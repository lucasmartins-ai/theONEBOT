//! HTTP handlers for Swarm lifecycle, plan editing, live steering, Tier 2
//! branch merges, and worktree cleanup (`/api/v1/projects/{id}/swarms`, `/api/v1/swarms/*`).

use std::collections::HashMap;
use std::sync::OnceLock;
use tokio::sync::Mutex as AsyncMutex;

fn auto_dispatch_lock() -> &'static AsyncMutex<()> {
    static LOCK: OnceLock<AsyncMutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| AsyncMutex::new(()))
}

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use nexus_harness::WorktreeError;
use nexus_orchestrator::{
    CreateSwarmRequest, MAX_SWARM_CONCURRENCY, MAX_SWARM_NODES, OrchestratorError, PlannedNode,
    PostBoardRequest, RecruitWorkersRequest, SwarmSnapshot, SwitchModelRequest,
};
use nexus_protocol::lang::pick;
use nexus_protocol::{
    ApprovalDecision, SwarmAutonomyMode, SwarmMemberState, SwarmMessageKind, SwarmNodeStage,
    SwarmStatus, tr,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::projects_api::{
    CreateProjectReq, create_project_internal, match_project_for_goal, workspace_name_from_goal,
};
use crate::sessions::DiscoveredProject;
use crate::state::{DaemonState, now_secs};

const HIERARCHY_PRESET_PREF_KEY: &str = "swarm_hierarchy_preset_v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DomainLeadRule {
    pub id: String,
    pub title: String,
    pub role: String,
    #[serde(default = "default_auto_source")]
    pub preferred_source: String,
    #[serde(default)]
    pub path_hints: Vec<String>,
}

fn default_auto_source() -> String {
    "auto".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmHierarchyPreset {
    pub enabled: bool,
    #[serde(default = "default_true_bool")]
    pub auto_match_repo: bool,
    #[serde(default = "default_true_bool")]
    pub auto_create_workspace: bool,
    #[serde(default = "default_regent_role")]
    pub regent_role: String,
    #[serde(default = "default_concurrency")]
    pub default_max_concurrency: i64,
    #[serde(default)]
    pub domain_leads: Vec<DomainLeadRule>,
    /// True when the preset is offered as an opt-in suggestion (e.g. commercial edition
    /// before the user enables or customizes it).
    #[serde(default)]
    pub suggested: bool,
}

fn default_true_bool() -> bool {
    true
}

fn default_regent_role() -> String {
    "architect".to_owned()
}

fn default_concurrency() -> i64 {
    3
}

fn default_domain_leads() -> Vec<DomainLeadRule> {
    vec![
        DomainLeadRule {
            id: "backend-lead".to_owned(),
            title: "Backend & API".to_owned(),
            role: "coder".to_owned(),
            preferred_source: "auto".to_owned(),
            path_hints: vec![
                "crates/".to_owned(),
                "server/".to_owned(),
                "api/".to_owned(),
            ],
        },
        DomainLeadRule {
            id: "frontend-lead".to_owned(),
            title: "UI & Experience".to_owned(),
            role: "coder".to_owned(),
            preferred_source: "auto".to_owned(),
            path_hints: vec![
                "dashboard/".to_owned(),
                "src/".to_owned(),
                "web/".to_owned(),
            ],
        },
        DomainLeadRule {
            id: "qa-lead".to_owned(),
            title: "QA & Verification".to_owned(),
            role: "reviewer".to_owned(),
            preferred_source: "auto".to_owned(),
            path_hints: vec!["tests/".to_owned(), "e2e/".to_owned()],
        },
    ]
}

fn is_commercial_edition() -> bool {
    // Public/commercial theONEBOT offers the Regent -> Leaders preset as a 1-click suggestion by default.
    !matches!(
        std::env::var("NEXUS_EDITION").as_deref(),
        Ok("personal") | Ok("local")
    )
}

pub fn default_hierarchy_preset() -> SwarmHierarchyPreset {
    let commercial = is_commercial_edition();
    SwarmHierarchyPreset {
        enabled: !commercial,
        auto_match_repo: true,
        auto_create_workspace: true,
        regent_role: default_regent_role(),
        default_max_concurrency: 3,
        domain_leads: default_domain_leads(),
        suggested: commercial,
    }
}

pub async fn load_hierarchy_preset(st: &DaemonState) -> SwarmHierarchyPreset {
    let Ok(Some((raw, _))) = st
        .ledger
        .get_ui_preferences(HIERARCHY_PRESET_PREF_KEY)
        .await
    else {
        return default_hierarchy_preset();
    };
    serde_json::from_str::<SwarmHierarchyPreset>(&raw)
        .unwrap_or_else(|_| default_hierarchy_preset())
}

pub fn build_hierarchy_prompt(preset: &SwarmHierarchyPreset) -> Option<String> {
    if !preset.enabled {
        return None;
    }
    let leads: Vec<String> = preset
        .domain_leads
        .iter()
        .take(6)
        .map(|l| {
            let paths = if l.path_hints.is_empty() {
                "*".to_owned()
            } else {
                l.path_hints.join(", ")
            };
            format!(
                "- Lead `{}` ({}): recruit focused task worker(s) with role=`{}` preferred_source=`{}` for paths [{}].",
                l.id, l.title, l.role, l.preferred_source, paths
            )
        })
        .collect();
    Some(format!(
        "Act as Regent (role `{}`). Group the goal under domain leads and recruit 1 focused worker agent per small independent sub-task (up to {} workers total, bounded active concurrency: max {} concurrent). Use `workspace_mode: \"inherit\"` for read-only audits, research, synthesis, and `@verifier` workers; use `workspace_mode: \"worktree\"` ONLY for parallel code edits (keeping parallel `owned_paths` disjoint). Respect configured routing criteria:\n{}",
        preset.regent_role,
        MAX_SWARM_NODES,
        preset
            .default_max_concurrency
            .clamp(1, MAX_SWARM_CONCURRENCY),
        leads.join("\n")
    ))
}

#[derive(Debug, Deserialize)]
pub struct DispatchSwarmReq {
    pub goal: String,
    /// Project ID, or `"auto"` / omitted to match the best repository from the goal.
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub autonomy_mode: Option<SwarmAutonomyMode>,
    #[serde(default)]
    pub max_concurrency: Option<i64>,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub source_hint: Option<String>,
    #[serde(default = "default_true_bool")]
    pub create_workspace_if_missing: bool,
}

pub struct DispatchedSwarm {
    pub project: DiscoveredProject,
    pub created_workspace: bool,
    pub match_reason: String,
    pub snapshot: SwarmSnapshot,
}

pub async fn dispatch_swarm_internal(
    st: &DaemonState,
    req: DispatchSwarmReq,
) -> Result<DispatchedSwarm, (StatusCode, String)> {
    dispatch_mode(st, req, false).await
}

async fn dispatch_mode(
    st: &DaemonState,
    req: DispatchSwarmReq,
    background: bool,
) -> Result<DispatchedSwarm, (StatusCode, String)> {
    let goal = req.goal.trim();
    if goal.is_empty() || goal.chars().count() > 8_000 {
        return Err((
            StatusCode::BAD_REQUEST,
            "goal must be 1..=8000 characters".to_owned(),
        ));
    }

    let preset = load_hierarchy_preset(st).await;
    let requested_pid = req
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));

    let (project_info, created_workspace, match_reason) = if let Some(pid) = requested_pid {
        let index = st.workspace_index().await;
        if let Some(found) = index.find_project(pid) {
            (found.clone(), false, format!("selected project `{pid}`"))
        } else if let Some(spec) = st.projects.projects.get(pid) {
            let is_git_repo = std::path::Path::new(&spec.repo_path).join(".git").exists();
            (
                DiscoveredProject {
                    project_id: pid.to_owned(),
                    name: pid.to_owned(),
                    repo_path: spec.repo_path.clone(),
                    configured: true,
                    is_git_repo,
                    managed: false,
                    test_cmd: spec.test_cmd.clone(),
                    lint_cmd: spec.lint_cmd.clone(),
                    last_activity_at: now_secs(),
                    counts: Default::default(),
                    sources: Vec::new(),
                },
                false,
                format!("selected project `{pid}`"),
            )
        } else {
            return Err((StatusCode::NOT_FOUND, format!("project `{pid}` not found")));
        }
    } else {
        // Serialize auto-match + auto-create so concurrent identical goals reuse one workspace.
        let _dispatch_guard = auto_dispatch_lock().lock().await;
        let index = st.workspace_index().await;
        let matched = if preset.auto_match_repo {
            match_project_for_goal(&index, goal)
        } else {
            None
        };
        if let Some((proj, reason)) = matched {
            (proj, false, reason)
        } else if req.create_workspace_if_missing && preset.auto_create_workspace {
            let name = workspace_name_from_goal(goal);
            let created = create_project_internal(
                st,
                CreateProjectReq {
                    name,
                    repo_path: None,
                    init_git: true,
                    test_cmd: None,
                    lint_cmd: None,
                },
            )
            .await?;
            (
                created,
                true,
                "created managed folderless workspace".to_owned(),
            )
        } else {
            return Err((
                StatusCode::BAD_REQUEST,
                "no matching git repository found; specify a project or allow automatic workspace creation".to_owned(),
            ));
        }
    };

    let spec = resolve_confined_project(st, &project_info.project_id).await?;
    let autonomy_mode = req.autonomy_mode.unwrap_or(SwarmAutonomyMode::Assisted);
    let max_concurrency = req
        .max_concurrency
        .unwrap_or(preset.default_max_concurrency)
        .clamp(1, MAX_SWARM_CONCURRENCY);
    let hierarchy_prompt = build_hierarchy_prompt(&preset);
    let regent_role = if preset.enabled {
        Some(preset.regent_role.clone())
    } else {
        None
    };

    let snapshot = st
        .swarm_runner
        .create_with_mode(
            &project_info.project_id,
            &spec,
            CreateSwarmRequest {
                goal: goal.to_owned(),
                autonomy_mode,
                max_concurrency,
                auto_start: req.auto_start,
                source_hint: req.source_hint,
                hierarchy_prompt,
                regent_role,
            },
            background,
        )
        .await
        .map_err(map_orch_err)?;

    Ok(DispatchedSwarm {
        project: project_info,
        created_workspace,
        match_reason,
        snapshot,
    })
}

