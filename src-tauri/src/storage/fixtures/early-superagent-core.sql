CREATE TABLE IF NOT EXISTS sa_orchestrations (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  coordinator_bot_id TEXT NOT NULL,
  worker_bot_id TEXT NOT NULL,
  project_id TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
  policy_revision INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sa_tickets (
  id TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES sa_orchestrations(id) ON DELETE RESTRICT,
  request_key TEXT NOT NULL,
  objective TEXT NOT NULL,
  actor TEXT NOT NULL,
  source TEXT NOT NULL CHECK(source='manual'),
  project_id TEXT NOT NULL,
  worker_bot_id TEXT NOT NULL,
  policy_revision INTEGER NOT NULL,
  state TEXT NOT NULL CHECK(state IN ('queued','running','waiting_approval','waiting_review','blocked','completed','failed','stopped','interrupted','inconclusive')),
  revision INTEGER NOT NULL DEFAULT 0,
  active_assignment_id TEXT,
  evidence TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  UNIQUE(orchestration_id,request_key)
);
CREATE TABLE IF NOT EXISTS sa_mandates (
  ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
  actor TEXT NOT NULL,
  authorization_id TEXT NOT NULL,
  policy_revision INTEGER NOT NULL,
  project_id TEXT NOT NULL,
  expires_at INTEGER NOT NULL,
  revoked INTEGER NOT NULL DEFAULT 0 CHECK(revoked IN (0,1)),
  allowed_tools TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(allowed_tools)),
  allowed_side_effects INTEGER NOT NULL DEFAULT 0 CHECK(allowed_side_effects IN (0,1)),
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sa_assignments (
  id TEXT PRIMARY KEY,
  ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
  bot_id TEXT NOT NULL,
  session_id TEXT NOT NULL UNIQUE,
  state TEXT NOT NULL CHECK(state IN ('running','finished','failed','stopped','interrupted')),
  attempt INTEGER NOT NULL CHECK(attempt > 0),
  result TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  UNIQUE(ticket_id,attempt)
);
CREATE UNIQUE INDEX IF NOT EXISTS sa_one_live_assignment_per_bot
  ON sa_assignments(bot_id) WHERE state='running';
CREATE INDEX IF NOT EXISTS sa_assignment_ticket ON sa_assignments(ticket_id,created_at);
CREATE TABLE IF NOT EXISTS sa_audit (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
  kind TEXT NOT NULL,
  detail TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS sa_audit_ticket ON sa_audit(ticket_id,id);
