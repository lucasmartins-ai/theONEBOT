-- 0009_cache_write_tokens.sql
-- P0 telemetry: persist prompt-cache write tokens (`cache_creation_input_tokens`)
-- per routed model call. Additive column; existing rows keep 0.

ALTER TABLE slot_usage_events
  ADD COLUMN cache_write_tokens INTEGER NOT NULL DEFAULT 0;
