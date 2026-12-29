//! HTTP handlers for Swarm lifecycle, plan editing, live steering, Tier 2
//! branch merges, and worktree cleanup (`/api/v1/projects/{id}/swarms`, `/api/v1/swarms/*`).

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use nexus_harness::WorktreeError;
use nexus_orchestrator::{CreateSwarmRequest, OrchestratorError, PlannedNode, SwarmSnapshot};
use nexus_protocol::{ApprovalDecision, SwarmMessageKind, SwarmNodeStage, SwarmStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::DaemonState;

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
        other => (StatusCode::INTERNAL_SERVER_ERROR, other.to_string()),
    }
}

async fn resolve_confined_project(
    st: &DaemonState,
    project_id: &str,
) -> Result<nexus_protocol::ProjectSpec, (StatusCode, String)> {
    let Some(project) = st.resolve_project_spec(project_id).await else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("project `{project_id}` not found"),
        ));
    };
    if crate::sessions::validate_project_dir(&project.repo_path).is_none() {
        return Err((
            StatusCode::FORBIDDEN,
            format!("project directory for `{project_id}` is invalid or outside HOME"),
        ));
    }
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
            detail: format!("{} worker(s) planned", snap.nodes.len()),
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
                    detail: node
                        .summary_md
                        .clone()
                        .unwrap_or_else(|| "Ready for merge review".to_owned()),
                });
            }
            SwarmNodeStage::Blocked => {
                let detail = snap
                    .messages
                    .iter()
                    .rev()
                    .find(|m| {
                        (m.to_node == node.node_key || m.from_node == node.node_key)
                            && m.kind == SwarmMessageKind::Blocker
                    })
                    .map(|m| m.body.clone())
                    .unwrap_or_else(|| "Blocked worker requires attention".to_owned());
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
                    .unwrap_or_else(|| "Worker failed".to_owned());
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
    Json(body): Json<CreateSwarmRequest>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let project = resolve_confined_project(&st, &project_id).await?;
    let snap = st
        .swarm_runner
        .create_and_plan(&project_id, &project, body)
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