pub async fn dispatch_swarm(
    State(st): State<DaemonState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<DispatchSwarmReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let dispatched = dispatch_mode(
        &st,
        body,
        headers.get("prefer").is_some_and(|h| h == "respond-async"),
    )
    .await?;
    let attention = derive_attention(&st, &dispatched.snapshot).await;
    Ok(Json(json!({
        "matched_project": dispatched.project,
        "created_workspace": dispatched.created_workspace,
        "match_reason": dispatched.match_reason,
        "swarm": dispatched.snapshot.swarm,
        "nodes": dispatched.snapshot.nodes,
        "messages": dispatched.snapshot.messages,
        "overlaps": dispatched.snapshot.overlaps,
        "attention": attention,
    })))
}

pub async fn get_hierarchy_preset(State(st): State<DaemonState>) -> Json<Value> {
    let preset = load_hierarchy_preset(&st).await;
    let available_roles: Vec<String> = st.router.config().routing.roles.keys().cloned().collect();
    Json(json!({
        "preset": preset,
        "available_roles": available_roles,
    }))
}

pub async fn save_hierarchy_preset(
    State(st): State<DaemonState>,
    Json(mut body): Json<SwarmHierarchyPreset>,
) -> Result<Json<Value>, (StatusCode, String)> {
    body.default_max_concurrency = body.default_max_concurrency.clamp(1, MAX_SWARM_CONCURRENCY);
    body.suggested = false;
    if body.regent_role.trim().is_empty() {
        body.regent_role = default_regent_role();
    }
    if body.domain_leads.is_empty() {
        body.domain_leads = default_domain_leads();
    }
    body.domain_leads.truncate(8);
    // Reject secrets in regent/lead metadata before persisting or injecting into planner prompts.
    for field in
        std::iter::once(body.regent_role.as_str()).chain(body.domain_leads.iter().flat_map(|l| {
            [
                l.id.as_str(),
                l.title.as_str(),
                l.role.as_str(),
                l.preferred_source.as_str(),
            ]
        }))
    {
        match st.dlp.redact(field) {
            Ok(res) if res.redactions == 0 => {}
            _ => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "hierarchy preset field rejected by DLP".to_owned(),
                ));
            }
        }
    }
    let raw = serde_json::to_string(&body)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    st.ledger
        .upsert_ui_preferences(HIERARCHY_PRESET_PREF_KEY, &raw, now_secs())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({ "preset": body })))
}

#[derive(Debug, Clone, Serialize)]
pub struct SwarmAttentionItem {
    pub kind: &'static str,
    pub swarm_id: String,
    pub node_key: Option<String>,
    pub task_id: Option<String>,
    pub approval_id: Option<String>,
    pub title: String,
    pub detail: String,
}

#[derive(Deserialize)]
pub struct ApprovePlanReq {
    pub nodes: Option<Vec<PlannedNode>>,
}

#[derive(Deserialize)]
pub struct SteerNodeReq {
    pub message: String,
}

fn map_orch_err(err: OrchestratorError) -> (StatusCode, String) {
    match err {
        OrchestratorError::TaskNotFound(msg) => (StatusCode::NOT_FOUND, msg),
        OrchestratorError::Worktree(WorktreeError::Git(msg)) => (StatusCode::CONFLICT, msg),
        OrchestratorError::Dlp(_) => (StatusCode::BAD_REQUEST, err.to_string()),
        OrchestratorError::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
            (StatusCode::BAD_REQUEST, e.to_string())
        }
        OrchestratorError::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            (StatusCode::FORBIDDEN, e.to_string())
        }
        other => (StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
    }
}

async fn resolve_confined_project(
    st: &DaemonState,
    project_id: &str,
) -> Result<nexus_protocol::ProjectSpec, (StatusCode, String)> {
    let Some(mut project) = st.resolve_project_spec(project_id).await else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("project `{project_id}` not found"),
        ));
    };
    // The parent repository of a worktree path must be allowed too. Swarms run git
    // inside `repo_path`, so hand back the exact directory that was checked.
    let Some(canon) = crate::sessions::validate_project_dir(&project.repo_path)
        .and_then(|_| crate::sessions::validate_exact_project_dir(&project.repo_path))
    else {
        return Err((
            StatusCode::FORBIDDEN,
            format!("project directory for `{project_id}` is invalid or outside HOME"),
        ));
    };
    project.repo_path = canon.to_string_lossy().into_owned();
    Ok(project)
}

