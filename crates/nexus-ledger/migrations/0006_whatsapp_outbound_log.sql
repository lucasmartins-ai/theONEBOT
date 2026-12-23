-- Persistent, deduplicated log of proactive notifications pushed to the owner's
-- WhatsApp self-chat (compat :3000/send, cron watchdog, notify_owner, bg tasks)
-- so the WhatsApp agent has live context when the user replies to them.

CREATE TABLE IF NOT EXISTS whatsapp_outbound_log (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  source       TEXT NOT NULL,
  fingerprint  TEXT NOT NULL,
  text         TEXT NOT NULL,
  repeat_count INTEGER NOT NULL DEFAULT 1,
  created_at   INTEGER NOT NULL,
  updated_at   INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_wa_outbound_updated
  ON whatsapp_outbound_log (updated_at DESC);

CREATE INDEX IF NOT EXISTS idx_wa_outbound_fp_updated
  ON whatsapp_outbound_log (fingerprint, updated_at DESC);
