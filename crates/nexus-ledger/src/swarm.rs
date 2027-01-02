//! Swarm ledger persistence (migrations `0011_swarm.sql`, `0012_swarm_v2.sql`):
//! typed CRUD for `swarms`, `swarm_nodes`, and `swarm_messages`, plus
//! live dynamic member recruitment, numbered board posts with `@mentions`,
//! and daemon boot recovery transitioning active swarms to `PAUSED`.

use nexus_protocol::{
    SwarmAutonomyMode, SwarmMemberKind, SwarmMemberState, SwarmMessageKind, SwarmNodeStage,
    SwarmStatus, SwarmWorkspaceMode,
};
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
    pub workspace_mode: SwarmWorkspaceMode,
    pub member_kind: SwarmMemberKind,
    pub member_state: SwarmMemberState,
    pub model_override: Option<String>,
    pub last_read_seq: i64,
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
    pub workspace_mode: SwarmWorkspaceMode,
    pub member_kind: SwarmMemberKind,
    pub member_state: SwarmMemberState,
    pub model_override: Option<&'a str>,
    pub sort_order: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmMessageRecord {
    pub msg_id: String,
    pub swarm_id: String,
    pub seq: i64,
    pub from_node: String,
    pub to_node: String,
    pub kind: SwarmMessageKind,
    pub body: String,
    pub mentions: Vec<String>,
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
    pub mentions: &'a [String],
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
         depends_on_json, preferred_source, stage, workspace_mode, member_kind, member_state, \
         model_override, last_read_seq, summary_md, sort_order, created_at, updated_at"
    };
}

macro_rules! swarm_message_cols {
    () => {
        "msg_id, swarm_id, seq, from_node, to_node, kind, body, mentions_json, created_at"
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
        workspace_mode: decode(r, "workspace_mode")?,
        member_kind: decode(r, "member_kind")?,
        member_state: decode(r, "member_state")?,
        model_override: r.try_get("model_override")?,
        last_read_seq: r.try_get("last_read_seq")?,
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
        seq: r.try_get("seq")?,
        from_node: r.try_get("from_node")?,
        to_node: r.try_get("to_node")?,
        kind: decode(r, "kind")?,
        body: r.try_get("body")?,
        mentions: json_vec(r, "mentions_json")?,
        created_at: r.try_get("created_at")?,
    })
}

