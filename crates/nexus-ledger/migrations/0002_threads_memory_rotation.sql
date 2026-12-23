-- Sprint 2: active slot rotation, model-agnostic conversation threads, and
-- incremental FTS5 memory document tracking.

ALTER TABLE slot_health ADD COLUMN last_used_at INTEGER;

CREATE TABLE threads (
  thread_id           TEXT PRIMARY KEY,
  channel             TEXT NOT NULL,
  title               TEXT,
  pinned_slot         TEXT,
  summary             TEXT NOT NULL DEFAULT '',
  summary_through_seq INTEGER NOT NULL DEFAULT 0,
  autonomy_mode       TEXT NOT NULL DEFAULT 'balanced'
                      CHECK (autonomy_mode IN ('balanced', 'auto')),
  created_at          INTEGER NOT NULL,
  updated_at          INTEGER NOT NULL
);

CREATE INDEX idx_threads_updated ON threads(updated_at DESC);

CREATE TABLE thread_messages (
  msg_id      INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id   TEXT NOT NULL REFERENCES threads(thread_id) ON DELETE CASCADE,
  role        TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'system')),
  content     TEXT NOT NULL,
  slot_id     TEXT,
  task_id     TEXT REFERENCES tasks(task_id) ON DELETE SET NULL,
  tokens_in   INTEGER NOT NULL DEFAULT 0,
  tokens_out  INTEGER NOT NULL DEFAULT 0,
  created_at  INTEGER NOT NULL
);

CREATE INDEX idx_thread_messages_thread ON thread_messages(thread_id, msg_id);

CREATE TABLE memory_docs (
  doc_id       TEXT PRIMARY KEY,
  scope        TEXT NOT NULL,
  source_path  TEXT,
  title        TEXT NOT NULL,
  mtime_secs   INTEGER NOT NULL DEFAULT 0,
  content_hash TEXT NOT NULL,
  updated_at   INTEGER NOT NULL
);

CREATE INDEX idx_memory_docs_scope ON memory_docs(scope);
