//! Coordinated multi-agent Swarm engine built on top of [`DagOrchestrator`].
//!
//! Enforces Plan-First coordination, deterministic DAG + `owned_paths` conflict
//! validation, bounded parallel waves (1..=5, shared global worker pool), live
//! steering, sequential Tier 2 branch merges, and restart recovery (`PAUSED`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use nexus_harness::WorktreeManager;
use nexus_ledger::{
    NewSwarm, NewSwarmMessage, NewSwarmNode, NewTask, SwarmMessageRecord, SwarmNodeRecord,
    SwarmRecord,
};
use nexus_memory::prune_output;
use nexus_protocol::{
    EventType, ProjectSpec, Sensitivity, SwarmAutonomyMode, SwarmMessageKind, SwarmNodeStage,
    SwarmStatus, TaskStatus, new_id,
};
use nexus_router::{ChatRequest, Message, RouteQuery, StreamEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{Mutex as AsyncMutex, Notify, OwnedMutexGuard, Semaphore};
use tokio::task::{AbortHandle, JoinSet};

use crate::{
    CodeTaskOptions, CodeTaskOutcome, DagOrchestrator, OrchestratorError, PipelineStage, Result,
    TaskCheckpoint, detect_verify_command,
};

pub const MAX_SWARM_NODES: usize = 5;
pub const DEFAULT_SWARM_CONCURRENCY: i64 = 3;
pub const MAX_SWARM_CONCURRENCY: i64 = 5;
pub const DEFAULT_GLOBAL_SWARM_WORKERS: usize = 6;

fn global_swarm_worker_limit() -> usize {
    if cfg!(test) {
        return DEFAULT_GLOBAL_SWARM_WORKERS;
    }
    std::env::var("NEXUS_MAX_CONCURRENT_SWARM_WORKERS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map_or(DEFAULT_GLOBAL_SWARM_WORKERS, |v| v.clamp(2, 12))
}

fn default_role() -> String {
    "coder".to_owned()
}

fn default_source() -> String {
    "auto".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedNode {
    pub node_key: String,
    #[serde(default = "default_role")]
    pub role: String,
    #[serde(default)]
    pub fellow: Option<String>,
    pub title: String,
    pub objective: String,
    #[serde(default)]
    pub owned_paths: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default = "default_source")]
    pub preferred_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwarmPlan {
    #[serde(default)]
    pub title: Option<String>,
    pub nodes: Vec<PlannedNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathOverlapWarning {
    pub node_a: String,
    pub node_b: String,
    pub path_a: String,
    pub path_b: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedPlan {
    pub nodes: Vec<PlannedNode>,
    pub order: Vec<String>,
    pub overlaps: Vec<PathOverlapWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanValidationError {
    #[error("swarm plan must contain at least 1 worker node")]
    EmptyPlan,
    #[error("swarm plan has {0} nodes; maximum is {MAX_SWARM_NODES}")]
    TooManyNodes(usize),
    #[error("invalid node_key `{0}`: must match [a-z0-9_-]{{1,32}}")]
    InvalidNodeKey(String),
    #[error("duplicate node_key `{0}`")]
    DuplicateNodeKey(String),
    #[error("node `{0}` title cannot be empty")]
    EmptyTitle(String),
    #[error("node `{0}` objective cannot be empty")]
    EmptyObjective(String),
    #[error("node `{node}` depends on unknown node `{dep}`")]
    UnknownDependency { node: String, dep: String },
    #[error("node `{0}` cannot depend on itself")]
    SelfDependency(String),
    #[error("cyclic dependency detected among nodes: {0:?}")]
    Cycle(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CreateSwarmRequest {
    pub goal: String,
    #[serde(default = "default_autonomy")]
    pub autonomy_mode: SwarmAutonomyMode,
    #[serde(default = "default_max_conc")]
    pub max_concurrency: i64,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub source_hint: Option<String>,
    #[serde(default)]
    pub hierarchy_prompt: Option<String>,
    #[serde(default)]
    pub regent_role: Option<String>,
}

fn default_autonomy() -> SwarmAutonomyMode {
    SwarmAutonomyMode::Assisted
}

fn default_max_conc() -> i64 {
    DEFAULT_SWARM_CONCURRENCY
}

#[derive(Debug, Clone, Serialize)]
pub struct SwarmSnapshot {
    pub swarm: SwarmRecord,
    pub nodes: Vec<SwarmNodeRecord>,
    pub messages: Vec<SwarmMessageRecord>,
    pub overlaps: Vec<PathOverlapWarning>,
}

pub trait SwarmLiveSink: Send + Sync {
    fn on_partial(
        &self,
        swarm_id: &str,
        node_key: &str,
        task_id: &str,
        source: &str,
        step: usize,
        text: &str,
    );
    fn on_tool_call(
        &self,
        swarm_id: &str,
        node_key: &str,
        task_id: &str,
        tool: &str,
        target: Option<&str>,
    );
    fn on_finish(&self, swarm_id: &str, node_key: &str, task_id: &str, source: &str, failed: bool);
}

pub fn fellow_for_source(source: &str, idx: usize) -> &'static str {
    match source.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => "sage",
        "codex" | "codex-cli" => "wren",
        "antigravity" | "gemini" => "rook",
        "grok" | "grok-build" => "grak",
        _ => match idx % 5 {
            0 => "sage",
            1 => "wren",
            2 => "rook",
            3 => "grak",
            _ => "nib",
        },
    }
}

pub fn normalize_owned_path(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_owned();
    }
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    s = s.trim_matches('/').to_owned();
    if s.is_empty() && raw.trim() == "." {
        ".".to_owned()
    } else {
        s
    }
}

fn paths_overlap(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == "." || b == "." || a == b {
        return true;
    }
    b.starts_with(&format!("{a}/")) || a.starts_with(&format!("{b}/"))
}

fn is_valid_node_key(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 32
        && k.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Deterministically validates a Swarm DAG: checks 1..=5 node bounds, node keys,
/// required titles/objectives, acyclic `depends_on` via Kahn's algorithm, and
/// non-overlapping `owned_paths` across concurrently runnable workers.
pub fn validate_plan(
    nodes: &[PlannedNode],
) -> std::result::Result<ValidatedPlan, PlanValidationError> {
    if nodes.is_empty() {
        return Err(PlanValidationError::EmptyPlan);
    }
    if nodes.len() > MAX_SWARM_NODES {
        return Err(PlanValidationError::TooManyNodes(nodes.len()));
    }

    let mut normalized = Vec::with_capacity(nodes.len());
    let mut key_to_idx: HashMap<String, usize> = HashMap::with_capacity(nodes.len());
    for (idx, n) in nodes.iter().enumerate() {
        let key = n.node_key.trim().to_owned();
        if !is_valid_node_key(&key) {
            return Err(PlanValidationError::InvalidNodeKey(key));
        }
        if key_to_idx.insert(key.clone(), idx).is_some() {
            return Err(PlanValidationError::DuplicateNodeKey(key));
        }
        if n.title.trim().is_empty() {
            return Err(PlanValidationError::EmptyTitle(key));
        }
        if n.objective.trim().is_empty() {
            return Err(PlanValidationError::EmptyObjective(key));
        }
        let mut deps = Vec::with_capacity(n.depends_on.len());
        let mut dep_seen = HashSet::new();
        for d in &n.depends_on {
            let dk = d.trim().to_owned();
            if dk.is_empty() {
                continue;
            }
            if dk == key {
                return Err(PlanValidationError::SelfDependency(key));
            }
            if dep_seen.insert(dk.clone()) {
                deps.push(dk);
            }
        }
        let owned = n
            .owned_paths
            .iter()
            .map(|p| normalize_owned_path(p))
            .filter(|p| !p.is_empty())
            .collect();
        normalized.push(PlannedNode {
            node_key: key,
            role: if n.role.trim().is_empty() {
                default_role()
            } else {
                n.role.trim().to_owned()
            },
            fellow: n.fellow.clone(),
            title: n.title.trim().to_owned(),
            objective: n.objective.trim().to_owned(),
            owned_paths: owned,
            depends_on: deps,
            preferred_source: if n.preferred_source.trim().is_empty() {
                default_source()
            } else {
                n.preferred_source.trim().to_ascii_lowercase()
            },
        });
    }

    let n_len = normalized.len();
    let mut adj = vec![Vec::<usize>::new(); n_len];
    let mut in_deg = vec![0usize; n_len];
    for (idx, node) in normalized.iter().enumerate() {
        for dep in &node.depends_on {
            let Some(&dep_idx) = key_to_idx.get(dep) else {
                return Err(PlanValidationError::UnknownDependency {
                    node: node.node_key.clone(),
                    dep: dep.clone(),
                });
            };
            adj[dep_idx].push(idx);
            in_deg[idx] += 1;
        }
    }

    let mut q = VecDeque::new();
    for (idx, &deg) in in_deg.iter().enumerate() {
        if deg == 0 {
            q.push_back(idx);
        }
    }
    let mut order_idx = Vec::with_capacity(n_len);
    while let Some(u) = q.pop_front() {
        order_idx.push(u);
        for &v in &adj[u] {
            in_deg[v] -= 1;
            if in_deg[v] == 0 {
                q.push_back(v);
            }
        }
    }
    if order_idx.len() != n_len {
        let cyclic: Vec<String> = normalized
            .iter()
            .enumerate()
            .filter(|(i, _)| in_deg[*i] > 0)
            .map(|(_, node)| node.node_key.clone())
            .collect();
        return Err(PlanValidationError::Cycle(cyclic));
    }

    // Compute transitive reachability so any pair without an ancestor/descendant
    // edge is treated as potentially concurrent.
    let mut reaches = vec![vec![false; n_len]; n_len];
    for &u in order_idx.iter().rev() {
        for &v in &adj[u] {
            reaches[u][v] = true;
            for k in 0..n_len {
                if reaches[v][k] {
                    reaches[u][k] = true;
                }
            }
        }
    }

    let mut overlaps = Vec::new();
    for i in 0..n_len {
        for j in (i + 1)..n_len {
            if reaches[i][j] || reaches[j][i] {
                continue;
            }
            for pa in &normalized[i].owned_paths {
                for pb in &normalized[j].owned_paths {
                    if paths_overlap(pa, pb) {
                        overlaps.push(PathOverlapWarning {
                            node_a: normalized[i].node_key.clone(),
                            node_b: normalized[j].node_key.clone(),
                            path_a: pa.clone(),
                            path_b: pb.clone(),
                        });
                    }
                }
            }
        }
    }

    let order = order_idx
        .into_iter()
        .map(|i| normalized[i].node_key.clone())
        .collect();
    Ok(ValidatedPlan {
        nodes: normalized,
        order,
        overlaps,
    })
}

pub fn overlaps_from_records(nodes: &[SwarmNodeRecord]) -> Vec<PathOverlapWarning> {
    let planned: Vec<PlannedNode> = nodes
        .iter()
        .map(|n| PlannedNode {
            node_key: n.node_key.clone(),
            role: n.role.clone(),
            fellow: Some(n.fellow.clone()),
            title: n.title.clone(),
            objective: n.objective.clone(),
            owned_paths: n.owned_paths.clone(),
            depends_on: n.depends_on.clone(),
            preferred_source: n.preferred_source.clone(),
        })
        .collect();
    validate_plan(&planned)
        .map(|v| v.overlaps)
        .unwrap_or_default()
}

#[derive(Default)]
struct SwarmRuntimeState {
    active_loops: HashSet<String>,
    notifies: HashMap<String, Arc<Notify>>,
    paused: HashSet<String>,
    cancelled: HashSet<String>,
    loop_aborts: HashMap<String, AbortHandle>,
    active_tasks: HashMap<(String, String), String>,
    steer_inboxes: HashMap<(String, String), Vec<String>>,
    swarm_locks: HashMap<String, Arc<AsyncMutex<()>>>,
}

#[derive(Clone)]
pub struct SwarmRunner {
    orch: DagOrchestrator,
    runtime: Arc<Mutex<SwarmRuntimeState>>,
    live_sink: Option<Arc<dyn SwarmLiveSink>>,
    global_worker_sem: Arc<Semaphore>,
}

impl SwarmRunner {
    pub fn new(orch: DagOrchestrator) -> Self {
        Self {
            orch,
            runtime: Arc::default(),
            live_sink: None,
            global_worker_sem: Arc::new(Semaphore::new(global_swarm_worker_limit())),
        }
    }

    pub fn with_global_worker_limit(mut self, limit: usize) -> Self {
        self.global_worker_sem = Arc::new(Semaphore::new(limit.clamp(1, 12)));
        self
    }

    pub fn with_live_sink(mut self, sink: Arc<dyn SwarmLiveSink>) -> Self {
        self.live_sink = Some(sink);
        self
    }

    pub fn orchestrator(&self) -> &DagOrchestrator {
        &self.orch
    }

    fn get_notify(&self, swarm_id: &str) -> Arc<Notify> {
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.notifies
            .entry(swarm_id.to_owned())
            .or_insert_with(|| Arc::new(Notify::new()))
            .clone()
    }

    async fn acquire_swarm_lock(&self, swarm_id: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            Arc::clone(
                rt.swarm_locks
                    .entry(swarm_id.to_owned())
                    .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
            )
        };
        lock.lock_owned().await
    }

    pub async fn get_snapshot(&self, swarm_id: &str) -> Result<Option<SwarmSnapshot>> {
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Ok(None);
        };
        let nodes = self.orch.ledger().list_swarm_nodes(swarm_id).await?;
        let messages = self
            .orch
            .ledger()
            .list_swarm_messages(swarm_id, 500)
            .await?;
        let overlaps = overlaps_from_records(&nodes);
        Ok(Some(SwarmSnapshot {
            swarm,
            nodes,
            messages,
            overlaps,
        }))
    }

    /// Creates a new Swarm in `PLANNING`, runs the read-only Plan-First coordinator
    /// turn, validates the resulting DAG, creates worker child tasks, and either
    /// pauses in `AWAITING_PLAN` (assisted / unresolved overlap / `!auto_start`)
    /// or launches parallel execution (`auto` + clean plan).
    pub async fn create_and_plan(
        &self,
        project_id: &str,
        project: &ProjectSpec,
        req: CreateSwarmRequest,
    ) -> Result<SwarmSnapshot> {
        let goal = req.goal.trim();
        if goal.is_empty() || goal.chars().count() > 8_000 {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "goal must be 1..=8000 characters",
            )));
        }
        let repo_path = Path::new(&project.repo_path);
        if !repo_path.join(".git").exists() {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("project `{project_id}` repository is not a git repo"),
            )));
        }
        let redacted_goal = self.orch.dlp().redact(goal)?;
        let safe_goal = redacted_goal.text.trim().to_owned();

        let swarm_id = new_id("swm");
        let root_task_id = new_id("tsk");
        self.orch
            .ledger()
            .insert_task(&NewTask {
                task_id: &root_task_id,
                root_task_id: &root_task_id,
                parent_task_id: None,
                role: "architect",
                objective: &safe_goal,
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await?;
        self.orch
            .ledger()
            .set_task_project_and_budget(&root_task_id, Some(project_id), None)
            .await?;

        let initial_title = prune_output(&safe_goal, 72);
        let max_conc = req.max_concurrency.clamp(1, MAX_SWARM_CONCURRENCY);
        self.orch
            .ledger()
            .create_swarm(&NewSwarm {
                swarm_id: &swarm_id,
                project_id,
                root_task_id: &root_task_id,
                title: &initial_title,
                goal: &safe_goal,
                autonomy_mode: req.autonomy_mode,
                status: SwarmStatus::Planning,
                max_concurrency: max_conc,
                plan_json: None,
            })
            .await?;

        let raw_plan = self
            .generate_plan(
                &root_task_id,
                project,
                &safe_goal,
                req.source_hint.as_deref(),
                req.hierarchy_prompt.as_deref(),
                req.regent_role.as_deref(),
            )
            .await;

        let source_hint = req
            .source_hint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        let mut planned_nodes = raw_plan.nodes;
        if let Some(hint) = &source_hint {
            for node in &mut planned_nodes {
                if node.preferred_source.is_empty() || node.preferred_source == "auto" {
                    node.preferred_source = hint.clone();
                }
            }
        }

        let validated = match validate_plan(&planned_nodes) {
            Ok(v) => v,
            Err(_) => {
                let fallback = deterministic_fallback_plan(&safe_goal, source_hint.as_deref());
                validate_plan(&fallback.nodes).map_err(|e| {
                    OrchestratorError::Io(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        e.to_string(),
                    ))
                })?
            }
        };

        let title = raw_plan
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| initial_title.clone());
        let plan_json = serde_json::to_string(&SwarmPlan {
            title: Some(title.clone()),
            nodes: validated.nodes.clone(),
        })?;

        self.materialize_nodes(&swarm_id, &root_task_id, project_id, &validated.nodes)
            .await?;

        let should_autostart = req.autonomy_mode == SwarmAutonomyMode::Auto
            && req.auto_start
            && validated.overlaps.is_empty();
        let next_status = if should_autostart {
            SwarmStatus::Running
        } else {
            SwarmStatus::AwaitingPlan
        };

        self.orch
            .ledger()
            .update_swarm_plan(&swarm_id, &plan_json, next_status)
            .await?;

        let plan_summary = format!(
            "Planned {} worker(s): {}",
            validated.nodes.len(),
            validated
                .nodes
                .iter()
                .map(|n| n.title.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        self.orch
            .ledger()
            .append_swarm_message(&NewSwarmMessage {
                msg_id: &new_id("msg"),
                swarm_id: &swarm_id,
                from_node: "coordinator",
                to_node: "all",
                kind: SwarmMessageKind::Plan,
                body: &plan_summary,
            })
            .await?;

        self.emit_swarm_event(
            &root_task_id,
            EventType::SwarmPlanned,
            json!({
                "swarm_id": swarm_id,
                "project_id": project_id,
                "status": next_status,
                "node_count": validated.nodes.len(),
                "overlaps": validated.overlaps.len(),
            }),
        )
        .await;

        if should_autostart {
            self.spawn_wave_loop(swarm_id.clone(), project.clone());
        } else {
            let _ = self
                .orch
                .ledger()
                .update_task_status(&root_task_id, TaskStatus::WaitingApproval)
                .await;
        }

        self.get_snapshot(&swarm_id)
            .await?
            .ok_or_else(|| OrchestratorError::TaskNotFound(swarm_id))
    }

    /// Validates user edits to a pending plan, updates child tasks & nodes,
    /// and begins wave execution.
    pub async fn approve_plan(
        &self,
        swarm_id: &str,
        project: &ProjectSpec,
        edited_nodes: Option<Vec<PlannedNode>>,
    ) -> Result<SwarmSnapshot> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Err(OrchestratorError::TaskNotFound(swarm_id.to_owned()));
        };
        if !matches!(
            swarm.status,
            SwarmStatus::AwaitingPlan | SwarmStatus::Paused
        ) {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "swarm `{swarm_id}` is in `{}` (expected AWAITING_PLAN)",
                    swarm.status
                ),
            )));
        }

        let existing = self.orch.ledger().list_swarm_nodes(swarm_id).await?;
        let candidate_nodes = match edited_nodes {
            Some(nodes) => nodes,
            None => existing
                .iter()
                .map(|n| PlannedNode {
                    node_key: n.node_key.clone(),
                    role: n.role.clone(),
                    fellow: Some(n.fellow.clone()),
                    title: n.title.clone(),
                    objective: n.objective.clone(),
                    owned_paths: n.owned_paths.clone(),
                    depends_on: n.depends_on.clone(),
                    preferred_source: n.preferred_source.clone(),
                })
                .collect(),
        };

        let mut validated = validate_plan(&candidate_nodes).map_err(|e| {
            OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                e.to_string(),
            ))
        })?;
        for n in &mut validated.nodes {
            n.objective = self.orch.dlp().redact(&n.objective)?.text;
        }

        let existing_by_key: HashMap<String, SwarmNodeRecord> = existing
            .into_iter()
            .map(|n| (n.node_key.clone(), n))
            .collect();
        let mut new_nodes = Vec::with_capacity(validated.nodes.len());
        let mut kept_tasks = HashSet::new();

        for (idx, n) in validated.nodes.iter().enumerate() {
            let fellow = n
                .fellow
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fellow_for_source(&n.preferred_source, idx))
                .to_owned();
            let full_obj = format_worker_objective(&n.objective, &n.owned_paths);
            let task_id = if let Some(prev) = existing_by_key.get(&n.node_key) {
                self.orch
                    .ledger()
                    .update_task_plan_fields(&prev.task_id, &n.role, &full_obj)
                    .await?;
                kept_tasks.insert(prev.task_id.clone());
                prev.task_id.clone()
            } else {
                let tid = self
                    .orch
                    .recruit_child(
                        &swarm.root_task_id,
                        &n.role,
                        &full_obj,
                        Some(&swarm.project_id),
                        Sensitivity::Standard,
                    )
                    .await?;
                kept_tasks.insert(tid.clone());
                tid
            };
            new_nodes.push((n.clone(), fellow, task_id, idx as i64));
        }

        for prev in existing_by_key.values() {
            if !kept_tasks.contains(&prev.task_id) {
                let _ = self.orch.cancel_child(&prev.task_id).await;
            }
        }

        let insert_refs: Vec<NewSwarmNode<'_>> = new_nodes
            .iter()
            .map(|(n, fellow, tid, order)| NewSwarmNode {
                swarm_id,
                task_id: tid,
                node_key: &n.node_key,
                role: &n.role,
                fellow,
                title: &n.title,
                objective: &n.objective,
                owned_paths: &n.owned_paths,
                depends_on: &n.depends_on,
                preferred_source: &n.preferred_source,
                stage: existing_by_key
                    .get(&n.node_key)
                    .map(|p| p.stage)
                    .unwrap_or(SwarmNodeStage::Queued),
                sort_order: *order,
            })
            .collect();
        self.orch
            .ledger()
            .replace_swarm_nodes(swarm_id, &insert_refs)
            .await?;

        let plan_json = serde_json::to_string(&SwarmPlan {
            title: Some(swarm.title.clone()),
            nodes: validated.nodes.clone(),
        })?;
        self.orch
            .ledger()
            .update_swarm_plan(swarm_id, &plan_json, SwarmStatus::Running)
            .await?;
        let _ = self
            .orch
            .ledger()
            .update_task_status(&swarm.root_task_id, TaskStatus::WaitingChildren)
            .await;

        self.emit_swarm_event(
            &swarm.root_task_id,
            EventType::SwarmPlanned,
            json!({
                "swarm_id": swarm_id,
                "project_id": swarm.project_id,
                "status": SwarmStatus::Running,
                "node_count": validated.nodes.len(),
            }),
        )
        .await;

        {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.paused.remove(swarm_id);
            rt.cancelled.remove(swarm_id);
        }
        self.spawn_wave_loop(swarm_id.to_owned(), project.clone());

        self.get_snapshot(swarm_id)
            .await?
            .ok_or_else(|| OrchestratorError::TaskNotFound(swarm_id.to_owned()))
    }

    pub async fn steer_node(
        &self,
        swarm_id: &str,
        node_key: &str,
        project: &ProjectSpec,
        message: &str,
    ) -> Result<()> {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "steer message cannot be empty",
            )));
        }
        let safe_msg = self.orch.dlp().redact(trimmed)?.text;

        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Err(OrchestratorError::TaskNotFound(swarm_id.to_owned()));
        };
        if swarm.status == SwarmStatus::Cancelled {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("swarm `{swarm_id}` is cancelled"),
            )));
        }
        let Some(node) = self
            .orch
            .ledger()
            .get_swarm_node(swarm_id, node_key)
            .await?
        else {
            return Err(OrchestratorError::TaskNotFound(format!(
                "{swarm_id}/{node_key}"
            )));
        };
        self.orch
            .ledger()
            .append_swarm_message(&NewSwarmMessage {
                msg_id: &new_id("msg"),
                swarm_id,
                from_node: "user",
                to_node: node_key,
                kind: SwarmMessageKind::Steer,
                body: &safe_msg,
            })
            .await?;
        self.emit_swarm_event(
            &node.task_id,
            EventType::SwarmSteer,
            json!({
                "swarm_id": swarm_id,
                "node_key": node_key,
                "task_id": node.task_id,
                "project_id": swarm.project_id,
            }),
        )
        .await;

        let is_running = {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            let active = rt
                .active_tasks
                .contains_key(&(swarm_id.to_owned(), node_key.to_owned()));
            if active {
                rt.steer_inboxes
                    .entry((swarm_id.to_owned(), node_key.to_owned()))
                    .or_default()
                    .push(safe_msg.clone());
            }
            active
        };

        if !is_running
            && matches!(
                node.stage,
                SwarmNodeStage::Failed | SwarmNodeStage::Blocked | SwarmNodeStage::AwaitingMerge
            )
        {
            self.requeue_node_with_feedback(&swarm, &node, Some(safe_msg))
                .await?;
            self.spawn_wave_loop(swarm_id.to_owned(), project.clone());
        }
        Ok(())
    }

    pub async fn retry_node(
        &self,
        swarm_id: &str,
        node_key: &str,
        project: &ProjectSpec,
    ) -> Result<()> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Err(OrchestratorError::TaskNotFound(swarm_id.to_owned()));
        };
        if swarm.status == SwarmStatus::Cancelled {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("swarm `{swarm_id}` is cancelled"),
            )));
        }
        let Some(node) = self
            .orch
            .ledger()
            .get_swarm_node(swarm_id, node_key)
            .await?
        else {
            return Err(OrchestratorError::TaskNotFound(format!(
                "{swarm_id}/{node_key}"
            )));
        };
        self.requeue_node_with_feedback(&swarm, &node, None).await?;
        self.spawn_wave_loop(swarm_id.to_owned(), project.clone());
        Ok(())
    }

    pub async fn cancel_node(&self, swarm_id: &str, node_key: &str) -> Result<()> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Err(OrchestratorError::TaskNotFound(swarm_id.to_owned()));
        };
        let Some(node) = self
            .orch
            .ledger()
            .get_swarm_node(swarm_id, node_key)
            .await?
        else {
            return Err(OrchestratorError::TaskNotFound(format!(
                "{swarm_id}/{node_key}"
            )));
        };
        let _ = self.orch.cancel_child(&node.task_id).await;
        self.orch
            .ledger()
            .update_swarm_node_stage(swarm_id, node_key, SwarmNodeStage::Failed)
            .await?;
        self.orch
            .ledger()
            .append_swarm_message(&NewSwarmMessage {
                msg_id: &new_id("msg"),
                swarm_id,
                from_node: "coordinator",
                to_node: node_key,
                kind: SwarmMessageKind::Blocker,
                body: "Worker cancelled by user.",
            })
            .await?;
        self.emit_swarm_event(
            &node.task_id,
            EventType::SwarmStage,
            json!({
                "swarm_id": swarm_id,
                "node_key": node_key,
                "task_id": node.task_id,
                "stage": SwarmNodeStage::Failed,
                "project_id": swarm.project_id,
            }),
        )
        .await;
        self.get_notify(swarm_id).notify_one();
        Ok(())
    }

    async fn record_node_merged_locked(
        &self,
        swarm_id: &str,
        node: &SwarmNodeRecord,
        project_id: &str,
        msg: &str,
    ) -> Result<()> {
        let existing_summary = node.summary_md.as_deref().unwrap_or_default();
        let next_summary = if existing_summary.is_empty() {
            msg.to_owned()
        } else {
            format!("{existing_summary}\nMerge: {msg}")
        };
        // Persist summary & handoff message before marking Done so finalizers observe complete state.
        self.orch
            .ledger()
            .update_swarm_node_summary(swarm_id, &node.node_key, &next_summary)
            .await?;
        self.orch
            .ledger()
            .append_swarm_message(&NewSwarmMessage {
                msg_id: &new_id("msg"),
                swarm_id,
                from_node: &node.node_key,
                to_node: "coordinator",
                kind: SwarmMessageKind::Summary,
                body: msg,
            })
            .await?;
        self.orch
            .ledger()
            .update_swarm_node_stage(swarm_id, &node.node_key, SwarmNodeStage::Done)
            .await?;
        self.emit_swarm_event(
            &node.task_id,
            EventType::SwarmStage,
            json!({
                "swarm_id": swarm_id,
                "node_key": node.node_key,
                "task_id": node.task_id,
                "stage": SwarmNodeStage::Done,
                "project_id": project_id,
            }),
        )
        .await;
        self.try_finalize_swarm_locked(swarm_id).await
    }

    pub async fn merge_node(
        &self,
        swarm_id: &str,
        node_key: &str,
        project: &ProjectSpec,
    ) -> Result<String> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Err(OrchestratorError::TaskNotFound(swarm_id.to_owned()));
        };
        if matches!(
            swarm.status,
            SwarmStatus::Cancelled | SwarmStatus::Done | SwarmStatus::Failed
        ) {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("swarm `{swarm_id}` is `{}` and cannot merge", swarm.status),
            )));
        }
        let Some(node) = self
            .orch
            .ledger()
            .get_swarm_node(swarm_id, node_key)
            .await?
        else {
            return Err(OrchestratorError::TaskNotFound(format!(
                "{swarm_id}/{node_key}"
            )));
        };
        if node.stage != SwarmNodeStage::AwaitingMerge {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "worker `{node_key}` is in stage `{}` (expected awaiting_merge)",
                    node.stage
                ),
            )));
        }

        // Self-heal a previously failed merge where the task was flipped to FAILED
        // while the swarm node remained awaiting_merge with its merge checkpoint intact.
        if let Some(task) = self.orch.ledger().get_task(&node.task_id).await?
            && task.status == TaskStatus::Failed
            && task
                .checkpoint_json
                .as_deref()
                .and_then(|raw| serde_json::from_str::<TaskCheckpoint>(raw).ok())
                .is_some_and(|cp| cp.stage == PipelineStage::AwaitingMergeApproval)
        {
            let _ = self
                .orch
                .ledger()
                .update_task_status_unless_cancelled(&node.task_id, TaskStatus::WaitingApproval)
                .await;
        }

        match self.orch.complete_approved_merge(&node.task_id).await {
            Ok(msg) => {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let _ = self
                    .orch
                    .ledger()
                    .mark_task_tool_approval_done(&node.task_id, "git.merge_main", &msg, ts)
                    .await;
                self.record_node_merged_locked(swarm_id, &node, &swarm.project_id, &msg)
                    .await?;
                if let Some(updated) = self.orch.ledger().get_swarm(swarm_id).await?
                    && updated.status == SwarmStatus::Running
                {
                    self.spawn_wave_loop(swarm_id.to_owned(), project.clone());
                }
                Ok(msg)
            }
            Err(err) => {
                let detail = err.to_string();
                let lower = detail.to_ascii_lowercase();
                let is_dirty_target =
                    lower.contains("uncommitted changes") || lower.contains("clean or stash");
                let body = if is_dirty_target {
                    format!(
                        "Merge blocked for `{node_key}` (dirty target repository): {detail}. Commit or stash local changes in the main repository, then retry Merge."
                    )
                } else {
                    format!(
                        "Merge conflict or blocked merge for `{node_key}`: {detail}. Ask worker to rebase & resolve."
                    )
                };
                self.orch
                    .ledger()
                    .append_swarm_message(&NewSwarmMessage {
                        msg_id: &new_id("msg"),
                        swarm_id,
                        from_node: "coordinator",
                        to_node: node_key,
                        kind: SwarmMessageKind::Blocker,
                        body: &body,
                    })
                    .await?;
                self.emit_swarm_event(
                    &node.task_id,
                    EventType::SwarmMessage,
                    json!({
                        "swarm_id": swarm_id,
                        "node_key": node_key,
                        "task_id": node.task_id,
                        "project_id": swarm.project_id,
                    }),
                )
                .await;
                Err(err)
            }
        }
    }

    pub async fn pause_swarm(&self, swarm_id: &str) -> Result<bool> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Ok(false);
        };
        {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.paused.insert(swarm_id.to_owned());
        }
        self.orch
            .ledger()
            .update_swarm_status(swarm_id, SwarmStatus::Paused)
            .await?;
        self.emit_swarm_event(
            &swarm.root_task_id,
            EventType::SwarmStage,
            json!({
                "swarm_id": swarm_id,
                "status": SwarmStatus::Paused,
                "project_id": swarm.project_id,
            }),
        )
        .await;
        self.get_notify(swarm_id).notify_one();
        Ok(true)
    }

    pub async fn resume_swarm(&self, swarm_id: &str, project: &ProjectSpec) -> Result<bool> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Ok(false);
        };
        if swarm.status != SwarmStatus::Paused {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "swarm `{swarm_id}` is `{}` (only PAUSED swarms can resume)",
                    swarm.status
                ),
            )));
        }
        if swarm
            .plan_json
            .as_deref()
            .is_none_or(|p| p.trim().is_empty())
        {
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("swarm `{swarm_id}` has no approved plan to resume"),
            )));
        }
        let nodes = self.orch.ledger().list_swarm_nodes(swarm_id).await?;
        for n in &nodes {
            if matches!(
                n.stage,
                SwarmNodeStage::Coding | SwarmNodeStage::Verifying | SwarmNodeStage::Reviewing
            ) {
                self.orch
                    .ledger()
                    .update_swarm_node_stage(swarm_id, &n.node_key, SwarmNodeStage::Queued)
                    .await?;
            }
        }
        {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.paused.remove(swarm_id);
            rt.cancelled.remove(swarm_id);
        }
        self.orch
            .ledger()
            .update_swarm_status(swarm_id, SwarmStatus::Running)
            .await?;
        self.emit_swarm_event(
            &swarm.root_task_id,
            EventType::SwarmStage,
            json!({
                "swarm_id": swarm_id,
                "status": SwarmStatus::Running,
                "project_id": swarm.project_id,
            }),
        )
        .await;
        self.spawn_wave_loop(swarm_id.to_owned(), project.clone());
        Ok(true)
    }

    pub async fn cancel_swarm(&self, swarm_id: &str) -> Result<Vec<String>> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Ok(Vec::new());
        };
        let nodes = self.orch.ledger().list_swarm_nodes(swarm_id).await?;
        let abort_handle = {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.cancelled.insert(swarm_id.to_owned());
            rt.paused.remove(swarm_id);
            rt.loop_aborts.remove(swarm_id)
        };
        if let Some(h) = abort_handle {
            h.abort();
        }
        let _ = self.orch.cancel_child(&swarm.root_task_id).await;
        if let Ok(pending) = self.orch.ledger().list_pending_approvals().await {
            let node_task_set: HashSet<&str> = nodes.iter().map(|n| n.task_id.as_str()).collect();
            for apr in pending {
                if node_task_set.contains(apr.task_id.as_str()) {
                    let _ = self
                        .orch
                        .ledger()
                        .decide_approval(
                            &apr.approval_id,
                            nexus_protocol::ApprovalDecision::Expired,
                            "swarm_cancel",
                        )
                        .await;
                }
            }
        }
        self.orch
            .ledger()
            .update_swarm_status(swarm_id, SwarmStatus::Cancelled)
            .await?;
        let mut task_ids = Vec::with_capacity(nodes.len());
        for n in nodes {
            task_ids.push(n.task_id);
            if n.stage != SwarmNodeStage::Done {
                let _ = self
                    .orch
                    .ledger()
                    .update_swarm_node_stage(swarm_id, &n.node_key, SwarmNodeStage::Failed)
                    .await;
            }
        }
        self.emit_swarm_event(
            &swarm.root_task_id,
            EventType::SwarmStage,
            json!({
                "swarm_id": swarm_id,
                "status": SwarmStatus::Cancelled,
                "project_id": swarm.project_id,
            }),
        )
        .await;
        Ok(task_ids)
    }

    /// Removes worktrees owned by `Done`, `Cancelled`, or terminal `Failed`
    /// swarm nodes that remain inside the managed `worktrees_root`, returning
    /// the cleaned `task_id`s (for PTY reaping).
    pub async fn cleanup_worktrees(
        &self,
        swarm_id: &str,
        project: &ProjectSpec,
    ) -> Result<Vec<String>> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Ok(Vec::new());
        };
        let nodes = self.orch.ledger().list_swarm_nodes(swarm_id).await?;
        let root_canon =
            nexus_protocol::os::canonicalize(self.orch.worktrees().worktrees_root()).ok();
        let repo_path = Path::new(&project.repo_path);
        let mut cleaned = Vec::new();
        for n in nodes {
            if !matches!(n.stage, SwarmNodeStage::Done | SwarmNodeStage::Failed)
                && swarm.status != SwarmStatus::Cancelled
            {
                continue;
            }
            let Some(task) = self.orch.ledger().get_task(&n.task_id).await? else {
                continue;
            };
            if matches!(
                task.status,
                TaskStatus::Queued | TaskStatus::Running | TaskStatus::WaitingApproval
            ) {
                continue;
            }
            let Some(wt_str) = task.worktree_path.as_deref() else {
                continue;
            };
            let wt_path = Path::new(wt_str);
            if !wt_path.exists() {
                continue;
            }
            let confined = root_canon.as_ref().is_some_and(|rc| {
                nexus_protocol::os::canonicalize(wt_path)
                    .ok()
                    .is_some_and(|wc| wc.starts_with(rc) && wc != *rc)
            });
            if confined
                && WorktreeManager::remove(repo_path, wt_path, task.branch_name.as_deref(), true)
                    .await
                    .is_ok()
            {
                cleaned.push(n.task_id);
            }
        }
        Ok(cleaned)
    }

    async fn requeue_node_with_feedback(
        &self,
        swarm: &SwarmRecord,
        node: &SwarmNodeRecord,
        feedback: Option<String>,
    ) -> Result<()> {
        if let Ok(pending) = self.orch.ledger().list_pending_approvals().await {
            for apr in pending {
                if apr.task_id == node.task_id && apr.tool_name == "git.merge_main" {
                    let expired = self
                        .orch
                        .ledger()
                        .decide_approval(
                            &apr.approval_id,
                            nexus_protocol::ApprovalDecision::Expired,
                            "swarm_requeue",
                        )
                        .await?;
                    if !expired {
                        return Err(OrchestratorError::Io(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            format!(
                                "merge approval for `{}` resolved concurrently; refresh state",
                                node.node_key
                            ),
                        )));
                    }
                }
            }
        }
        if let Some(task) = self.orch.ledger().get_task(&node.task_id).await? {
            if let Some(cp_raw) = task.checkpoint_json.as_deref()
                && let Ok(mut cp) = serde_json::from_str::<TaskCheckpoint>(cp_raw)
            {
                cp.stage = PipelineStage::Coding;
                if let Some(fb) = feedback {
                    cp.last_feedback = Some(fb);
                }
                let cp_json = serde_json::to_string(&cp)?;
                let saved = self
                    .orch
                    .ledger()
                    .save_task_checkpoint(
                        &node.task_id,
                        TaskStatus::Queued,
                        i64::from(cp.round),
                        &cp_json,
                        None,
                    )
                    .await?;
                if !saved {
                    return Err(OrchestratorError::Io(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "worker task `{}` is cancelled and cannot be requeued",
                            node.node_key
                        ),
                    )));
                }
            } else {
                let updated = self
                    .orch
                    .ledger()
                    .update_task_status_unless_cancelled(&node.task_id, TaskStatus::Queued)
                    .await?;
                if !updated {
                    return Err(OrchestratorError::Io(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "worker task `{}` is cancelled and cannot be requeued",
                            node.node_key
                        ),
                    )));
                }
            }
        }

        self.orch
            .ledger()
            .update_swarm_node_stage(&swarm.swarm_id, &node.node_key, SwarmNodeStage::Queued)
            .await?;

        // Re-queue downstream nodes that were only blocked waiting on this node.
        let all_nodes = self.orch.ledger().list_swarm_nodes(&swarm.swarm_id).await?;
        for other in &all_nodes {
            if other.stage == SwarmNodeStage::Blocked
                && other.depends_on.iter().any(|d| d == &node.node_key)
            {
                self.orch
                    .ledger()
                    .update_swarm_node_stage(
                        &swarm.swarm_id,
                        &other.node_key,
                        SwarmNodeStage::Queued,
                    )
                    .await?;
            }
        }

        if matches!(
            swarm.status,
            SwarmStatus::Failed | SwarmStatus::Paused | SwarmStatus::Done
        ) {
            self.orch
                .ledger()
                .update_swarm_status(&swarm.swarm_id, SwarmStatus::Running)
                .await?;
        }
        self.emit_swarm_event(
            &node.task_id,
            EventType::SwarmStage,
            json!({
                "swarm_id": swarm.swarm_id,
                "node_key": node.node_key,
                "task_id": node.task_id,
                "stage": SwarmNodeStage::Queued,
                "project_id": swarm.project_id,
            }),
        )
        .await;
        Ok(())
    }

    async fn materialize_nodes(
        &self,
        swarm_id: &str,
        root_task_id: &str,
        project_id: &str,
        nodes: &[PlannedNode],
    ) -> Result<Vec<SwarmNodeRecord>> {
        let mut insert_rows = Vec::with_capacity(nodes.len());
        let mut owned_strings: Vec<(String, String, PlannedNode)> = Vec::with_capacity(nodes.len());
        for (idx, n) in nodes.iter().enumerate() {
            let full_obj = format_worker_objective(&n.objective, &n.owned_paths);
            let tid = self
                .orch
                .recruit_child(
                    root_task_id,
                    &n.role,
                    &full_obj,
                    Some(project_id),
                    Sensitivity::Standard,
                )
                .await?;
            let fellow = n
                .fellow
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fellow_for_source(&n.preferred_source, idx))
                .to_owned();
            owned_strings.push((tid, fellow, n.clone()));
        }
        for (idx, (tid, fellow, n)) in owned_strings.iter().enumerate() {
            insert_rows.push(NewSwarmNode {
                swarm_id,
                task_id: tid,
                node_key: &n.node_key,
                role: &n.role,
                fellow,
                title: &n.title,
                objective: &n.objective,
                owned_paths: &n.owned_paths,
                depends_on: &n.depends_on,
                preferred_source: &n.preferred_source,
                stage: SwarmNodeStage::Queued,
                sort_order: idx as i64,
            });
        }
        Ok(self
            .orch
            .ledger()
            .replace_swarm_nodes(swarm_id, &insert_rows)
            .await?)
    }

    async fn generate_plan(
        &self,
        root_task_id: &str,
        project: &ProjectSpec,
        safe_goal: &str,
        source_hint: Option<&str>,
        hierarchy_prompt: Option<&str>,
        regent_role: Option<&str>,
    ) -> SwarmPlan {
        let repo_path = Path::new(&project.repo_path);
        let context = inspect_workspace_readonly(repo_path);
        let safe_ctx = self
            .orch
            .dlp()
            .redact(&context)
            .map(|r| r.text)
            .unwrap_or_default();

        let hierarchy_block = hierarchy_prompt
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|h| self.orch.dlp().redact(h).ok().map(|r| r.text))
            .map(|h| format!("\nHierarchy & recruitment policy:\n{h}\n"))
            .unwrap_or_default();

        let prompt = format!(
            "Plan a multi-agent coding swarm for this goal.\n\
             Return ONLY valid JSON matching:\n\
             {{\"title\":\"short title\",\"nodes\":[{{\"node_key\":\"slug\",\"role\":\"coder\",\"title\":\"short\",\"objective\":\"what to change\",\"owned_paths\":[\"dir/or/file\"],\"depends_on\":[],\"preferred_source\":\"auto\"}}]}}\n\
             Rules:\n\
             - 2 to 5 worker nodes max.\n\
             - Ensure parallel nodes have NON-OVERLAPPING `owned_paths`, or serialize via `depends_on`.\n\
             - `preferred_source` is one of: auto, claude, codex, grok, antigravity.\
             {hierarchy_block}\n\
             Goal: {safe_goal}\n\nWorkspace snapshot:\n{safe_ctx}"
        );
        let role = {
            let cfg = self.orch.router().config();
            pick_planner_role(&cfg, regent_role)
        };
        if let Some(role_name) = role {
            let query = RouteQuery::role(&role_name);
            let req = ChatRequest {
                system: Some(
                    "You are a technical software architect. Output strictly compact JSON without markdown commentary."
                        .to_owned(),
                ),
                messages: vec![Message::user(prompt)],
                ..ChatRequest::default()
            };
            if let Ok(routed) = self
                .orch
                .router()
                .call(root_task_id, &query, &req, &mut |_| {})
                .await
            {
                let text = routed.response.text();
                if let Some(plan) = parse_plan_json(&text) {
                    return plan;
                }
            }
        }
        deterministic_fallback_plan(safe_goal, source_hint)
    }

    fn spawn_wave_loop(&self, swarm_id: String, project: ProjectSpec) {
        let notify = self.get_notify(&swarm_id);
        {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            if rt.active_loops.contains(&swarm_id) {
                notify.notify_one();
                return;
            }
            rt.active_loops.insert(swarm_id.clone());
        }

        let runner = self.clone();
        let swarm_id_loop = swarm_id.clone();
        let handle = tokio::spawn(async move {
            runner
                .run_wave_loop(swarm_id_loop.clone(), project, notify)
                .await;
            let mut rt = runner.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.active_loops.remove(&swarm_id_loop);
            rt.loop_aborts.remove(&swarm_id_loop);
        });
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.loop_aborts.insert(swarm_id, handle.abort_handle());
    }

    async fn run_wave_loop(&self, swarm_id: String, project: ProjectSpec, notify: Arc<Notify>) {
        type GlobalAcqFuture = std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = std::result::Result<
                            tokio::sync::OwnedSemaphorePermit,
                            tokio::sync::AcquireError,
                        >,
                    > + Send,
            >,
        >;

        let mut in_flight: HashSet<String> = HashSet::new();
        let mut join_set: JoinSet<(String, Result<CodeTaskOutcome>)> = JoinSet::new();
        let mut sem: Option<Arc<Semaphore>> = None;
        let mut reserved_global_permit: Option<tokio::sync::OwnedSemaphorePermit> = None;
        let mut pending_global_acq: Option<GlobalAcqFuture> = None;

        loop {
            let Some(swarm) = self.orch.ledger().get_swarm(&swarm_id).await.ok().flatten() else {
                drop(reserved_global_permit.take());
                break;
            };
            if swarm.status != SwarmStatus::Running {
                drop(reserved_global_permit.take());
                break;
            }
            let paused_or_cancelled = {
                let rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
                rt.paused.contains(&swarm_id) || rt.cancelled.contains(&swarm_id)
            };
            if paused_or_cancelled {
                drop(reserved_global_permit.take());
                break;
            }

            let max_conc =
                usize::try_from(swarm.max_concurrency.clamp(1, MAX_SWARM_CONCURRENCY)).unwrap_or(3);
            let semaphore = sem
                .get_or_insert_with(|| Arc::new(Semaphore::new(max_conc)))
                .clone();

            let mut nodes = match self.orch.ledger().list_swarm_nodes(&swarm_id).await {
                Ok(n) => n,
                Err(_) => break,
            };

            let stage_map: HashMap<String, SwarmNodeStage> = nodes
                .iter()
                .map(|n| (n.node_key.clone(), n.stage))
                .collect();

            // Propagate blockers from failed/blocked dependencies.
            let mut blocked_any = false;
            for node in &nodes {
                if node.stage != SwarmNodeStage::Queued {
                    continue;
                }
                if let Some(failed_dep) = node.depends_on.iter().find(|d| {
                    matches!(
                        stage_map.get(d.as_str()),
                        Some(SwarmNodeStage::Failed | SwarmNodeStage::Blocked)
                    )
                }) {
                    let _ = self
                        .orch
                        .ledger()
                        .update_swarm_node_stage(&swarm_id, &node.node_key, SwarmNodeStage::Blocked)
                        .await;
                    let _ = self
                        .orch
                        .ledger()
                        .append_swarm_message(&NewSwarmMessage {
                            msg_id: &new_id("msg"),
                            swarm_id: &swarm_id,
                            from_node: "coordinator",
                            to_node: &node.node_key,
                            kind: SwarmMessageKind::Blocker,
                            body: &format!("Blocked waiting on `{failed_dep}`."),
                        })
                        .await;
                    self.emit_swarm_event(
                        &node.task_id,
                        EventType::SwarmStage,
                        json!({
                            "swarm_id": swarm_id,
                            "node_key": node.node_key,
                            "task_id": node.task_id,
                            "stage": SwarmNodeStage::Blocked,
                            "project_id": swarm.project_id,
                        }),
                    )
                    .await;
                    blocked_any = true;
                }
            }
            if blocked_any
                && let Ok(refreshed) = self.orch.ledger().list_swarm_nodes(&swarm_id).await
            {
                nodes = refreshed;
            }

            let stage_map: HashMap<String, SwarmNodeStage> = nodes
                .iter()
                .map(|n| (n.node_key.clone(), n.stage))
                .collect();

            let mut need_global_slot = false;

            // Dispatch ready nodes up to `max_concurrency` and the FIFO global pool.
            for node in &nodes {
                if in_flight.contains(&node.node_key) || node.stage != SwarmNodeStage::Queued {
                    continue;
                }
                let deps_done = node
                    .depends_on
                    .iter()
                    .all(|d| stage_map.get(d.as_str()) == Some(&SwarmNodeStage::Done));
                if !deps_done {
                    continue;
                }
                let Ok(swarm_permit) = Arc::clone(&semaphore).try_acquire_owned() else {
                    break;
                };
                let global_permit = match reserved_global_permit.take() {
                    Some(p) => p,
                    None => match Arc::clone(&self.global_worker_sem).try_acquire_owned() {
                        Ok(p) => p,
                        Err(_) => {
                            drop(swarm_permit);
                            need_global_slot = true;
                            break;
                        }
                    },
                };
                in_flight.insert(node.node_key.clone());
                {
                    let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
                    rt.active_tasks.insert(
                        (swarm_id.clone(), node.node_key.clone()),
                        node.task_id.clone(),
                    );
                }

                let runner = self.clone();
                let node_c = node.clone();
                let proj_c = project.clone();
                let project_id = swarm.project_id.clone();
                let swarm_id_c = swarm_id.clone();
                join_set.spawn(async move {
                    let _swarm_permit = swarm_permit;
                    let _global_permit = global_permit;
                    let res = runner
                        .execute_single_node(&swarm_id_c, &project_id, &node_c, &proj_c)
                        .await;
                    (node_c.node_key, res)
                });
            }

            // Release any unused prefetched global permit immediately so waiting swarms proceed.
            drop(reserved_global_permit.take());

            if join_set.is_empty() && !need_global_slot {
                let _ = self.try_finalize_swarm(&swarm_id).await;
                break;
            }

            if need_global_slot {
                if pending_global_acq.is_none() {
                    pending_global_acq =
                        Some(Box::pin(Arc::clone(&self.global_worker_sem).acquire_owned()));
                }
            } else {
                pending_global_acq = None;
            }

            tokio::select! {
                Some(joined) = join_set.join_next(), if !join_set.is_empty() => {
                    if let Ok((nk, outcome)) = joined {
                        in_flight.remove(&nk);
                        {
                            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
                            rt.active_tasks.remove(&(swarm_id.clone(), nk.clone()));
                        }
                        let _swarm_lock = self.acquire_swarm_lock(&swarm_id).await;
                        self.handle_node_completion_locked(&swarm_id, &swarm.project_id, &nk, &project, outcome).await;
                    }
                }
                res = async {
                    pending_global_acq
                        .as_mut()
                        .expect("guarded by is_some")
                        .as_mut()
                        .await
                }, if pending_global_acq.is_some() => {
                    pending_global_acq = None;
                    match res {
                        Ok(p) => reserved_global_permit = Some(p),
                        Err(_) => break,
                    }
                }
                _ = notify.notified() => {}
            }
        }
    }

    async fn execute_single_node(
        &self,
        swarm_id: &str,
        project_id: &str,
        node: &SwarmNodeRecord,
        project: &ProjectSpec,
    ) -> Result<CodeTaskOutcome> {
        loop {
            let steer_note = self.drain_steer_inbox(swarm_id, &node.node_key);
            let stream_buf = Arc::new(Mutex::new(LiveBufferState::default()));
            let (stage_tx, mut stage_rx) = tokio::sync::mpsc::unbounded_channel::<PipelineStage>();
            let runner_stage = self.clone();
            let sid_stage = swarm_id.to_owned();
            let pid_stage = project_id.to_owned();
            let nk_stage = node.node_key.clone();
            let tid_stage = node.task_id.clone();

            let stage_pump = tokio::spawn(async move {
                while let Some(pstage) = stage_rx.recv().await {
                    let mapped = map_pipeline_stage(pstage);
                    let _ = runner_stage
                        .orch
                        .ledger()
                        .update_swarm_node_stage(&sid_stage, &nk_stage, mapped)
                        .await;
                    runner_stage
                        .emit_swarm_event(
                            &tid_stage,
                            EventType::SwarmStage,
                            json!({
                                "swarm_id": sid_stage,
                                "node_key": nk_stage,
                                "task_id": tid_stage,
                                "stage": mapped,
                                "project_id": pid_stage,
                            }),
                        )
                        .await;
                }
            });

            let on_stage: Arc<dyn Fn(PipelineStage) + Send + Sync> = Arc::new(move |pstage| {
                let _ = stage_tx.send(pstage);
            });

            let sink_opt = self.live_sink.clone();
            let sid_stream = swarm_id.to_owned();
            let nk_stream = node.node_key.clone();
            let tid_stream = node.task_id.clone();
            let source_stream = node.preferred_source.clone();
            let buf_c = Arc::clone(&stream_buf);

            let on_stream: Arc<dyn Fn(&StreamEvent) + Send + Sync> = Arc::new(move |ev| {
                let Some(sink) = sink_opt.as_ref() else {
                    return;
                };
                match ev {
                    StreamEvent::TextDelta(delta) => {
                        let mut st = buf_c.lock().unwrap_or_else(|e| e.into_inner());
                        st.text.push_str(delta);
                        let now = Instant::now();
                        if st
                            .last_emit
                            .is_none_or(|t| now.saturating_duration_since(t).as_millis() >= 160)
                        {
                            st.last_emit = Some(now);
                            let snippet = tail_snippet(&st.text, 16_000);
                            sink.on_partial(
                                &sid_stream,
                                &nk_stream,
                                &tid_stream,
                                &source_stream,
                                st.step,
                                &snippet,
                            );
                        }
                    }
                    StreamEvent::ToolCall(tc) => {
                        let parsed = serde_json::from_str::<serde_json::Value>(&tc.arguments).ok();
                        let target = parsed.as_ref().and_then(|v| {
                            v.get("file_path")
                                .or_else(|| v.get("path"))
                                .or_else(|| v.get("command"))
                                .and_then(|s| s.as_str())
                        });
                        sink.on_tool_call(&sid_stream, &nk_stream, &tid_stream, &tc.name, target);
                    }
                    StreamEvent::Done { .. } => {
                        let mut st = buf_c.lock().unwrap_or_else(|e| e.into_inner());
                        if !st.text.is_empty() {
                            let snippet = tail_snippet(&st.text, 16_000);
                            sink.on_partial(
                                &sid_stream,
                                &nk_stream,
                                &tid_stream,
                                &source_stream,
                                st.step,
                                &snippet,
                            );
                            st.step += 1;
                            st.text.clear();
                        }
                    }
                    StreamEvent::Reasoning(_) | StreamEvent::Usage(_) => {}
                }
            });

            let outcome = self
                .orch
                .run_code_task_with_options(
                    &node.task_id,
                    project,
                    true,
                    CodeTaskOptions {
                        preferred_source: Some(node.preferred_source.clone()),
                        extra_instruction: steer_note.as_ref().map(|s| format!("Live steer:\n{s}")),
                        on_stage: Some(on_stage),
                        on_stream: Some(on_stream),
                    },
                )
                .await;
            let _ = stage_pump.await;

            if let Some(sink) = &self.live_sink {
                let failed = matches!(outcome, Err(_) | Ok(CodeTaskOutcome::Failed { .. }));
                sink.on_finish(
                    swarm_id,
                    &node.node_key,
                    &node.task_id,
                    &node.preferred_source,
                    failed,
                );
            }

            // If live steer arrived during this run, feed it back into one more Coding round.
            if matches!(
                outcome,
                Ok(CodeTaskOutcome::WaitingApproval { .. } | CodeTaskOutcome::Done { .. })
            ) && let Some(more_steer) = self.drain_steer_inbox(swarm_id, &node.node_key)
                && let Ok(Some(task)) = self.orch.ledger().get_task(&node.task_id).await
                && let Some(cp_raw) = task.checkpoint_json.as_deref()
                && let Ok(mut cp) = serde_json::from_str::<TaskCheckpoint>(cp_raw)
            {
                cp.stage = PipelineStage::Coding;
                cp.last_feedback = Some(more_steer);
                let cp_json = serde_json::to_string(&cp)?;
                self.orch
                    .ledger()
                    .save_task_checkpoint(
                        &node.task_id,
                        TaskStatus::Running,
                        i64::from(cp.round),
                        &cp_json,
                        None,
                    )
                    .await?;
                continue;
            }

            return outcome;
        }
    }

    async fn handle_node_completion_locked(
        &self,
        swarm_id: &str,
        project_id: &str,
        node_key: &str,
        project: &ProjectSpec,
        outcome: Result<CodeTaskOutcome>,
    ) {
        if let Ok(Some(swarm)) = self.orch.ledger().get_swarm(swarm_id).await
            && swarm.status == SwarmStatus::Cancelled
        {
            return;
        }
        let Some(node) = self
            .orch
            .ledger()
            .get_swarm_node(swarm_id, node_key)
            .await
            .ok()
            .flatten()
        else {
            return;
        };

        let (stage, msg_kind, summary_text) = match outcome {
            Ok(CodeTaskOutcome::WaitingApproval { branch_name, .. }) => {
                let verify_hint = project
                    .test_cmd
                    .clone()
                    .or_else(|| detect_verify_command(Path::new(&project.repo_path)))
                    .unwrap_or_else(|| "none configured".to_owned());
                let text = format!(
                    "Worker `{}` verified (`{}`) & cross-reviewed on `{}`. Ready for merge approval.",
                    node.title, verify_hint, branch_name
                );
                (
                    SwarmNodeStage::AwaitingMerge,
                    SwarmMessageKind::Summary,
                    text,
                )
            }
            Ok(CodeTaskOutcome::Done {
                author_family,
                reviewer_slot,
                ..
            }) => {
                let text = format!(
                    "Worker `{}` done (author: `{}`, review: `{}`).",
                    node.title, author_family, reviewer_slot
                );
                (SwarmNodeStage::Done, SwarmMessageKind::Summary, text)
            }
            Ok(CodeTaskOutcome::SuspendedQuota { resume_at, .. }) => {
                let wait_note = match resume_at {
                    Some(ts) => format!("Quota exhausted; retry window at unix `{ts}`."),
                    None => "Quota exhausted across configured slots.".to_owned(),
                };
                (
                    SwarmNodeStage::Blocked,
                    SwarmMessageKind::Blocker,
                    wait_note,
                )
            }
            Ok(CodeTaskOutcome::Failed { reason, .. }) => (
                SwarmNodeStage::Failed,
                SwarmMessageKind::Blocker,
                format!(
                    "Worker `{}` failed: {}",
                    node.title,
                    prune_output(&reason, 240)
                ),
            ),
            Ok(CodeTaskOutcome::Cancelled { .. }) => (
                SwarmNodeStage::Failed,
                SwarmMessageKind::Blocker,
                format!("Worker `{}` cancelled.", node.title),
            ),
            Err(err) => (
                SwarmNodeStage::Failed,
                SwarmMessageKind::Blocker,
                format!(
                    "Worker `{}` error: {}",
                    node.title,
                    prune_output(&err.to_string(), 240)
                ),
            ),
        };

        let _ = self
            .orch
            .ledger()
            .update_swarm_node_summary(swarm_id, node_key, &summary_text)
            .await;
        let _ = self
            .orch
            .ledger()
            .append_swarm_message(&NewSwarmMessage {
                msg_id: &new_id("msg"),
                swarm_id,
                from_node: node_key,
                to_node: "coordinator",
                kind: msg_kind,
                body: &summary_text,
            })
            .await;
        let _ = self
            .orch
            .ledger()
            .update_swarm_node_stage(swarm_id, node_key, stage)
            .await;
        self.emit_swarm_event(
            &node.task_id,
            EventType::SwarmStage,
            json!({
                "swarm_id": swarm_id,
                "node_key": node_key,
                "task_id": node.task_id,
                "stage": stage,
                "project_id": project_id,
            }),
        )
        .await;
    }

    async fn try_finalize_swarm(&self, swarm_id: &str) -> Result<()> {
        let _swarm_lock = self.acquire_swarm_lock(swarm_id).await;
        self.try_finalize_swarm_locked(swarm_id).await
    }

    async fn try_finalize_swarm_locked(&self, swarm_id: &str) -> Result<()> {
        let Some(swarm) = self.orch.ledger().get_swarm(swarm_id).await? else {
            return Ok(());
        };
        if !matches!(swarm.status, SwarmStatus::Running | SwarmStatus::Paused) {
            return Ok(());
        }
        let nodes = self.orch.ledger().list_swarm_nodes(swarm_id).await?;
        if nodes.is_empty() {
            return Ok(());
        }
        let all_done = nodes.iter().all(|n| n.stage == SwarmNodeStage::Done);
        if all_done {
            let summary = build_swarm_summary_md(&nodes);
            self.orch
                .ledger()
                .update_swarm_summary(swarm_id, &summary)
                .await?;
            self.orch
                .ledger()
                .update_swarm_status(swarm_id, SwarmStatus::Done)
                .await?;
            let _ = self
                .orch
                .ledger()
                .update_task_status(&swarm.root_task_id, TaskStatus::Done)
                .await;
            self.emit_swarm_event(
                &swarm.root_task_id,
                EventType::SwarmStage,
                json!({
                    "swarm_id": swarm_id,
                    "status": SwarmStatus::Done,
                    "project_id": swarm.project_id,
                }),
            )
            .await;
            return Ok(());
        }

        let any_active_or_waiting = nodes.iter().any(|n| {
            matches!(
                n.stage,
                SwarmNodeStage::Queued
                    | SwarmNodeStage::Coding
                    | SwarmNodeStage::Verifying
                    | SwarmNodeStage::Reviewing
                    | SwarmNodeStage::AwaitingMerge
            )
        });
        if !any_active_or_waiting && swarm.status == SwarmStatus::Running {
            let summary = build_swarm_summary_md(&nodes);
            self.orch
                .ledger()
                .update_swarm_summary(swarm_id, &summary)
                .await?;
            self.orch
                .ledger()
                .update_swarm_status(swarm_id, SwarmStatus::Failed)
                .await?;
            let _ = self
                .orch
                .ledger()
                .update_task_status(&swarm.root_task_id, TaskStatus::Failed)
                .await;
            self.emit_swarm_event(
                &swarm.root_task_id,
                EventType::SwarmStage,
                json!({
                    "swarm_id": swarm_id,
                    "status": SwarmStatus::Failed,
                    "project_id": swarm.project_id,
                }),
            )
            .await;
        }
        Ok(())
    }

    fn drain_steer_inbox(&self, swarm_id: &str, node_key: &str) -> Option<String> {
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let msgs = rt
            .steer_inboxes
            .remove(&(swarm_id.to_owned(), node_key.to_owned()))?;
        (!msgs.is_empty()).then(|| msgs.join("\n---\n"))
    }

    async fn emit_swarm_event(&self, task_id: &str, kind: EventType, payload: serde_json::Value) {
        let _ = self
            .orch
            .ledger()
            .append_event(task_id, kind, &payload.to_string())
            .await;
    }
}