async fn derive_attention(st: &DaemonState, snap: &SwarmSnapshot) -> Vec<SwarmAttentionItem> {
    if matches!(
        snap.swarm.status,
        SwarmStatus::Done | SwarmStatus::Cancelled | SwarmStatus::Failed
    ) {
        return Vec::new();
    }
    let mut items = Vec::new();
    if snap.swarm.status == SwarmStatus::AwaitingPlan {
        items.push(SwarmAttentionItem {
            kind: "awaiting_plan",
            swarm_id: snap.swarm.swarm_id.clone(),
            node_key: None,
            task_id: Some(snap.swarm.root_task_id.clone()),
            approval_id: None,
            title: snap.swarm.title.clone(),
            detail: tr!(
                "{} worker(s) planned",
                "{} worker(s) planejado(s)",
                snap.nodes.len()
            ),
        });
    }

    let pending = st.ledger.list_pending_approvals().await.unwrap_or_default();
    let mut approvals_by_task: HashMap<String, Vec<nexus_ledger::Approval>> = HashMap::new();
    for apr in pending {
        approvals_by_task
            .entry(apr.task_id.clone())
            .or_default()
            .push(apr);
    }

    for node in &snap.nodes {
        if node.member_state == SwarmMemberState::Killed {
            continue;
        }
        if let Some(aprs) = approvals_by_task.get(&node.task_id) {
            for apr in aprs {
                if apr.tool_name != "git.merge_main" {
                    items.push(SwarmAttentionItem {
                        kind: "approval",
                        swarm_id: snap.swarm.swarm_id.clone(),
                        node_key: Some(node.node_key.clone()),
                        task_id: Some(node.task_id.clone()),
                        approval_id: Some(apr.approval_id.clone()),
                        title: node.title.clone(),
                        detail: apr.action_summary.clone(),
                    });
                }
            }
        }
        match node.stage {
            SwarmNodeStage::AwaitingMerge => {
                let merge_apr = approvals_by_task
                    .get(&node.task_id)
                    .and_then(|list| list.iter().find(|a| a.tool_name == "git.merge_main"))
                    .map(|a| a.approval_id.clone());
                items.push(SwarmAttentionItem {
                    kind: "awaiting_merge",
                    swarm_id: snap.swarm.swarm_id.clone(),
                    node_key: Some(node.node_key.clone()),
                    task_id: Some(node.task_id.clone()),
                    approval_id: merge_apr,
                    title: node.title.clone(),
                    detail: node.summary_md.clone().unwrap_or_else(|| {
                        pick("Ready for merge review", "Pronto para revisão e merge").to_owned()
                    }),
                });
            }
            SwarmNodeStage::Blocked => {
                let fallback = if node.member_state == SwarmMemberState::PausedQuota {
                    pick(
                        "Worker paused on provider quota; switch model/provider to resume",
                        "Worker pausado por cota; troque o provedor ou modelo para retomar",
                    )
                } else {
                    pick(
                        "Blocked worker requires attention",
                        "Worker bloqueado precisa de atenção",
                    )
                };
                let detail = snap
                    .messages
                    .iter()
                    .rev()
                    .find(|m| {
                        (m.to_node == node.node_key || m.from_node == node.node_key)
                            && m.kind == SwarmMessageKind::Blocker
                    })
                    .map(|m| m.body.clone())
                    .unwrap_or_else(|| fallback.to_owned());
                items.push(SwarmAttentionItem {
                    kind: "blocked",
                    swarm_id: snap.swarm.swarm_id.clone(),
                    node_key: Some(node.node_key.clone()),
                    task_id: Some(node.task_id.clone()),
                    approval_id: None,
                    title: node.title.clone(),
                    detail,
                });
            }
            SwarmNodeStage::Failed => {
                let detail = snap
                    .messages
                    .iter()
                    .rev()
                    .find(|m| {
                        (m.to_node == node.node_key || m.from_node == node.node_key)
                            && m.kind == SwarmMessageKind::Blocker
                    })
                    .map(|m| m.body.clone())
                    .unwrap_or_else(|| pick("Worker failed", "Worker falhou").to_owned());
                items.push(SwarmAttentionItem {
                    kind: "failed",
                    swarm_id: snap.swarm.swarm_id.clone(),
                    node_key: Some(node.node_key.clone()),
                    task_id: Some(node.task_id.clone()),
                    approval_id: None,
                    title: node.title.clone(),
                    detail,
                });
            }
            _ if node.member_state == SwarmMemberState::PausedQuota => {
                let detail = snap
                    .messages
                    .iter()
                    .rev()
                    .find(|m| {
                        (m.to_node == node.node_key || m.from_node == node.node_key)
                            && m.kind == SwarmMessageKind::Blocker
                    })
                    .map(|m| m.body.clone())
                    .unwrap_or_else(|| {
                        pick(
                            "Worker paused on provider quota; switch model/provider to resume",
                            "Worker pausado por cota; troque o provedor ou modelo para retomar",
                        )
                        .to_owned()
                    });
                items.push(SwarmAttentionItem {
                    kind: "blocked",
                    swarm_id: snap.swarm.swarm_id.clone(),
                    node_key: Some(node.node_key.clone()),
                    task_id: Some(node.task_id.clone()),
                    approval_id: None,
                    title: node.title.clone(),
                    detail,
                });
            }
            _ => {}
        }
    }
    items
}

async fn snapshot_response(st: &DaemonState, snap: SwarmSnapshot) -> Json<Value> {
    let attention = derive_attention(st, &snap).await;
    Json(json!({
        "swarm": snap.swarm,
        "nodes": snap.nodes,
        "messages": snap.messages,
        "overlaps": snap.overlaps,
        "attention": attention,
    }))
}

