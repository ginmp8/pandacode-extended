-- Test fixture: apply to stock-v25.sql (stock schema v25 at 0b483ec8b91ca092cf926b1650d1d49b5f26be01).
-- v26–v29: storage.rs and bots.rs SCHEMA, aicodeking/pandacode@fe8b16bfbe143cdf401a1e022383881ca9cdaa02.
ALTER TABLE sessions ADD COLUMN remote_device TEXT;
ALTER TABLE sessions ADD COLUMN remote_session TEXT;
ALTER TABLE sessions ADD COLUMN remote_synced_id INTEGER NOT NULL DEFAULT 0;
CREATE UNIQUE INDEX IF NOT EXISTS sessions_remote ON sessions(remote_device,remote_session) WHERE remote_session IS NOT NULL;
PRAGMA user_version=26;
ALTER TABLE sessions ADD COLUMN cloud TEXT CHECK(cloud IS NULL OR json_valid(cloud));
PRAGMA user_version=27;
ALTER TABLE bots ADD COLUMN soul TEXT NOT NULL DEFAULT '';
PRAGMA user_version=28;
ALTER TABLE bots ADD COLUMN skills TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(skills));
ALTER TABLE bots ADD COLUMN mcp TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(mcp));

CREATE TABLE IF NOT EXISTS bots(
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  role TEXT NOT NULL DEFAULT '',
  instructions TEXT NOT NULL DEFAULT '',
  goals TEXT NOT NULL DEFAULT '',
  soul TEXT NOT NULL DEFAULT '',
  avatar TEXT NOT NULL DEFAULT '',
  project_id TEXT NOT NULL REFERENCES projects(id),
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  mode TEXT NOT NULL,
  heartbeat_minutes INTEGER NOT NULL DEFAULT 0 CHECK(heartbeat_minutes >= 0),
  next_heartbeat_at INTEGER,
  paused INTEGER NOT NULL DEFAULT 0 CHECK(paused IN (0,1)),
  memory_version INTEGER NOT NULL DEFAULT 0,
  notify_channel_id TEXT,
  notify_thread TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  skills TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(skills)),
  mcp TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(mcp)));
CREATE TABLE IF NOT EXISTS bot_memories(
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  content TEXT NOT NULL,
  source TEXT NOT NULL CHECK(source IN ('user','bot')),
  created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS bot_memories_bot ON bot_memories(bot_id,created_at);
CREATE TABLE IF NOT EXISTS bot_threads(
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  channel_id TEXT NOT NULL,
  external_id TEXT NOT NULL,
  session_id TEXT NOT NULL UNIQUE REFERENCES sessions(id) ON DELETE CASCADE,
  brief_version INTEGER NOT NULL DEFAULT -1,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY(bot_id,channel_id,external_id));
CREATE TABLE IF NOT EXISTS bot_activity(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  summary TEXT NOT NULL,
  detail TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(detail)),
  at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS bot_activity_bot ON bot_activity(bot_id,id);
CREATE TABLE IF NOT EXISTS bot_schedules(
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  title TEXT NOT NULL,
  prompt TEXT NOT NULL,
  kind TEXT NOT NULL CHECK(kind IN ('once','interval','daily','weekdays')),
  interval_minutes INTEGER,
  time_of_day TEXT,
  next_run_at INTEGER,
  last_run_at INTEGER,
  enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
  created_by TEXT NOT NULL CHECK(created_by IN ('user','bot')),
  created_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS bot_schedules_due ON bot_schedules(enabled,next_run_at);
CREATE TABLE IF NOT EXISTS bot_channels(
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK(kind IN ('web','telegram','slack','discord','whatsapp')),
  label TEXT NOT NULL DEFAULT '',
  config TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(config)),
  enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
  status TEXT NOT NULL DEFAULT '',
  secret_names TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(secret_names)),
  web_token TEXT,
  created_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS bot_pairings(
  channel_id TEXT NOT NULL REFERENCES bot_channels(id) ON DELETE CASCADE,
  sender_id TEXT NOT NULL,
  sender_name TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL CHECK(status IN ('pending','approved','blocked')),
  code TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY(channel_id,sender_id));
CREATE TABLE IF NOT EXISTS bot_tasks(
  session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  brief_version INTEGER NOT NULL DEFAULT -1);
CREATE TABLE IF NOT EXISTS bot_rules(
  id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  pattern TEXT NOT NULL,
  decision TEXT NOT NULL CHECK(decision IN ('allow','ask','deny')),
  created_at INTEGER NOT NULL);
PRAGMA user_version=29;
