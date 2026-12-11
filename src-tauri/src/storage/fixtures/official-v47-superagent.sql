-- Frozen SuperAgent domain DDL: ginmp8/pandacode-extended@6643edfd204c30ab1df7152adc8ddad394ad2643.
-- superagent.rs: SCHEMA and PROJECT_LEASE; events.rs: SCHEMA, THREAD_LINK_SCHEMA,
-- CHECK_RESULT_SCHEMA; effects.rs: SCHEMA; roster.rs: SCHEMA, TICKET_PROFILE_SCHEMA.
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
CREATE TABLE IF NOT EXISTS sa_council_targets (
  ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
  assignment_id TEXT NOT NULL REFERENCES sa_assignments(id) ON DELETE RESTRICT,
  session_id TEXT NOT NULL,
  ticket_revision INTEGER NOT NULL,
  policy_revision INTEGER NOT NULL,
  artifact_sha256 TEXT NOT NULL,
  council_since INTEGER NOT NULL,
  council_generation INTEGER NOT NULL,
  council_config_sha256 TEXT NOT NULL,
  bound_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sa_audit (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
  kind TEXT NOT NULL,
  detail TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS sa_audit_ticket ON sa_audit(ticket_id,id);
CREATE TRIGGER IF NOT EXISTS sa_project_lease_insert
 BEFORE INSERT ON sa_assignments
 WHEN NEW.state='running' AND EXISTS(
   SELECT 1 FROM sa_assignments a
   JOIN sa_tickets previous ON previous.id=a.ticket_id
   JOIN sa_tickets incoming ON incoming.id=NEW.ticket_id
   LEFT JOIN sessions previous_session ON previous_session.id=a.session_id
   LEFT JOIN sessions incoming_session ON incoming_session.id=NEW.session_id
   WHERE a.state='running' AND (
     previous.project_id=incoming.project_id
     OR previous.project_id=incoming_session.project_id
     OR previous_session.project_id=incoming.project_id
     OR previous_session.project_id=incoming_session.project_id
     OR previous_session.id IS NULL OR incoming_session.id IS NULL
     OR EXISTS(SELECT 1 FROM projects old_checkout,projects new_checkout
               WHERE old_checkout.id IN (previous.project_id,previous_session.project_id)
                 AND new_checkout.id IN (incoming.project_id,incoming_session.project_id)
                 AND old_checkout.path=new_checkout.path)
   )
 )
 BEGIN SELECT RAISE(ABORT,'SuperAgent project already has an active assignment'); END;
CREATE TRIGGER IF NOT EXISTS sa_project_lease_update
 BEFORE UPDATE OF state ON sa_assignments
 WHEN NEW.state='running' AND EXISTS(
   SELECT 1 FROM sa_assignments a
   JOIN sa_tickets previous ON previous.id=a.ticket_id
   JOIN sa_tickets incoming ON incoming.id=NEW.ticket_id
   LEFT JOIN sessions previous_session ON previous_session.id=a.session_id
   LEFT JOIN sessions incoming_session ON incoming_session.id=NEW.session_id
   WHERE a.id<>NEW.id AND a.state='running' AND (
     previous.project_id=incoming.project_id
     OR previous.project_id=incoming_session.project_id
     OR previous_session.project_id=incoming.project_id
     OR previous_session.project_id=incoming_session.project_id
     OR previous_session.id IS NULL OR incoming_session.id IS NULL
     OR EXISTS(SELECT 1 FROM projects old_checkout,projects new_checkout
               WHERE old_checkout.id IN (previous.project_id,previous_session.project_id)
                 AND new_checkout.id IN (incoming.project_id,incoming_session.project_id)
                 AND old_checkout.path=new_checkout.path)
   )
 )
 BEGIN SELECT RAISE(ABORT,'SuperAgent project already has an active assignment'); END;
CREATE TABLE IF NOT EXISTS sa_event_sources (
  id TEXT PRIMARY KEY,
  orchestration_id TEXT NOT NULL REFERENCES sa_orchestrations(id) ON DELETE RESTRICT,
  repository TEXT NOT NULL,
  actor_filter TEXT NOT NULL,
  event_kind TEXT NOT NULL,
  mode TEXT NOT NULL DEFAULT 'off' CHECK(mode IN ('off','observe')),
  policy_revision INTEGER NOT NULL DEFAULT 1,
  last_sequence INTEGER NOT NULL DEFAULT 0 CHECK(last_sequence>=0),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  UNIQUE(orchestration_id,repository,actor_filter,event_kind)
);
CREATE TABLE IF NOT EXISTS sa_event_decisions (
  source_id TEXT NOT NULL REFERENCES sa_event_sources(id) ON DELETE RESTRICT,
  delivery_id TEXT NOT NULL,
  repository TEXT NOT NULL,
  actor TEXT NOT NULL,
  event_kind TEXT NOT NULL,
  subject_key TEXT NOT NULL,
  sequence INTEGER NOT NULL CHECK(sequence>0),
  decision TEXT NOT NULL CHECK(decision IN ('ignored_off','ignored_filter',
    'ignored_stale','observed_permitted')),
  policy_revision INTEGER NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY(source_id,delivery_id)
);
CREATE INDEX IF NOT EXISTS sa_event_decisions_source_cursor
  ON sa_event_decisions(source_id,sequence);
CREATE TABLE IF NOT EXISTS sa_source_thread_links (
  source_id TEXT NOT NULL REFERENCES sa_event_sources(id) ON DELETE RESTRICT,
  subject_key TEXT NOT NULL,
  ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
  created_at INTEGER NOT NULL,
  PRIMARY KEY(source_id,subject_key)
);
CREATE INDEX IF NOT EXISTS sa_thread_links_ticket
  ON sa_source_thread_links(ticket_id,created_at);
CREATE TABLE IF NOT EXISTS sa_effect_receipts (
 ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 effect_key TEXT NOT NULL,
 payload_sha256 TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('pending','uncertain','applied')),
 created_at INTEGER NOT NULL,
 updated_at INTEGER NOT NULL,
 PRIMARY KEY(ticket_id,effect_key)
);
CREATE INDEX IF NOT EXISTS sa_effect_unresolved ON sa_effect_receipts(ticket_id,state)
 WHERE state!='applied';
CREATE TABLE IF NOT EXISTS sa_team_roles(
    orchestration_id TEXT NOT NULL REFERENCES sa_orchestrations(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK(role IN ('worker','reviewer')),
    position INTEGER NOT NULL CHECK(position >= 0),
    bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE RESTRICT,
    PRIMARY KEY(orchestration_id,role,position),
    UNIQUE(orchestration_id,bot_id)
);
CREATE INDEX IF NOT EXISTS sa_team_roles_bot ON sa_team_roles(bot_id);
CREATE TABLE IF NOT EXISTS sa_check_run_results (
  source_id TEXT NOT NULL,
  delivery_id TEXT NOT NULL,
  conclusion TEXT NOT NULL CHECK(conclusion IN (
    'success','failure','neutral','cancelled','skipped','timed_out','action_required'
  )),
  head_sha TEXT NOT NULL CHECK(length(head_sha)=40),
  completed_at INTEGER NOT NULL CHECK(completed_at>0),
  PRIMARY KEY(source_id,delivery_id),
  FOREIGN KEY(source_id,delivery_id)
    REFERENCES sa_event_decisions(source_id,delivery_id) ON DELETE RESTRICT
);
CREATE TABLE IF NOT EXISTS sa_ticket_profiles(
    ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
    policy_revision INTEGER NOT NULL CHECK(policy_revision > 0),
    profiles_json TEXT NOT NULL CHECK(json_valid(profiles_json)),
    captured_at INTEGER NOT NULL
);