#[derive(Default)]
struct LiveBufferState {
    step: usize,
    text: String,
    last_emit: Option<Instant>,
}

fn tail_snippet(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_owned();
    }
    text.chars().skip(total - max_chars).collect()
}

fn map_pipeline_stage(s: PipelineStage) -> SwarmNodeStage {
    match s {
        PipelineStage::Coding => SwarmNodeStage::Coding,
        PipelineStage::Verifying => SwarmNodeStage::Verifying,
        PipelineStage::Reviewing | PipelineStage::Finalizing => SwarmNodeStage::Reviewing,
        PipelineStage::AwaitingMergeApproval => SwarmNodeStage::AwaitingMerge,
        PipelineStage::Completed => SwarmNodeStage::Done,
    }
}

fn format_worker_objective(objective: &str, owned_paths: &[String]) -> String {
    if owned_paths.is_empty() {
        return objective.to_owned();
    }
    format!(
        "{objective}\n\nOwned paths (confine edits to these paths): {}",
        owned_paths.join(", ")
    )
}

fn build_swarm_summary_md(nodes: &[SwarmNodeRecord]) -> String {
    let mut lines = Vec::with_capacity(nodes.len() + 1);
    for n in nodes {
        let note = n.summary_md.as_deref().unwrap_or(n.stage.as_str());
        lines.push(format!(
            "- **{}** (`{}`): {}",
            n.title,
            n.stage.as_str(),
            note
        ));
    }
    lines.join("\n")
}

