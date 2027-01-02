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
