-- Stock PandaCode 0.3.151, frozen at schema version 13.
-- Source: aicodeking/pandacode@52702085784ee5a4d78ef3817f433935ba29d1a8.
-- Empty-database migration prefix from stock-v37.sql through v13.
PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-1024; PRAGMA mmap_size=0;
CREATE TABLE IF NOT EXISTS projects(id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  title TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, mode TEXT NOT NULL, status TEXT NOT NULL,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived INTEGER NOT NULL DEFAULT 0, resume_id TEXT);
CREATE TABLE IF NOT EXISTS messages(id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  role TEXT NOT NULL, content TEXT NOT NULL, created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS messages_session ON messages(session_id, id);
CREATE INDEX IF NOT EXISTS messages_handoffs ON messages(session_id, id) WHERE role='handoff';
-- v2
ALTER TABLE sessions ADD COLUMN last_response_at INTEGER;
UPDATE sessions SET last_response_at=(
  SELECT MAX(created_at) FROM messages
  WHERE session_id=sessions.id AND role='assistant' AND content<>'');
CREATE TRIGGER messages_record_response AFTER INSERT ON messages
  WHEN NEW.role='assistant' AND NEW.content<>''
  BEGIN
    UPDATE sessions SET last_response_at=MAX(COALESCE(last_response_at,NEW.created_at),NEW.created_at)
    WHERE id=NEW.session_id;
  END;
PRAGMA user_version=2;
-- v3
ALTER TABLE messages ADD COLUMN tool_id TEXT;
  CREATE UNIQUE INDEX messages_tool ON messages(session_id,tool_id);
  PRAGMA user_version=3;
-- v4
ALTER TABLE sessions ADD COLUMN worktree_path TEXT;
-- v5
PRAGMA user_version=5;
-- v6
ALTER TABLE messages ADD COLUMN turn_duration_ms INTEGER CHECK(turn_duration_ms >= 0);
    PRAGMA user_version=6;
-- v7
ALTER TABLE sessions ADD COLUMN reasoning_effort TEXT;
    ALTER TABLE sessions ADD COLUMN context_used_tokens INTEGER CHECK(context_used_tokens >= 0 AND context_used_tokens <= 1000000000);
    ALTER TABLE sessions ADD COLUMN context_window INTEGER CHECK(context_window > 0 AND context_window <= 1000000000);
    PRAGMA user_version=7;
-- v8
ALTER TABLE sessions ADD COLUMN task_stage TEXT NOT NULL DEFAULT 'pending' CHECK(task_stage IN ('pending','in_progress','review','completed'));
    ALTER TABLE sessions ADD COLUMN task_description TEXT NOT NULL DEFAULT '';
    ALTER TABLE sessions ADD COLUMN completed_at INTEGER;
    UPDATE sessions SET task_stage=CASE
      WHEN status IN ('running','waiting','interrupted','error') THEN 'in_progress'
      WHEN EXISTS(SELECT 1 FROM messages WHERE session_id=sessions.id) THEN 'review'
      ELSE 'pending' END,
      task_description=COALESCE((SELECT substr(content,1,131072) FROM messages WHERE session_id=sessions.id AND role='user' ORDER BY id LIMIT 1),'');
    CREATE INDEX sessions_completed_archive ON sessions(completed_at) WHERE archived=0 AND task_stage='completed';
    PRAGMA user_version=8;
-- v9
CREATE TABLE subagents(
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    id TEXT NOT NULL,content TEXT NOT NULL,updated_at INTEGER NOT NULL,
    PRIMARY KEY(session_id,id));
    CREATE INDEX subagents_session_updated ON subagents(session_id,updated_at DESC);
    PRAGMA user_version=9;
-- v10
ALTER TABLE sessions ADD COLUMN goal_state TEXT;
    ALTER TABLE sessions ADD COLUMN codex_settings TEXT;
    PRAGMA user_version=10;
-- v11
CREATE TABLE IF NOT EXISTS architect_teams(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,content TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS architect_workers(parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,worker_id TEXT NOT NULL,session_id TEXT NOT NULL UNIQUE REFERENCES sessions(id) ON DELETE CASCADE,PRIMARY KEY(parent_session_id,worker_id));
    CREATE INDEX IF NOT EXISTS architect_workers_parent ON architect_workers(parent_session_id);
    CREATE TABLE IF NOT EXISTS architect_requests(parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,key TEXT NOT NULL,kind TEXT NOT NULL,content TEXT NOT NULL,worker_id TEXT NOT NULL,PRIMARY KEY(parent_session_id,key));
    PRAGMA user_version=11;
-- v12
CREATE TABLE IF NOT EXISTS architect_library(id INTEGER PRIMARY KEY CHECK(id=1),content TEXT NOT NULL CHECK(json_valid(content))); PRAGMA user_version=12;
-- v13
CREATE TABLE IF NOT EXISTS turn_changes(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,message_id INTEGER NOT NULL UNIQUE REFERENCES messages(id) ON DELETE CASCADE,summary TEXT NOT NULL CHECK(json_valid(summary)),created_at INTEGER NOT NULL,diff_bytes INTEGER NOT NULL DEFAULT 0); CREATE INDEX IF NOT EXISTS turn_changes_session ON turn_changes(session_id,message_id); CREATE INDEX IF NOT EXISTS turn_changes_retained ON turn_changes(created_at,id) WHERE diff_bytes>0; CREATE TABLE IF NOT EXISTS turn_change_files(change_id TEXT NOT NULL REFERENCES turn_changes(id) ON DELETE CASCADE,path TEXT NOT NULL,detail TEXT NOT NULL CHECK(json_valid(detail)),PRIMARY KEY(change_id,path)); PRAGMA user_version=13;