fn pick_planner_role(config: &nexus_protocol::Config, preferred: Option<&str>) -> Option<String> {
    if let Some(role) = preferred.map(str::trim).filter(|s| !s.is_empty())
        && config.routing.roles.contains_key(role)
    {
        return Some(role.to_owned());
    }
    ["architect", "planner", "chat"]
        .into_iter()
        .find(|r| config.routing.roles.contains_key(*r))
        .map(str::to_owned)
}

fn parse_plan_json(raw: &str) -> Option<SwarmPlan> {
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end <= start {
        return None;
    }
    let candidate = &raw[start..=end];
    serde_json::from_str::<SwarmPlan>(candidate).ok()
}

fn deterministic_fallback_plan(goal: &str, source_hint: Option<&str>) -> SwarmPlan {
    let src = source_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("auto")
        .to_owned();
    SwarmPlan {
        title: Some(prune_output(goal, 60)),
        nodes: vec![
            PlannedNode {
                node_key: "implement".to_owned(),
                role: "coder".to_owned(),
                fellow: Some(fellow_for_source(&src, 0).to_owned()),
                title: "Implement core changes".to_owned(),
                objective: goal.to_owned(),
                owned_paths: vec!["src".to_owned()],
                depends_on: Vec::new(),
                preferred_source: src.clone(),
            },
            PlannedNode {
                node_key: "verify".to_owned(),
                role: "coder".to_owned(),
                fellow: Some("wren".to_owned()),
                title: "Verify and add tests".to_owned(),
                objective: format!("Add targeted tests and verify: {goal}"),
                owned_paths: vec!["tests".to_owned()],
                depends_on: vec!["implement".to_owned()],
                preferred_source: "auto".to_owned(),
            },
        ],
    }
}

