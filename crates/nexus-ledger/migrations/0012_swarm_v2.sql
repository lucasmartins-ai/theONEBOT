-- 0012_swarm_v2.sql
-- Swarm v2 additive schema: dual workspace modes (inherit vs worktree),
-- member kind/lifecycle state, per-member model override, board read cursors,
-- monotonic per-swarm board message sequence numbers, and parsed @mentions.

ALTER TABLE swarm_nodes ADD COLUMN workspace_mode TEXT NOT NULL DEFAULT 'worktree';
ALTER TABLE swarm_nodes ADD COLUMN member_kind TEXT NOT NULL DEFAULT 'worker';
ALTER TABLE swarm_nodes ADD COLUMN member_state TEXT NOT NULL DEFAULT 'waiting';
ALTER TABLE swarm_nodes ADD COLUMN model_override TEXT;
ALTER TABLE swarm_nodes ADD COLUMN last_read_seq INTEGER NOT NULL DEFAULT 0;

ALTER TABLE swarm_messages ADD COLUMN seq INTEGER NOT NULL DEFAULT 0;
ALTER TABLE swarm_messages ADD COLUMN mentions_json TEXT NOT NULL DEFAULT '[]';

-- Backfill monotonic per-swarm sequence numbers on any pre-0012 board rows.
WITH numbered AS (
  SELECT
    rowid AS rid,
    ROW_NUMBER() OVER (
      PARTITION BY swarm_id
      ORDER BY created_at ASC, rowid ASC
    ) AS new_seq
  FROM swarm_messages
  WHERE seq = 0
)
UPDATE swarm_messages
SET seq = numbered.new_seq
FROM numbered
WHERE swarm_messages.rowid = numbered.rid;

CREATE INDEX IF NOT EXISTS idx_swarm_messages_swarm_seq
  ON swarm_messages(swarm_id, seq ASC);
