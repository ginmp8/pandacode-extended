-- Frozen PandaCode v19 schema: exact migration prefix from the pinned v25 source.
-- Source: aicodeking/pandacode 0b483ec8b91ca092cf926b1650d1d49b5f26be01, storage.rs through v19.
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
-- v14
CREATE TABLE IF NOT EXISTS context_recovery(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,through_message_id INTEGER NOT NULL); PRAGMA user_version=14;
-- v15
CREATE TABLE IF NOT EXISTS moodboards(id TEXT PRIMARY KEY,project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,name TEXT NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL); CREATE INDEX IF NOT EXISTS moodboards_project ON moodboards(project_id,updated_at); CREATE TABLE IF NOT EXISTS moodboard_images(id TEXT PRIMARY KEY,board_id TEXT NOT NULL REFERENCES moodboards(id) ON DELETE CASCADE,name TEXT NOT NULL,caption TEXT NOT NULL DEFAULT '',mime_type TEXT NOT NULL,width INTEGER NOT NULL,height INTEGER NOT NULL,original BLOB NOT NULL,thumbnail BLOB NOT NULL,agent_image BLOB NOT NULL,created_at INTEGER NOT NULL); CREATE INDEX IF NOT EXISTS moodboard_images_board ON moodboard_images(board_id,created_at); PRAGMA user_version=15;
-- v16
CREATE TABLE IF NOT EXISTS architect_messages(id INTEGER PRIMARY KEY AUTOINCREMENT,parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,sender TEXT NOT NULL,recipient TEXT NOT NULL,request_key TEXT NOT NULL,content TEXT NOT NULL,created_at INTEGER NOT NULL,UNIQUE(parent_session_id,sender,request_key)); CREATE INDEX IF NOT EXISTS architect_messages_mailbox ON architect_messages(parent_session_id,recipient,id); CREATE INDEX IF NOT EXISTS architect_messages_team ON architect_messages(parent_session_id,id); PRAGMA user_version=16;
INSERT INTO context_recovery(session_id,through_message_id) SELECT s.id,MAX(m.id) FROM sessions s JOIN messages m ON m.session_id=s.id WHERE s.provider='codex' AND s.resume_id IS NOT NULL AND (s.id IN (SELECT session_id FROM architect_teams) OR s.id IN (SELECT session_id FROM architect_workers)) GROUP BY s.id ON CONFLICT(session_id) DO UPDATE SET through_message_id=MAX(through_message_id,excluded.through_message_id); UPDATE sessions SET resume_id=NULL,context_used_tokens=NULL,context_window=NULL WHERE provider='codex' AND (id IN (SELECT session_id FROM architect_teams) OR id IN (SELECT session_id FROM architect_workers));
-- v17
CREATE TABLE IF NOT EXISTS jev_assessments(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,created_at INTEGER NOT NULL,report TEXT NOT NULL CHECK(json_valid(report))); CREATE INDEX IF NOT EXISTS jev_assessments_task ON jev_assessments(session_id,created_at DESC,id); CREATE INDEX IF NOT EXISTS jev_assessments_retention ON jev_assessments(created_at DESC,id); CREATE TABLE IF NOT EXISTS jev_project_rules(project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,rules TEXT NOT NULL CHECK(json_valid(rules))); PRAGMA user_version=17;
-- v18
ALTER TABLE sessions ADD COLUMN worktree_branch TEXT;
CREATE TABLE IF NOT EXISTS task_links(session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,kind TEXT NOT NULL CHECK(kind IN ('issue','pull')),number INTEGER NOT NULL,url TEXT NOT NULL,title TEXT NOT NULL DEFAULT '',state TEXT NOT NULL DEFAULT '',checked_at INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(session_id,kind)); CREATE INDEX IF NOT EXISTS task_links_number ON task_links(kind,number); PRAGMA user_version=18;
-- v19
ALTER TABLE sessions ADD COLUMN last_prompt_at INTEGER;
UPDATE sessions SET last_prompt_at=(SELECT MAX(created_at) FROM messages WHERE session_id=sessions.id AND role='user' AND trim(content)<>'');
  CREATE TRIGGER IF NOT EXISTS messages_record_prompt AFTER INSERT ON messages
    WHEN NEW.role='user' AND trim(NEW.content)<>''
    BEGIN
      UPDATE sessions SET last_prompt_at=MAX(COALESCE(last_prompt_at,NEW.created_at),NEW.created_at) WHERE id=NEW.session_id;
    END;
  PRAGMA user_version=19;