fn inspect_workspace_readonly(repo_path: &Path) -> String {
    let mut sections = Vec::new();
    for file in ["AGENTS.md", "CLAUDE.md"] {
        let p = repo_path.join(file);
        if p.is_file()
            && let Ok(content) = std::fs::read_to_string(&p)
        {
            let head: String = content.lines().take(80).collect::<Vec<_>>().join("\n");
            sections.push(format!("{file} (first 80 lines):\n{head}"));
            break;
        }
    }
    if let Ok(rd) = std::fs::read_dir(repo_path) {
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(str::to_owned))
            .filter(|n| n != ".git" && n != "target" && n != "node_modules")
            .take(40)
            .collect();
        names.sort();
        sections.push(format!("Top-level entries: {}", names.join(", ")));
    }
    if let Ok(out) = nexus_protocol::os::command("git")
        .arg("-C")
        .arg(repo_path)
        .args(["status", "--short"])
        .output()
        && out.status.success()
    {
        let st = String::from_utf8_lossy(&out.stdout);
        let head: String = st.lines().take(40).collect::<Vec<_>>().join("\n");
        if !head.trim().is_empty() {
            sections.push(format!("git status:\n{head}"));
        }
    }
    sections.join("\n\n")
}

#[allow(dead_code)]
fn epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use nexus_harness::register_cli_drivers;
    use nexus_ledger::Ledger;
    use nexus_protocol::{ApprovalDecision, Config, DlpConfig};
    use nexus_router::Router;
    use nexus_security::{DlpRedactor, MemoryStore};
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;
    use tokio::process::Command;

    fn node(key: &str, owned: &[&str], deps: &[&str]) -> PlannedNode {
        PlannedNode {
            node_key: key.to_owned(),
            role: "coder".to_owned(),
            fellow: None,
            title: format!("Work {key}"),
            objective: format!("Execute {key}"),
            owned_paths: owned.iter().map(|s| (*s).to_owned()).collect(),
            depends_on: deps.iter().map(|s| (*s).to_owned()).collect(),
            preferred_source: "auto".to_owned(),
        }
    }

    #[test]
    fn validator_rejects_cycles_caps_nodes_and_flags_concurrent_path_overlaps() {
        assert!(matches!(
            validate_plan(&[]),
            Err(PlanValidationError::EmptyPlan)
        ));

        let six: Vec<PlannedNode> = (0..6)
            .map(|i| node(&format!("n{i}"), &[&format!("dir{i}")], &[]))
            .collect();
        assert!(matches!(
            validate_plan(&six),
            Err(PlanValidationError::TooManyNodes(6))
        ));

        let cycle = vec![node("a", &["src/a"], &["b"]), node("b", &["src/b"], &["a"])];
        assert!(matches!(
            validate_plan(&cycle),
            Err(PlanValidationError::Cycle(_))
        ));

        let overlap = vec![
            node("api", &["crates/api"], &[]),
            node("routes", &["crates/api/routes.rs"], &[]),
        ];
        let v_overlap = validate_plan(&overlap).unwrap();
        assert_eq!(v_overlap.overlaps.len(), 1);
        assert_eq!(v_overlap.overlaps[0].node_a, "api");
        assert_eq!(v_overlap.overlaps[0].node_b, "routes");

        // Serializing via `depends_on` eliminates the concurrent overlap warning.
        let serial = vec![
            node("api", &["crates/api"], &[]),
            node("routes", &["crates/api/routes.rs"], &["api"]),
        ];
        let v_serial = validate_plan(&serial).unwrap();
        assert!(v_serial.overlaps.is_empty());
        assert_eq!(v_serial.order, vec!["api", "routes"]);
    }

    fn write_exec(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = std::fs::metadata(&p).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&p, perms).unwrap();
        p.to_string_lossy().into_owned()
    }

    async fn init_git_repo(dir: &Path) {
        for args in [
            &["init"][..],
            &["config", "user.email", "test@nexus.local"],
            &["config", "user.name", "Nexus Test"],
        ] {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(dir)
                    .args(args)
                    .status()
                    .await
                    .unwrap()
                    .success()
            );
        }
        std::fs::write(dir.join("base.txt"), "base\n").unwrap();
        for args in [&["add", "base.txt"][..], &["commit", "-m", "initial"]] {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(dir)
                    .args(args)
                    .status()
                    .await
                    .unwrap()
                    .success()
            );
        }
    }

    #[tokio::test]
    async fn swarm_runner_plan_approve_execute_steer_pause_resume_and_merge() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_git_repo(&repo).await;

        let claude_coder = write_exec(
            tmp.path(),
            "fake-claude-swarm",
            r#"input=$(cat)
if printf '%s' "$input" | grep -q "Owned paths (confine edits to these paths): file_a.txt"; then
  echo "from-worker-a" > file_a.txt
elif printf '%s' "$input" | grep -q "Write steered-b"; then
  echo "steered-b" > file_b.txt
else
  echo "from-worker-b" > file_b.txt
fi
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"working on swarm node"}}}\n'
printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":12,"output_tokens":6}}\n'"#,
        );
        let codex_reviewer = write_exec(
            tmp.path(),
            "fake-codex-swarm",
            r#"cat >/dev/null
printf '{"type":"item.completed","item":{"type":"agent_message","text":"APPROVED\\nClean diff."}}\n'
printf '{"type":"turn.completed","usage":{"input_tokens":7,"output_tokens":3}}\n'"#,
        );

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.claude-sub]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{claude_coder}"

