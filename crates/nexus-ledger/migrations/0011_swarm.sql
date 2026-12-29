CREATE TABLE IF NOT EXISTS swarms (
  swarm_id        TEXT PRIMARY KEY NOT NULL,
  project_id      TEXT NOT NULL,
  root_task_id    TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
  title           TEXT NOT NULL,
  goal            TEXT NOT NULL,
  autonomy_mode   TEXT NOT NULL DEFAULT 'assisted'
                  CHECK (autonomy_mode IN ('assisted', 'auto')),
  status          TEXT NOT NULL
                  CHECK (status IN (
                    'PLANNING', 'AWAITING_PLAN', 'RUNNING',
                    'PAUSED', 'DONE', 'FAILED', 'CANCELLED'
                  )),
  max_concurrency INTEGER NOT NULL DEFAULT 3
                  CHECK (max_concurrency BETWEEN 1 AND 4),
  plan_json       TEXT,
  summary_md      TEXT,
  created_at      INTEGER NOT NULL,
  updated_at      INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_swarms_project_status
  ON swarms(project_id, status, updated_at DESC);

CREATE TABLE IF NOT EXISTS swarm_nodes (
  swarm_id          TEXT NOT NULL REFERENCES swarms(swarm_id) ON DELETE CASCADE,
  task_id           TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
  node_key          TEXT NOT NULL,
  role              TEXT NOT NULL,
  fellow            TEXT NOT NULL DEFAULT 'sage',
  title             TEXT NOT NULL,
  objective         TEXT NOT NULL,
  owned_paths_json  TEXT NOT NULL DEFAULT '[]',
  depends_on_json   TEXT NOT NULL DEFAULT '[]',
  preferred_source  TEXT NOT NULL DEFAULT 'auto',
  stage             TEXT NOT NULL DEFAULT 'queued'
                    CHECK (stage IN (
                      'queued', 'coding', 'verifying', 'reviewing',
                      'awaiting_merge', 'done', 'failed', 'blocked'
                    )),
  summary_md        TEXT,
  sort_order        INTEGER NOT NULL DEFAULT 0,
  created_at        INTEGER NOT NULL,
  updated_at        INTEGER NOT NULL,
  PRIMARY KEY (swarm_id, node_key)
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_swarm_nodes_task
  ON swarm_nodes(task_id);

CREATE TABLE IF NOT EXISTS swarm_messages (
  msg_id      TEXT PRIMARY KEY NOT NULL,
  swarm_id    TEXT NOT NULL REFERENCES swarms(swarm_id) ON DELETE CASCADE,
  from_node   TEXT NOT NULL,
  to_node     TEXT NOT NULL,
  kind        TEXT NOT NULL
              CHECK (kind IN ('plan', 'handoff', 'steer', 'blocker', 'review', 'summary')),
  body        TEXT NOT NULL,
  created_at  INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_swarm_messages_swarm_time
  ON swarm_messages(swarm_id, created_at ASC);
