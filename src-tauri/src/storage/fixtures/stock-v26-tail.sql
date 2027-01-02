-- Stock PandaCode v26 addition at dac7aee76d9a143276bd91f8e31e9a714f9320c3.
-- v26
ALTER TABLE sessions ADD COLUMN remote_device TEXT;
ALTER TABLE sessions ADD COLUMN remote_session TEXT;
ALTER TABLE sessions ADD COLUMN remote_synced_id INTEGER NOT NULL DEFAULT 0;
CREATE UNIQUE INDEX IF NOT EXISTS sessions_remote ON sessions(remote_device,remote_session) WHERE remote_session IS NOT NULL; PRAGMA user_version=26;