[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "default"
binary = "{codex_reviewer}"
"#
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 2
default_task_budget_usd = 0.0

[roles.coder]
strategy = "subscription_first"
chain = ["claude-sub"]

[roles.reviewer]
strategy = "different_family_than_author"
chain = ["codex-sub"]
"#,
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);

        let orch = DagOrchestrator::new(
            ledger.clone(),
            Arc::new(router),
            WorktreeManager::new(tmp.path().join("worktrees")),
            DlpRedactor::new(DlpConfig::default()),
        );
        let runner = SwarmRunner::new(orch);

        let proj = ProjectSpec {
            repo_path: repo.to_string_lossy().into_owned(),
            test_cmd: Some("git status --short".into()),
            lint_cmd: None,
            role_overrides: BTreeMap::new(),
        };

        let snap = runner
            .create_and_plan(
                "demo",
                &proj,
                CreateSwarmRequest {
                    goal: "Update file_a and file_b in parallel".into(),
                    autonomy_mode: SwarmAutonomyMode::Assisted,
                    max_concurrency: 2,
                    auto_start: false,
                    source_hint: None,
                    hierarchy_prompt: None,
                    regent_role: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(snap.swarm.status, SwarmStatus::AwaitingPlan);
        assert_eq!(snap.nodes.len(), 2);

        // Edit plan into two independent nodes before approving.
        let edited = vec![
            PlannedNode {
                node_key: "worker_a".into(),
                role: "coder".into(),
                fellow: Some("sage".into()),
                title: "Write file A".into(),
                objective: "Create file_a.txt".into(),
                owned_paths: vec!["file_a.txt".into()],
                depends_on: Vec::new(),
                preferred_source: "claude".into(),
            },
            PlannedNode {
                node_key: "worker_b".into(),
                role: "coder".into(),
                fellow: Some("wren".into()),
                title: "Write file B".into(),
                objective: "Create file_b.txt".into(),
                owned_paths: vec!["file_b.txt".into()],
                depends_on: vec!["worker_a".into()],
                preferred_source: "claude".into(),
            },
        ];
        runner
            .approve_plan(&snap.swarm.swarm_id, &proj, Some(edited))
            .await
            .unwrap();

        // Wait for worker_a to reach awaiting_merge.
        for _ in 0..80 {
            let s = runner
                .get_snapshot(&snap.swarm.swarm_id)
                .await
                .unwrap()
                .unwrap();
            if s.nodes
                .iter()
                .find(|n| n.node_key == "worker_a")
                .is_some_and(|n| n.stage == SwarmNodeStage::AwaitingMerge)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let s1 = runner
            .get_snapshot(&snap.swarm.swarm_id)
            .await
            .unwrap()
            .unwrap();
        let node_a = s1.nodes.iter().find(|n| n.node_key == "worker_a").unwrap();
        assert_eq!(node_a.stage, SwarmNodeStage::AwaitingMerge);
        // worker_b must stay Queued until worker_a merges -> Done.
        assert_eq!(
            s1.nodes
                .iter()
                .find(|n| n.node_key == "worker_b")
                .unwrap()
                .stage,
            SwarmNodeStage::Queued
        );

        // Simulate Tier 2 approval and merge worker_a.
        let pending = ledger.list_pending_approvals().await.unwrap();
        let apr_a = pending
            .iter()
            .find(|a| a.task_id == node_a.task_id)
            .unwrap();
        assert!(
            ledger
                .decide_approval(&apr_a.approval_id, ApprovalDecision::Approved, "test")
                .await
                .unwrap()
        );
        runner
            .merge_node(&snap.swarm.swarm_id, "worker_a", &proj)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(repo.join("file_a.txt")).unwrap(),
            "from-worker-a\n"
        );

        // Wait for dependent worker_b to reach awaiting_merge.
        for _ in 0..80 {
            let s = runner
                .get_snapshot(&snap.swarm.swarm_id)
                .await
                .unwrap()
                .unwrap();
            if s.nodes
                .iter()
                .find(|n| n.node_key == "worker_b")
                .is_some_and(|n| n.stage == SwarmNodeStage::AwaitingMerge)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }

        // Steer worker_b while in awaiting_merge -> relaunches & writes steered-b.
        runner
            .steer_node(&snap.swarm.swarm_id, "worker_b", &proj, "Write steered-b")
            .await
            .unwrap();
        let mut saw_steered = false;
        for _ in 0..80 {
            let s = runner
                .get_snapshot(&snap.swarm.swarm_id)
                .await
                .unwrap()
                .unwrap();
            let b = s.nodes.iter().find(|n| n.node_key == "worker_b").unwrap();
            if b.stage == SwarmNodeStage::AwaitingMerge
                && ledger
                    .get_task(&b.task_id)
                    .await
                    .unwrap()
                    .and_then(|t| t.worktree_path)
                    .is_some_and(|wt| {
                        std::fs::read_to_string(Path::new(&wt).join("file_b.txt"))
                            .is_ok_and(|c| c.contains("steered-b"))
                    })
            {
                saw_steered = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(
            saw_steered,
            "worker_b never reached awaiting_merge with steered-b"
        );

        // Boot recovery simulation: mark paused at boot -> resume -> approve & merge B -> Swarm Done.
        let _ = ledger.pause_active_swarms_at_boot(999_999).await.unwrap();
        assert_eq!(
            ledger
                .get_swarm(&snap.swarm.swarm_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            SwarmStatus::Paused
        );
        runner
            .resume_swarm(&snap.swarm.swarm_id, &proj)
            .await
            .unwrap();

        let s2 = runner
            .get_snapshot(&snap.swarm.swarm_id)
            .await
            .unwrap()
            .unwrap();
        let node_b = s2.nodes.iter().find(|n| n.node_key == "worker_b").unwrap();
        for apr in ledger.list_pending_approvals().await.unwrap() {
            if apr.task_id == node_b.task_id {
                let _ = ledger
                    .decide_approval(&apr.approval_id, ApprovalDecision::Approved, "test")
                    .await;
            }
        }
        runner
            .merge_node(&snap.swarm.swarm_id, "worker_b", &proj)
            .await
            .unwrap();

        let final_snap = runner
            .get_snapshot(&snap.swarm.swarm_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(final_snap.swarm.status, SwarmStatus::Done);
        assert!(final_snap.swarm.summary_md.is_some());
        assert_eq!(
            std::fs::read_to_string(repo.join("file_b.txt")).unwrap(),
            "steered-b\n"
        );
    }

    #[tokio::test]
    async fn global_worker_pool_serializes_across_swarms_without_premature_finalize() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_git_repo(&repo).await;

        let claude_coder = write_exec(
            tmp.path(),
            "fake-claude-pool",
            r#"input=$(cat)
if printf '%s' "$input" | grep -q "Owned paths (confine edits to these paths): file_s1.txt"; then
  echo "s1" > file_s1.txt
else
  echo "s2" > file_s2.txt
fi
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"pool test"}}}\n'
printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":5,"output_tokens":3}}\n'"#,
        );
        let codex_reviewer = write_exec(
            tmp.path(),
            "fake-codex-pool",
            r#"cat >/dev/null
printf '{"type":"item.completed","item":{"type":"agent_message","text":"APPROVED\\nClean."}}\n'
printf '{"type":"turn.completed","usage":{"input_tokens":4,"output_tokens":2}}\n'"#,
        );

        let cfg_dir = tmp.path().join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            format!(
                r#"
[slots.claude-sub]
kind = "cli_sub"
driver = "claude-code"
model_family = "claude"
model = "default"
binary = "{claude_coder}"

[slots.codex-sub]
kind = "cli_sub"
driver = "codex-cli"
model_family = "openai"
model = "default"
binary = "{codex_reviewer}"
"#
            ),
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            r#"
[global]
max_delegation_depth = 2
max_review_rounds = 2
default_task_budget_usd = 0.0

[roles.coder]
strategy = "subscription_first"
chain = ["claude-sub"]

[roles.reviewer]
strategy = "different_family_than_author"
chain = ["codex-sub"]
"#,
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let mut router = Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
            .await
            .unwrap();
        register_cli_drivers(&mut router);

        let orch = DagOrchestrator::new(
            ledger.clone(),
            Arc::new(router),
            WorktreeManager::new(tmp.path().join("worktrees")),
            DlpRedactor::new(DlpConfig::default()),
        );
        let runner = SwarmRunner::new(orch).with_global_worker_limit(1);

        let proj = ProjectSpec {
            repo_path: repo.to_string_lossy().into_owned(),
            test_cmd: Some("git status --short".into()),
            lint_cmd: None,
            role_overrides: BTreeMap::new(),
        };

        let s1 = runner
            .create_and_plan(
                "demo",
                &proj,
                CreateSwarmRequest {
                    goal: "Single task swarm 1".into(),
                    autonomy_mode: SwarmAutonomyMode::Assisted,
                    max_concurrency: 1,
                    auto_start: false,
                    source_hint: Some("claude".into()),
                    hierarchy_prompt: None,
                    regent_role: None,
                },
            )
            .await
            .unwrap();
        let s2 = runner
            .create_and_plan(
                "demo",
                &proj,
                CreateSwarmRequest {
                    goal: "Single task swarm 2".into(),
                    autonomy_mode: SwarmAutonomyMode::Assisted,
                    max_concurrency: 1,
                    auto_start: false,
                    source_hint: Some("claude".into()),
                    hierarchy_prompt: None,
                    regent_role: None,
                },
            )
            .await
            .unwrap();

        let single_node = |key: &str, path: &str| {
            vec![PlannedNode {
                node_key: key.into(),
                role: "coder".into(),
                fellow: Some("sage".into()),
                title: key.into(),
                objective: format!("Write {path}"),
                owned_paths: vec![path.into()],
                depends_on: Vec::new(),
                preferred_source: "claude".into(),
            }]
        };

        // Hold the single global permit while launching swarm B so its wave loop must
        // register on `global_worker_sem` (FIFO) rather than finalizing early.
        let held = Arc::clone(&runner.global_worker_sem)
            .acquire_owned()
            .await
            .unwrap();
        runner
            .approve_plan(&s2.swarm.swarm_id, &proj, Some(single_node("w2", "file_s2.txt")))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        let mid = runner.get_snapshot(&s2.swarm.swarm_id).await.unwrap().unwrap();
        assert_eq!(mid.swarm.status, SwarmStatus::Running);
        assert_eq!(mid.nodes[0].stage, SwarmNodeStage::Queued);

        // Dropping the held permit wakes swarm B natively in FIFO order, then swarm A runs.
        drop(held);
        runner
            .approve_plan(&s1.swarm.swarm_id, &proj, Some(single_node("w1", "file_s1.txt")))
            .await
            .unwrap();

        for sid in [&s2.swarm.swarm_id, &s1.swarm.swarm_id] {
            let mut reached = false;
            for _ in 0..80 {
                let snap = runner.get_snapshot(sid).await.unwrap().unwrap();
                if snap.nodes[0].stage == SwarmNodeStage::AwaitingMerge {
                    reached = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            assert!(reached, "swarm {sid} did not finish waiting on global pool");
        }
    }

    #[tokio::test]
    async fn merge_node_heals_failed_task_and_labels_dirty_target_repo() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_git_repo(&repo).await;

        let coder_bin = write_exec(
            dir.path(),
            "fake-coder.sh",
            r#"cat >/dev/null
printf 'updated\n' > feature.txt
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"implemented feature.txt"}}}\n'
printf '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":10,"output_tokens":5}}\n'"#,
        );
        let review_bin = write_exec(
            dir.path(),
            "fake-review.sh",
            r#"cat >/dev/null
printf '{"type":"item.completed","item":{"type":"agent_message","text":"APPROVED\\nClean diff."}}\n'
printf '{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":2}}\n'"#,
        );

        let accounts = format!(
            "[slots.claude-sub]\nkind = \"cli_sub\"\ndriver = \"claude-code\"\nmodel_family = \"claude\"\nmodel = \"default\"\nbinary = \"{coder_bin}\"\n\n\
             [slots.codex-sub]\nkind = \"cli_sub\"\ndriver = \"codex-cli\"\nmodel_family = \"openai\"\nmodel = \"default\"\nbinary = \"{review_bin}\"\n"
        );
        let routing = "[global]\nmax_delegation_depth = 3\nmax_review_rounds = 2\ndefault_task_budget_usd = 0.0\n\n\
             [roles.architect]\nstrategy = \"subscription_first\"\nchain = [\"codex-sub\"]\n\n\
             [roles.coder]\nstrategy = \"subscription_first\"\nchain = [\"claude-sub\"]\n\n\
             [roles.reviewer]\nstrategy = \"different_family_than_author\"\nchain = [\"codex-sub\"]\n";
        let cfg_dir = dir.path().join("cfg");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join("accounts.toml"), accounts).unwrap();
        std::fs::write(cfg_dir.join("routing.toml"), routing).unwrap();
        let cfg = nexus_protocol::Config::load(&cfg_dir).unwrap();
        let ledger = nexus_ledger::Ledger::open(dir.path().join("ledger.db"))
            .await
            .unwrap();
        let mut router = nexus_router::Router::new(
            cfg,
            ledger.clone(),
            Arc::new(nexus_security::MemoryStore::default()),
        )
        .await
        .unwrap();
        nexus_harness::register_cli_drivers(&mut router);
        let orch = DagOrchestrator::new(
            ledger.clone(),
            Arc::new(router),
            WorktreeManager::new(dir.path().join("worktrees")),
            nexus_security::DlpRedactor::new(nexus_protocol::DlpConfig::default()),
        );
        let runner = SwarmRunner::new(orch);
        let proj = ProjectSpec {
            repo_path: repo.to_string_lossy().into_owned(),
            test_cmd: Some("git status --short".into()),
            lint_cmd: None,
            role_overrides: BTreeMap::new(),
        };

        let snap = runner
            .create_and_plan(
                "demo",
                &proj,
                CreateSwarmRequest {
                    goal: "Add feature.txt".into(),
                    autonomy_mode: SwarmAutonomyMode::Assisted,
                    max_concurrency: 1,
                    auto_start: false,
                    source_hint: Some("claude".into()),
                    hierarchy_prompt: Some("Lead backend-lead recruits 1 worker.".into()),
                    regent_role: None,
                },
            )
            .await
            .unwrap();

        runner
            .approve_plan(
                &snap.swarm.swarm_id,
                &proj,
                Some(vec![PlannedNode {
                    node_key: "feat".into(),
                    role: "coder".into(),
                    fellow: Some("sage".into()),
                    title: "Feature worker".into(),
                    objective: "Write feature.txt".into(),
                    owned_paths: vec!["feature.txt".into()],
                    depends_on: Vec::new(),
                    preferred_source: "claude".into(),
                }]),
            )
            .await
            .unwrap();

        let mut awaiting = false;
        for _ in 0..80 {
            let cur = runner.get_snapshot(&snap.swarm.swarm_id).await.unwrap().unwrap();
            if cur.nodes[0].stage == SwarmNodeStage::AwaitingMerge {
                awaiting = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let final_cur = runner.get_snapshot(&snap.swarm.swarm_id).await.unwrap().unwrap();
        assert!(
            awaiting,
            "worker did not reach awaiting_merge: nodes={:?} msgs={:?}",
            final_cur.nodes, final_cur.messages
        );

        let cur = runner.get_snapshot(&snap.swarm.swarm_id).await.unwrap().unwrap();
        let task_id = cur.nodes[0].task_id.clone();
        // Approve pending git.merge_main gate.
        for apr in ledger.list_pending_approvals().await.unwrap() {
            if apr.task_id == task_id && apr.tool_name == "git.merge_main" {
                ledger
                    .decide_approval(&apr.approval_id, nexus_protocol::ApprovalDecision::Approved, "test")
                    .await
                    .unwrap();
            }
        }

        // Dirty main repo -> merge fails with clear dirty-target diagnosis (not misleading rebase prompt).
        std::fs::write(repo.join("base.txt"), "dirty local edit\n").unwrap();
        let err = runner
            .merge_node(&snap.swarm.swarm_id, "feat", &proj)
            .await
            .expect_err("dirty target repo should block merge");
        assert!(err.to_string().to_ascii_lowercase().contains("uncommitted"));
        let after_dirty = runner.get_snapshot(&snap.swarm.swarm_id).await.unwrap().unwrap();
        let last_blocker = after_dirty
            .messages
            .iter()
            .rev()
            .find(|m| m.kind == SwarmMessageKind::Blocker)
            .expect("blocker recorded");
        assert!(
            last_blocker.body.contains("dirty target repository"),
            "unexpected blocker message: {}",
            last_blocker.body
        );

        // Simulate legacy bug where task was flipped to FAILED while node stayed awaiting_merge.
        ledger
            .update_task_status(&task_id, TaskStatus::Failed)
            .await
            .unwrap();
        // Clean main repo -> merge_node self-heals FAILED -> WAITING_APPROVAL and succeeds!
        let _ = tokio::process::Command::new("git")
            .args(["checkout", "--", "base.txt"])
            .current_dir(&repo)
            .output()
            .await
            .unwrap();
        let merged = runner
            .merge_node(&snap.swarm.swarm_id, "feat", &proj)
            .await
            .expect("merge_node should self-heal failed task status and merge cleanly");
        assert!(!merged.is_empty());
        let done_snap = runner.get_snapshot(&snap.swarm.swarm_id).await.unwrap().unwrap();
        assert_eq!(done_snap.nodes[0].stage, SwarmNodeStage::Done);
        assert_eq!(done_snap.swarm.status, SwarmStatus::Done);
    }
}