async fn enrich_swarm_list_items(
    st: &DaemonState,
    swarms: Vec<nexus_ledger::SwarmRecord>,
) -> Result<Vec<Value>, (StatusCode, String)> {
    let mut out = Vec::with_capacity(swarms.len());
    for s in swarms {
        let nodes = st
            .ledger
            .list_swarm_nodes(&s.swarm_id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let mut by_stage: HashMap<&'static str, usize> = HashMap::new();
        let mut node_previews = Vec::with_capacity(nodes.len());
        for n in &nodes {
            *by_stage.entry(n.stage.as_str()).or_insert(0) += 1;
            node_previews.push(json!({
                "node_key": n.node_key,
                "task_id": n.task_id,
                "fellow": n.fellow,
                "title": n.title,
                "stage": n.stage,
                "preferred_source": n.preferred_source,
                "workspace_mode": n.workspace_mode,
                "member_kind": n.member_kind,
                "member_state": n.member_state,
                "updated_at": n.updated_at,
            }));
        }
        out.push(json!({
            "swarm_id": s.swarm_id,
            "project_id": s.project_id,
            "root_task_id": s.root_task_id,
            "title": s.title,
            "goal": s.goal,
            "autonomy_mode": s.autonomy_mode,
            "status": s.status,
            "max_concurrency": s.max_concurrency,
            "summary_md": s.summary_md,
            "created_at": s.created_at,
            "updated_at": s.updated_at,
            "node_counts": {
                "total": nodes.len(),
                "queued": by_stage.get("queued").copied().unwrap_or(0),
                "coding": by_stage.get("coding").copied().unwrap_or(0),
                "verifying": by_stage.get("verifying").copied().unwrap_or(0),
                "reviewing": by_stage.get("reviewing").copied().unwrap_or(0),
                "awaiting_merge": by_stage.get("awaiting_merge").copied().unwrap_or(0),
                "done": by_stage.get("done").copied().unwrap_or(0),
                "failed": by_stage.get("failed").copied().unwrap_or(0),
                "blocked": by_stage.get("blocked").copied().unwrap_or(0),
            },
            "nodes": node_previews,
        }));
    }
    Ok(out)
}

pub async fn list_all_swarms(
    State(st): State<DaemonState>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let swarms = st
        .ledger
        .list_recent_swarms(60)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let out = enrich_swarm_list_items(&st, swarms).await?;
    Ok(Json(json!({ "swarms": out })))
}

pub async fn list_project_swarms(
    State(st): State<DaemonState>,
    AxumPath(project_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if st.resolve_project_spec(&project_id).await.is_none() {
        return Err((
            StatusCode::NOT_FOUND,
            format!("project `{project_id}` not found"),
        ));
    }
    let swarms = st
        .ledger
        .list_swarms_for_project(&project_id, 50)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let out = enrich_swarm_list_items(&st, swarms).await?;
    Ok(Json(json!({ "swarms": out })))
}

pub async fn create_project_swarm(
    State(st): State<DaemonState>,
    AxumPath(project_id): AxumPath<String>,
    headers: axum::http::HeaderMap,
    Json(mut body): Json<CreateSwarmRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let project = resolve_confined_project(&st, &project_id).await?;
    if body.hierarchy_prompt.is_none() || body.regent_role.is_none() {
        let preset = load_hierarchy_preset(&st).await;
        if body.hierarchy_prompt.is_none() {
            body.hierarchy_prompt = build_hierarchy_prompt(&preset);
        }
        if body.regent_role.is_none() && preset.enabled {
            body.regent_role = Some(preset.regent_role);
        }
    }
    let snap = st
        .swarm_runner
        .create_with_mode(
            &project_id,
            &project,
            body,
            headers.get("prefer").is_some_and(|h| h == "respond-async"),
        )
        .await
        .map_err(map_orch_err)?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn get_swarm(
    State(st): State<DaemonState>,
    AxumPath(swarm_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let snap = st
        .swarm_runner
        .get_snapshot(&swarm_id)
        .await
        .map_err(map_orch_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("swarm `{swarm_id}` not found"),
            )
        })?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn approve_swarm_plan(
    State(st): State<DaemonState>,
    AxumPath(swarm_id): AxumPath<String>,
    Json(body): Json<ApprovePlanReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(swarm) = st
        .ledger
        .get_swarm(&swarm_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    };
    let project = resolve_confined_project(&st, &swarm.project_id).await?;
    let snap = st
        .swarm_runner
        .approve_plan(&swarm_id, &project, body.nodes)
        .await
        .map_err(map_orch_err)?;
    Ok(snapshot_response(&st, snap).await)
}

async fn resolve_swarm_project(
    st: &DaemonState,
    swarm_id: &str,
) -> Result<nexus_protocol::ProjectSpec, (StatusCode, String)> {
    let Some(swarm) = st
        .ledger
        .get_swarm(swarm_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    };
    resolve_confined_project(st, &swarm.project_id).await
}

pub async fn post_swarm_board(
    State(st): State<DaemonState>,
    AxumPath(swarm_id): AxumPath<String>,
    Json(mut body): Json<PostBoardRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let project = resolve_swarm_project(&st, &swarm_id).await?;
    // Enforce sender identity on the dashboard HTTP boundary so external callers
    // cannot spoof `"coordinator"`, `"monitor"`, or arbitrary worker keys.
    body.from_node = "user".to_owned();
    let snap = st
        .swarm_runner
        .post_board_message(&swarm_id, &project, body)
        .await
        .map_err(map_orch_err)?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn recruit_swarm_workers(
    State(st): State<DaemonState>,
    AxumPath(swarm_id): AxumPath<String>,
    Json(body): Json<RecruitWorkersRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let project = resolve_swarm_project(&st, &swarm_id).await?;
    let snap = st
        .swarm_runner
        .recruit_workers(&swarm_id, &project, body)
        .await
        .map_err(map_orch_err)?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn switch_swarm_node_model(
    State(st): State<DaemonState>,
    AxumPath((swarm_id, node_key)): AxumPath<(String, String)>,
    Json(body): Json<SwitchModelRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let project = resolve_swarm_project(&st, &swarm_id).await?;
    let snap = st
        .swarm_runner
        .switch_node_model(&swarm_id, &node_key, &project, body)
        .await
        .map_err(map_orch_err)?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn kill_swarm_node(
    State(st): State<DaemonState>,
    AxumPath((swarm_id, node_key)): AxumPath<(String, String)>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let _project = resolve_swarm_project(&st, &swarm_id).await?;
    let node_task_id = st
        .ledger
        .get_swarm_node(&swarm_id, &node_key)
        .await
        .ok()
        .flatten()
        .map(|n| n.task_id);
    let snap = st
        .swarm_runner
        .kill_node(&swarm_id, &node_key)
        .await
        .map_err(map_orch_err)?;
    if let Some(tid) = node_task_id {
        let _ = st.pty_hub.remove(&tid);
    }
    Ok(snapshot_response(&st, snap).await)
}

pub async fn steer_swarm_node(
    State(st): State<DaemonState>,
    AxumPath((swarm_id, node_key)): AxumPath<(String, String)>,
    Json(body): Json<SteerNodeReq>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(swarm) = st
        .ledger
        .get_swarm(&swarm_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    };
    let project = resolve_confined_project(&st, &swarm.project_id).await?;
    st.swarm_runner
        .steer_node(&swarm_id, &node_key, &project, &body.message)
        .await
        .map_err(map_orch_err)?;
    let snap = st
        .swarm_runner
        .get_snapshot(&swarm_id)
        .await
        .map_err(map_orch_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("swarm `{swarm_id}` not found"),
            )
        })?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn retry_swarm_node(
    State(st): State<DaemonState>,
    AxumPath((swarm_id, node_key)): AxumPath<(String, String)>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(swarm) = st
        .ledger
        .get_swarm(&swarm_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    };
    let project = resolve_confined_project(&st, &swarm.project_id).await?;
    st.swarm_runner
        .retry_node(&swarm_id, &node_key, &project)
        .await
        .map_err(map_orch_err)?;
    let snap = st
        .swarm_runner
        .get_snapshot(&swarm_id)
        .await
        .map_err(map_orch_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("swarm `{swarm_id}` not found"),
            )
        })?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn cancel_swarm_node(
    State(st): State<DaemonState>,
    AxumPath((swarm_id, node_key)): AxumPath<(String, String)>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let node_task_id = st
        .ledger
        .get_swarm_node(&swarm_id, &node_key)
        .await
        .ok()
        .flatten()
        .map(|n| n.task_id);
    st.swarm_runner
        .cancel_node(&swarm_id, &node_key)
        .await
        .map_err(map_orch_err)?;
    if let Some(tid) = node_task_id {
        let _ = st.pty_hub.remove(&tid);
    }
    let snap = st
        .swarm_runner
        .get_snapshot(&swarm_id)
        .await
        .map_err(map_orch_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("swarm `{swarm_id}` not found"),
            )
        })?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn merge_swarm_node(
    State(st): State<DaemonState>,
    AxumPath((swarm_id, node_key)): AxumPath<(String, String)>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(swarm) = st
        .ledger
        .get_swarm(&swarm_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    };
    let Some(node) = st
        .ledger
        .get_swarm_node(&swarm_id, &node_key)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("node `{node_key}` not found in `{swarm_id}`"),
        ));
    };
    let project = resolve_confined_project(&st, &swarm.project_id).await?;

    // Approve pending Tier 2 git.merge_main gate for this node, failing cleanly on concurrent reject.
    if let Ok(pending) = st.ledger.list_pending_approvals().await {
        for apr in pending {
            if apr.task_id == node.task_id && apr.tool_name == "git.merge_main" {
                let decided = st
                    .ledger
                    .decide_approval(
                        &apr.approval_id,
                        ApprovalDecision::Approved,
                        "dashboard_swarm",
                    )
                    .await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                if !decided {
                    return Err((
                        StatusCode::CONFLICT,
                        format!(
                            "merge approval `{}` was resolved concurrently",
                            apr.approval_id
                        ),
                    ));
                }
            }
        }
    }

    let message = st
        .swarm_runner
        .merge_node(&swarm_id, &node_key, &project)
        .await
        .map_err(map_orch_err)?;
    let _ = st.pty_hub.remove(&node.task_id);

    let snap = st
        .swarm_runner
        .get_snapshot(&swarm_id)
        .await
        .map_err(map_orch_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("swarm `{swarm_id}` not found"),
            )
        })?;
    let attention = derive_attention(&st, &snap).await;
    Ok(Json(json!({
        "ok": true,
        "message": message,
        "swarm": snap.swarm,
        "nodes": snap.nodes,
        "messages": snap.messages,
        "overlaps": snap.overlaps,
        "attention": attention,
    })))
}

pub async fn pause_swarm(
    State(st): State<DaemonState>,
    AxumPath(swarm_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let found = st
        .swarm_runner
        .pause_swarm(&swarm_id)
        .await
        .map_err(map_orch_err)?;
    if !found {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    }
    let snap = st
        .swarm_runner
        .get_snapshot(&swarm_id)
        .await
        .map_err(map_orch_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("swarm `{swarm_id}` not found"),
            )
        })?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn resume_swarm(
    State(st): State<DaemonState>,
    AxumPath(swarm_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(swarm) = st
        .ledger
        .get_swarm(&swarm_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    };
    let project = resolve_confined_project(&st, &swarm.project_id).await?;
    st.swarm_runner
        .resume_swarm(&swarm_id, &project)
        .await
        .map_err(map_orch_err)?;
    let snap = st
        .swarm_runner
        .get_snapshot(&swarm_id)
        .await
        .map_err(map_orch_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("swarm `{swarm_id}` not found"),
            )
        })?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn cancel_swarm(
    State(st): State<DaemonState>,
    AxumPath(swarm_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if st
        .ledger
        .get_swarm(&swarm_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .is_none()
    {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    }
    let task_ids = st
        .swarm_runner
        .cancel_swarm(&swarm_id)
        .await
        .map_err(map_orch_err)?;
    for tid in task_ids {
        let _ = st.pty_hub.remove(&tid);
    }
    let snap = st
        .swarm_runner
        .get_snapshot(&swarm_id)
        .await
        .map_err(map_orch_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("swarm `{swarm_id}` not found"),
            )
        })?;
    Ok(snapshot_response(&st, snap).await)
}

