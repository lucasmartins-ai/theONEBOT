-- The dashboard lists the newest tasks on every burst of events.

CREATE INDEX idx_tasks_created ON tasks(created_at);
