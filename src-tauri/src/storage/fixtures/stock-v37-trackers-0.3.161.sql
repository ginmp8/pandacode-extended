-- v0.3.161 startup repair from aicodeking/pandacode@8efd8b043bf39dd125ddbe66f5744ffbf924b181.
-- schema_v38.rs blob 5b95f9f1976e1e37d2c6b98b989f969796221eb4; storage/model_audit.rs blob d3246cedd645dba2cb9031024730f9d0052fa09b.
-- Keeps user_version=37. Model audit initialization follows tracker repair.

DROP INDEX IF EXISTS architect_teams_status;
DROP INDEX IF EXISTS turn_changes_retained;
DROP TRIGGER IF EXISTS architect_team_status_insert;
DROP TRIGGER IF EXISTS architect_team_status_update;
DROP TRIGGER IF EXISTS architect_team_status_delete;
DROP TABLE IF EXISTS architect_team_status;

DROP TRIGGER IF EXISTS running_tools_insert;
DROP TRIGGER IF EXISTS running_tools_update_start;
DROP TRIGGER IF EXISTS running_tools_update_stop;
DROP TRIGGER IF EXISTS running_subagents_insert;
DROP TRIGGER IF EXISTS running_subagents_update_start;
DROP TRIGGER IF EXISTS running_subagents_update_stop;
DROP TRIGGER IF EXISTS architect_team_meta_insert;
DROP TRIGGER IF EXISTS architect_team_meta_update_sync;
DROP TRIGGER IF EXISTS architect_team_meta_update_clear;

