-- theONEBOT UI preferences (themes, motions, user custom presets)
-- and KV-cache token telemetry persistence.

CREATE TABLE IF NOT EXISTS ui_preferences (
  profile_key  TEXT PRIMARY KEY,
  payload_json TEXT NOT NULL,
  updated_at   INTEGER NOT NULL
);

ALTER TABLE slot_usage_events
  ADD COLUMN cache_read_tokens INTEGER NOT NULL DEFAULT 0;
