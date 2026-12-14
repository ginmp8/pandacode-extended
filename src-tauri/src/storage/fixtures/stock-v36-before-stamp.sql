-- v36 DDL from 753d1485598de011ce1fa64f7f142325d86b4f3e before its version stamp.
CREATE TABLE IF NOT EXISTS machine_threads(parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE, created_at INTEGER NOT NULL, reported INTEGER NOT NULL DEFAULT 0);
  CREATE INDEX IF NOT EXISTS machine_threads_parent ON machine_threads(parent_session_id,reported);
ALTER TABLE sessions ADD COLUMN restart_interrupted INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN stop_requested INTEGER NOT NULL DEFAULT 0;
ALTER TABLE machine_threads ADD COLUMN reported_by INTEGER;
CREATE INDEX IF NOT EXISTS machine_threads_reported_by ON machine_threads(reported_by) WHERE reported_by IS NOT NULL;
