-- Autonomous OS v2: quota-dilution rolling usage, resumable Tier 2 approvals,
-- scoped /auto grants with TTL, persistent proactive Goals, event Triggers,
-- and inter-agent handoff mailbox.

CREATE TABLE IF NOT EXISTS slot_usage_events (
  seq_id      INTEGER PRIMARY KEY AUTOINCREMENT,
  slot_id     TEXT NOT NULL,
  quota_pool  TEXT NOT NULL,
  tokens_in   INTEGER NOT NULL DEFAULT 0 CHECK (tokens_in >= 0),
  tokens_out  INTEGER NOT NULL DEFAULT 0 CHECK (tokens_out >= 0),
  cost_usd    REAL NOT NULL DEFAULT 0.0 CHECK (cost_usd >= 0.0),
  created_at  INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_slot_usage_created ON slot_usage_events(created_at);
CREATE INDEX IF NOT EXISTS idx_slot_usage_slot_created ON slot_usage_events(slot_id, created_at);
CREATE INDEX IF NOT EXISTS idx_slot_usage_pool_created ON slot_usage_events(quota_pool, created_at);

ALTER TABLE approvals ADD COLUMN payload_json TEXT;
ALTER TABLE approvals ADD COLUMN execution_status TEXT NOT NULL DEFAULT 'NONE'
  CHECK (execution_status IN ('NONE', 'RUNNING', 'DONE', 'FAILED'));
ALTER TABLE approvals ADD COLUMN execution_result TEXT;
ALTER TABLE approvals ADD COLUMN executed_at INTEGER;

CREATE TABLE IF NOT EXISTS autonomy_grants (
  grant_id      TEXT PRIMARY KEY,
  thread_id     TEXT NOT NULL REFERENCES threads(thread_id) ON DELETE CASCADE,
  scope_pattern TEXT NOT NULL,
  expires_at    INTEGER,
  created_at    INTEGER NOT NULL,
  CHECK (expires_at IS NOT NULL OR lower(trim(scope_pattern)) NOT IN ('*', 'all'))
);

CREATE INDEX IF NOT EXISTS idx_autonomy_grants_thread ON autonomy_grants(thread_id, expires_at);

CREATE TABLE IF NOT EXISTS goals (
  goal_id             TEXT PRIMARY KEY,
  title               TEXT NOT NULL,
  description         TEXT NOT NULL,
  status              TEXT NOT NULL DEFAULT 'ACTIVE'
                      CHECK (status IN ('ACTIVE', 'PAUSED', 'DONE', 'FAILED')),
  project_id          TEXT,
  thread_id           TEXT REFERENCES threads(thread_id) ON DELETE SET NULL,
  role_profile        TEXT NOT NULL DEFAULT 'automation',
  check_interval_secs INTEGER NOT NULL DEFAULT 1800 CHECK (check_interval_secs > 0),
  next_check_at       INTEGER NOT NULL,
  last_check_at       INTEGER,
  milestones_json     TEXT NOT NULL DEFAULT '[]',
  state_json          TEXT NOT NULL DEFAULT '{}',
  last_summary        TEXT,
  notify_whatsapp     INTEGER NOT NULL DEFAULT 1 CHECK (notify_whatsapp IN (0, 1)),
  created_at          INTEGER NOT NULL,
  updated_at          INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_goals_due ON goals(status, next_check_at);

CREATE TABLE IF NOT EXISTS triggers (
  trigger_id       TEXT PRIMARY KEY,
  name             TEXT NOT NULL,
  kind             TEXT NOT NULL CHECK (kind IN ('webhook', 'command_watch')),
  config_json      TEXT NOT NULL DEFAULT '{}',
  action_prompt    TEXT NOT NULL,
  role_profile     TEXT NOT NULL DEFAULT 'automation',
  goal_id          TEXT REFERENCES goals(goal_id) ON DELETE SET NULL,
  cooldown_secs    INTEGER NOT NULL DEFAULT 300 CHECK (cooldown_secs >= 0),
  last_fired_at    INTEGER,
  last_fingerprint TEXT,
  enabled          INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  created_at       INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_triggers_enabled ON triggers(enabled, kind, created_at);

CREATE TABLE IF NOT EXISTS agent_messages (
  msg_id         INTEGER PRIMARY KEY AUTOINCREMENT,
  root_task_id   TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
  from_task_id   TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
  to_task_id     TEXT REFERENCES tasks(task_id) ON DELETE SET NULL,
  topic          TEXT NOT NULL,
  content        TEXT NOT NULL,
  artifacts_json TEXT NOT NULL DEFAULT '[]',
  read_at        INTEGER,
  created_at     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_agent_messages_root ON agent_messages(root_task_id, to_task_id, msg_id);
