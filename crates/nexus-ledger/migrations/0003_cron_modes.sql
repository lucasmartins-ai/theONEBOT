-- Sprint 3: support deterministic 0-token script crons alongside agent crons,
-- plus execution telemetry for Hermes migration parity.

ALTER TABLE cron_jobs ADD COLUMN kind TEXT NOT NULL DEFAULT 'agent'
  CHECK (kind IN ('script', 'agent'));
ALTER TABLE cron_jobs ADD COLUMN script_path TEXT;
ALTER TABLE cron_jobs ADD COLUMN working_dir TEXT;
ALTER TABLE cron_jobs ADD COLUMN last_status TEXT;
ALTER TABLE cron_jobs ADD COLUMN last_output_preview TEXT;
ALTER TABLE cron_jobs ADD COLUMN last_run_at INTEGER;

CREATE INDEX idx_cron_jobs_due ON cron_jobs(enabled, next_run_at);
CREATE INDEX idx_approvals_pending ON approvals(decision, created_at);
