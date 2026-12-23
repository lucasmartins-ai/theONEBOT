-- 1. Saúde, cotas e estado do Circuit Breaker por slot (assinatura, API ou local)
CREATE TABLE slot_health (
  slot_id         TEXT PRIMARY KEY,
  provider_kind   TEXT NOT NULL CHECK (provider_kind IN ('cli_sub', 'http_api', 'local')),
  model_family    TEXT NOT NULL,          -- 'claude' | 'openai' | 'gemini' | 'deepseek' | 'local'
  circuit_state   TEXT NOT NULL DEFAULT 'CLOSED'
                  CHECK (circuit_state IN ('CLOSED', 'COOLDOWN', 'HALF_OPEN', 'OPEN')),
  cooldown_until  INTEGER,                -- Epoch em segundos
  failure_streak  INTEGER NOT NULL DEFAULT 0,
  spent_today_usd REAL NOT NULL DEFAULT 0.0,
  daily_cap_usd   REAL,
  last_error      TEXT,
  updated_at      INTEGER NOT NULL
);

-- 2. Tarefas e sub-agentes recrutados (DAG persistente)
CREATE TABLE tasks (
  task_id         TEXT PRIMARY KEY,
  root_task_id    TEXT NOT NULL,
  parent_task_id  TEXT REFERENCES tasks(task_id) ON DELETE CASCADE,
  depth           INTEGER NOT NULL DEFAULT 0,
  project_id      TEXT,
  role            TEXT NOT NULL,          -- 'lead' | 'architect' | 'coder' | 'reviewer' | 'researcher' | 'pc_ops'
  objective       TEXT NOT NULL,
  assigned_slot   TEXT,
  author_family   TEXT,                   -- Usado para impor Autor != Revisor
  sensitivity     TEXT NOT NULL DEFAULT 'standard'
                  CHECK (sensitivity IN ('standard', 'local_only')),
  status          TEXT NOT NULL
                  CHECK (status IN (
                    'QUEUED', 'RUNNING', 'WAITING_CHILDREN',
                    'WAITING_APPROVAL', 'SUSPENDED_QUOTA',
                    'DONE', 'FAILED', 'CANCELLED'
                  )),
  worktree_path   TEXT,
  branch_name     TEXT,
  review_round    INTEGER NOT NULL DEFAULT 0,
  budget_usd      REAL,
  spent_usd       REAL NOT NULL DEFAULT 0.0,
  checkpoint_json TEXT,
  resume_at       INTEGER,
  created_at      INTEGER NOT NULL,
  updated_at      INTEGER NOT NULL
);

CREATE INDEX idx_tasks_status_resume ON tasks(status, resume_at);
CREATE INDEX idx_tasks_root ON tasks(root_task_id, parent_task_id);

-- 3. Event Sourcing imutável (fonte única da verdade para X-Ray UI e WhatsApp)
CREATE TABLE events (
  seq_id          INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id         TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
  event_type      TEXT NOT NULL,          -- 'TASK_CREATED' | 'RECRUIT' | 'SLOT_SWITCH' | 'THOUGHT_SUMMARY'
                                          -- 'TOOL_CALL' | 'TOOL_RESULT' | 'PTY_CHUNK' | 'DIFF_SNAPSHOT'
                                          -- 'VERIFY_RESULT' | 'REVIEW_RESULT' | 'APPROVAL_REQ' | 'ERROR'
  payload_json    TEXT NOT NULL,
  tokens_in       INTEGER NOT NULL DEFAULT 0,
  tokens_out      INTEGER NOT NULL DEFAULT 0,
  cost_usd        REAL NOT NULL DEFAULT 0.0,
  created_at      INTEGER NOT NULL
);

CREATE INDEX idx_events_task_seq ON events(task_id, seq_id);

-- 4. Fila de aprovações Tier 2 (desbloqueável via Dashboard ou WhatsApp)
CREATE TABLE approvals (
  approval_id     TEXT PRIMARY KEY,
  task_id         TEXT NOT NULL REFERENCES tasks(task_id) ON DELETE CASCADE,
  tool_name       TEXT NOT NULL,
  action_summary  TEXT NOT NULL,
  args_redacted   TEXT NOT NULL,
  risk_reason     TEXT NOT NULL,
  decision        TEXT NOT NULL DEFAULT 'PENDING'
                  CHECK (decision IN ('PENDING', 'APPROVED', 'REJECTED', 'EXPIRED')),
  decided_via     TEXT,                   -- 'dashboard' | 'whatsapp' | 'cli'
  created_at      INTEGER NOT NULL,
  decided_at      INTEGER
);

-- 5. Crons duráveis com garantia de idempotência
CREATE TABLE cron_jobs (
  cron_id         TEXT PRIMARY KEY,
  name            TEXT NOT NULL,
  schedule_expr   TEXT NOT NULL,
  timezone        TEXT NOT NULL DEFAULT 'UTC',
  project_id      TEXT,
  role_profile    TEXT NOT NULL,
  prompt_template TEXT NOT NULL,
  sensitivity     TEXT NOT NULL DEFAULT 'standard',
  missed_policy   TEXT NOT NULL DEFAULT 'catch_up'
                  CHECK (missed_policy IN ('catch_up', 'skip_missed')),
  last_run_key    TEXT,
  next_run_at     INTEGER NOT NULL,
  enabled         INTEGER NOT NULL DEFAULT 1
);

-- 6. Índice full-text local para memória híbrida
CREATE VIRTUAL TABLE memory_fts USING fts5(
  doc_id UNINDEXED,
  scope,                                  -- 'global' | 'project:<id>' | 'episodic'
  title,
  content,
  tokenize = 'porter unicode61'
);
