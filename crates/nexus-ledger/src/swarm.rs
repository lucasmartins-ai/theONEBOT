//! Swarm ledger persistence (migration `0011_swarm.sql`):
//! typed CRUD for `swarms`, `swarm_nodes`, and `swarm_messages`, plus
//! daemon boot recovery transitioning active swarms to `PAUSED`.

use nexus_protocol::{SwarmAutonomyMode, SwarmMessageKind, SwarmNodeStage, SwarmStatus};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

use super::{Ledger, Result, decode, now};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmRecord {
    pub swarm_id: String,
    pub project_id: String,
    pub root_task_id: String,
    pub title: String,
    pub goal: String,
    pub autonomy_mode: SwarmAutonomyMode,
    pub status: SwarmStatus,
    pub max_concurrency: i64,
    pub plan_json: Option<String>,
    pub summary_md: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewSwarm<'a> {
    pub swarm_id: &'a str,
    pub project_id: &'a str,
    pub root_task_id: &'a str,
    pub title: &'a str,
    pub goal: &'a str,
    pub autonomy_mode: SwarmAutonomyMode,
    pub status: SwarmStatus,
    pub max_concurrency: i64,
    pub plan_json: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmNodeRecord {
    pub swarm_id: String,
    pub task_id: String,
    pub node_key: String,
    pub role: String,
    pub fellow: String,
    pub title: String,
    pub objective: String,
    pub owned_paths: Vec<String>,
    pub depends_on: Vec<String>,
    pub preferred_source: String,
    pub stage: SwarmNodeStage,
    pub summary_md: Option<String>,
    pub sort_order: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewSwarmNode<'a> {
    pub swarm_id: &'a str,
    pub task_id: &'a str,
    pub node_key: &'a str,
    pub role: &'a str,
    pub fellow: &'a str,
    pub title: &'a str,
    pub objective: &'a str,
    pub owned_paths: &'a [String],
    pub depends_on: &'a [String],
    pub preferred_source: &'a str,
    pub stage: SwarmNodeStage,
    pub sort_order: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmMessageRecord {
    pub msg_id: String,
    pub swarm_id: String,
    pub from_node: String,
    pub to_node: String,
    pub kind: SwarmMessageKind,
    pub body: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewSwarmMessage<'a> {
    pub msg_id: &'a str,
    pub swarm_id: &'a str,
    pub from_node: &'a str,
    pub to_node: &'a str,
    pub kind: SwarmMessageKind,
    pub body: &'a str,
}

macro_rules! swarm_cols {
    () => {
        "swarm_id, project_id, root_task_id, title, goal, autonomy_mode, status, \
         max_concurrency, plan_json, summary_md, created_at, updated_at"
    };
}

macro_rules! swarm_node_cols {
    () => {
        "swarm_id, task_id, node_key, role, fellow, title, objective, owned_paths_json, \
         depends_on_json, preferred_source, stage, summary_md, sort_order, created_at, updated_at"
    };
}

fn json_vec(row: &SqliteRow, col: &str) -> sqlx::Result<Vec<String>> {
    let raw: String = row.try_get(col)?;
    serde_json::from_str(&raw).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

fn swarm_from_row(r: &SqliteRow) -> sqlx::Result<SwarmRecord> {
    Ok(SwarmRecord {
        swarm_id: r.try_get("swarm_id")?,
        project_id: r.try_get("project_id")?,
        root_task_id: r.try_get("root_task_id")?,
        title: r.try_get("title")?,
        goal: r.try_get("goal")?,
        autonomy_mode: decode(r, "autonomy_mode")?,
        status: decode(r, "status")?,
        max_concurrency: r.try_get("max_concurrency")?,
        plan_json: r.try_get("plan_json")?,
        summary_md: r.try_get("summary_md")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn node_from_row(r: &SqliteRow) -> sqlx::Result<SwarmNodeRecord> {
    Ok(SwarmNodeRecord {
        swarm_id: r.try_get("swarm_id")?,
        task_id: r.try_get("task_id")?,
        node_key: r.try_get("node_key")?,
        role: r.try_get("role")?,
        fellow: r.try_get("fellow")?,
        title: r.try_get("title")?,
        objective: r.try_get("objective")?,
        owned_paths: json_vec(r, "owned_paths_json")?,
        depends_on: json_vec(r, "depends_on_json")?,
        preferred_source: r.try_get("preferred_source")?,
        stage: decode(r, "stage")?,
        summary_md: r.try_get("summary_md")?,
        sort_order: r.try_get("sort_order")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn message_from_row(r: &SqliteRow) -> sqlx::Result<SwarmMessageRecord> {
    Ok(SwarmMessageRecord {
        msg_id: r.try_get("msg_id")?,
        swarm_id: r.try_get("swarm_id")?,
        from_node: r.try_get("from_node")?,
        to_node: r.try_get("to_node")?,
        kind: decode(r, "kind")?,
        body: r.try_get("body")?,
        created_at: r.try_get("created_at")?,
    })
}

impl Ledger {
    pub async fn create_swarm(&self, s: &NewSwarm<'_>) -> Result<SwarmRecord> {
        let ts = now();
        let max_c = s.max_concurrency.clamp(1, 4);
        sqlx::query(
            "INSERT INTO swarms (
               swarm_id, project_id, root_task_id, title, goal, autonomy_mode, status,
               max_concurrency, plan_json, summary_md, created_at, updated_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?)",
        )
        .bind(s.swarm_id)
        .bind(s.project_id)
        .bind(s.root_task_id)
        .bind(s.title)
        .bind(s.goal)
        .bind(s.autonomy_mode.as_str())
        .bind(s.status.as_str())
        .bind(max_c)
        .bind(s.plan_json)
        .bind(ts)
        .bind(ts)
        .execute(&self.pool)
        .await?;

        self.get_swarm(s.swarm_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    pub async fn get_swarm(&self, swarm_id: &str) -> Result<Option<SwarmRecord>> {
        sqlx::query(concat!(
            "SELECT ",
            swarm_cols!(),
            " FROM swarms WHERE swarm_id = ?"
        ))
        .bind(swarm_id)
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(swarm_from_row)
        .transpose()
    }

    pub async fn list_swarms_for_project(
        &self,
        project_id: &str,
        limit: i64,
    ) -> Result<Vec<SwarmRecord>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            swarm_cols!(),
            " FROM swarms WHERE project_id = ? ORDER BY updated_at DESC LIMIT ?"
        ))
        .bind(project_id)
        .bind(limit.clamp(1, 100))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(swarm_from_row).collect()
    }

    pub async fn list_recent_swarms(&self, limit: i64) -> Result<Vec<SwarmRecord>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            swarm_cols!(),
            " FROM swarms ORDER BY CASE WHEN status IN ('PLANNING', 'AWAITING_PLAN', 'RUNNING', 'PAUSED') OR EXISTS (SELECT 1 FROM swarm_nodes n WHERE n.swarm_id = swarms.swarm_id AND n.stage IN ('awaiting_merge', 'blocked', 'failed')) THEN 0 ELSE 1 END ASC, updated_at DESC LIMIT ?"
        ))
        .bind(limit.clamp(1, 100))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(swarm_from_row).collect()
    }

    pub async fn update_swarm_status(&self, swarm_id: &str, status: SwarmStatus) -> Result<bool> {
        let res = sqlx::query("UPDATE swarms SET status = ?, updated_at = ? WHERE swarm_id = ?")
            .bind(status.as_str())
            .bind(now())
            .bind(swarm_id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() == 1)
    }

    pub async fn update_swarm_plan(
        &self,
        swarm_id: &str,
        plan_json: &str,
        status: SwarmStatus,
    ) -> Result<bool> {
        let res = sqlx::query(
            "UPDATE swarms SET plan_json = ?, status = ?, updated_at = ? WHERE swarm_id = ?",
        )
        .bind(plan_json)
        .bind(status.as_str())
        .bind(now())
        .bind(swarm_id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    pub async fn update_swarm_summary(&self, swarm_id: &str, summary_md: &str) -> Result<bool> {
        let res =
            sqlx::query("UPDATE swarms SET summary_md = ?, updated_at = ? WHERE swarm_id = ?")
                .bind(summary_md)
                .bind(now())
                .bind(swarm_id)
                .execute(&self.pool)
                .await?;
        Ok(res.rows_affected() == 1)
    }

    pub async fn update_task_plan_fields(
        &self,
        task_id: &str,
        role: &str,
        objective: &str,
    ) -> Result<bool> {
        let res = sqlx::query(
            "UPDATE tasks SET role = ?, objective = ?, updated_at = ? WHERE task_id = ?",
        )
        .bind(role)
        .bind(objective)
        .bind(now())
        .bind(task_id)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    pub async fn replace_swarm_nodes(
        &self,
        swarm_id: &str,
        nodes: &[NewSwarmNode<'_>],
    ) -> Result<Vec<SwarmNodeRecord>> {
        let ts = now();
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM swarm_nodes WHERE swarm_id = ?")
            .bind(swarm_id)
            .execute(&mut *tx)
            .await?;

        for n in nodes {
            let owned_json =
                serde_json::to_string(n.owned_paths).unwrap_or_else(|_| "[]".to_owned());
            let deps_json = serde_json::to_string(n.depends_on).unwrap_or_else(|_| "[]".to_owned());
            sqlx::query(
                "INSERT INTO swarm_nodes (
                   swarm_id, task_id, node_key, role, fellow, title, objective,
                   owned_paths_json, depends_on_json, preferred_source, stage,
                   summary_md, sort_order, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?, ?)",
            )
            .bind(n.swarm_id)
            .bind(n.task_id)
            .bind(n.node_key)
            .bind(n.role)
            .bind(n.fellow)
            .bind(n.title)
            .bind(n.objective)
            .bind(owned_json)
            .bind(deps_json)
            .bind(n.preferred_source)
            .bind(n.stage.as_str())
            .bind(n.sort_order)
            .bind(ts)
            .bind(ts)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query("UPDATE swarms SET updated_at = ? WHERE swarm_id = ?")
            .bind(ts)
            .bind(swarm_id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;
        self.list_swarm_nodes(swarm_id).await
    }

    pub async fn list_swarm_nodes(&self, swarm_id: &str) -> Result<Vec<SwarmNodeRecord>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            swarm_node_cols!(),
            " FROM swarm_nodes WHERE swarm_id = ? ORDER BY sort_order ASC, created_at ASC"
        ))
        .bind(swarm_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(node_from_row).collect()
    }

    pub async fn get_swarm_node(
        &self,
        swarm_id: &str,
        node_key: &str,
    ) -> Result<Option<SwarmNodeRecord>> {
        sqlx::query(concat!(
            "SELECT ",
            swarm_node_cols!(),
            " FROM swarm_nodes WHERE swarm_id = ? AND node_key = ?"
        ))
        .bind(swarm_id)
        .bind(node_key)
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(node_from_row)
        .transpose()
    }

    pub async fn get_swarm_node_by_task_id(
        &self,
        task_id: &str,
    ) -> Result<Option<SwarmNodeRecord>> {
        sqlx::query(concat!(
            "SELECT ",
            swarm_node_cols!(),
            " FROM swarm_nodes WHERE task_id = ?"
        ))
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(node_from_row)
        .transpose()
    }

    pub async fn update_swarm_node_stage(
        &self,
        swarm_id: &str,
        node_key: &str,
        stage: SwarmNodeStage,
    ) -> Result<bool> {
        let ts = now();
        let res = sqlx::query(
            "UPDATE swarm_nodes SET stage = ?, updated_at = ? WHERE swarm_id = ? AND node_key = ?",
        )
        .bind(stage.as_str())
        .bind(ts)
        .bind(swarm_id)
        .bind(node_key)
        .execute(&self.pool)
        .await?;
        if res.rows_affected() == 1 {
            let _ = sqlx::query("UPDATE swarms SET updated_at = ? WHERE swarm_id = ?")
                .bind(ts)
                .bind(swarm_id)
                .execute(&self.pool)
                .await;
            return Ok(true);
        }
        Ok(false)
    }

    pub async fn update_swarm_node_summary(
        &self,
        swarm_id: &str,
        node_key: &str,
        summary_md: &str,
    ) -> Result<bool> {
        let res = sqlx::query(
            "UPDATE swarm_nodes SET summary_md = ?, updated_at = ? WHERE swarm_id = ? AND node_key = ?",
        )
        .bind(summary_md)
        .bind(now())
        .bind(swarm_id)
        .bind(node_key)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
    }

    pub async fn append_swarm_message(
        &self,
        m: &NewSwarmMessage<'_>,
    ) -> Result<SwarmMessageRecord> {
        let ts = now();
        sqlx::query(
            "INSERT INTO swarm_messages (
               msg_id, swarm_id, from_node, to_node, kind, body, created_at
             ) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(m.msg_id)
        .bind(m.swarm_id)
        .bind(m.from_node)
        .bind(m.to_node)
        .bind(m.kind.as_str())
        .bind(m.body)
        .bind(ts)
        .execute(&self.pool)
        .await?;

        Ok(SwarmMessageRecord {
            msg_id: m.msg_id.to_owned(),
            swarm_id: m.swarm_id.to_owned(),
            from_node: m.from_node.to_owned(),
            to_node: m.to_node.to_owned(),
            kind: m.kind,
            body: m.body.to_owned(),
            created_at: ts,
        })
    }

    pub async fn list_swarm_messages(
        &self,
        swarm_id: &str,
        limit: i64,
    ) -> Result<Vec<SwarmMessageRecord>> {
        let rows = sqlx::query(
            "SELECT msg_id, swarm_id, from_node, to_node, kind, body, created_at
             FROM swarm_messages WHERE swarm_id = ? ORDER BY created_at ASC LIMIT ?",
        )
        .bind(swarm_id)
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(message_from_row).collect()
    }

    /// Transitions swarms left `RUNNING` before a daemon restart to `PAUSED`,
    /// preserving completed nodes and on-disk worktrees, and marks interrupted
    /// `PLANNING` swarms `FAILED` so unapproved nodes never execute on resume.
    pub async fn pause_active_swarms_at_boot(&self, now_ts: i64) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query("SELECT swarm_id FROM swarms WHERE status = 'RUNNING'")
            .fetch_all(&mut *tx)
            .await?;
        let ids: Vec<String> = rows
            .iter()
            .filter_map(|r| r.try_get::<String, _>("swarm_id").ok())
            .collect();
        if !ids.is_empty() {
            sqlx::query(
                "UPDATE swarms SET status = 'PAUSED', updated_at = ? WHERE status = 'RUNNING'",
            )
            .bind(now_ts)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE swarms SET status = 'FAILED', updated_at = ? WHERE status = 'PLANNING'",
        )
        .bind(now_ts)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewTask;
    use nexus_protocol::{Sensitivity, TaskStatus};

    async fn setup_ledger() -> (tempfile::TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().join("ledger.db")).await.unwrap();
        for (tid, role) in [
            ("tsk_root", "architect"),
            ("tsk_w1", "coder"),
            ("tsk_w2", "coder"),
        ] {
            ledger
                .insert_task(&NewTask {
                    task_id: tid,
                    root_task_id: "tsk_root",
                    parent_task_id: (tid != "tsk_root").then_some("tsk_root"),
                    role,
                    objective: "test swarm",
                    status: TaskStatus::Queued,
                    sensitivity: Sensitivity::Standard,
                })
                .await
                .unwrap();
        }
        (dir, ledger)
    }

    #[tokio::test]
    async fn swarm_crud_boot_recovery_and_cascade_work() {
        let (_dir, ledger) = setup_ledger().await;
        let created = ledger
            .create_swarm(&NewSwarm {
                swarm_id: "swm_1",
                project_id: "proj_a",
                root_task_id: "tsk_root",
                title: "Build cockpit",
                goal: "Implement modular cockpit and swarm graph",
                autonomy_mode: SwarmAutonomyMode::Assisted,
                status: SwarmStatus::Planning,
                max_concurrency: 3,
                plan_json: Some("{\"nodes\":[]}"),
            })
            .await
            .unwrap();
        assert_eq!(created.status, SwarmStatus::Planning);

        let nodes = ledger
            .replace_swarm_nodes(
                "swm_1",
                &[
                    NewSwarmNode {
                        swarm_id: "swm_1",
                        task_id: "tsk_w1",
                        node_key: "api",
                        role: "coder",
                        fellow: "sage",
                        title: "API",
                        objective: "Add routes",
                        owned_paths: &["src/api".into()],
                        depends_on: &[],
                        preferred_source: "claude",
                        stage: SwarmNodeStage::Queued,
                        sort_order: 0,
                    },
                    NewSwarmNode {
                        swarm_id: "swm_1",
                        task_id: "tsk_w2",
                        node_key: "ui",
                        role: "coder",
                        fellow: "wren",
                        title: "UI",
                        objective: "Add view",
                        owned_paths: &["dashboard/src".into()],
                        depends_on: &["api".into()],
                        preferred_source: "codex",
                        stage: SwarmNodeStage::Queued,
                        sort_order: 1,
                    },
                ],
            )
            .await
            .unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[1].depends_on, vec!["api"]);

        ledger
            .update_swarm_node_stage("swm_1", "api", SwarmNodeStage::Done)
            .await
            .unwrap();
        ledger
            .update_swarm_node_summary("swm_1", "api", "API done and verified.")
            .await
            .unwrap();

        let msg = ledger
            .append_swarm_message(&NewSwarmMessage {
                msg_id: "msg_1",
                swarm_id: "swm_1",
                from_node: "user",
                to_node: "ui",
                kind: SwarmMessageKind::Steer,
                body: "Keep tabs compact",
            })
            .await
            .unwrap();
        assert_eq!(msg.kind, SwarmMessageKind::Steer);
        assert_eq!(
            ledger.list_swarm_messages("swm_1", 50).await.unwrap().len(),
            1
        );

        ledger
            .update_swarm_status("swm_1", SwarmStatus::Running)
            .await
            .unwrap();
        // Interrupted PLANNING swarm fails at boot instead of skipping plan approval via PAUSED.
        ledger
            .create_swarm(&NewSwarm {
                swarm_id: "swm_planning",
                project_id: "proj_a",
                root_task_id: "tsk_root",
                title: "Planning",
                goal: "Unapproved plan",
                autonomy_mode: SwarmAutonomyMode::Assisted,
                status: SwarmStatus::Planning,
                max_concurrency: 2,
                plan_json: None,
            })
            .await
            .unwrap();
        let paused = ledger.pause_active_swarms_at_boot(2_000_000).await.unwrap();
        assert_eq!(paused, vec!["swm_1"]);
        assert_eq!(
            ledger.get_swarm("swm_1").await.unwrap().unwrap().status,
            SwarmStatus::Paused
        );
        assert_eq!(
            ledger
                .get_swarm("swm_planning")
                .await
                .unwrap()
                .unwrap()
                .status,
            SwarmStatus::Failed
        );

        // NOT NULL primary keys reject NULL swarm_id/msg_id in SQLite.
        let null_pk = sqlx::query(
            "INSERT INTO swarms (swarm_id, project_id, root_task_id, title, goal, autonomy_mode, status, max_concurrency, created_at, updated_at)
             VALUES (NULL, 'proj_a', 'tsk_root', 't', 'g', 'assisted', 'PLANNING', 2, 1, 1)",
        )
        .execute(ledger.pool())
        .await;
        assert!(null_pk.is_err());
        // Done worker stays Done across boot recovery.
        assert_eq!(
            ledger
                .get_swarm_node("swm_1", "api")
                .await
                .unwrap()
                .unwrap()
                .stage,
            SwarmNodeStage::Done
        );

        // CHECK constraint rejects invalid max_concurrency when bypassed directly via SQL.
        let bad_sql = sqlx::query(
            "INSERT INTO swarms (swarm_id, project_id, root_task_id, title, goal, autonomy_mode, status, max_concurrency, created_at, updated_at)
             VALUES ('swm_bad', 'proj_a', 'tsk_root', 't', 'g', 'assisted', 'PLANNING', 9, 1, 1)",
        )
        .execute(ledger.pool())
        .await;
        assert!(bad_sql.is_err());

        // Cascade delete when root task is removed cleans swarms, nodes, and messages.
        sqlx::query("DELETE FROM tasks WHERE task_id = 'tsk_root'")
            .execute(ledger.pool())
            .await
            .unwrap();
        assert!(ledger.get_swarm("swm_1").await.unwrap().is_none());
        assert!(ledger.list_swarm_nodes("swm_1").await.unwrap().is_empty());
        assert!(
            ledger
                .list_swarm_messages("swm_1", 10)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
