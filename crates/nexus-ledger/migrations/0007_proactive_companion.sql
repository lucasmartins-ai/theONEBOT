-- 0007_proactive_companion.sql
-- Proactive Companion tables: fingerprinted signals, Muse-style Ideas, Feed,
-- Library, behavioral Learnings, Spaces, and Main/Side chat extensions.

CREATE TABLE IF NOT EXISTS signal_snapshots (
  source_key   TEXT PRIMARY KEY,
  fingerprint  TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  item_count   INTEGER NOT NULL DEFAULT 0,
  status       TEXT NOT NULL DEFAULT 'ok',
  collected_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS spaces (
  space_id     TEXT PRIMARY KEY,
  name         TEXT NOT NULL,
  icon_key     TEXT NOT NULL DEFAULT 'sparkles',
  description  TEXT NOT NULL DEFAULT '',
  instructions TEXT NOT NULL DEFAULT '',
  sort_order   INTEGER NOT NULL DEFAULT 0,
  created_at   INTEGER NOT NULL,
  updated_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS companion_ideas (
  idea_id          TEXT PRIMARY KEY,
  fingerprint      TEXT NOT NULL UNIQUE,
  title            TEXT NOT NULL,
  summary          TEXT NOT NULL,
  category         TEXT NOT NULL DEFAULT 'ops'
                   CHECK (category IN ('sales', 'content', 'product', 'ops', 'personal', 'learning')),
  icon_key         TEXT NOT NULL DEFAULT 'lightbulb',
  action_prompt    TEXT NOT NULL,
  source_refs_json TEXT NOT NULL DEFAULT '[]',
  confidence       REAL NOT NULL DEFAULT 0.7 CHECK (confidence >= 0.0 AND confidence <= 1.0),
  status           TEXT NOT NULL DEFAULT 'OPEN'
                   CHECK (status IN ('OPEN', 'PREPARING', 'READY', 'ACCEPTED', 'SNOOZED', 'DISMISSED', 'EXPIRED')),
  library_item_id  TEXT REFERENCES library_items(item_id) ON DELETE SET NULL,
  thread_id        TEXT REFERENCES threads(thread_id) ON DELETE SET NULL,
  goal_id          TEXT REFERENCES goals(goal_id) ON DELETE SET NULL,
  space_id         TEXT REFERENCES spaces(space_id) ON DELETE SET NULL,
  task_id          TEXT REFERENCES tasks(task_id) ON DELETE SET NULL,
  feedback_note    TEXT,
  snoozed_until    INTEGER,
  expires_at       INTEGER NOT NULL,
  created_at       INTEGER NOT NULL,
  updated_at       INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_companion_ideas_status_updated
  ON companion_ideas(status, updated_at DESC);

CREATE TABLE IF NOT EXISTS feed_items (
  item_id            TEXT PRIMARY KEY,
  dedup_key          TEXT,
  kind               TEXT NOT NULL
                     CHECK (kind IN ('recap_morning', 'recap_evening', 'insight', 'alert', 'milestone', 'learning')),
  title              TEXT NOT NULL,
  body_md            TEXT NOT NULL,
  category           TEXT NOT NULL DEFAULT 'ops',
  icon_key           TEXT NOT NULL DEFAULT 'sparkles',
  priority           TEXT NOT NULL DEFAULT 'normal' CHECK (priority IN ('normal', 'high')),
  linked_goal_id     TEXT REFERENCES goals(goal_id) ON DELETE SET NULL,
  linked_idea_id     TEXT REFERENCES companion_ideas(idea_id) ON DELETE SET NULL,
  linked_library_id  TEXT REFERENCES library_items(item_id) ON DELETE SET NULL,
  linked_approval_id TEXT REFERENCES approvals(approval_id) ON DELETE SET NULL,
  space_id           TEXT REFERENCES spaces(space_id) ON DELETE SET NULL,
  read_at            INTEGER,
  pinned             INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
  created_at         INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_feed_items_created
  ON feed_items(pinned DESC, created_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_feed_items_dedup
  ON feed_items(dedup_key) WHERE dedup_key IS NOT NULL;

CREATE TABLE IF NOT EXISTS library_items (
  item_id          TEXT PRIMARY KEY,
  title            TEXT NOT NULL,
  kind             TEXT NOT NULL DEFAULT 'note'
                   CHECK (kind IN ('draft', 'script', 'decision_sheet', 'briefing', 'plan', 'audit', 'note')),
  category         TEXT NOT NULL DEFAULT 'ops',
  content_md       TEXT NOT NULL,
  summary          TEXT NOT NULL DEFAULT '',
  source           TEXT NOT NULL DEFAULT 'companion'
                   CHECK (source IN ('companion', 'external', 'chat')),
  source_path      TEXT,
  source_hash      TEXT,
  status           TEXT NOT NULL DEFAULT 'READY'
                   CHECK (status IN ('DRAFT', 'READY', 'APPROVED', 'ARCHIVED')),
  goal_id          TEXT REFERENCES goals(goal_id) ON DELETE SET NULL,
  idea_id          TEXT REFERENCES companion_ideas(idea_id) ON DELETE SET NULL,
  thread_id        TEXT REFERENCES threads(thread_id) ON DELETE SET NULL,
  space_id         TEXT REFERENCES spaces(space_id) ON DELETE SET NULL,
  pinned           INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
  last_edited_diff TEXT,
  created_at       INTEGER NOT NULL,
  updated_at       INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_library_items_updated
  ON library_items(pinned DESC, updated_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS idx_library_items_source_path
  ON library_items(source_path) WHERE source_path IS NOT NULL;

CREATE TABLE IF NOT EXISTS companion_learnings (
  learning_id TEXT PRIMARY KEY,
  kind        TEXT NOT NULL
              CHECK (kind IN ('preference', 'voice_rule', 'priority', 'anti_pattern', 'rhythm')),
  statement   TEXT NOT NULL,
  evidence    TEXT NOT NULL DEFAULT '',
  category    TEXT NOT NULL DEFAULT 'general',
  confidence  REAL NOT NULL DEFAULT 0.7 CHECK (confidence >= 0.0 AND confidence <= 1.0),
  weight      REAL NOT NULL DEFAULT 1.0,
  active      INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_companion_learnings_active
  ON companion_learnings(active, weight DESC, updated_at DESC);

ALTER TABLE goals ADD COLUMN category TEXT NOT NULL DEFAULT 'general';
ALTER TABLE goals ADD COLUMN icon_key TEXT NOT NULL DEFAULT 'target';
ALTER TABLE goals ADD COLUMN next_action TEXT;
ALTER TABLE goals ADD COLUMN library_item_id TEXT REFERENCES library_items(item_id) ON DELETE SET NULL;
ALTER TABLE goals ADD COLUMN space_id TEXT REFERENCES spaces(space_id) ON DELETE SET NULL;
ALTER TABLE goals ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1));

ALTER TABLE threads ADD COLUMN thread_kind TEXT NOT NULL DEFAULT 'side'
  CHECK (thread_kind IN ('main', 'side'));
ALTER TABLE threads ADD COLUMN space_id TEXT REFERENCES spaces(space_id) ON DELETE SET NULL;
ALTER TABLE threads ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1));

CREATE UNIQUE INDEX IF NOT EXISTS idx_threads_single_main
  ON threads(thread_kind) WHERE thread_kind = 'main';