async fn insert_swarm_node_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    n: &NewSwarmNode<'_>,
    ts: i64,
) -> Result<()> {
    let owned_json = serde_json::to_string(n.owned_paths).unwrap_or_else(|_| "[]".to_owned());
    let deps_json = serde_json::to_string(n.depends_on).unwrap_or_else(|_| "[]".to_owned());
    sqlx::query(
        "INSERT INTO swarm_nodes (
           swarm_id, task_id, node_key, role, fellow, title, objective,
           owned_paths_json, depends_on_json, preferred_source, stage,
           workspace_mode, member_kind, member_state, model_override, last_read_seq,
           summary_md, sort_order, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, NULL, ?, ?, ?)",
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
    .bind(n.workspace_mode.as_str())
    .bind(n.member_kind.as_str())
    .bind(n.member_state.as_str())
    .bind(n.model_override)
    .bind(n.sort_order)
    .bind(ts)
    .bind(ts)
    .execute(&mut **tx)
    .await?;
    Ok(())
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
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM swarm_nodes WHERE swarm_id = ?")
            .bind(swarm_id)
            .execute(&mut *tx)
            .await?;

        for n in nodes {
            insert_swarm_node_in_tx(&mut tx, n, ts).await?;
        }

        sqlx::query("UPDATE swarms SET updated_at = ? WHERE swarm_id = ?")
            .bind(ts)
            .bind(swarm_id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;
        self.list_swarm_nodes(swarm_id).await
    }

    /// Inserts a single member into a running or planned swarm without
    /// replacing existing nodes (live dynamic recruitment).
    pub async fn insert_swarm_node(&self, n: &NewSwarmNode<'_>) -> Result<SwarmNodeRecord> {
        let ts = now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        insert_swarm_node_in_tx(&mut tx, n, ts).await?;

        sqlx::query("UPDATE swarms SET updated_at = ? WHERE swarm_id = ?")
            .bind(ts)
            .bind(n.swarm_id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;
        self.get_swarm_node(n.swarm_id, n.node_key)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    pub async fn next_swarm_node_sort_order(&self, swarm_id: &str) -> Result<i64> {
        sqlx::query_scalar(
            "SELECT COALESCE(MAX(sort_order) + 1, 0) FROM swarm_nodes WHERE swarm_id = ?",
        )
        .bind(swarm_id)
        .fetch_one(&self.pool)
        .await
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

    pub async fn update_swarm_node_state(
        &self,
        swarm_id: &str,
        node_key: &str,
        state: SwarmMemberState,
    ) -> Result<bool> {
        let ts = now();
        let res = sqlx::query(
            "UPDATE swarm_nodes
             SET member_state = ?, updated_at = ?
             WHERE swarm_id = ? AND node_key = ? AND member_state <> 'killed'",
        )
        .bind(state.as_str())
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

    pub async fn update_swarm_node_model(
        &self,
        swarm_id: &str,
        node_key: &str,
        preferred_source: &str,
        model_override: Option<&str>,
    ) -> Result<bool> {
        let ts = now();
        let res = sqlx::query(
            "UPDATE swarm_nodes
             SET preferred_source = ?, model_override = ?, updated_at = ?
             WHERE swarm_id = ? AND node_key = ?",
        )
        .bind(preferred_source)
        .bind(model_override)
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

    pub async fn update_swarm_node_last_read_seq(
        &self,
        swarm_id: &str,
        node_key: &str,
        seq: i64,
    ) -> Result<bool> {
        let res = sqlx::query(
            "UPDATE swarm_nodes
             SET last_read_seq = ?, updated_at = ?
             WHERE swarm_id = ? AND node_key = ?",
        )
        .bind(seq.max(0))
        .bind(now())
        .bind(swarm_id)
        .bind(node_key)
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() == 1)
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
        let mentions_json = serde_json::to_string(m.mentions).unwrap_or_else(|_| "[]".to_owned());
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let seq: i64 = sqlx::query_scalar(
            "INSERT INTO swarm_messages (
               msg_id, swarm_id, seq, from_node, to_node, kind, body, mentions_json, created_at
             ) VALUES (
               ?, ?,
               (SELECT COALESCE(MAX(seq), 0) + 1 FROM swarm_messages WHERE swarm_id = ?),
               ?, ?, ?, ?, ?, ?
             ) RETURNING seq",
        )
        .bind(m.msg_id)
        .bind(m.swarm_id)
        .bind(m.swarm_id)
        .bind(m.from_node)
        .bind(m.to_node)
        .bind(m.kind.as_str())
        .bind(m.body)
        .bind(mentions_json)
        .bind(ts)
        .fetch_one(&mut *tx)
        .await?;

        sqlx::query("UPDATE swarms SET updated_at = ? WHERE swarm_id = ?")
            .bind(ts)
            .bind(m.swarm_id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;

        Ok(SwarmMessageRecord {
            msg_id: m.msg_id.to_owned(),
            swarm_id: m.swarm_id.to_owned(),
            seq,
            from_node: m.from_node.to_owned(),
            to_node: m.to_node.to_owned(),
            kind: m.kind,
            body: m.body.to_owned(),
            mentions: m.mentions.to_vec(),
            created_at: ts,
        })
    }

    pub async fn list_swarm_messages(
        &self,
        swarm_id: &str,
        limit: i64,
    ) -> Result<Vec<SwarmMessageRecord>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            swarm_message_cols!(),
            " FROM (SELECT ",
            swarm_message_cols!(),
            " FROM swarm_messages WHERE swarm_id = ? ORDER BY seq DESC, created_at DESC LIMIT ?) ",
            "ORDER BY seq ASC, created_at ASC"
        ))
        .bind(swarm_id)
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(message_from_row).collect()
    }

    pub async fn list_swarm_messages_since(
        &self,
        swarm_id: &str,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<SwarmMessageRecord>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            swarm_message_cols!(),
            " FROM swarm_messages WHERE swarm_id = ? AND seq > ? ORDER BY seq ASC, created_at ASC LIMIT ?"
        ))
        .bind(swarm_id)
        .bind(after_seq)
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
        // Take the write lock first. Upgrading a stale WAL snapshot can fail
        // immediately with SQLITE_BUSY even with a configured busy timeout.
        let ids = sqlx::query_scalar::<_, String>(
            "UPDATE swarms SET status = 'PAUSED', updated_at = ? WHERE status = 'RUNNING' RETURNING swarm_id",
        )
        .bind(now_ts)
        .fetch_all(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE swarms SET status = 'FAILED', updated_at = ? WHERE status = 'PLANNING'",
        )
        .bind(now_ts)
        .execute(&mut *tx)
        .await?;
        // Restore the presentation of durable gates, never the decision itself.
        sqlx::query(
            "UPDATE swarm_nodes SET stage='awaiting_merge', member_state='waiting', updated_at=?
             WHERE stage IN ('coding','verifying','reviewing','queued')
               AND member_state!='killed' AND workspace_mode='worktree'
               AND swarm_id IN (SELECT swarm_id FROM swarms WHERE status='PAUSED')
               AND task_id IN (SELECT task_id FROM tasks WHERE status='WAITING_APPROVAL'
                   AND json_extract(CASE WHEN json_valid(checkpoint_json) THEN checkpoint_json END, '$.stage')='awaiting_merge_approval')",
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
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    async fn setup_ledger() -> (tempfile::TempDir, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path().join("ledger.db")).await.unwrap();
        for (tid, role) in [
            ("tsk_root", "architect"),
            ("tsk_w1", "coder"),
            ("tsk_w2", "coder"),
            ("tsk_w3", "verifier"),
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
    async fn quota_paused_swarm_worker_is_not_swept_as_recoverable() {
        let (_dir, ledger) = setup_ledger().await;
        ledger
            .create_swarm(&NewSwarm {
                swarm_id: "swm_q",
                project_id: "proj_a",
                root_task_id: "tsk_root",
                title: "Quota",
                goal: "Quota pause",
                autonomy_mode: SwarmAutonomyMode::Assisted,
                status: SwarmStatus::Running,
                max_concurrency: 2,
                plan_json: None,
            })
            .await
            .unwrap();
        ledger
            .insert_swarm_node(&NewSwarmNode {
                swarm_id: "swm_q",
                task_id: "tsk_w1",
                node_key: "audit",
                role: "auditor",
                fellow: "sage",
                title: "Audit",
                objective: "Read-only audit",
                owned_paths: &[],
                depends_on: &[],
                preferred_source: "auto",
                stage: SwarmNodeStage::Blocked,
                workspace_mode: SwarmWorkspaceMode::Inherit,
                member_kind: SwarmMemberKind::Worker,
                member_state: SwarmMemberState::PausedQuota,
                model_override: None,
                sort_order: 0,
            })
            .await
            .unwrap();
        for tid in ["tsk_w1", "tsk_w3"] {
            ledger
                .update_task_status_unless_cancelled(tid, TaskStatus::SuspendedQuota)
                .await
                .unwrap();
        }
        let ids: Vec<String> = ledger
            .list_recoverable_tasks(i64::MAX)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.task_id)
            .collect();
        assert!(!ids.contains(&"tsk_w1".to_owned()), "{ids:?}");
        assert!(ids.contains(&"tsk_w3".to_owned()), "{ids:?}");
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
        assert_eq!(ledger.next_swarm_node_sort_order("swm_1").await.unwrap(), 0);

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
                        workspace_mode: SwarmWorkspaceMode::Worktree,
                        member_kind: SwarmMemberKind::Worker,
                        member_state: SwarmMemberState::Waiting,
                        model_override: None,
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
                        workspace_mode: SwarmWorkspaceMode::Worktree,
                        member_kind: SwarmMemberKind::Worker,
                        member_state: SwarmMemberState::Working,
                        model_override: Some("gpt-5.3-codex"),
                        sort_order: 1,
                    },
                ],
            )
            .await
            .unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].workspace_mode, SwarmWorkspaceMode::Worktree);
        assert_eq!(nodes[0].member_kind, SwarmMemberKind::Worker);
        assert_eq!(nodes[0].member_state, SwarmMemberState::Waiting);
        assert_eq!(nodes[0].model_override, None);
        assert_eq!(nodes[0].last_read_seq, 0);
        assert_eq!(nodes[1].depends_on, vec!["api"]);
        assert_eq!(nodes[1].member_state, SwarmMemberState::Working);
        assert_eq!(nodes[1].model_override.as_deref(), Some("gpt-5.3-codex"));
        assert_eq!(ledger.next_swarm_node_sort_order("swm_1").await.unwrap(), 2);

        // Live dynamic recruitment preserves existing nodes.
        let verifier = ledger
            .insert_swarm_node(&NewSwarmNode {
                swarm_id: "swm_1",
                task_id: "tsk_w3",
                node_key: "verifier",
                role: "verifier",
                fellow: "owl",
                title: "Verifier",
                objective: "Audit changes read-only",
                owned_paths: &[],
                depends_on: &["ui".into()],
                preferred_source: "gemini",
                stage: SwarmNodeStage::Queued,
                workspace_mode: SwarmWorkspaceMode::Inherit,
                member_kind: SwarmMemberKind::Verifier,
                member_state: SwarmMemberState::Waiting,
                model_override: None,
                sort_order: 2,
            })
            .await
            .unwrap();
        assert_eq!(verifier.workspace_mode, SwarmWorkspaceMode::Inherit);
        assert_eq!(verifier.member_kind, SwarmMemberKind::Verifier);
        assert_eq!(verifier.member_state, SwarmMemberState::Waiting);
        assert_eq!(ledger.list_swarm_nodes("swm_1").await.unwrap().len(), 3);
        assert_eq!(ledger.next_swarm_node_sort_order("swm_1").await.unwrap(), 3);

        // State, model, and read-cursor updates.
        assert!(
            ledger
                .update_swarm_node_state("swm_1", "verifier", SwarmMemberState::PausedQuota)
                .await
                .unwrap()
        );
        assert!(
            ledger
                .update_swarm_node_model("swm_1", "verifier", "claude", Some("claude-sonnet-4-6"))
                .await
                .unwrap()
        );
        assert!(
            ledger
                .update_swarm_node_last_read_seq("swm_1", "verifier", 2)
                .await
                .unwrap()
        );
        assert!(
            !ledger
                .update_swarm_node_state("swm_1", "missing", SwarmMemberState::Killed)
                .await
                .unwrap()
        );
        let refreshed = ledger
            .get_swarm_node("swm_1", "verifier")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(refreshed.member_state, SwarmMemberState::PausedQuota);
        assert_eq!(refreshed.preferred_source, "claude");
        assert_eq!(
            refreshed.model_override.as_deref(),
            Some("claude-sonnet-4-6")
        );
        assert_eq!(refreshed.last_read_seq, 2);

        // A delayed worker startup must not overwrite a terminal kill.
        assert!(
            ledger
                .update_swarm_node_state("swm_1", "verifier", SwarmMemberState::Killed)
                .await
                .unwrap()
        );
        for stale in [SwarmMemberState::Working, SwarmMemberState::Waiting] {
            assert!(
                !ledger
                    .update_swarm_node_state("swm_1", "verifier", stale)
                    .await
                    .unwrap()
            );
        }
        assert_eq!(
            ledger
                .get_swarm_node("swm_1", "verifier")
                .await
                .unwrap()
                .unwrap()
                .member_state,
            SwarmMemberState::Killed
        );

        ledger
            .update_swarm_node_stage("swm_1", "api", SwarmNodeStage::Done)
            .await
            .unwrap();
        ledger
            .update_swarm_node_summary("swm_1", "api", "API done and verified.")
            .await
            .unwrap();

        // Monotonic seq, mentions round-trip, and cursor-based slicing.
        let mentions1 = vec!["ui".to_owned(), "verifier".to_owned()];
        let msg1 = ledger
            .append_swarm_message(&NewSwarmMessage {
                msg_id: "msg_1",
                swarm_id: "swm_1",
                from_node: "user",
                to_node: "ui",
                kind: SwarmMessageKind::Steer,
                body: "@ui @verifier Keep tabs compact",
                mentions: &mentions1,
            })
            .await
            .unwrap();
        assert_eq!(msg1.seq, 1);
        assert_eq!(msg1.kind, SwarmMessageKind::Steer);
        assert_eq!(msg1.mentions, mentions1);

        let mentions2 = vec!["all".to_owned()];
        let msg2 = ledger
            .append_swarm_message(&NewSwarmMessage {
                msg_id: "msg_2",
                swarm_id: "swm_1",
                from_node: "api",
                to_node: "all",
                kind: SwarmMessageKind::Handoff,
                body: "@all API routes landed",
                mentions: &mentions2,
            })
            .await
            .unwrap();
        assert_eq!(msg2.seq, 2);
        assert_eq!(msg2.mentions, mentions2);

        let msg3 = ledger
            .append_swarm_message(&NewSwarmMessage {
                msg_id: "msg_3",
                swarm_id: "swm_1",
                from_node: "verifier",
                to_node: "coordinator",
                kind: SwarmMessageKind::Review,
                body: "@coordinator looks clean",
                mentions: &["coordinator".to_owned()],
            })
            .await
            .unwrap();
        assert_eq!(msg3.seq, 3);

        let all_msgs = ledger.list_swarm_messages("swm_1", 50).await.unwrap();
        assert_eq!(
            all_msgs.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        let latest_two = ledger.list_swarm_messages("swm_1", 2).await.unwrap();
        assert_eq!(
            latest_two.iter().map(|m| m.seq).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(all_msgs[0].mentions, mentions1);
        assert_eq!(all_msgs[1].mentions, mentions2);

        let since_1 = ledger
            .list_swarm_messages_since("swm_1", 1, 50)
            .await
            .unwrap();
        assert_eq!(
            since_1
                .iter()
                .map(|m| m.msg_id.as_str())
                .collect::<Vec<_>>(),
            vec!["msg_2", "msg_3"]
        );
        let since_1_limited = ledger
            .list_swarm_messages_since("swm_1", 1, 1)
            .await
            .unwrap();
        assert_eq!(since_1_limited.len(), 1);
        assert_eq!(since_1_limited[0].seq, 2);
        assert!(
            ledger
                .list_swarm_messages_since("swm_1", 3, 50)
                .await
                .unwrap()
                .is_empty()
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
        sqlx::query(r#"UPDATE tasks SET status='WAITING_APPROVAL',checkpoint_json='{"stage":"awaiting_merge_approval"}' WHERE task_id='tsk_w2'"#).execute(ledger.pool()).await.unwrap();
        ledger
            .update_swarm_node_stage("swm_1", "ui", SwarmNodeStage::Coding)
            .await
            .unwrap();
        let paused = ledger.pause_active_swarms_at_boot(2_000_000).await.unwrap();
        let restored = ledger.get_swarm_node("swm_1", "ui").await.unwrap().unwrap();
        assert_eq!(restored.stage, SwarmNodeStage::AwaitingMerge);
        assert_eq!(restored.member_state, SwarmMemberState::Waiting);
        assert!(
            ledger
                .pause_active_swarms_at_boot(2_000_001)
                .await
                .unwrap()
                .is_empty()
        );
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

    #[tokio::test]
    async fn migration_0012_applies_cleanly_over_pre_v2_database() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("legacy_v1.db");

        // Build a DB with only migrations 0001..=0011 applied and seed legacy rows.
        {
            let opts = SqliteConnectOptions::new()
                .filename(&db_path)
                .create_if_missing(true)
                .foreign_keys(true);
            let pool = SqlitePoolOptions::new().connect_with(opts).await.unwrap();
            let mut pre_v2 = sqlx::migrate!();
            pre_v2.migrations = std::borrow::Cow::Owned(
                pre_v2
                    .migrations
                    .iter()
                    .filter(|m| m.version <= 11)
                    .cloned()
                    .collect(),
            );
            pre_v2.run(&pool).await.unwrap();

            sqlx::query(
                "INSERT INTO tasks (task_id, root_task_id, parent_task_id, role, objective, status, sensitivity, depth, created_at, updated_at)
                 VALUES ('tsk_r', 'tsk_r', NULL, 'architect', 'legacy', 'QUEUED', 'standard', 0, 100, 100),
                        ('tsk_n', 'tsk_r', 'tsk_r', 'coder', 'legacy worker', 'QUEUED', 'standard', 1, 100, 100)",
            )
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO swarms (swarm_id, project_id, root_task_id, title, goal, autonomy_mode, status, max_concurrency, created_at, updated_at)
                 VALUES ('swm_old', 'proj_old', 'tsk_r', 'Legacy', 'Upgrade cleanly', 'assisted', 'PAUSED', 3, 100, 100)",
            )
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO swarm_nodes (swarm_id, task_id, node_key, role, fellow, title, objective, owned_paths_json, depends_on_json, preferred_source, stage, sort_order, created_at, updated_at)
                 VALUES ('swm_old', 'tsk_n', 'legacy_worker', 'coder', 'sage', 'Legacy Worker', 'Work', '[]', '[]', 'auto', 'done', 0, 100, 100)",
            )
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO swarm_messages (msg_id, swarm_id, from_node, to_node, kind, body, created_at)
                 VALUES ('m_old_1', 'swm_old', 'user', 'all', 'plan', 'First legacy post', 101),
                        ('m_old_2', 'swm_old', 'legacy_worker', 'all', 'summary', 'Second legacy post', 102)",
            )
            .execute(&pool)
            .await
            .unwrap();
            pool.close().await;
        }

        // Opening via Ledger::open applies 0012_swarm_v2.sql over existing data.
        let ledger = Ledger::open(&db_path).await.unwrap();
        let node = ledger
            .get_swarm_node("swm_old", "legacy_worker")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(node.workspace_mode, SwarmWorkspaceMode::Worktree);
        assert_eq!(node.member_kind, SwarmMemberKind::Worker);
        assert_eq!(node.member_state, SwarmMemberState::Waiting);
        assert_eq!(node.model_override, None);
        assert_eq!(node.last_read_seq, 0);

        let msgs = ledger.list_swarm_messages("swm_old", 10).await.unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].msg_id, "m_old_1");
        assert_eq!(msgs[0].seq, 1);
        assert!(msgs[0].mentions.is_empty());
        assert_eq!(msgs[1].msg_id, "m_old_2");
        assert_eq!(msgs[1].seq, 2);

        // Subsequent posts continue monotonically after backfilled rows.
        let next = ledger
            .append_swarm_message(&NewSwarmMessage {
                msg_id: "m_new_3",
                swarm_id: "swm_old",
                from_node: "coordinator",
                to_node: "all",
                kind: SwarmMessageKind::Handoff,
                body: "@all resumed on v2",
                mentions: &["all".to_owned()],
            })
            .await
            .unwrap();
        assert_eq!(next.seq, 3);
        assert_eq!(next.mentions, vec!["all"]);
    }
}