pub async fn cleanup_swarm_worktrees(
    State(st): State<DaemonState>,
    AxumPath(swarm_id): AxumPath<String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let Some(swarm) = st
        .ledger
        .get_swarm(&swarm_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("swarm `{swarm_id}` not found"),
        ));
    };
    let project = resolve_confined_project(&st, &swarm.project_id).await?;
    let cleaned = st
        .swarm_runner
        .cleanup_worktrees(&swarm_id, &project)
        .await
        .map_err(map_orch_err)?;
    for tid in &cleaned {
        let _ = st.pty_hub.remove(tid);
    }
    Ok(Json(json!({ "cleaned_task_ids": cleaned })))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::time::Duration;

    use nexus_harness::WorktreeManager;
    use nexus_ledger::Ledger;
    use nexus_memory::MemoryEngine;
    use nexus_orchestrator::{CronWatchdog, DagOrchestrator, SwarmRunner};
    use nexus_protocol::{
        AutonomyMode, Config, MemoryConfig, PoliciesConfig, ProjectSpec, ProjectsConfig,
        SwarmMemberState,
    };
    use nexus_router::Router;
    use nexus_security::{DlpRedactor, MemoryStore, PolicyEngine};
    use tokio::sync::{broadcast, watch};

    use super::*;
    use crate::ipc::generate_ipc_token;
    use crate::tools::{ToolContext, ToolExecOutcome, execute_tool};

    struct TestEnv {
        state: DaemonState,
        token: String,
        _tmp: tempfile::TempDir,
        _confined: tempfile::TempDir,
        tx_shut: watch::Sender<bool>,
    }

    async fn build_test_env(init_git: bool) -> TestEnv {
        let tmp = tempfile::tempdir().unwrap();
        let target_parent = crate::home_fixture_parent();
        let confined = tempfile::Builder::new()
            .prefix(".theonebot_swarm_v2_")
            .tempdir_in(&target_parent)
            .unwrap();
        let proj_dir = confined.path().join("demo_proj");
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::write(proj_dir.join("README.md"), "# Demo Project\n").unwrap();

        if init_git {
            for args in [
                &["init", "-b", "main"][..],
                &["config", "user.email", "test@example.invalid"],
                &["config", "user.name", "Swarm Test"],
                &["add", "README.md"],
                &["commit", "-m", "initial"],
            ] {
                assert!(
                    tokio::process::Command::new("git")
                        .arg("-C")
                        .arg(&proj_dir)
                        .args(args)
                        .status()
                        .await
                        .unwrap()
                        .success()
                );
            }
        }

        let cfg_dir = tmp.path().join("cfg");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(
            cfg_dir.join("accounts.toml"),
            "[slots.mock]\nkind = \"local\"\nprovider = \"openai-compat\"\nmodel_family = \"local\"\nmodel = \"mock-model\"\nbase_url = \"http://127.0.0.1:1\"\n",
        )
        .unwrap();
        std::fs::write(
            cfg_dir.join("routing.toml"),
            "[global]\nmax_delegation_depth = 2\nmax_review_rounds = 2\ndefault_task_budget_usd = 0.0\n\
             [roles.chat]\nstrategy = \"subscription_first\"\nchain = [\"mock\"]\n\
             [roles.architect]\nstrategy = \"subscription_first\"\nchain = [\"mock\"]\n\
             [roles.coder]\nstrategy = \"subscription_first\"\nchain = [\"mock\"]\n\
             [roles.reviewer]\nstrategy = \"subscription_first\"\nchain = [\"mock\"]\n",
        )
        .unwrap();

        let cfg = Config::load(&cfg_dir).unwrap();
        let ledger = Ledger::open(tmp.path().join("ledger.db")).await.unwrap();
        let router = Arc::new(
            Router::new(cfg, ledger.clone(), Arc::new(MemoryStore::default()))
                .await
                .unwrap(),
        );
        let policies = PoliciesConfig::default();
        let dlp = DlpRedactor::new(policies.dlp.clone());
        let policy = PolicyEngine::new(policies.clone());
        let token = generate_ipc_token();
        let token_str = token.expose().to_owned();
        let (outbound_tx, _) = broadcast::channel(16);
        let (tx_shut, rx_shut) = watch::channel(false);
        let browser = nexus_pc::BrowserRouter::new(
            None,
            None,
            &tmp.path().join("sidecars/browser-ts/server.ts"),
            &tmp.path().join("sockets/browser.sock"),
            policy.clone(),
            dlp.clone(),
        )
        .unwrap();

        let mut projects = BTreeMap::new();
        projects.insert(
            "demo-proj".to_owned(),
            ProjectSpec {
                repo_path: proj_dir.to_string_lossy().into_owned(),
                test_cmd: None,
                lint_cmd: None,
                role_overrides: BTreeMap::new(),
            },
        );

        let orch = DagOrchestrator::new(
            ledger.clone(),
            Arc::clone(&router),
            WorktreeManager::new(tmp.path().join("worktrees")),
            dlp.clone(),
        );
        let swarm_runner = Arc::new(SwarmRunner::new(orch.clone()));
        let state = DaemonState {
            memory: MemoryEngine::new(
                ledger.clone(),
                tmp.path().join("mem"),
                MemoryConfig::default(),
            ),
            policy,
            watchdog: CronWatchdog::new(ledger.clone(), Arc::clone(&router), dlp.clone()),
            orchestrator: orch,
            swarm_runner,
            pty_hub: crate::pty_hub::PtyHub::new(),
            code_runners: crate::state::CodeRunnerHub::new(),
            browser,
            mcp: crate::mcp::McpBridge::default(),
            artifacts_dir: tmp.path().join("artifacts"),
            self_heal: crate::self_heal::SelfHealHub::new(tmp.path().join("health"), false),
            stream_tickets: crate::state::TicketStore::new(),
            tailscale_sessions: crate::state::TailscaleSessionStore::new(),
            config_dir: cfg_dir,
            remote: crate::remote::RemoteAccess::in_memory(),
            projects: ProjectsConfig { projects },
            ledger,
            router,
            dlp,
            policies,
            ipc_token: token.clone(),
            dashboard_token: token,
            outbound_tx,
            shutdown: rx_shut,
        };

        TestEnv {
            state,
            token: token_str,
            _tmp: tmp,
            _confined: confined,
            tx_shut,
        }
    }

    #[test]
    fn build_hierarchy_prompt_guides_elastic_dual_mode_workers() {
        let mut preset = default_hierarchy_preset();
        preset.enabled = false;
        assert!(build_hierarchy_prompt(&preset).is_none());

        preset.enabled = true;
        preset.default_max_concurrency = 4;
        let prompt = build_hierarchy_prompt(&preset).expect("enabled preset yields prompt");
        assert!(
            !prompt.contains("2 to 5 workers"),
            "old 5-worker cap must be removed: {prompt}"
        );
        assert!(
            prompt.contains("24"),
            "expected 24-worker guidance: {prompt}"
        );
        assert!(
            prompt.contains("workspace_mode: \"inherit\""),
            "expected inherit mode guidance: {prompt}"
        );
        assert!(
            prompt.contains("workspace_mode: \"worktree\""),
            "expected worktree mode guidance: {prompt}"
        );
        assert!(
            prompt.contains("@verifier"),
            "expected verifier guidance: {prompt}"
        );
    }

    #[tokio::test]
    async fn http_swarm_v2_board_workers_model_kill_auth_and_sse() {
        // Use a non-git project directory to also verify non-git Swarm v2 inherit planning & dispatch.
        let env = build_test_env(false).await;
        let mut rx_shut = env.state.shutdown.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(env.state.clone());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");
        let auth = format!("Bearer {}", env.token);

        async fn post_json(
            client: &reqwest::Client,
            url: String,
            auth: Option<&str>,
            payload: Option<Value>,
        ) -> reqwest::Response {
            let mut req = client.post(url);
            if let Some(a) = auth {
                req = req.header("Authorization", a);
            }
            if let Some(p) = payload {
                req = req
                    .header("Content-Type", "application/json")
                    .body(serde_json::to_string(&p).unwrap());
            }
            req.send().await.unwrap()
        }

        async fn parse_json(resp: reqwest::Response) -> Value {
            let text = resp.text().await.unwrap();
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("invalid JSON `{text}`: {e}"))
        }

        // 1. Auth required on all 4 new Swarm v2 endpoints
        for (path, payload) in [
            (
                "/api/v1/swarms/swm_missing/board",
                Some(json!({ "body": "hello" })),
            ),
            (
                "/api/v1/swarms/swm_missing/workers",
                Some(json!({ "name": "audit", "brief": "check logs" })),
            ),
            (
                "/api/v1/swarms/swm_missing/nodes/w1/model",
                Some(json!({ "preferred_source": "codex" })),
            ),
            ("/api/v1/swarms/swm_missing/nodes/w1/kill", None),
        ] {
            let res = post_json(&client, format!("{base}{path}"), None, payload).await;
            assert_eq!(
                res.status(),
                reqwest::StatusCode::UNAUTHORIZED,
                "expected 401 on {path}"
            );
        }

        // 2. Non-git project supports both direct create and dispatch cleanly in inherit mode
        let r_create = post_json(
            &client,
            format!("{base}/api/v1/projects/demo-proj/swarms"),
            Some(&auth),
            Some(json!({
                "goal": "Read-only architecture audit",
                "autonomy_mode": "assisted",
                "max_concurrency": 3,
                "auto_start": false
            })),
        )
        .await;
        assert_eq!(r_create.status(), reqwest::StatusCode::OK);
        let created = parse_json(r_create).await;
        let swarm_id = created["swarm"]["swarm_id"].as_str().unwrap().to_owned();
        assert!(
            created["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|n| n["workspace_mode"] == "inherit"),
            "non-git swarm should plan inherit workers: {created}"
        );

        let r_dispatch = post_json(
            &client,
            format!("{base}/api/v1/swarms/dispatch"),
            Some(&auth),
            Some(json!({
                "goal": "Second read-only audit via dispatch",
                "project_id": "demo-proj",
                "auto_start": false
            })),
        )
        .await;
        assert_eq!(r_dispatch.status(), reqwest::StatusCode::OK);

        // 3. List endpoint enriches node_previews with v2 fields
        let r_list = client
            .get(format!("{base}/api/v1/swarms"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_list.status(), reqwest::StatusCode::OK);
        let list_v = parse_json(r_list).await;
        let listed = list_v["swarms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["swarm_id"] == swarm_id)
            .expect("created swarm in list");
        let preview0 = &listed["nodes"][0];
        assert_eq!(preview0["workspace_mode"], "inherit");
        assert!(preview0["member_kind"].is_string());
        assert!(preview0["member_state"].is_string());

        // 4. Recruit single worker + sharded tasks[] batch via /workers
        let r_single = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/workers"),
            Some(&auth),
            Some(json!({
                "name": "logs-audit",
                "title": "Logs Auditor",
                "brief": "Inspect daemon logs read-only",
                "workspace_mode": "inherit",
                "member_kind": "worker",
                "preferred_source": "claude"
            })),
        )
        .await;
        assert_eq!(r_single.status(), reqwest::StatusCode::OK);
        let single_v = parse_json(r_single).await;
        assert!(
            single_v["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["node_key"] == "logs-audit" && n["workspace_mode"] == "inherit")
        );

        let r_sharded = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/workers"),
            Some(&auth),
            Some(json!({
                "name": "sec-scan",
                "brief": "Audit security surfaces",
                "tasks": ["Check HTTP auth routes", "Check DLP redaction rules"],
                "workspace_mode": "inherit",
                "member_kind": "verifier"
            })),
        )
        .await;
        assert_eq!(r_sharded.status(), reqwest::StatusCode::OK);
        let sharded_v = parse_json(r_sharded).await;
        let node_keys: Vec<&str> = sharded_v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n["node_key"].as_str())
            .collect();
        assert!(node_keys.contains(&"sec-scan-1"));
        assert!(node_keys.contains(&"sec-scan-2"));

        // Validation & 404 errors on /workers
        let r_wt_nongit = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/workers"),
            Some(&auth),
            Some(json!({
                "name": "bad-wt",
                "brief": "Should reject worktree on non-git project",
                "workspace_mode": "worktree"
            })),
        )
        .await;
        assert_eq!(r_wt_nongit.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_dup = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/workers"),
            Some(&auth),
            Some(json!({
                "name": "logs-audit",
                "brief": "Duplicate key",
                "workspace_mode": "inherit"
            })),
        )
        .await;
        assert_eq!(r_dup.status(), reqwest::StatusCode::BAD_REQUEST);

        // Reserved node key, unknown preferred_source, and DLP secrets in metadata -> 400
        let synthetic_secret = format!("{}{}", "ghp_", "1234567890abcdefghijklmnopqrstuvwxyz");
        for bad_worker in [
            json!({
                "name": "coordinator",
                "brief": "Reserved sender identity",
                "workspace_mode": "inherit"
            }),
            json!({
                "name": "bad-source",
                "brief": "Unknown provider typo",
                "workspace_mode": "inherit",
                "preferred_source": "typo-provider"
            }),
            json!({
                "name": "secret-role",
                "role": synthetic_secret,
                "brief": "Secret in role metadata",
                "workspace_mode": "inherit"
            }),
            json!({
                "name": "secret-source",
                "preferred_source": synthetic_secret,
                "brief": "Secret in preferred_source metadata",
                "workspace_mode": "inherit"
            }),
        ] {
            let r_bad = post_json(
                &client,
                format!("{base}/api/v1/swarms/{swarm_id}/workers"),
                Some(&auth),
                Some(bad_worker),
            )
            .await;
            assert_eq!(r_bad.status(), reqwest::StatusCode::BAD_REQUEST);
        }

        let r_missing_workers = post_json(
            &client,
            format!("{base}/api/v1/swarms/swm_nope/workers"),
            Some(&auth),
            Some(json!({ "name": "x", "brief": "y", "workspace_mode": "inherit" })),
        )
        .await;
        assert_eq!(r_missing_workers.status(), reqwest::StatusCode::NOT_FOUND);

        // 5. Post to board via /board — forces from_node = "user" (no coordinator spoofing!)
        let r_board = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/board"),
            Some(&auth),
            Some(json!({
                "from_node": "coordinator",
                "to_node": "logs-audit",
                "kind": "steer",
                "body": "@logs-audit Focus on the last 24h of logs."
            })),
        )
        .await;
        assert_eq!(r_board.status(), reqwest::StatusCode::OK);
        let board_v = parse_json(r_board).await;
        let last_msg = board_v["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(
            last_msg["from_node"], "user",
            "HTTP /board must enforce from_node=user"
        );
        assert!(last_msg["seq"].as_i64().unwrap() >= 2);
        assert!(
            last_msg["mentions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m == "logs-audit")
        );

        let r_empty_board = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/board"),
            Some(&auth),
            Some(json!({ "body": "   " })),
        )
        .await;
        assert_eq!(r_empty_board.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_missing_board = post_json(
            &client,
            format!("{base}/api/v1/swarms/swm_nope/board"),
            Some(&auth),
            Some(json!({ "body": "hello" })),
        )
        .await;
        assert_eq!(r_missing_board.status(), reqwest::StatusCode::NOT_FOUND);

        // 6. PausedQuota attention surfacing + /nodes/{key}/model switch
        env.state
            .ledger
            .update_swarm_node_state(&swarm_id, "logs-audit", SwarmMemberState::PausedQuota)
            .await
            .unwrap();
        let r_snap = client
            .get(format!("{base}/api/v1/swarms/{swarm_id}"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_snap.status(), reqwest::StatusCode::OK);
        let snap_v = parse_json(r_snap).await;
        assert!(
            snap_v["attention"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["kind"] == "blocked" && a["node_key"] == "logs-audit"),
            "paused_quota worker must surface in attention: {}",
            snap_v["attention"]
        );

        let r_switch = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/nodes/logs-audit/model"),
            Some(&auth),
            Some(json!({
                "preferred_source": "codex",
                "model_override": "gpt-5.3-codex",
                "wake": false
            })),
        )
        .await;
        assert_eq!(r_switch.status(), reqwest::StatusCode::OK);
        let switched_v = parse_json(r_switch).await;
        let switched_node = switched_v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_key"] == "logs-audit")
            .unwrap();
        assert_eq!(switched_node["preferred_source"], "codex");
        assert_eq!(switched_node["model_override"], "gpt-5.3-codex");

        let r_bad_model = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/nodes/logs-audit/model"),
            Some(&auth),
            Some(json!({ "preferred_source": "  " })),
        )
        .await;
        assert_eq!(r_bad_model.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_typo_model = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/nodes/logs-audit/model"),
            Some(&auth),
            Some(json!({ "preferred_source": "typo-provider" })),
        )
        .await;
        assert_eq!(r_typo_model.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_missing_model = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/nodes/ghost/model"),
            Some(&auth),
            Some(json!({ "preferred_source": "codex" })),
        )
        .await;
        assert_eq!(r_missing_model.status(), reqwest::StatusCode::NOT_FOUND);

        // 7. Kill worker via /nodes/{key}/kill — retires cleanly & omits from attention
        let r_kill = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/nodes/logs-audit/kill"),
            Some(&auth),
            None,
        )
        .await;
        assert_eq!(r_kill.status(), reqwest::StatusCode::OK);
        let killed_v = parse_json(r_kill).await;
        let killed_node = killed_v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_key"] == "logs-audit")
            .unwrap();
        assert_eq!(killed_node["member_state"], "killed");
        assert!(
            !killed_v["attention"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["node_key"] == "logs-audit"),
            "killed worker must not appear in attention: {}",
            killed_v["attention"]
        );

        let r_switch_killed = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/nodes/logs-audit/model"),
            Some(&auth),
            Some(json!({ "preferred_source": "grok" })),
        )
        .await;
        assert_eq!(r_switch_killed.status(), reqwest::StatusCode::BAD_REQUEST);

        let r_kill_missing = post_json(
            &client,
            format!("{base}/api/v1/swarms/{swarm_id}/nodes/ghost/kill"),
            Some(&auth),
            None,
        )
        .await;
        assert_eq!(r_kill_missing.status(), reqwest::StatusCode::NOT_FOUND);

        // 8. Verify SSE /api/v1/stream emits both SWARM_MEMBER_ADDED and SWARM_MESSAGE events
        let mut sse_resp = client
            .get(format!("{base}/api/v1/stream?after=0"))
            .header("Authorization", &auth)
            .send()
            .await
            .unwrap();
        assert_eq!(sse_resp.status(), reqwest::StatusCode::OK);
        let mut sse_buf = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        while tokio::time::Instant::now() < deadline {
            if sse_buf.contains("SWARM_MEMBER_ADDED") && sse_buf.contains("SWARM_MESSAGE") {
                break;
            }
            match tokio::time::timeout(Duration::from_millis(400), sse_resp.chunk()).await {
                Ok(Ok(Some(chunk))) => sse_buf.push_str(&String::from_utf8_lossy(&chunk)),
                _ => break,
            }
        }
        assert!(
            sse_buf.contains("SWARM_MEMBER_ADDED"),
            "expected SWARM_MEMBER_ADDED in SSE stream: {sse_buf}"
        );
        assert!(
            sse_buf.contains("SWARM_MESSAGE"),
            "expected SWARM_MESSAGE in SSE stream: {sse_buf}"
        );

        let _ = env.tx_shut.send(true);
        let _ = srv.await;
    }

    #[tokio::test]
    async fn tools_swarm_v2_board_add_worker_and_switch_model() {
        let env = build_test_env(true).await;
        let project = env.state.resolve_project_spec("demo-proj").await.unwrap();
        let snap = env
            .state
            .swarm_runner
            .create_and_plan(
                "demo-proj",
                &project,
                CreateSwarmRequest {
                    goal: "Audit and fix demo project".to_owned(),
                    autonomy_mode: SwarmAutonomyMode::Assisted,
                    max_concurrency: 3,
                    auto_start: false,
                    source_hint: None,
                    hierarchy_prompt: None,
                    regent_role: None,
                },
            )
            .await
            .unwrap();
        let swarm_id = snap.swarm.swarm_id.clone();

        let balanced_ctx = ToolContext {
            task_id: snap.swarm.root_task_id.clone(),
            root_task_id: snap.swarm.root_task_id.clone(),
            thread_id: None,
            depth: 0,
            autonomy: AutonomyMode::Balanced,
            goal_id: None,
            notify_whatsapp: false,
        };

        // 1. swarm.add_worker with workspace_mode=inherit succeeds at Tier 1 in Balanced mode
        let out_inherit = execute_tool(
            &env.state,
            &balanced_ctx,
            "swarm.add_worker",
            &json!({
                "swarm_id": swarm_id,
                "name": "doc-audit",
                "brief": "Inspect README and docs",
                "tasks": ["Check README", "Check links"],
                "workspace_mode": "inherit",
                "member_kind": "worker",
                "preferred_source": "claude"
            }),
            false,
        )
        .await;
        match out_inherit {
            ToolExecOutcome::Completed { output, .. } => {
                assert!(output.contains("doc-audit-1"), "{output}");
                assert!(output.contains("doc-audit-2"), "{output}");
            }
            other => panic!("expected Completed for inherit add_worker, got {other:?}"),
        }

        // 2. swarm.add_worker with workspace_mode=worktree requires Tier 2 approval in Balanced mode
        let out_wt_gate = execute_tool(
            &env.state,
            &balanced_ctx,
            "swarm.add_worker",
            &json!({
                "swarm_id": swarm_id,
                "name": "code-fix",
                "brief": "Edit code in isolated worktree",
                "workspace_mode": "worktree"
            }),
            false,
        )
        .await;
        assert!(
            matches!(out_wt_gate, ToolExecOutcome::ApprovalRequired { ref policy_tool, .. } if policy_tool == "swarm.add_worker"),
            "expected ApprovalRequired for worktree add_worker, got {out_wt_gate:?}"
        );

        // Once force_approved, worktree recruitment succeeds
        let out_wt_ok = execute_tool(
            &env.state,
            &balanced_ctx,
            "swarm.add_worker",
            &json!({
                "swarm_id": swarm_id,
                "name": "code-fix",
                "brief": "Edit code in isolated worktree",
                "workspace_mode": "worktree"
            }),
            true,
        )
        .await;
        assert!(
            matches!(out_wt_ok, ToolExecOutcome::Completed { ref output, .. } if output.contains("code-fix")),
            "expected Completed after approval, got {out_wt_ok:?}"
        );

        // 3. swarm.board_post resolves from_node strictly (coordinator, worker key, or user for unrelated task)
        let out_post = execute_tool(
            &env.state,
            &balanced_ctx,
            "swarm.board_post",
            &json!({
                "swarm_id": swarm_id,
                "to_node": "doc-audit-1",
                "kind": "handoff",
                "body": "@doc-audit-1 Start with README.md"
            }),
            false,
        )
        .await;
        match out_post {
            ToolExecOutcome::Completed { output, .. } => {
                assert!(output.contains("@doc-audit-1"), "{output}");
            }
            other => panic!("expected Completed for board_post, got {other:?}"),
        }
        let msgs = env
            .state
            .ledger
            .list_swarm_messages(&swarm_id, 50)
            .await
            .unwrap();
        assert_eq!(msgs.last().unwrap().from_node, "coordinator");

        // Unrelated external task must NOT escalate to "coordinator"
        let unrelated_ctx = ToolContext {
            task_id: "tsk_unrelated_chat".to_owned(),
            root_task_id: "tsk_unrelated_chat".to_owned(),
            thread_id: None,
            depth: 0,
            autonomy: AutonomyMode::Balanced,
            goal_id: None,
            notify_whatsapp: false,
        };
        let out_unrel = execute_tool(
            &env.state,
            &unrelated_ctx,
            "swarm.board_post",
            &json!({
                "swarm_id": swarm_id,
                "to_node": "doc-audit-1",
                "body": "@doc-audit-1 External note from another task"
            }),
            false,
        )
        .await;
        assert!(
            matches!(out_unrel, ToolExecOutcome::Completed { ref output, .. } if output.contains("Posted #")),
            "expected Completed for unrelated board_post, got {out_unrel:?}"
        );
        let msgs_after_unrel = env
            .state
            .ledger
            .list_swarm_messages(&swarm_id, 50)
            .await
            .unwrap();
        assert_eq!(
            msgs_after_unrel.last().unwrap().from_node,
            "user",
            "unrelated task must post as `user`, never escalate to `coordinator`"
        );

        // Worker node task posts as its own node_key
        let worker_node = env
            .state
            .ledger
            .get_swarm_node(&swarm_id, "doc-audit-1")
            .await
            .unwrap()
            .unwrap();
        let worker_ctx = ToolContext {
            task_id: worker_node.task_id.clone(),
            root_task_id: snap.swarm.root_task_id.clone(),
            thread_id: None,
            depth: 1,
            autonomy: AutonomyMode::Balanced,
            goal_id: None,
            notify_whatsapp: false,
        };
        let out_worker = execute_tool(
            &env.state,
            &worker_ctx,
            "swarm.board_post",
            &json!({
                "swarm_id": swarm_id,
                "to_node": "doc-audit-2",
                "body": "@doc-audit-2 Handoff from doc-audit-1"
            }),
            false,
        )
        .await;
        assert!(
            matches!(out_worker, ToolExecOutcome::Completed { ref output, .. } if output.contains("Posted #")),
            "expected Completed for worker board_post, got {out_worker:?}"
        );
        let msgs_after_worker = env
            .state
            .ledger
            .list_swarm_messages(&swarm_id, 50)
            .await
            .unwrap();
        assert_eq!(msgs_after_worker.last().unwrap().from_node, "doc-audit-1");

        // 4. swarm.switch_model updates worker provider & model_override (and notes worktree slot routing)
        let out_switch = execute_tool(
            &env.state,
            &balanced_ctx,
            "swarm.switch_model",
            &json!({
                "swarm_id": swarm_id,
                "node_key": "doc-audit-1",
                "preferred_source": "antigravity",
                "model_override": "gemini-3-pro",
                "wake": false
            }),
            false,
        )
        .await;
        match out_switch {
            ToolExecOutcome::Completed { output, .. } => {
                assert!(output.contains("antigravity"), "{output}");
                assert!(output.contains("gemini-3-pro"), "{output}");
            }
            other => panic!("expected Completed for switch_model, got {other:?}"),
        }

        let out_wt_switch = execute_tool(
            &env.state,
            &balanced_ctx,
            "swarm.switch_model",
            &json!({
                "swarm_id": swarm_id,
                "node_key": "code-fix",
                "preferred_source": "codex",
                "model_override": "arbitrary-model-id",
                "wake": false
            }),
            false,
        )
        .await;
        match out_wt_switch {
            ToolExecOutcome::Completed { output, .. } => {
                assert!(output.contains("accounts.slots"), "{output}");
            }
            other => panic!("expected Completed for worktree switch_model, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn kill_swarm_node_rejects_unconfined_project_path() {
        use nexus_ledger::{NewSwarm, NewSwarmNode, NewTask};
        use nexus_protocol::{Sensitivity, SwarmMemberKind, SwarmWorkspaceMode, TaskStatus};

        let mut env = build_test_env(false).await;
        env.state.projects.projects.insert(
            "escaped-proj".to_owned(),
            ProjectSpec {
                repo_path: std::env::temp_dir().to_string_lossy().into_owned(),
                test_cmd: None,
                lint_cmd: None,
                role_overrides: BTreeMap::new(),
            },
        );

        let swarm_id = "swm_unconfined_kill";
        let root_tid = "tsk_unconfined_root";
        let node_tid = "tsk_unconfined_node";
        env.state
            .ledger
            .insert_task(&NewTask {
                task_id: root_tid,
                root_task_id: root_tid,
                parent_task_id: None,
                role: "architect",
                objective: "Unconfined swarm test",
                status: TaskStatus::Running,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        env.state
            .ledger
            .insert_task(&NewTask {
                task_id: node_tid,
                root_task_id: root_tid,
                parent_task_id: Some(root_tid),
                role: "coder",
                objective: "Worker task",
                status: TaskStatus::Queued,
                sensitivity: Sensitivity::Standard,
            })
            .await
            .unwrap();
        env.state
            .ledger
            .create_swarm(&NewSwarm {
                swarm_id,
                project_id: "escaped-proj",
                root_task_id: root_tid,
                title: "Escaped Project Swarm",
                goal: "Verify confinement on kill",
                autonomy_mode: SwarmAutonomyMode::Assisted,
                status: SwarmStatus::Running,
                max_concurrency: 2,
                plan_json: None,
            })
            .await
            .unwrap();
        env.state
            .ledger
            .insert_swarm_node(&NewSwarmNode {
                swarm_id,
                task_id: node_tid,
                node_key: "w1",
                role: "coder",
                fellow: "sage",
                title: "Worker 1",
                objective: "Worker task",
                owned_paths: &[],
                depends_on: &[],
                preferred_source: "auto",
                stage: SwarmNodeStage::Queued,
                workspace_mode: SwarmWorkspaceMode::Inherit,
                member_kind: SwarmMemberKind::Worker,
                member_state: SwarmMemberState::Waiting,
                model_override: None,
                sort_order: 0,
            })
            .await
            .unwrap();

        let mut rx_shut = env.state.shutdown.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::http::build_http_router(env.state.clone());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx_shut.changed().await;
                })
                .await;
        });

        let client = reqwest::Client::new();
        let res = client
            .post(format!(
                "http://{addr}/api/v1/swarms/{swarm_id}/nodes/w1/kill"
            ))
            .header("Authorization", format!("Bearer {}", env.token))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), reqwest::StatusCode::FORBIDDEN);

        let node = env
            .state
            .ledger
            .get_swarm_node(swarm_id, "w1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            node.member_state,
            SwarmMemberState::Waiting,
            "unconfined kill request must not mutate worker state"
        );

        let _ = env.tx_shut.send(true);
        let _ = srv.await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn resolve_confined_project_rejects_worktree_symlink_outside_home() {
        let mut env = build_test_env(false).await;
        let repo = std::path::PathBuf::from(&env.state.projects.projects["demo-proj"].repo_path);
        let outside = tempfile::tempdir_in("/tmp").unwrap();
        let worktrees = repo.join(".worktrees");
        std::fs::create_dir_all(worktrees.join("inside")).unwrap();
        std::os::unix::fs::symlink(outside.path(), worktrees.join("outside")).unwrap();
        // Outside HOME without matching any excluded temp prefix.
        std::os::unix::fs::symlink("/usr", worktrees.join("system")).unwrap();
        std::os::unix::fs::symlink(repo.join("gone"), worktrees.join("dangling")).unwrap();
        std::os::unix::fs::symlink(worktrees.join("inside"), worktrees.join("alias")).unwrap();

        // Parent repository outside HOME whose worktree entry points back inside.
        std::fs::create_dir(outside.path().join(".worktrees")).unwrap();
        std::os::unix::fs::symlink(
            worktrees.join("inside"),
            outside.path().join(".worktrees/back"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), repo.join("foreign")).unwrap();
        let mut rejected = vec!["outside", "system", "dangling", "foreign"];

        // A non-UTF-8 target must not be swapped for its lossy look-alike.
        // Some filesystems (APFS) refuse such names, so there is nothing to test there.
        let raw_name = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"bad\xff");
        if std::fs::create_dir(worktrees.join(raw_name)).is_ok() {
            std::fs::create_dir(worktrees.join("bad\u{fffd}")).unwrap();
            std::os::unix::fs::symlink(worktrees.join(raw_name), worktrees.join("non-utf8"))
                .unwrap();
            rejected.push("non-utf8");
        }

        for name in rejected.iter().copied().chain(["inside", "alias"]) {
            let path = match name {
                "foreign" => repo.join("foreign/.worktrees/back"),
                _ => worktrees.join(name),
            };
            env.state.projects.projects.insert(
                name.to_owned(),
                ProjectSpec {
                    repo_path: path.to_string_lossy().into_owned(),
                    test_cmd: None,
                    lint_cmd: None,
                    role_overrides: BTreeMap::new(),
                },
            );
        }

        for name in rejected {
            let raw = &env.state.projects.projects[name].repo_path;
            assert!(
                crate::sessions::validate_project_dir(raw).is_none(),
                "{name}"
            );
            let err = resolve_confined_project(&env.state, name)
                .await
                .expect_err(name);
            assert_eq!(err.0, StatusCode::FORBIDDEN, "{name}");
        }

        let canon = |p: &std::path::Path| {
            nexus_protocol::os::canonicalize(p)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        let inside = canon(&worktrees.join("inside"));
        for (id, expected) in [
            ("demo-proj", canon(&repo)),
            ("inside", inside.clone()),
            ("alias", inside),
        ] {
            let spec = resolve_confined_project(&env.state, id).await.unwrap();
            assert_eq!(spec.repo_path, expected, "{id}");
        }
        // Worktree paths still fold back to the parent repository, even once removed.
        for name in ["inside", "removed"] {
            let raw = worktrees.join(name);
            assert_eq!(
                crate::sessions::validate_project_dir(&raw.to_string_lossy()),
                Some(std::path::PathBuf::from(canon(&repo)))
            );
        }
    }
}