CREATE TABLE IF NOT EXISTS running_tools(
  message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  session_id TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS running_tools_insert AFTER INSERT ON messages WHEN NEW.role='tool' AND NEW.tool_id IS NOT NULL AND (instr(NEW.content,'running')>0 OR instr(NEW.content,'\u')>0 OR NEW.content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(NEW.content,6) THEN json_extract(NEW.content,'$.type')='tool_activity' AND json_extract(NEW.content,'$.version')=1 AND json_extract(NEW.content,'$.status')='running' ELSE 0 END,0)=1
  BEGIN INSERT INTO running_tools(message_id,session_id) VALUES (NEW.id,NEW.session_id) ON CONFLICT(message_id) DO UPDATE SET session_id=excluded.session_id; END;
CREATE TRIGGER IF NOT EXISTS running_tools_update_stop AFTER UPDATE OF role,content,tool_id,session_id ON messages WHEN OLD.role='tool' AND EXISTS(SELECT 1 FROM running_tools WHERE message_id=NEW.id) AND NOT (NEW.role='tool' AND NEW.tool_id IS NOT NULL AND (instr(NEW.content,'running')>0 OR instr(NEW.content,'\u')>0 OR NEW.content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(NEW.content,6) THEN json_extract(NEW.content,'$.type')='tool_activity' AND json_extract(NEW.content,'$.version')=1 AND json_extract(NEW.content,'$.status')='running' ELSE 0 END,0)=1)
  BEGIN DELETE FROM running_tools WHERE message_id=NEW.id; END;
CREATE TRIGGER IF NOT EXISTS running_tools_update_start AFTER UPDATE OF role,content,tool_id,session_id ON messages WHEN (OLD.session_id<>NEW.session_id OR NOT EXISTS(SELECT 1 FROM running_tools WHERE message_id=NEW.id)) AND NEW.role='tool' AND NEW.tool_id IS NOT NULL AND (instr(NEW.content,'running')>0 OR instr(NEW.content,'\u')>0 OR NEW.content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(NEW.content,6) THEN json_extract(NEW.content,'$.type')='tool_activity' AND json_extract(NEW.content,'$.version')=1 AND json_extract(NEW.content,'$.status')='running' ELSE 0 END,0)=1
  BEGIN INSERT INTO running_tools(message_id,session_id) VALUES (NEW.id,NEW.session_id) ON CONFLICT(message_id) DO UPDATE SET session_id=excluded.session_id; END;

CREATE TABLE IF NOT EXISTS running_subagents(
  session_id TEXT NOT NULL,
  id TEXT NOT NULL,
  PRIMARY KEY(session_id,id),
  FOREIGN KEY(session_id,id) REFERENCES subagents(session_id,id) ON DELETE CASCADE);
CREATE TRIGGER IF NOT EXISTS running_subagents_insert AFTER INSERT ON subagents WHEN (instr(NEW.content,'running')>0 OR instr(NEW.content,'waiting')>0 OR instr(NEW.content,'\u')>0 OR NEW.content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(NEW.content,6) THEN json_extract(NEW.content,'$.status') IN ('running','waiting') ELSE 0 END,0)=1
  BEGIN INSERT INTO running_subagents(session_id,id) VALUES (NEW.session_id,NEW.id) ON CONFLICT DO NOTHING; END;
CREATE TRIGGER IF NOT EXISTS running_subagents_update_stop AFTER UPDATE OF content ON subagents WHEN EXISTS(SELECT 1 FROM running_subagents WHERE session_id=NEW.session_id AND id=NEW.id) AND NOT ((instr(NEW.content,'running')>0 OR instr(NEW.content,'waiting')>0 OR instr(NEW.content,'\u')>0 OR NEW.content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(NEW.content,6) THEN json_extract(NEW.content,'$.status') IN ('running','waiting') ELSE 0 END,0)=1)
  BEGIN DELETE FROM running_subagents WHERE session_id=NEW.session_id AND id=NEW.id; END;
CREATE TRIGGER IF NOT EXISTS running_subagents_update_start AFTER UPDATE OF content ON subagents WHEN NOT EXISTS(SELECT 1 FROM running_subagents WHERE session_id=NEW.session_id AND id=NEW.id) AND (instr(NEW.content,'running')>0 OR instr(NEW.content,'waiting')>0 OR instr(NEW.content,'\u')>0 OR NEW.content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(NEW.content,6) THEN json_extract(NEW.content,'$.status') IN ('running','waiting') ELSE 0 END,0)=1
  BEGIN INSERT INTO running_subagents(session_id,id) VALUES (NEW.session_id,NEW.id) ON CONFLICT DO NOTHING; END;

CREATE TABLE IF NOT EXISTS architect_team_meta(
  session_id TEXT PRIMARY KEY REFERENCES architect_teams(session_id) ON DELETE CASCADE,
  status,
  valid_json INTEGER NOT NULL DEFAULT 1,
  needs_legacy_cutoff INTEGER NOT NULL DEFAULT 0,
  skip_sync INTEGER NOT NULL DEFAULT 0);
CREATE TRIGGER IF NOT EXISTS architect_team_meta_insert AFTER INSERT ON architect_teams
  BEGIN INSERT INTO architect_team_meta(session_id,status,valid_json,needs_legacy_cutoff,skip_sync) VALUES(NEW.session_id,CASE WHEN json_valid(NEW.content,6) THEN json_extract(NEW.content,'$.status') END,json_valid(NEW.content,6),CASE WHEN json_valid(NEW.content,6) AND COALESCE(json_type(NEW.content,'$.legacyPromptThroughId'),'null')='null' THEN 1 ELSE 0 END,0) ON CONFLICT(session_id) DO UPDATE SET status=excluded.status,valid_json=excluded.valid_json,needs_legacy_cutoff=excluded.needs_legacy_cutoff,skip_sync=0; END;
CREATE TRIGGER IF NOT EXISTS architect_team_meta_update_clear AFTER UPDATE OF content ON architect_teams
  WHEN EXISTS(SELECT 1 FROM architect_team_meta WHERE session_id=NEW.session_id AND skip_sync=1)
  BEGIN UPDATE architect_team_meta SET skip_sync=0 WHERE session_id=NEW.session_id; END;
CREATE TRIGGER IF NOT EXISTS architect_team_meta_update_sync AFTER UPDATE OF content ON architect_teams
  WHEN NOT EXISTS(SELECT 1 FROM architect_team_meta WHERE session_id=NEW.session_id AND skip_sync=1)
  BEGIN INSERT INTO architect_team_meta(session_id,status,valid_json,needs_legacy_cutoff,skip_sync) VALUES(NEW.session_id,CASE WHEN json_valid(NEW.content,6) THEN json_extract(NEW.content,'$.status') END,json_valid(NEW.content,6),CASE WHEN json_valid(NEW.content,6) AND COALESCE(json_type(NEW.content,'$.legacyPromptThroughId'),'null')='null' THEN 1 ELSE 0 END,0) ON CONFLICT(session_id) DO UPDATE SET status=excluded.status,valid_json=excluded.valid_json,needs_legacy_cutoff=excluded.needs_legacy_cutoff,skip_sync=0; END;

DELETE FROM running_tools WHERE NOT EXISTS(SELECT 1 FROM messages WHERE id=running_tools.message_id AND role='tool' AND tool_id IS NOT NULL AND (instr(content,'running')>0 OR instr(content,'\u')>0 OR content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(content,6) THEN json_extract(content,'$.type')='tool_activity' AND json_extract(content,'$.version')=1 AND json_extract(content,'$.status')='running' ELSE 0 END,0)=1);
INSERT INTO running_tools(message_id,session_id) SELECT id,session_id FROM messages WHERE role='tool' AND tool_id IS NOT NULL AND (instr(content,'running')>0 OR instr(content,'\u')>0 OR content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(content,6) THEN json_extract(content,'$.type')='tool_activity' AND json_extract(content,'$.version')=1 AND json_extract(content,'$.status')='running' ELSE 0 END,0)=1
  ON CONFLICT(message_id) DO UPDATE SET session_id=excluded.session_id;
DELETE FROM running_subagents WHERE NOT EXISTS(SELECT 1 FROM subagents WHERE session_id=running_subagents.session_id AND id=running_subagents.id AND (instr(content,'running')>0 OR instr(content,'waiting')>0 OR instr(content,'\u')>0 OR content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(content,6) THEN json_extract(content,'$.status') IN ('running','waiting') ELSE 0 END,0)=1);
INSERT OR IGNORE INTO running_subagents(session_id,id) SELECT session_id,id FROM subagents WHERE (instr(content,'running')>0 OR instr(content,'waiting')>0 OR instr(content,'\u')>0 OR content GLOB ('*\[x' || char(10,13,8232,8233) || ']*')) AND COALESCE(CASE WHEN json_valid(content,6) THEN json_extract(content,'$.status') IN ('running','waiting') ELSE 0 END,0)=1;
DELETE FROM architect_team_meta WHERE NOT EXISTS(SELECT 1 FROM architect_teams WHERE session_id=architect_team_meta.session_id);
INSERT INTO architect_team_meta(session_id,status,valid_json,needs_legacy_cutoff,skip_sync)
  SELECT session_id,CASE WHEN json_valid(content,6) THEN json_extract(content,'$.status') END,json_valid(content,6),CASE WHEN json_valid(content,6) AND COALESCE(json_type(content,'$.legacyPromptThroughId'),'null')='null' THEN 1 ELSE 0 END,0 FROM architect_teams WHERE true ON CONFLICT(session_id) DO UPDATE SET status=excluded.status,valid_json=excluded.valid_json,needs_legacy_cutoff=excluded.needs_legacy_cutoff,skip_sync=0;
CREATE INDEX IF NOT EXISTS running_tools_session ON running_tools(session_id);
CREATE INDEX IF NOT EXISTS architect_team_meta_status ON architect_team_meta(status);
CREATE INDEX IF NOT EXISTS architect_team_meta_legacy_cutoff ON architect_team_meta(session_id) WHERE needs_legacy_cutoff=1;

CREATE INDEX IF NOT EXISTS bot_shared_channel_deliveries_message ON bot_shared_channel_deliveries(message_id,created_at,id);
CREATE INDEX IF NOT EXISTS bot_shared_channel_deliveries_channel ON bot_shared_channel_deliveries(channel_id,created_at,id);
CREATE INDEX IF NOT EXISTS bot_shared_channel_deliveries_bot_status ON bot_shared_channel_deliveries(bot_id,status);
CREATE INDEX IF NOT EXISTS bot_activity_model_switch ON bot_activity(id DESC) WHERE kind='model-switch';
CREATE INDEX IF NOT EXISTS bots_project ON bots(project_id);

CREATE INDEX IF NOT EXISTS sessions_project ON sessions(project_id,updated_at DESC);
CREATE INDEX IF NOT EXISTS sessions_provider_resume ON sessions(provider,resume_id,updated_at DESC) WHERE resume_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS sessions_limit_resume ON sessions(limited_until) WHERE resume_at_reset=1 AND limited_until IS NOT NULL AND archived=0 AND draft=0;
CREATE INDEX IF NOT EXISTS sessions_active_status ON sessions(status) WHERE status IN ('running','waiting');
CREATE INDEX IF NOT EXISTS sessions_worktree ON sessions(worktree_path) WHERE worktree_path IS NOT NULL;
CREATE INDEX IF NOT EXISTS sessions_draft ON sessions(id) WHERE draft=1;
CREATE INDEX IF NOT EXISTS sessions_archived ON sessions(id) WHERE archived=1;
CREATE INDEX IF NOT EXISTS sessions_active_goal ON sessions(id) WHERE json_valid(goal_state) AND json_extract(goal_state,'$.status')='active';
CREATE INDEX IF NOT EXISTS sessions_remote_pending ON sessions(id) WHERE remote_device IS NOT NULL AND remote_session IS NULL;
CREATE INDEX IF NOT EXISTS messages_user_activity ON messages(created_at,session_id) WHERE role='user';
CREATE INDEX IF NOT EXISTS messages_session_conversation ON messages(session_id,id) WHERE role IN ('user','assistant');
CREATE INDEX IF NOT EXISTS messages_remote_cut ON messages(session_id,id) WHERE remote_cut IS NOT NULL;
CREATE INDEX IF NOT EXISTS architect_requests_worker ON architect_requests(worker_id);
CREATE INDEX IF NOT EXISTS turn_changes_retained_bytes ON turn_changes(created_at,id,diff_bytes) WHERE diff_bytes > 0;
CREATE INDEX IF NOT EXISTS message_attachments_moodboard ON message_attachments(moodboard_id) WHERE moodboard_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS message_attachments_moodboard_image ON message_attachments(moodboard_image_id) WHERE moodboard_image_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS task_schedules_creator ON task_schedules(created_by_session) WHERE created_by_session IS NOT NULL;
CREATE TABLE IF NOT EXISTS task_model_runs (
    turn_message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    harness TEXT NOT NULL,
    requested_model TEXT NOT NULL,
    requested_effort TEXT,
    reported_model TEXT
);

