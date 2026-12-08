//! Durable, explicit local-operator dispatch intents consumed only by the live
//! headless host. A request is not a grant, assignment, provider receipt, or
//! Council verdict. Admission and consumption share the existing native
//! Assignment transaction; a committed reservation is never automatically replayed.
use super::{configuration, effects, get_ticket, open_headless_transition_store, Ticket};
#[cfg(test)]
use super::mandate;
use crate::{storage::{self, Store}, Result};
use rusqlite::{params, OptionalExtension, Transaction};
use sha2::{Digest,Sha256};

const MAX_REQUEST_AGE_MS: i64 = 5 * 60 * 1000;
const MAX_DISPATCH_SLOTS: i64 = 200;
const OBSERVED_INITIAL_KEY: &str = "source-create.initial";
const MANUAL_INITIAL_KEY: &str = "manual-create.initial";

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_headless_dispatch_requests (
    id TEXT PRIMARY KEY,
    ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
    request_key TEXT NOT NULL,
    expected_revision INTEGER NOT NULL CHECK(expected_revision >= 0),
    kind TEXT NOT NULL CHECK(kind IN ('retry','coordinated')),
    state TEXT NOT NULL CHECK(state IN ('pending','admitted','rejected')),
    assignment_id TEXT UNIQUE REFERENCES sa_assignments(id) ON DELETE RESTRICT,
    rejection TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE(ticket_id,request_key),
    CHECK((state='admitted')=(assignment_id IS NOT NULL)),
    CHECK((state='rejected')=(rejection IS NOT NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS sa_headless_dispatch_pending_ticket
    ON sa_headless_dispatch_requests(ticket_id) WHERE state='pending';
CREATE INDEX IF NOT EXISTS sa_headless_dispatch_pending_order
    ON sa_headless_dispatch_requests(created_at,id) WHERE state='pending';
";

/// Explicit opt-in to continue the exact reviewed plan after each separate
/// human acceptance. No historical request inherits this authority.
pub(crate) const PLAN_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_headless_plan_dispatch (
 request_id TEXT PRIMARY KEY REFERENCES sa_headless_dispatch_requests(id) ON DELETE RESTRICT,
 plan_sha256 TEXT NOT NULL CHECK(length(plan_sha256)=64),
 previous_request_id TEXT UNIQUE REFERENCES sa_headless_plan_dispatch(request_id) ON DELETE RESTRICT,
 CHECK(previous_request_id IS NULL OR previous_request_id<>request_id)
);
CREATE TRIGGER IF NOT EXISTS sa_headless_plan_dispatch_immutable_update
 BEFORE UPDATE ON sa_headless_plan_dispatch
 BEGIN SELECT RAISE(ABORT,'Plan dispatch authorization is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_headless_plan_dispatch_immutable_delete
 BEFORE DELETE ON sa_headless_plan_dispatch
 BEGIN SELECT RAISE(ABORT,'Plan dispatch authorization is immutable'); END;
";

/// An explicit Desktop authorization is distinct from a CLI-only intent.
/// A continuation inherits this immutable marker, never ambient host authority.
pub(crate) const DESKTOP_PLAN_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_desktop_plan_dispatch (
 request_id TEXT PRIMARY KEY REFERENCES sa_headless_plan_dispatch(request_id) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS sa_desktop_plan_dispatch_immutable_update
 BEFORE UPDATE ON sa_desktop_plan_dispatch
 BEGIN SELECT RAISE(ABORT,'Desktop plan authorization is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_desktop_plan_dispatch_immutable_delete
 BEFORE DELETE ON sa_desktop_plan_dispatch
 BEGIN SELECT RAISE(ABORT,'Desktop plan authorization is immutable'); END;
";

/// Initial observed Demand authorization is not a reviewed WorkItem plan.
/// Keep its immutable host marker separate from the legacy plan-only FK.
pub(crate) const DESKTOP_SOURCE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_desktop_source_dispatch (
 request_id TEXT PRIMARY KEY REFERENCES sa_headless_dispatch_requests(id) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS sa_desktop_source_dispatch_validate
 BEFORE INSERT ON sa_desktop_source_dispatch
 WHEN NOT EXISTS(
   SELECT 1 FROM sa_headless_dispatch_requests r
   JOIN sa_audit a ON a.ticket_id=r.ticket_id
     AND a.kind='source_dispatch_authorized' AND a.detail=r.id
   WHERE r.id=NEW.request_id AND r.request_key='source-create.initial'
     AND r.state='pending'
 )
 BEGIN SELECT RAISE(ABORT,'Desktop source authorization requires its initial receipt'); END;
CREATE TRIGGER IF NOT EXISTS sa_desktop_source_dispatch_immutable_update
 BEFORE UPDATE ON sa_desktop_source_dispatch
 BEGIN SELECT RAISE(ABORT,'Desktop source authorization is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_desktop_source_dispatch_immutable_delete
 BEFORE DELETE ON sa_desktop_source_dispatch
 BEGIN SELECT RAISE(ABORT,'Desktop source authorization is immutable'); END;
";

/// Manual intake has its own immutable Desktop host authorization.
pub(crate) const DESKTOP_MANUAL_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_desktop_manual_dispatch (
 request_id TEXT PRIMARY KEY REFERENCES sa_headless_dispatch_requests(id) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS sa_desktop_manual_dispatch_validate
 BEFORE INSERT ON sa_desktop_manual_dispatch
 WHEN NOT EXISTS(
   SELECT 1 FROM sa_headless_dispatch_requests r
   JOIN sa_audit a ON a.ticket_id=r.ticket_id
     AND a.kind='manual_dispatch_authorized' AND a.detail=r.id
   WHERE r.id=NEW.request_id AND r.request_key='manual-create.initial'
     AND r.state='pending'
 )
 BEGIN SELECT RAISE(ABORT,'Desktop manual authorization requires its initial receipt'); END;
CREATE TRIGGER IF NOT EXISTS sa_desktop_manual_dispatch_immutable_update
 BEFORE UPDATE ON sa_desktop_manual_dispatch
 BEGIN SELECT RAISE(ABORT,'Desktop manual authorization is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_desktop_manual_dispatch_immutable_delete
 BEFORE DELETE ON sa_desktop_manual_dispatch
 BEGIN SELECT RAISE(ABORT,'Desktop manual authorization is immutable'); END;
";

/// Immutable local-user authorization for exactly one selected read-only
/// continuation from the initial native Coordinator. Legacy Demands have no row.
pub(crate) const COORDINATOR_CONTINUATION_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_coordinator_continuation_opt_in (
 ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 initial_request_id TEXT NOT NULL UNIQUE REFERENCES sa_desktop_manual_dispatch(request_id) ON DELETE RESTRICT,
 worker_bot_id TEXT NOT NULL,
 authorization_id TEXT NOT NULL
);
CREATE TRIGGER IF NOT EXISTS sa_coordinator_continuation_immutable_update
 BEFORE UPDATE ON sa_coordinator_continuation_opt_in
 BEGIN SELECT RAISE(ABORT,'Coordinator continuation authorization is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_coordinator_continuation_immutable_delete
 BEFORE DELETE ON sa_coordinator_continuation_opt_in
 BEGIN SELECT RAISE(ABORT,'Coordinator continuation authorization is immutable'); END;
";

/// V73: retain legacy Desktop receipts and migrate their exact authority.
/// New authorizations bind the original dispatch host explicitly.
pub(crate) const NATIVE_COORDINATOR_CONTINUATION_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_native_coordinator_continuation (
 ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 initial_request_id TEXT NOT NULL UNIQUE REFERENCES sa_headless_dispatch_requests(id) ON DELETE RESTRICT,
 worker_bot_id TEXT NOT NULL,
 authorization_id TEXT NOT NULL,
 desktop_allowed INTEGER NOT NULL CHECK(desktop_allowed IN (0,1))
);
INSERT OR IGNORE INTO sa_native_coordinator_continuation(ticket_id,initial_request_id,worker_bot_id,authorization_id,desktop_allowed)
 SELECT ticket_id,initial_request_id,worker_bot_id,authorization_id,1 FROM sa_coordinator_continuation_opt_in;
CREATE TRIGGER IF NOT EXISTS sa_native_coordinator_continuation_immutable_update
 BEFORE UPDATE ON sa_native_coordinator_continuation
 BEGIN SELECT RAISE(ABORT,'Coordinator continuation authorization is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_native_coordinator_continuation_immutable_delete
 BEFORE DELETE ON sa_native_coordinator_continuation
 BEGIN SELECT RAISE(ABORT,'Coordinator continuation authorization is immutable'); END;
";

const COORDINATOR_NEXT_PREFIX: &str = "coordinator-next.";

pub(super) fn coordinator_continuation_opted_in(store: &Store, ticket_id: &str) -> Result<bool> {
    store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_native_coordinator_continuation WHERE ticket_id=?1)",
        [ticket_id], |row| row.get(0),
    ).map_err(|e| e.to_string())
}

/// Called only in the original trusted manual intake transaction.
pub(super) fn authorize_coordinator_continuation(
    store: &Store, tx: &Transaction<'_>, ticket: &Ticket, desktop_allowed: bool,
    observed: bool,
) -> Result<()> {
    if observed && !desktop_allowed {
        return Err("Observed continuation is Desktop-only.".into());
    }
    let initial = (if observed { initial_observed_request(store, &ticket.id)? }
        else { initial_manual_request(store, &ticket.id)? })
        .ok_or("Coordinator continuation requires its original authorized request.")?;
    if observed { require_current_initial_source_dispatch(tx, &initial, ticket)?; }
    let changed = tx.execute(
        "INSERT INTO sa_native_coordinator_continuation(ticket_id,initial_request_id,worker_bot_id,authorization_id,desktop_allowed)
         SELECT t.id,r.id,t.worker_bot_id,m.authorization_id,?3
         FROM sa_tickets t JOIN sa_mandates m ON m.ticket_id=t.id
         JOIN sa_headless_dispatch_requests r ON r.ticket_id=t.id
         LEFT JOIN sa_desktop_manual_dispatch desktop ON desktop.request_id=r.id
         LEFT JOIN sa_desktop_source_dispatch source ON source.request_id=r.id
         WHERE (CASE WHEN ?4='source-create.initial' THEN source.request_id IS NOT NULL
                     ELSE desktop.request_id IS NOT NULL END)=?3
           AND t.id=?1 AND r.id=?2 AND r.state='pending' AND r.kind='retry'
           AND r.request_key=?4 AND r.expected_revision=t.revision
           AND t.state='blocked' AND t.actor='local-user' AND m.actor=t.actor
           AND m.revoked=0 AND m.allowed_tools='[]' AND m.allowed_side_effects=0
           AND EXISTS(SELECT 1 FROM sa_audit a WHERE a.ticket_id=t.id AND a.kind='coordinator_staged')",
        params![ticket.id,initial.id,desktop_allowed,if observed { OBSERVED_INITIAL_KEY } else { MANUAL_INITIAL_KEY }],
    ).map_err(|e| e.to_string())?;
    if changed != 1 { return Err("Coordinator continuation has no trusted initial admission.".into()); }
    Ok(())
}

/// Preserve the original Desktop opt-in across its single explicit native
/// Coordinator launch retry, but only when the failed launch was never
/// claimed. This is not retry authority: the caller has already admitted
/// that exact retry under the existing native policy in an immediate
/// transaction. Reserve its continuation slot before committing admission.
pub(super) fn authorize_desktop_coordinator_retry(
    tx: &Transaction<'_>, ticket: &Ticket, assignment_id: &str, now: i64,
) -> Result<()> {
    let eligible: bool = tx.query_row(
        "SELECT EXISTS(
         SELECT 1 FROM sa_native_coordinator_continuation opt
         JOIN sa_tickets t ON t.id=opt.ticket_id AND t.worker_bot_id=opt.worker_bot_id
         JOIN sa_mandates m ON m.ticket_id=t.id AND m.authorization_id=opt.authorization_id
         JOIN sa_orchestrations o ON o.id=t.orchestration_id
         JOIN sa_headless_dispatch_requests initial ON initial.id=opt.initial_request_id AND initial.ticket_id=t.id
         JOIN sa_desktop_manual_dispatch desktop ON desktop.request_id=initial.id
         JOIN sa_assignments original ON original.id=initial.assignment_id AND original.ticket_id=t.id
         JOIN sa_assignments retry ON retry.id=t.active_assignment_id AND retry.ticket_id=t.id
         WHERE t.id=?1 AND opt.desktop_allowed=1 AND t.state='running' AND t.revision=?2+1
           AND initial.request_key='manual-create.initial' AND initial.kind='retry'
           AND initial.state='admitted' AND initial.expected_revision+2=?2
           AND original.attempt=1 AND original.bot_id=o.coordinator_bot_id AND original.state='failed'
           AND retry.id=?3 AND retry.attempt=2 AND retry.bot_id=original.bot_id AND retry.state='running'
           AND t.actor='local-user' AND m.actor=t.actor AND m.revoked=0 AND m.expires_at>?4
           AND m.allowed_tools='[]' AND m.allowed_side_effects=0 AND o.enabled=1
           AND t.policy_revision=m.policy_revision AND m.policy_revision=o.policy_revision
           AND t.project_id=m.project_id AND m.project_id=o.project_id
           AND EXISTS(SELECT 1 FROM sa_audit marker WHERE marker.ticket_id=t.id
                      AND marker.kind='manual_dispatch_authorized' AND marker.detail=initial.id)
           AND EXISTS(SELECT 1 FROM sa_audit proof WHERE proof.ticket_id=t.id
                      AND proof.kind='coordinator_retry_admitted' AND proof.detail=retry.id)
           AND EXISTS(SELECT 1 FROM sa_audit failure WHERE failure.ticket_id=t.id
                      AND failure.kind='launch_failed' AND failure.detail=original.result)
           AND NOT EXISTS(SELECT 1 FROM messages WHERE session_id=original.session_id)
           AND NOT EXISTS(SELECT 1 FROM sa_work_items w WHERE w.ticket_id=t.id)
           AND NOT EXISTS(SELECT 1 FROM sa_assignments other WHERE other.ticket_id=t.id
                          AND other.id<>original.id AND other.id<>retry.id))",
        params![ticket.id,ticket.revision,assignment_id,now], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !eligible { return Ok(()); }
    if dispatch_slots_used(tx, now)? >= MAX_DISPATCH_SLOTS {
        return Err("Native dispatch capacity is reserved; retry the Coordinator when a continuation slot is free.".into());
    }
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'coordinator_continuation_retry_authorized',?2,?3)",
        params![ticket.id,assignment_id,now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Derive one deterministic intent from the successful original Coordinator
/// or its explicitly admitted Desktop launch retry. The first launch must
/// remain attributable, and no Worker or WorkItem may have intervened.
fn coordinator_continuation_key(
    tx: &Transaction<'_>, ticket: &Ticket, new_assignment: Option<&str>,
) -> Result<String> {
    let origin: Option<(String,String,String,String)> = tx.query_row(
        "SELECT a.id,a.result,initial.id,initial.request_key
         FROM sa_native_coordinator_continuation opt
         JOIN sa_tickets t ON t.id=opt.ticket_id AND t.worker_bot_id=opt.worker_bot_id
         JOIN sa_mandates m ON m.ticket_id=t.id AND m.authorization_id=opt.authorization_id
         JOIN sa_orchestrations o ON o.id=t.orchestration_id
         JOIN sa_headless_dispatch_requests initial ON initial.id=opt.initial_request_id AND initial.ticket_id=t.id
         LEFT JOIN sa_desktop_manual_dispatch desktop ON desktop.request_id=initial.id
         LEFT JOIN sa_desktop_source_dispatch source ON source.request_id=initial.id
         JOIN sa_assignments original ON original.id=initial.assignment_id AND original.ticket_id=t.id
         JOIN sa_assignments a ON a.ticket_id=t.id AND a.bot_id=o.coordinator_bot_id
         WHERE t.id=?1 AND opt.desktop_allowed=1
           AND ((initial.request_key='manual-create.initial' AND desktop.request_id IS NOT NULL)
             OR (initial.request_key='source-create.initial' AND source.request_id IS NOT NULL
                 AND NOT EXISTS(SELECT 1 FROM sa_audit revoked WHERE revoked.ticket_id=t.id
                     AND revoked.kind='source_continuation_revoked')))
           AND initial.kind='retry' AND initial.state='admitted'
           AND original.bot_id=o.coordinator_bot_id AND original.attempt=1
           AND a.state='finished' AND length(trim(a.result))>0
           AND ((a.id=original.id AND initial.expected_revision+2=?2)
             OR (initial.request_key='manual-create.initial' AND a.attempt=2 AND original.state='failed' AND initial.expected_revision+4=?2
               AND EXISTS(SELECT 1 FROM sa_audit proof WHERE proof.ticket_id=t.id
                          AND proof.kind='coordinator_continuation_retry_authorized' AND proof.detail=a.id)
               AND EXISTS(SELECT 1 FROM sa_audit failure WHERE failure.ticket_id=t.id
                          AND failure.kind='launch_failed' AND failure.detail=original.result)
               AND NOT EXISTS(SELECT 1 FROM messages WHERE session_id=original.session_id)))
           AND t.actor='local-user' AND m.actor=t.actor AND m.revoked=0
           AND m.allowed_tools='[]' AND m.allowed_side_effects=0
           AND t.policy_revision=m.policy_revision AND m.policy_revision=o.policy_revision
           AND t.project_id=m.project_id AND m.project_id=o.project_id AND o.enabled=1
           AND EXISTS(SELECT 1 FROM sa_audit proof WHERE proof.ticket_id=t.id
                      AND proof.kind='coordinator_planned' AND proof.detail='queued')
           AND EXISTS(SELECT 1 FROM sa_audit marker WHERE marker.ticket_id=t.id
                      AND marker.kind=CASE initial.request_key WHEN 'source-create.initial'
                          THEN 'source_dispatch_authorized' ELSE 'manual_dispatch_authorized' END
                      AND marker.detail=initial.id)
           AND NOT EXISTS(SELECT 1 FROM sa_work_items w WHERE w.ticket_id=t.id)
           AND NOT EXISTS(SELECT 1 FROM sa_assignments other WHERE other.ticket_id=t.id
                 AND other.id<>a.id AND other.id<>original.id AND (?3 IS NULL OR other.id<>?3))
           AND (?3 IS NULL OR EXISTS(SELECT 1 FROM sa_assignments worker
                 WHERE worker.id=?3 AND worker.ticket_id=t.id AND worker.bot_id=opt.worker_bot_id
                   AND worker.attempt=a.attempt+1 AND worker.state='running'))",
        params![ticket.id,ticket.revision,new_assignment], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)),
    ).optional().map_err(|e| e.to_string())?;
    let (assignment, evidence, initial_id, initial_key) = origin.ok_or("Original Coordinator continuation authority changed.")?;
    if initial_key == OBSERVED_INITIAL_KEY {
        let initial = tx.query_row(&format!("{SELECT} WHERE id=?1"), [&initial_id], row)
            .map_err(|e| e.to_string())?;
        require_current_initial_source_dispatch(tx, &initial, ticket)?;
    }
    if ticket.evidence.as_deref() != Some(evidence.as_str()) || super::structured_coordinator_advice(&evidence) {
        return Err("Coordinator continuation requires exact original unstructured advice.".into());
    }
    let mut hash = Sha256::new();
    hash.update(assignment.as_bytes());
    hash.update([0u8]);
    hash.update(evidence.as_bytes());
    Ok(format!("{COORDINATOR_NEXT_PREFIX}{:x}", hash.finalize()))
}

pub(super) fn enqueue_coordinator_continuation(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str, now: i64,
) -> Result<()> {
    let ticket = get_ticket(store, ticket_id)?;
    let key = coordinator_continuation_key(tx, &ticket, None)?;
    let request = enqueue_in_transaction(store, tx, ticket_id, ticket.revision, &key, now, Some(ticket_id))?;
    if request.state != "pending" { return Err("Coordinator continuation already settled.".into()); }
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'coordinator_continuation_queued',?2,?3)",
        params![ticket_id,request.id,now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Database-local pause authority shared by Desktop and detached hosts.
/// NULL is the legacy state: use the existing local feature control until
/// the first explicit pause/resume operation records a durable decision.
pub(crate) const PAUSE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_global_pause (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 paused INTEGER CHECK(paused IN (0,1))
);
INSERT OR IGNORE INTO sa_global_pause(singleton,paused) VALUES(1,NULL);
";

fn pause_state(db: &rusqlite::Connection) -> Result<Option<bool>> {
    db.query_row("SELECT paused FROM sa_global_pause WHERE singleton=1", [],
        |row| row.get(0)).map_err(|e| e.to_string())
}

fn global_pause_on(db: &rusqlite::Connection) -> Result<bool> {
    Ok(pause_state(db)?.unwrap_or_else(|| crate::feature_controls::get().bots_paused))
}

pub(super) fn globally_paused(store: &Store) -> Result<bool> {
    global_pause_on(&store.db)
}

fn set_pause_state(db: &rusqlite::Connection, paused: bool) -> Result<()> {
    let changed = db.execute("UPDATE sa_global_pause SET paused=?1 WHERE singleton=1",
        [paused]).map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("SuperAgent global pause authority is missing.".into());
    }
    Ok(())
}

/// Persist the native fence even when the ordinary settings write fails.
/// The local settings callback is serialized with peer resume operations.
pub(crate) fn persist_global_pause<T>(store: &Store, persist: impl FnOnce() -> Result<T>) -> Result<T> {
    let tx = Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    set_pause_state(&tx, true)?;
    let result = persist();
    tx.commit().map_err(|e| e.to_string())?;
    result
}

/// A fast resume cannot resurrect a running pre-pause assignment. Complete
/// the audited retirement before clearing the shared fence; failures leave
/// the original pause visible to every connection.
pub(crate) fn resume_global_pause<T>(store: &Store, resume: impl FnOnce() -> Result<T>) -> Result<T> {
    let tx = Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    if global_pause_on(&tx)? {
        retire_pause_authority(&tx)?;
    }
    let result = resume()?;
    set_pause_state(&tx, false)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DispatchRequest {
    pub(super) id: String,
    pub(super) ticket_id: String,
    pub(super) request_key: String,
    pub(super) expected_revision: i64,
    pub(super) kind: String,
    pub(super) state: String,
    assignment_id: Option<String>,
    pub(super) rejection: Option<String>,
    created_at: i64,
}

const SELECT: &str = "SELECT id,ticket_id,request_key,expected_revision,kind,state,
    assignment_id,rejection,created_at FROM sa_headless_dispatch_requests";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DispatchRequest> {
    Ok(DispatchRequest {
        id: r.get(0)?, ticket_id: r.get(1)?, request_key: r.get(2)?,
        expected_revision: r.get(3)?, kind: r.get(4)?, state: r.get(5)?,
        assignment_id: r.get(6)?, rejection: r.get(7)?, created_at: r.get(8)?,
    })
}

fn by_key(store: &Store, ticket_id: &str, key: &str) -> Result<Option<DispatchRequest>> {
    store.db.query_row(&format!("{SELECT} WHERE ticket_id=?1 AND request_key=?2"),
        params![ticket_id,key], row).optional().map_err(|e| e.to_string())
}

/// The combined intake marker binds one original native queue receipt. A
/// stage-only or historical manual request cannot acquire this authorization
/// by replaying its admission key.
pub(super) fn initial_observed_request(store: &Store, ticket_id: &str) -> Result<Option<DispatchRequest>> {
    let marker: Option<String> = store.db.query_row(
        "SELECT detail FROM sa_audit WHERE ticket_id=?1 AND kind='source_dispatch_authorized'
         ORDER BY id LIMIT 1",
        [ticket_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let Some(id) = marker else {
        if by_key(store, ticket_id, OBSERVED_INITIAL_KEY)?.is_some() {
            return Err("Observed Demand dispatch authorization receipt missing.".into());
        }
        return Ok(None);
    };
    let request = by_key(store, ticket_id, OBSERVED_INITIAL_KEY)?
        .ok_or("Observed Demand dispatch receipt missing.")?;
    if request.id != id {
        return Err("Observed Demand dispatch receipt identity changed.".into());
    }
    Ok(Some(request))
}

/// Only the fresh native observed-receipt admission may call this inside
/// its Ticket transaction. No queue request or marker can commit alone.
pub(super) fn enqueue_initial_observed(
    store: &Store, tx: &Transaction<'_>, ticket: &Ticket, desktop: bool,
) -> Result<()> {
    if by_key(store, &ticket.id, OBSERVED_INITIAL_KEY)?.is_some() {
        return Err("Observed Demand initial dispatch already exists.".into());
    }
    let now = storage::now();
    let request = enqueue_in_transaction(
        store, tx, &ticket.id, ticket.revision, OBSERVED_INITIAL_KEY, now, None,
    )?;
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,'source_dispatch_authorized',?2,?3)",
        params![&ticket.id,&request.id,now],
    ).map_err(|e| e.to_string())?;
    if desktop {
        tx.execute("INSERT INTO sa_desktop_source_dispatch(request_id) VALUES(?1)",
            [&request.id]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Only the original combined local request owns this marker. A later
/// independently authorized dispatch must never be mistaken for initial intake.
pub(super) fn initial_manual_request(store: &Store, ticket_id: &str) -> Result<Option<DispatchRequest>> {
    let marker: Option<String> = store.db.query_row(
        "SELECT detail FROM sa_audit WHERE ticket_id=?1 AND kind='manual_dispatch_authorized'
         ORDER BY id LIMIT 1",
        [ticket_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let Some(id) = marker else {
        if by_key(store, ticket_id, MANUAL_INITIAL_KEY)?.is_some() {
            return Err("Manual Demand dispatch authorization receipt missing.".into());
        }
        return Ok(None);
    };
    let request = by_key(store, ticket_id, MANUAL_INITIAL_KEY)?
        .ok_or("Manual Demand initial dispatch receipt missing.")?;
    if request.id != id {
        return Err("Manual Demand initial dispatch receipt identity changed.".into());
    }
    Ok(Some(request))
}

/// Called only inside the fresh manual Ticket admission transaction.
/// Capacity failure or a failed audit insertion rolls back the entire intake.
pub(super) fn enqueue_initial_manual(
    store: &Store, tx: &Transaction<'_>, ticket: &Ticket, desktop: bool,
) -> Result<()> {
    if by_key(store, &ticket.id, MANUAL_INITIAL_KEY)?.is_some() {
        return Err("Manual Demand initial dispatch already exists.".into());
    }
    let now = storage::now();
    let request = enqueue_in_transaction(
        store, tx, &ticket.id, ticket.revision, MANUAL_INITIAL_KEY, now, None,
    )?;
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,'manual_dispatch_authorized',?2,?3)",
        params![&ticket.id,&request.id,now],
    ).map_err(|e| e.to_string())?;
    if desktop {
        tx.execute("INSERT INTO sa_desktop_manual_dispatch(request_id) VALUES(?1)",
            [&request.id]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Read the single pending intent inside the Ticket snapshot transaction.
pub(super) fn pending_for_ticket(store: &Store, ticket_id: &str) -> Result<Option<DispatchRequest>> {
    store.db.query_row(&format!("{SELECT} WHERE ticket_id=?1 AND state='pending'"),
        [ticket_id], row).optional().map_err(|e| e.to_string())
}

/// Manual admission must not silently replace a live queued authorization.
/// The same immediate transaction serializes this check with consumption
/// and operator cancellation. Expired or stale intents cannot block a new
/// explicit admission; successful manual admission retires them atomically.
pub(super) fn require_no_live_pending(store: &Store, ticket: &Ticket) -> Result<()> {
    if pending_for_ticket(store, &ticket.id)?.is_some_and(|request|
        request.expected_revision == ticket.revision && is_current(&request, storage::now()))
    {
        return Err("Demand already has a pending dispatch; cancel it or wait for native admission.".into());
    }
    Ok(())
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 128
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'|b'.'))
}

/// Expired intents never reserved an Assignment. Settle their receipts and
/// audit together before counting pending capacity, even without a live
/// serve host. Never touch an admitted intent or refresh an old key's lifetime.
fn expire_pending(tx: &Transaction<'_>, ticket_id: Option<&str>, now: i64) -> Result<()> {
    let cutoff = now.saturating_sub(MAX_REQUEST_AGE_MS);
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         SELECT ticket_id,'headless_dispatch_rejected',
            'Dispatch request ' || id || ' rejected: expired or invalid creation time',?1
         FROM sa_headless_dispatch_requests
         WHERE (?3 IS NULL OR ticket_id=?3) AND state='pending'
           AND (created_at<=?2 OR created_at>?1 OR created_at<=0)",
        params![now,cutoff,ticket_id],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE sa_headless_dispatch_requests
         SET state='rejected',rejection='expired or invalid creation time',updated_at=?1
         WHERE (?3 IS NULL OR ticket_id=?3) AND state='pending'
           AND (created_at<=?2 OR created_at>?1 OR created_at<=0)",
        params![now,cutoff,ticket_id],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Retire expired, revision-stale and unauthorized intents at native host startup, after
/// Ticket recovery has revoked interrupted work. Never launch a provider or
/// change admitted receipts. A failed optional cleanup is rolled back as a
/// unit; later native admission still rejects obsolete authorizations.
pub(crate) fn recover_pending_after_restart(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("SAVEPOINT sa_dispatch_restart_maintenance")
        .map_err(|e| e.to_string())?;
    let now = storage::now();
    let maintenance = maintain_pending(tx, None, now);
    if maintenance.is_err() {
        tx.execute_batch("ROLLBACK TO sa_dispatch_restart_maintenance; RELEASE sa_dispatch_restart_maintenance")
            .map_err(|e| e.to_string())?;
        eprintln!("SuperAgent restart dispatch maintenance failed; obsolete receipts remain fenced by native admission.");
    } else {
        tx.execute_batch("RELEASE sa_dispatch_restart_maintenance")
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Retire only unconsumed requests whose exact Ticket revision has changed.
/// The caller owns the transaction: plan edits and their revocation audit
/// must commit together. Admitted requests are immutable native receipts.
pub(super) fn reject_stale_pending(
    tx: &rusqlite::Connection, ticket_id: &str, now: i64,
) -> Result<()> {
    retire_stale_pending(tx, Some(ticket_id), now)
}

/// The queue capacity is global. Retire obsolete intents across all Tickets
/// before counting capacity, even if another writer left an old intent behind.
/// This only rejects pending requests whose recorded revision no longer matches;
/// it cannot admit, replay or modify a current or already admitted request.
fn retire_stale_pending(
    tx: &rusqlite::Connection, ticket_id: Option<&str>, now: i64,
) -> Result<()> {
    let predicate = "(?1 IS NULL OR ticket_id=?1) AND state='pending' AND EXISTS(
        SELECT 1 FROM sa_tickets t WHERE t.id=sa_headless_dispatch_requests.ticket_id
        AND t.revision<>sa_headless_dispatch_requests.expected_revision)";
    tx.execute(
        &format!("INSERT INTO sa_audit(ticket_id,kind,detail,at)
         SELECT ticket_id,'headless_dispatch_rejected',
         'Dispatch request ' || id || ' rejected: Ticket revision changed',?2
         FROM sa_headless_dispatch_requests WHERE {predicate}"),
        params![ticket_id,now],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        &format!("UPDATE sa_headless_dispatch_requests
         SET state='rejected',rejection='Ticket revision changed',updated_at=?2
         WHERE {predicate}"),
        params![ticket_id,now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// A still-current Ticket revision is not a live mandate. Retire unconsumed
/// requests whose persisted admission scope has expired, been revoked or
/// become invalid, even when a legacy writer did not bump the revision.
/// Non-read-only tools, archived Demands, unresolved effects and running
/// Assignments also invalidate an unconsumed read-only intent.
/// This is a rejection-only preflight; actual admission still validates the
/// complete native policy, profile, tools and leases.
fn retire_invalid_authority(
    tx: &Transaction<'_>, ticket_id: Option<&str>, now: i64,
) -> Result<usize> {
    let predicate = "(?1 IS NULL OR ticket_id=?1) AND state='pending' AND NOT EXISTS(
        SELECT 1 FROM sa_tickets t
        JOIN sa_mandates m ON m.ticket_id=t.id
        JOIN sa_orchestrations o ON o.id=t.orchestration_id
        WHERE t.id=sa_headless_dispatch_requests.ticket_id
          AND t.actor='local-user' AND t.actor=m.actor
          AND t.active_assignment_id IS NULL
          AND ((t.state='queued' AND sa_headless_dispatch_requests.kind='coordinated')
            OR (t.state='blocked' AND sa_headless_dispatch_requests.kind='retry'))
          AND m.revoked=0 AND m.expires_at>?2
          -- Match Rust str::trim (Unicode White_Space), not SQLite\x27s ASCII-space default.
          AND length(trim(m.authorization_id,char(9,10,11,12,13,32,133,160,5760,
                8192,8193,8194,8195,8196,8197,8198,8199,8200,8201,8202,
                8232,8233,8239,8287,12288)))>0
          AND t.project_id=m.project_id AND m.project_id=o.project_id
          AND t.policy_revision=m.policy_revision AND m.policy_revision=o.policy_revision
          AND o.enabled=1 AND m.allowed_side_effects=0
          -- Native read-only admission requires the exact canonical grant.
          AND m.allowed_tools='[]'
          -- Reserved intake keys cannot stand in for their exact native consent receipts.
          AND (sa_headless_dispatch_requests.request_key<>'manual-create.initial'
               OR EXISTS(SELECT 1 FROM sa_audit marker
                         WHERE marker.ticket_id=t.id AND marker.kind='manual_dispatch_authorized'
                           AND marker.detail=sa_headless_dispatch_requests.id))
          AND (sa_headless_dispatch_requests.request_key<>'source-create.initial'
               OR EXISTS(SELECT 1 FROM sa_audit marker
                         WHERE marker.ticket_id=t.id AND marker.kind='source_dispatch_authorized'
                           AND marker.detail=sa_headless_dispatch_requests.id))
          -- Match native admission: a modern strategy without its frozen profile is invalid.
          AND (NOT EXISTS(SELECT 1 FROM sa_ticket_strategies strategy WHERE strategy.ticket_id=t.id)
               OR EXISTS(SELECT 1 FROM sa_ticket_profiles profile WHERE profile.ticket_id=t.id))
          -- A pending request would consume a new Worker attempt; match enqueue admission.
          AND EXISTS(SELECT 1 FROM sa_ticket_attempt_limits budget
                     WHERE budget.ticket_id=t.id AND budget.policy_revision=t.policy_revision
                       AND typeof(budget.max_worker_attempts)='integer'
                       AND budget.max_worker_attempts BETWEEN 1 AND 4
                       AND (SELECT COUNT(*) FROM sa_assignments attempt
                            WHERE attempt.ticket_id=t.id AND attempt.bot_id<>o.coordinator_bot_id)
                           < budget.max_worker_attempts)
          AND NOT EXISTS(SELECT 1 FROM sa_demand_archives archive WHERE archive.ticket_id=t.id)
          AND NOT EXISTS(SELECT 1 FROM sa_effect_receipts effect
                         WHERE effect.ticket_id=t.id AND effect.state!='applied')
          AND NOT EXISTS(SELECT 1 FROM sa_assignments assignment
                         WHERE assignment.ticket_id=t.id AND assignment.state='running'))";
    tx.execute(
        &format!("INSERT INTO sa_audit(ticket_id,kind,detail,at)
         SELECT ticket_id,'headless_dispatch_rejected',
         'Dispatch request ' || id || ' rejected: Native dispatch authority no longer current',?2
         FROM sa_headless_dispatch_requests WHERE {predicate}"),
        params![ticket_id,now],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        &format!("UPDATE sa_headless_dispatch_requests
         SET state='rejected',rejection='Native dispatch authority no longer current',updated_at=?2
         WHERE {predicate}"),
        params![ticket_id,now],
    ).map_err(|e| e.to_string())
}

fn maintain_pending(tx: &Transaction<'_>, ticket_id: Option<&str>, now: i64) -> Result<()> {
    expire_pending(tx, ticket_id, now)?;
    retire_stale_pending(tx, ticket_id, now)?;
    retire_invalid_authority(tx, ticket_id, now)?;
    Ok(())
}

/// Detect old pending intents even if a legacy writer already persisted Off.
pub(super) fn team_has_pending(db: &rusqlite::Connection, team_id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_headless_dispatch_requests r
         JOIN sa_tickets t ON t.id=r.ticket_id
         WHERE t.orchestration_id=?1 AND r.state='pending')",
        [team_id], |row| row.get(0),
    ).map_err(|e| e.to_string())
}

/// Team Off retires only its unconsumed requests, including legacy terminal
/// Tickets, in the same transaction as the policy and Mandate revocation.
pub(super) fn reject_team_pending(
    tx: &Transaction<'_>, team_id: &str, now: i64,
) -> Result<()> {
    let predicate = "state='pending' AND ticket_id IN (
        SELECT id FROM sa_tickets WHERE orchestration_id=?1)";
    tx.execute(
        &format!("INSERT INTO sa_audit(ticket_id,kind,detail,at)
         SELECT ticket_id,'headless_dispatch_rejected',
         'Dispatch request ' || id || ' rejected: Team disabled',?2
         FROM sa_headless_dispatch_requests WHERE {predicate}"),
        params![team_id,now],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        &format!("UPDATE sa_headless_dispatch_requests
         SET state='rejected',rejection='Team disabled',updated_at=?2
         WHERE {predicate}"),
        params![team_id,now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Retire every unconsumed intent and revoke live Mandates, retaining
/// Assignment/lease ownership until the native watchdog or callback settles it.
pub(crate) fn reject_all_pending_for_global_pause(store: &Store) -> Result<()> {
    let tx = Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    // A peer may have already explicitly resumed after the pause was saved.
    // Do not revoke post-resume work in that case.
    if pause_state(&tx)? != Some(false) {
        retire_pause_authority(&tx)?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

fn retire_pause_authority(tx: &Transaction<'_>) -> Result<()> {
    let now = storage::now();
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         SELECT ticket_id,'headless_dispatch_rejected',
         'Dispatch request ' || id || ' rejected: Bots globally paused',?1
         FROM sa_headless_dispatch_requests WHERE state='pending'",
        [now],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE sa_headless_dispatch_requests
         SET state='rejected',rejection='Bots globally paused',updated_at=?1
         WHERE state='pending'",
        [now],
    ).map_err(|e| e.to_string())?;
    // Persist revocation for every unsettled native assignment, not just
    // the current process's live sessions. Do not release a checkout lease
    // or infer provider termination from this operator decision.
    let live_scope = "revoked=0 AND EXISTS(
        SELECT 1 FROM sa_tickets t WHERE t.id=sa_mandates.ticket_id
          AND (t.state='running' OR t.active_assignment_id IS NOT NULL
               OR EXISTS(SELECT 1 FROM sa_assignments a
                         WHERE a.ticket_id=t.id AND a.state='running')))";
    tx.execute(
        &format!("INSERT INTO sa_audit(ticket_id,kind,detail,at)
         SELECT ticket_id,'global_pause_authority_revoked',
         'Global pause revoked live native assignment authority; provider settlement remains required',?1
         FROM sa_mandates WHERE {live_scope}"),
        [now],
    ).map_err(|e| e.to_string())?;
    tx.execute(&format!("UPDATE sa_mandates SET revoked=1 WHERE {live_scope}"), [])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Clone, Copy)]
struct DispatchMode {
    reviewed: bool,
    desktop: bool,
    continue_on_failure: bool,
}

pub(super) fn enqueue(
    store: &Store, ticket_id: &str, revision: i64, key: &str,
) -> Result<DispatchRequest> {
    enqueue_mode(store,ticket_id,revision,key,DispatchMode {
        reviewed: false, desktop: false, continue_on_failure: false,
    })
}

pub(super) fn enqueue_plan(
    store: &Store, ticket_id: &str, revision: i64, key: &str,
) -> Result<DispatchRequest> {
    enqueue_mode(store,ticket_id,revision,key,DispatchMode {
        reviewed: true, desktop: false, continue_on_failure: false,
    })
}

pub(super) fn enqueue_desktop_plan(
    store: &Store, ticket_id: &str, revision: i64, key: &str,
) -> Result<DispatchRequest> {
    enqueue_mode(store,ticket_id,revision,key,DispatchMode {
        reviewed: true, desktop: true, continue_on_failure: false,
    })
}

/// A separate, explicit local operator opt-in for an existing reviewed plan.
/// Requests without opt-in keep stopping after a provider failure.
pub(super) fn enqueue_plan_continuing_independent(
    store: &Store, ticket_id: &str, revision: i64, key: &str, desktop: bool,
) -> Result<DispatchRequest> {
    enqueue_mode(store,ticket_id,revision,key,DispatchMode {
        reviewed: true, desktop, continue_on_failure: true,
    })
}

pub(super) fn desktop_authorized(db: &rusqlite::Connection, request_id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_desktop_plan_dispatch WHERE request_id=?1)
            OR EXISTS(SELECT 1 FROM sa_desktop_source_dispatch WHERE request_id=?1)
            OR EXISTS(SELECT 1 FROM sa_desktop_manual_dispatch WHERE request_id=?1)",
        [request_id], |r| r.get(0),
    ).map_err(|e| e.to_string())
}

fn mark_desktop(tx: &Transaction<'_>, request_id: &str) -> Result<()> {
    tx.execute("INSERT INTO sa_desktop_plan_dispatch(request_id) VALUES(?1)",
        [request_id]).map_err(|e| e.to_string())?;
    Ok(())
}

/// Bind content, dependencies, routing and cancellations, but exclude
/// runtime acceptance and assignment changes from the reviewed plan digest.
/// The v64 additional dependency sets must be included in the same snapshot.
/// Plans without extra edges retain their historical digest; old receipts
/// for joins fail closed and require a fresh explicit confirmation.
fn plan_digest(db: &rusqlite::Connection, ticket_id: &str) -> Result<String> {
    let mut stmt=db.prepare(
        "SELECT w.id,w.parent_id,w.summary,r.worker_bot_id,r.routing_reason,c.item_id,
                COALESCE(d.dependencies_json,'[]')
         FROM sa_work_items w LEFT JOIN sa_work_item_routes r ON r.item_id=w.id
         LEFT JOIN sa_work_item_cancellations c ON c.item_id=w.id
         LEFT JOIN sa_work_item_dependency_sets d ON d.item_id=w.id
         WHERE w.ticket_id=?1 ORDER BY w.id LIMIT 101",
    ).map_err(|e|e.to_string())?;
    let rows=stmt.query_map([ticket_id],|r|Ok(((
        r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,String>(2)?,
        r.get::<_,Option<String>>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,Option<String>>(5)?,
    ),r.get::<_,String>(6)?))).map_err(|e|e.to_string())?;
    let mut items=Vec::new();
    let mut additional=Vec::new();
    for row in rows {
        let (item, raw)=row.map_err(|e|e.to_string())?;
        let mut dependencies:Vec<String>=serde_json::from_str(&raw).map_err(|e|e.to_string())?;
        // A set is independent of its serialization/insertion order.
        dependencies.sort_unstable();
        if !dependencies.is_empty() {
            additional.push((item.0.clone(),dependencies));
        }
        items.push(item);
    }
    if items.is_empty() || items.len()>100 {
        return Err("Plan progression requires a bounded reviewed WorkItem plan.".into());
    }
    let bytes=if additional.is_empty() {
        serde_json::to_vec(&items)
    } else {
        serde_json::to_vec(&("reviewed-plan-dependencies-v1",&items,&additional))
    }.map_err(|e|e.to_string())?;
    Ok(format!("{:x}",Sha256::digest(bytes)))
}

// Preserve legacy first-attempt plan digests. An explicitly authorized retry
// additionally pins the exact previous attempt; older intents cannot acquire
// retry authority merely because the selected WorkItem has changed.
fn attempt_plan_digest(plan: &str, previous: Option<&str>) -> String {
    match previous {
        Some(id) => format!("{:x}", Sha256::digest(format!("reviewed-plan-retry-v1:{plan}:{id}").as_bytes())),
        None => plan.to_owned(),
    }
}

fn previous_item_attempt(db: &rusqlite::Connection, ticket_id: &str, assignment_id: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT (SELECT prior.assignment_id FROM sa_work_item_attempts prior
                 JOIN sa_assignments a ON a.id=prior.assignment_id AND a.ticket_id=prior.ticket_id
                 WHERE prior.item_id=b.item_id AND prior.ticket_id=b.ticket_id
                   AND prior.assignment_id<>b.assignment_id
                 ORDER BY a.attempt DESC LIMIT 1)
         FROM sa_work_item_attempts b WHERE b.assignment_id=?1 AND b.ticket_id=?2",
        params![assignment_id,ticket_id], |r| r.get(0),
    ).map_err(|e| e.to_string())
}

/// A failed provider callback can leave an explicitly reviewed WorkItem
/// recoverable, but cannot inherit a continuation or accept its evidence.
/// Require the exact admitted plan, attempt, revision and remaining budget.
pub(super) fn reviewed_failure_can_recover(
    store: &Store, ticket: &Ticket, assignment_id: &str, coordinator_id: &str,
) -> Result<bool> {
    let digest: Option<String> = store.db.query_row(
        "SELECT p.plan_sha256 FROM sa_headless_plan_dispatch p
         JOIN sa_headless_dispatch_requests r ON r.id=p.request_id
         JOIN sa_work_item_attempts b ON b.assignment_id=r.assignment_id AND b.ticket_id=r.ticket_id
         JOIN sa_work_items w ON w.id=b.item_id AND w.ticket_id=b.ticket_id
         WHERE r.ticket_id=?1 AND r.assignment_id=?2 AND r.state='admitted'
           AND b.confirmed_revision=r.expected_revision AND r.expected_revision=?3
           AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id)
           AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)",
        params![ticket.id, assignment_id, ticket.revision.saturating_sub(1)],
        |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let Some(digest) = digest else { return Ok(false); };
    let previous = previous_item_attempt(&store.db, &ticket.id, assignment_id)?;
    if digest != attempt_plan_digest(&plan_digest(&store.db, &ticket.id)?, previous.as_deref()) {
        return Ok(false);
    }
    let attempts: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1 AND bot_id<>?2",
        params![ticket.id, coordinator_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    Ok(attempts < super::roster::ticket_worker_attempt_limit(store, &ticket.id)?)
}

fn binding(db: &rusqlite::Connection, request_id: &str) -> Result<Option<String>> {
    db.query_row("SELECT plan_sha256 FROM sa_headless_plan_dispatch WHERE request_id=?1",
        [request_id],|r|r.get(0)).optional().map_err(|e|e.to_string())
}

/// A missing reviewed-plan sidecar is not evidence of an ordinary manual
/// authorization. Native reserved keys and the independent audit receipt
/// distinguish a damaged reviewed intent from a genuinely unbound request.
fn checked_plan_binding(
    db: &rusqlite::Connection, request: &DispatchRequest,
) -> Result<Option<String>> {
    let digest = binding(db, &request.id)?;
    if digest.is_none() {
        let reserved = ["plan-create.", "plan-next.", "plan-retry."]
            .iter().any(|prefix| request.request_key.starts_with(*prefix));
        let reviewed: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1
               AND kind='headless_plan_dispatch_requested'
               AND CASE WHEN json_valid(detail) THEN
                   CASE WHEN json_type(detail,'$.requestId')='text'
                        THEN json_extract(detail,'$.requestId')=?2 ELSE 1 END
                   ELSE 1 END)",
            params![&request.ticket_id, &request.id], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if reserved || reviewed {
            return Err("Reviewed WorkItem dispatch has lost its native plan binding; explicit recovery required.".into());
        }
    }
    Ok(digest)
}

// Resolve the immutable authorization before choosing a route. A plain digest
// authorizes new items only; a retry digest pins one exact previous attempt,
// not whichever attempted item happens to be first in the current frontier.
// Consumption still checks the actual reserved Assignment in the transaction.
pub(super) enum ReviewedDispatchScope {
    Unbound,
    New,
    Retry(String),
}

pub(super) fn reviewed_dispatch_scope(
    store: &Store, request: Option<&DispatchRequest>,
) -> Result<ReviewedDispatchScope> {
    let Some(request) = request else { return Ok(ReviewedDispatchScope::Unbound); };
    let selected_retry = request.request_key.starts_with("plan-retry.");
    let Some(digest) = checked_plan_binding(&store.db, request)? else {
        return Ok(ReviewedDispatchScope::Unbound);
    };
    let plan = plan_digest(&store.db, &request.ticket_id)?;
    if digest == plan && !selected_retry {
        return Ok(ReviewedDispatchScope::New);
    }
    if request.kind == "retry" {
        let (items, truncated) = super::work_items::list(store, &request.ticket_id, 100)?;
        if !truncated {
            for item in items.into_iter().filter(|item| item.state == "planned") {
                if let Some(prior) = item.assignment_id.as_deref() {
                    if digest == attempt_plan_digest(&plan, Some(prior)) {
                        if selected_retry {
                            require_selected_retry_worker(store,&request.ticket_id,&item,prior)?;
                            let detail = format!("{}:{prior}", request.id);
                            let matching: bool = store.db.query_row(
                                "SELECT EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1
                                    AND kind='selected_work_item_retry_authorized' AND detail=?2)",
                                params![request.ticket_id,detail], |row| row.get(0),
                            ).map_err(|e| e.to_string())?;
                            if !matching {
                                return Err("Selected retry has no exact operator authorization.".into());
                            }
                        }
                        return Ok(ReviewedDispatchScope::Retry(prior.to_owned()));
                    }
                }
            }
        }
    }
    Err("Reviewed WorkItem plan or prior attempt changed; progression authorization is stale.".into())
}

fn continue_on_failure(db: &rusqlite::Connection, request_id: &str) -> Result<bool> {
    db.query_row(
        "SELECT continue_on_failure FROM sa_headless_plan_dispatch WHERE request_id=?1",
        [request_id], |row| row.get(0),
    ).optional().map(|value| value.unwrap_or(false)).map_err(|e|e.to_string())
}

fn bind_plan(tx: &Transaction<'_>, request: &DispatchRequest, digest: &str,
    previous: Option<&str>, continue_on_failure: bool, now: i64) -> Result<()> {
    tx.execute(
        "INSERT INTO sa_headless_plan_dispatch(request_id,plan_sha256,previous_request_id,continue_on_failure)
         VALUES(?1,?2,?3,?4)",params![request.id,digest,previous,continue_on_failure],
    ).map_err(|e|e.to_string())?;
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'headless_plan_dispatch_requested',?2,?3)",
        params![request.ticket_id,serde_json::json!({
            "requestId":request.id,"requestKey":request.request_key,
            "planSha256":digest,"previousRequestId":previous,"revision":request.expected_revision,
            "continueIndependentOnFailure":continue_on_failure,
        }).to_string(),now],
    ).map_err(|e|e.to_string())?;
    Ok(())
}

fn enqueue_mode(
    store: &Store, ticket_id: &str, revision: i64, key: &str, mode: DispatchMode,
) -> Result<DispatchRequest> {
    if !valid_key(key) || revision < 0 || ticket_id.is_empty() || ticket_id.len() > 128
        || !ticket_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'))
    {
        return Err("Dispatch requires a bounded Ticket ID, revision and stable request key.".into());
    }
    let tx = Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    if key.starts_with(COORDINATOR_NEXT_PREFIX) {
        return Err("This request key namespace is reserved for native Coordinator continuation.".into());
    }
    if key.starts_with("plan-next.") || key.starts_with("plan-retry.")
        || (key.starts_with("plan-create.") && by_key(store,ticket_id,key)?.is_none()) {
        return Err("This request key namespace is reserved for native plan operations.".into());
    }
    if key == OBSERVED_INITIAL_KEY && by_key(store,ticket_id,key)?.is_none() {
        return Err("This request key is reserved for native observed Demand intake.".into());
    }
    if key == MANUAL_INITIAL_KEY && by_key(store,ticket_id,key)?.is_none() {
        return Err("This request key is reserved for native manual Demand intake.".into());
    }
    let request = enqueue_mode_in_transaction(store, &tx, ticket_id, revision, key, mode)?;
    tx.commit().map_err(|e|e.to_string())?;
    Ok(request)
}

fn require_selected_retry_worker(
    store: &Store, ticket_id: &str, item: &super::work_items::WorkItem, previous: &str,
) -> Result<()> {
    if !matches!(item.assignment_state.as_deref(), Some("failed" | "finished")) {
        return Err("Selected retry requires a settled failed or rejected Worker attempt.".into());
    }
    let worker = super::worker_for_selected_item(store,ticket_id,Some(item))?;
    let same_worker: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_assignments a
            JOIN sa_work_item_attempts b ON b.assignment_id=a.id AND b.ticket_id=a.ticket_id
            JOIN sa_assignment_worker_authority auth ON auth.assignment_id=a.id AND auth.worker_bot_id=a.bot_id
            WHERE a.id=?1 AND a.ticket_id=?2 AND b.item_id=?3 AND a.bot_id=?4
              AND a.state IN ('failed','finished'))",
        params![previous,ticket_id,item.id,worker], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !same_worker {
        return Err("Selected retry's original native Worker route changed or is unverified.".into());
    }
    if !super::roster::reviewed_worker_available(store,ticket_id,&worker,item.worker_bot_id.is_some())? {
        return Err("Selected WorkItem's original Worker is unavailable.".into());
    }
    Ok(())
}

/// Explicit operator recovery for one exact, previously attempted WorkItem.
/// A retry may not select a different item when the ready frontier changes.
/// The existing reviewed-plan digest and native admission are authoritative.
pub(super) fn enqueue_selected_retry(
    store: &Store, ticket_id: &str, revision: i64, key: &str,
    previous_assignment: &str, desktop: bool,
) -> Result<DispatchRequest> {
    let scoped_key = format!("plan-retry.{key}");
    let valid_id = |id: &str| !id.is_empty() && id.len() <= 128
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'));
    if !valid_key(key) || !valid_key(&scoped_key) || revision < 0
        || !valid_id(ticket_id) || !valid_id(previous_assignment) {
        return Err("Selected retry requires a bounded Ticket, previous Assignment, revision and stable key.".into());
    }
    let tx = Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let existed = by_key(store,ticket_id,&scoped_key)?.is_some();
    let now = storage::now();
    let request = enqueue_in_transaction(store,&tx,ticket_id,revision,&scoped_key,now,None)?;
    let detail = format!("{}:{previous_assignment}", request.id);
    if request.kind != "retry" {
        return Err("Selected retry requires a blocked Demand.".into());
    }
    if existed {
        let matching: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1
                AND kind='selected_work_item_retry_authorized' AND detail=?2)",
            params![ticket_id,&detail], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if !matching || binding(&tx,&request.id)?.is_none()
            || desktop_authorized(&tx,&request.id)? != desktop
            || continue_on_failure(&tx,&request.id)? {
            return Err("Selected retry key is bound to another authorization.".into());
        }
    } else {
        if super::initial_coordinator_pending(store,ticket_id)? {
            return Err("Resolve the initial Coordinator before selecting a Worker retry.".into());
        }
        let scope = ReviewedDispatchScope::Retry(previous_assignment.to_owned());
        let item = super::next_work_item_with_live_availability(
            store,ticket_id,false,&scope, |_| Ok(false), super::RETRY_WORKER_OCCUPIED,
        )?.ok_or("Selected WorkItem is not ready for retry.")?;
        require_selected_retry_worker(store,ticket_id,&item,previous_assignment)?;
        let digest = attempt_plan_digest(&plan_digest(&tx,ticket_id)?,Some(previous_assignment));
        bind_plan(&tx,&request,&digest,None,false,now)?;
        if desktop { mark_desktop(&tx,&request.id)?; }
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'selected_work_item_retry_authorized',?2,?3)",
            params![ticket_id,detail,now],
        ).map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(request)
}

pub(super) fn combined_plan_key(key: &str) -> Result<String> {
    let scoped = format!("plan-create.{key}");
    if !valid_key(key) || !valid_key(&scoped) {
        return Err("Initial plan requires a bounded dispatch request key.".into());
    }
    Ok(scoped)
}

pub(super) fn existing_combined_plan(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str, revision: i64,
    key: &str, desktop: bool, failure_policy: bool,
) -> Result<Option<DispatchRequest>> {
    let Some(prior) = by_key(store, ticket_id, key)? else { return Ok(None); };
    let combined: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1
           AND kind='initial_plan_dispatch_authorized' AND detail=?2)",
        params![ticket_id, &prior.id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !combined || prior.expected_revision != revision || binding(tx, &prior.id)?.is_none()
        || desktop_authorized(tx, &prior.id)? != desktop
        || continue_on_failure(tx, &prior.id)? != failure_policy
    {
        return Err("Initial plan request key is bound to another authorization.".into());
    }
    Ok(Some(prior))
}

pub(super) fn enqueue_combined_plan(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str, revision: i64,
    key: &str, desktop: bool, failure_policy: bool,
) -> Result<DispatchRequest> {
    if !key.starts_with("plan-create.") || !valid_key(key) || by_key(store, ticket_id, key)?.is_some() {
        return Err("Invalid or previously used initial plan request key.".into());
    }
    let request = enqueue_mode_in_transaction(store, tx, ticket_id, revision, key, DispatchMode {
        reviewed: true, desktop, continue_on_failure: failure_policy,
    })?;
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,'initial_plan_dispatch_authorized',?2,?3)",
        params![ticket_id, &request.id, storage::now()],
    ).map_err(|e| e.to_string())?;
    Ok(request)
}

fn enqueue_mode_in_transaction(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str, revision: i64,
    key: &str, mode: DispatchMode,
) -> Result<DispatchRequest> {
    let DispatchMode { reviewed: plan, desktop, continue_on_failure: failure_policy } = mode;
    let now=storage::now();
    let existed=by_key(store,ticket_id,key)?.is_some();
    let request=enqueue_in_transaction(store,tx,ticket_id,revision,key,now,None)?;
    if existed {
        if checked_plan_binding(tx,&request)?.is_some()!=plan || desktop_authorized(tx,&request.id)?!=desktop
            || continue_on_failure(tx,&request.id)?!=failure_policy {
            return Err("Dispatch request key is bound to another progression mode, failure policy or operator surface.".into());
        }
    } else if plan {
        if super::initial_coordinator_pending(store,ticket_id)? {
            return Err("Dispatch the initial Coordinator before authorizing a reviewed plan.".into());
        }
        let item=super::next_work_item_with_preference(store,ticket_id,true)?
            .ok_or("Plan progression requires a blocked or queued Demand and a ready WorkItem.")?;
        if item.assignment_id.is_some() && request.kind!="retry" {
            return Err("An attempted WorkItem requires a blocked Demand and explicit retry authorization.".into());
        }
        let digest=attempt_plan_digest(&plan_digest(tx,ticket_id)?,item.assignment_id.as_deref());
        bind_plan(tx,&request,&digest,None,failure_policy,now)?;
        if desktop { mark_desktop(tx,&request.id)?; }
    }
    Ok(request)
}

/// An admitted reviewed chain with remaining unattempted work retains one
/// queue slot while its exact native Assignment runs or awaits a decision.
/// An opted-in Desktop Coordinator also retains the original slot until its
/// settlement transfers the reservation atomically to the next Worker intent.
/// Without this reservation, unrelated pending intents can fill the queue
/// between admission and acceptance and strand an already authorized plan.
/// This is conservative capacity accounting, never admission authority:
/// all plan, dependency, mandate and lease checks still run on continuation.
fn dispatch_slots_used(db: &rusqlite::Connection, now: i64) -> Result<i64> {
    db.query_row(
        "SELECT (SELECT COUNT(*) FROM sa_headless_dispatch_requests WHERE state='pending') +
         (SELECT COUNT(DISTINCT t.id) FROM sa_tickets t
          JOIN sa_headless_dispatch_requests r ON r.ticket_id=t.id AND r.state='admitted'
          JOIN sa_headless_plan_dispatch p ON p.request_id=r.id
          JOIN sa_work_item_attempts b ON b.assignment_id=r.assignment_id AND b.ticket_id=t.id
          JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=t.id
          JOIN sa_mandates m ON m.ticket_id=t.id
          JOIN sa_orchestrations o ON o.id=t.orchestration_id
          JOIN sa_ticket_attempt_limits budget ON budget.ticket_id=t.id
          WHERE t.actor='local-user' AND m.actor=t.actor AND m.revoked=0 AND m.expires_at>?1
            AND m.allowed_side_effects=0 AND m.allowed_tools='[]' AND o.enabled=1
            AND t.project_id=m.project_id AND m.project_id=o.project_id
            AND t.policy_revision=m.policy_revision AND m.policy_revision=o.policy_revision
            AND b.confirmed_revision=r.expected_revision AND a.bot_id<>o.coordinator_bot_id
            AND ((t.state='running' AND t.active_assignment_id=a.id AND a.state='running'
                  AND t.revision=r.expected_revision+1)
              OR (t.state IN ('waiting_approval','waiting_review') AND t.active_assignment_id IS NULL AND a.state='finished'
                  AND t.revision=r.expected_revision+2 AND a.result=t.evidence
                  AND length(trim(a.result))>0))
            AND budget.policy_revision=t.policy_revision AND typeof(budget.max_worker_attempts)='integer'
            AND budget.max_worker_attempts BETWEEN 1 AND 4
            AND (SELECT COUNT(*) FROM sa_assignments n WHERE n.ticket_id=t.id
                 AND n.bot_id<>o.coordinator_bot_id)<budget.max_worker_attempts
            AND NOT EXISTS(SELECT 1 FROM sa_headless_plan_dispatch n WHERE n.previous_request_id=p.request_id)
            AND NOT EXISTS(SELECT 1 FROM sa_headless_dispatch_requests n WHERE n.ticket_id=t.id AND n.state='pending')
            AND NOT EXISTS(SELECT 1 FROM sa_demand_archives d WHERE d.ticket_id=t.id)
            AND NOT EXISTS(SELECT 1 FROM sa_effect_receipts e WHERE e.ticket_id=t.id AND e.state!='applied')
            AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations x WHERE x.item_id=b.item_id)
            AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=b.item_id)
            AND EXISTS(SELECT 1 FROM sa_work_items w WHERE w.ticket_id=t.id
                AND NOT EXISTS(SELECT 1 FROM sa_work_item_attempts x WHERE x.item_id=w.id)
                AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations x WHERE x.item_id=w.id)
                AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id))) +
         (SELECT COUNT(DISTINCT t.id) FROM sa_native_coordinator_continuation opt
          JOIN sa_tickets t ON t.id=opt.ticket_id AND t.worker_bot_id=opt.worker_bot_id
          JOIN sa_mandates m ON m.ticket_id=t.id AND m.authorization_id=opt.authorization_id
          JOIN sa_orchestrations o ON o.id=t.orchestration_id
          JOIN sa_headless_dispatch_requests r ON r.id=opt.initial_request_id AND r.ticket_id=t.id
          LEFT JOIN sa_desktop_manual_dispatch desktop ON desktop.request_id=r.id
          LEFT JOIN sa_desktop_source_dispatch source ON source.request_id=r.id
          JOIN sa_assignments original ON original.id=r.assignment_id AND original.ticket_id=t.id
          JOIN sa_assignments a ON a.id=t.active_assignment_id AND a.ticket_id=t.id
          JOIN sa_ticket_attempt_limits budget ON budget.ticket_id=t.id
          WHERE opt.desktop_allowed=1
            AND ((r.request_key='manual-create.initial' AND desktop.request_id IS NOT NULL)
              OR (r.request_key='source-create.initial' AND source.request_id IS NOT NULL
                  AND NOT EXISTS(SELECT 1 FROM sa_audit revoked WHERE revoked.ticket_id=t.id
                      AND revoked.kind='source_continuation_revoked')))
            AND r.kind='retry' AND r.state='admitted'
            AND t.state='running' AND a.bot_id=o.coordinator_bot_id AND a.state='running'
            AND original.bot_id=o.coordinator_bot_id AND original.attempt=1
            AND ((a.id=original.id AND t.revision=r.expected_revision+1)
              OR (r.request_key='manual-create.initial' AND a.attempt=2 AND original.state='failed' AND t.revision=r.expected_revision+3
                AND EXISTS(SELECT 1 FROM sa_audit proof WHERE proof.ticket_id=t.id
                           AND proof.kind='coordinator_continuation_retry_authorized' AND proof.detail=a.id)
                AND EXISTS(SELECT 1 FROM sa_audit failure WHERE failure.ticket_id=t.id
                           AND failure.kind='launch_failed' AND failure.detail=original.result)
                AND NOT EXISTS(SELECT 1 FROM messages WHERE session_id=original.session_id)))
            AND t.actor='local-user' AND m.actor=t.actor AND m.revoked=0 AND m.expires_at>?1
            AND m.allowed_side_effects=0 AND m.allowed_tools='[]' AND o.enabled=1
            AND t.project_id=m.project_id AND m.project_id=o.project_id
            AND t.policy_revision=m.policy_revision AND m.policy_revision=o.policy_revision
            AND budget.policy_revision=t.policy_revision AND typeof(budget.max_worker_attempts)='integer'
            AND budget.max_worker_attempts BETWEEN 1 AND 4
            AND EXISTS(SELECT 1 FROM sa_audit marker WHERE marker.ticket_id=t.id
                       AND marker.kind=CASE r.request_key WHEN 'source-create.initial'
                           THEN 'source_dispatch_authorized' ELSE 'manual_dispatch_authorized' END
                       AND marker.detail=r.id)
            AND NOT EXISTS(SELECT 1 FROM sa_assignments other WHERE other.ticket_id=t.id
                           AND other.id<>a.id AND other.id<>original.id)
            AND NOT EXISTS(SELECT 1 FROM sa_headless_dispatch_requests n WHERE n.ticket_id=t.id AND n.state='pending')
            AND NOT EXISTS(SELECT 1 FROM sa_work_items w WHERE w.ticket_id=t.id)
            AND NOT EXISTS(SELECT 1 FROM sa_demand_archives d WHERE d.ticket_id=t.id)
            AND NOT EXISTS(SELECT 1 FROM sa_effect_receipts e WHERE e.ticket_id=t.id AND e.state!='applied'))",
        [now], |row| row.get(0),
    ).map_err(|e| e.to_string())
}

fn enqueue_in_transaction(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str, revision: i64, key: &str, now: i64,
    maintenance_ticket: Option<&str>,
) -> Result<DispatchRequest> {
    if let Some(prior) = by_key(store, ticket_id, key)? {
        if prior.expected_revision != revision {
            return Err("Dispatch request key is already bound to another Ticket revision.".into());
        }
        // Existing keys recover a receipt, not capacity or new authority.
        // Keep terminal history independent of unrelated maintenance. Pending
        // keys still require atomic, audited retirement of their own intent.
        if prior.state != "pending" {
            return Ok(prior);
        }
        maintain_pending(tx,Some(ticket_id),now)?;
        return by_key(store,ticket_id,key)?
            .ok_or_else(||"Dispatch request was not persisted.".into());
    }
    // This also guards internally generated reviewed-plan continuations.
    // Existing idempotent keys above are still inspectable while paused.
    if global_pause_on(tx)? {
        return Err("Bots are globally paused; new SuperAgent dispatch denied.".into());
    }
    // Global cleanup is opportunistic; a different Ticket's failed audit
    // must not prevent a safe independent request when raw capacity remains.
    // Roll back the entire cleanup before retrying only our own Ticket.
    let maintenance_deferred = if let Some(scope) = maintenance_ticket {
        maintain_pending(tx,Some(scope),now)?;
        false
    } else {
        tx.execute_batch("SAVEPOINT sa_dispatch_global_maintenance")
            .map_err(|e|e.to_string())?;
        let maintenance = maintain_pending(tx,None,now);
        if maintenance.is_err() {
            tx.execute_batch("ROLLBACK TO sa_dispatch_global_maintenance; RELEASE sa_dispatch_global_maintenance")
                .map_err(|e|e.to_string())?;
            maintain_pending(tx,Some(ticket_id),now)?;
            true
        } else {
            tx.execute_batch("RELEASE sa_dispatch_global_maintenance")
                .map_err(|e|e.to_string())?;
            false
        }
    };
    let ticket = get_ticket(store, ticket_id)?;
    let kind = match ticket.state.as_str() {
        "blocked" => "retry",
        "queued" => "coordinated",
        _ => return Err("Only a blocked or queued Demand can request native dispatch.".into()),
    };
    if ticket.revision != revision || ticket.actor != "local-user"
        || ticket.active_assignment_id.is_some()
    {
        return Err("Demand revision, actor or active assignment changed; dispatch request denied.".into());
    }
    let cfg = configuration(store, &ticket.orchestration_id)?;
    // Queue admission and direct native reservation must agree on the
    // immutable read-only authority, including the exact serialized grant.
    if !cfg.enabled || !super::manual_dispatch_mandate_current(store, ticket_id, &cfg)?
        || effects::unresolved_count(store, ticket_id)? != 0
    {
        return Err("Demand no longer has a current read-only native mandate.".into());
    }
    // Reuse the same ready-plan fence as native retry/coordinated admission.
    // A fresh confirmation cannot widen a cancelled plan into an unbound
    // objective; old request keys above remain inspectable.
    super::next_work_item(store, ticket_id)?;
    // Use the same immutable admission-time ceiling as the native Worker
    // dispatcher. Exhausted Demands must not reserve queue capacity for an
    // impossible retry. Coordinator attempts do not spend the Worker budget.
    // Existing request-key receipts returned above are still inspectable.
    let worker_attempts: i64 = tx.query_row(
        "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1 AND bot_id<>?2",
        params![ticket_id, &cfg.coordinator_bot_id],
        |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if worker_attempts >= super::roster::ticket_worker_attempt_limit(store, ticket_id)? {
        return Err("Native Worker attempt limit reached; create a new authorized Demand.".into());
    }
    let unsafe_state: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_assignments WHERE ticket_id=?1 AND state='running')
            OR EXISTS(SELECT 1 FROM sa_demand_archives WHERE ticket_id=?1)
            OR EXISTS(SELECT 1 FROM sa_headless_dispatch_requests WHERE ticket_id=?1 AND state='pending')",
        [ticket_id], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if unsafe_state {
        return Err("Demand has an active reservation, archive or pending dispatch; inspect before requesting again.".into());
    }
    if dispatch_slots_used(tx, now)? >= MAX_DISPATCH_SLOTS {
        return Err("Native dispatch capacity is reserved for pending intents and admitted reviewed continuations; retry when a slot is free.".into());
    }
    if maintenance_deferred {
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'headless_dispatch_maintenance_deferred',
             'Global dispatch maintenance failed; unresolved requests still count toward queue capacity',?2)",
            params![ticket_id,now],
        ).map_err(|e|e.to_string())?;
    }
    let id = storage::id();
    tx.execute(
        "INSERT INTO sa_headless_dispatch_requests
         (id,ticket_id,request_key,expected_revision,kind,state,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,'pending',?6,?6)",
        params![id,ticket_id,key,revision,kind,now],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'headless_dispatch_requested',?2,?3)",
        params![ticket_id,format!("Explicit local operator dispatch request {id} at revision {revision}"),now],
    ).map_err(|e| e.to_string())?;
    by_key(store,ticket_id,key)?.ok_or_else(||"Dispatch request was not persisted.".into())
}

/// A chain may advance only from the exact accepted native Assignment.
/// Never infer authority from provider text, manual retry or a cancelled intent.
pub(super) fn advance_after_acceptance(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str, accepted_revision: i64, now: i64,
) -> Result<()> {
    // The verified human decision precedes continuation. Isolate the whole
    // continuation, including preflight and stale-intent maintenance, rather
    // than only its final enqueue. A failed cleanup must never replay work
    // or undo accepted evidence if the durable pause can be recorded.
    tx.execute_batch("SAVEPOINT sa_acceptance_continuation")
        .map_err(|e|e.to_string())?;
    let continuation = (|| -> Result<()> {
        let prior:Option<(String,String,String)>=tx.query_row(
            "SELECT r.id,p.plan_sha256,b.assignment_id FROM sa_headless_plan_dispatch p
             JOIN sa_headless_dispatch_requests r ON r.id=p.request_id
             JOIN sa_work_item_attempts b ON b.assignment_id=r.assignment_id
             JOIN sa_work_item_acceptances v ON v.assignment_id=b.assignment_id AND v.item_id=b.item_id
             WHERE r.ticket_id=?1 AND b.ticket_id=r.ticket_id AND r.state='admitted'
               AND v.accepted_revision=?2
               AND NOT EXISTS(SELECT 1 FROM sa_headless_plan_dispatch n WHERE n.previous_request_id=r.id)",
            params![ticket_id,accepted_revision],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
        ).optional().map_err(|e|e.to_string())?;
        advance_reviewed_plan(store,tx,ticket_id,accepted_revision,now,prior)
    })();
    if continuation.is_err() {
        tx.execute_batch("ROLLBACK TO sa_acceptance_continuation; RELEASE sa_acceptance_continuation")
            .map_err(|e|e.to_string())?;
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'headless_plan_progression_paused',
             'Accepted WorkItem continuation unavailable; explicit recovery required',?2)",
            params![ticket_id,now],
        ).map_err(|e|e.to_string())?;
    } else {
        tx.execute_batch("RELEASE sa_acceptance_continuation").map_err(|e|e.to_string())?;
    }
    Ok(())
}

/// Called only from the native local rejection transaction after its exact
/// WorkItem/Assignment decision and explicit continuation consent are recorded.
/// A rejected result never becomes accepted evidence or authorizes a retry.
pub(super) fn advance_after_rejection(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str,
    assignment_id: &str, rejected_revision: i64, now: i64,
) -> Result<()> {
    let prior:Option<(String,String,String)>=tx.query_row(
        "SELECT r.id,p.plan_sha256,b.assignment_id FROM sa_headless_plan_dispatch p
         JOIN sa_headless_dispatch_requests r ON r.id=p.request_id
         JOIN sa_work_item_attempts b ON b.assignment_id=r.assignment_id
         JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
         WHERE r.ticket_id=?1 AND b.ticket_id=r.ticket_id AND b.assignment_id=?2
           AND r.state='admitted' AND a.state='finished'
           AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=b.item_id)
           AND NOT EXISTS(SELECT 1 FROM sa_headless_plan_dispatch n WHERE n.previous_request_id=r.id)",
        params![ticket_id,assignment_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    ).optional().map_err(|e|e.to_string())?;
    if prior.is_none() || global_pause_on(tx)? {
        return Err("No eligible reviewed plan continuation or bots globally paused.".into());
    }
    advance_reviewed_plan(store,tx,ticket_id,rejected_revision,now,prior)
}

/// A provider failure is not evidence or a human decision. Only a prior
/// immutable opt-in for this admitted attempt may enqueue a NEW independent
/// WorkItem. The normal revision, lease, mandate and plan gates still apply.
pub(super) fn advance_after_provider_failure(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str,
    assignment_id: &str, running_revision: i64, now: i64,
) -> Result<()> {
    let prior: Option<(String,String,String)> = tx.query_row(
        "SELECT r.id,p.plan_sha256,b.assignment_id FROM sa_headless_plan_dispatch p
         JOIN sa_headless_dispatch_requests r ON r.id=p.request_id
         JOIN sa_work_item_attempts b ON b.assignment_id=r.assignment_id AND b.ticket_id=r.ticket_id
         JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
         WHERE r.ticket_id=?1 AND b.assignment_id=?2 AND a.state='failed'
           AND r.state='admitted' AND r.expected_revision=?3
           AND b.confirmed_revision=r.expected_revision AND p.continue_on_failure=1
           AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=b.item_id)
           AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=b.item_id)
           AND NOT EXISTS(SELECT 1 FROM sa_headless_plan_dispatch n WHERE n.previous_request_id=r.id)",
        params![ticket_id,assignment_id,running_revision.saturating_sub(1)],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
    ).optional().map_err(|e|e.to_string())?;
    if prior.is_none() { return Ok(()); }
    if global_pause_on(tx)? {
        return Err("Bots globally paused; independent continuation denied.".into());
    }
    advance_reviewed_plan(store,tx,ticket_id,running_revision,now,prior)
}

fn advance_reviewed_plan(
    store: &Store, tx: &Transaction<'_>, ticket_id: &str, decision_revision: i64,
    now: i64, prior: Option<(String,String,String)>,
) -> Result<()> {
    let Some((previous,digest,assignment_id))=prior else {return Ok(());};
    let ticket=get_ticket(store,ticket_id)?;
    if !matches!(ticket.state.as_str(),"queued"|"blocked")
        || ticket.revision!=decision_revision.saturating_add(1) {
        return Ok(());
    }
    // A human decision and its next reviewed intent must not depend on
    // unrelated Tickets' rejection audits. The live scheduler or an explicit
    // new request can retire those receipts; the raw global capacity check
    // below still counts them and any active reviewed-chain reservations.
    maintain_pending(tx,Some(ticket_id),now)?;
    let pending:bool=tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_headless_dispatch_requests WHERE ticket_id=?1 AND state='pending')",
        [ticket_id],|r|r.get(0),
    ).map_err(|e|e.to_string())?;
    // The previous Assignment's slot was released by the decision's
    // Ticket transition inside this transaction. A new continuation may
    // consume it before any other SQLite writer can acquire capacity.
    let occupied = pending || dispatch_slots_used(tx, now)? >= MAX_DISPATCH_SLOTS;
    let ready=super::next_work_item_with_preference(store,ticket_id,true)
        .is_ok_and(|item|item.is_some_and(|w|w.assignment_id.is_none()));
    let current_plan=plan_digest(tx,ticket_id)?;
    let previous_attempt=previous_item_attempt(tx,ticket_id,&assignment_id)?;
    if occupied || !ready || attempt_plan_digest(&current_plan,previous_attempt.as_deref())!=digest {
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'headless_plan_progression_paused','Plan changed, queue occupied or next item not new; explicit dispatch required',?2)",
            params![ticket_id,now],
        ).map_err(|e|e.to_string())?;
        return Ok(());
    }
    // The human decided the previous WorkItem, not a promise that its next
    // dispatch can be persisted. Roll back any partial continuation and keep
    // the decision only if a durable pause receipt can be written.
    tx.execute_batch("SAVEPOINT sa_plan_continuation")
        .map_err(|e|e.to_string())?;
    let continuation = (|| -> Result<()> {
        let key=format!("plan-next.{}",storage::id());
        let request=enqueue_in_transaction(store,tx,ticket_id,ticket.revision,&key,now,Some(ticket_id))?;
        // Only the explicitly requested retry may repeat an item. Every automatic
        // continuation is bound to a new item and the original plain plan digest.
        let failure_policy = continue_on_failure(tx,&previous)?;
        bind_plan(tx,&request,&current_plan,Some(&previous),failure_policy,now)?;
        if desktop_authorized(tx,&previous)? { mark_desktop(tx,&request.id)?; }
        Ok(())
    })();
    if continuation.is_err() {
        tx.execute_batch("ROLLBACK TO sa_plan_continuation; RELEASE sa_plan_continuation")
            .map_err(|e|e.to_string())?;
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'headless_plan_progression_paused','Next dispatch could not be persisted; explicit dispatch required',?2)",
            params![ticket_id,now],
        ).map_err(|e|e.to_string())?;
    } else {
        tx.execute_batch("RELEASE sa_plan_continuation").map_err(|e|e.to_string())?;
    }
    Ok(())
}

pub(crate) fn headless_enqueue(
    database_path: &std::path::Path, ticket_id: &str, revision: i64, key: &str,
) -> Result<String> {
    let store = open_headless_transition_store(database_path)?;
    let request = enqueue(&store, ticket_id, revision, key)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "dispatchRequest": request,
        "providerDispatchedByCommand": false,
        "grantIssued": false,
        "externalEffectReplayed": false,
    })).map_err(|e| e.to_string())
}

pub(crate) fn headless_enqueue_plan(
    database_path: &std::path::Path, ticket_id: &str, revision: i64, key: &str,
) -> Result<String> {
    let store=open_headless_transition_store(database_path)?;
    let request=enqueue_plan(&store,ticket_id,revision,key)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "dispatchRequest":request,"planProgressionRequested":true,
        "humanAcceptanceStillRequired":true,"providerDispatchedByCommand":false,
        "grantIssued":false,"externalEffectReplayed":false,
    })).map_err(|e|e.to_string())
}

pub(crate) fn headless_enqueue_plan_continuing_independent(
    database_path: &std::path::Path, ticket_id: &str, revision: i64, key: &str,
) -> Result<String> {
    let store=open_headless_transition_store(database_path)?;
    let request=enqueue_plan_continuing_independent(&store,ticket_id,revision,key,false)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "dispatchRequest":request,"planProgressionRequested":true,
        "continueIndependentOnFailure":true,"humanAcceptanceStillRequired":true,
        "providerDispatchedByCommand":false,"grantIssued":false,"externalEffectReplayed":false,
    })).map_err(|e|e.to_string())
}

pub(crate) fn headless_enqueue_selected_retry(
    database_path: &std::path::Path, ticket_id: &str, revision: i64,
    key: &str, previous_assignment: &str,
) -> Result<String> {
    let store=open_headless_transition_store(database_path)?;
    let request=enqueue_selected_retry(&store,ticket_id,revision,key,previous_assignment,false)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "dispatchRequest":request,"selectedRetryAssignmentId":previous_assignment,
        "planProgressionRequested":true,"humanAcceptanceStillRequired":true,
        "providerDispatchedByCommand":false,"grantIssued":false,"externalEffectReplayed":false,
    })).map_err(|e|e.to_string())
}

/// Cancel only the exact local operator intent, not a reserved Assignment.
/// The expected revision belongs to the request, so a stale confirmation
/// remains cancellable after a WorkItem plan changes the Ticket revision.
pub(super) fn cancel(
    store: &Store, ticket_id: &str, revision: i64, key: &str,
) -> Result<DispatchRequest> {
    if !valid_key(key) || revision < 0 || ticket_id.is_empty() || ticket_id.len() > 128
        || !ticket_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'))
    {
        return Err("Cancellation requires a bounded Ticket ID, request revision and stable request key.".into());
    }
    let tx = Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let ticket = get_ticket(store, ticket_id)?;
    if ticket.actor != "local-user" {
        return Err("Only a local operator Demand dispatch can be cancelled.".into());
    }
    let prior = by_key(store, ticket_id, key)?.ok_or("Dispatch request not found.")?;
    if prior.expected_revision != revision {
        return Err("Dispatch request key is bound to another Ticket revision.".into());
    }
    match prior.state.as_str() {
        "rejected" => {
            tx.commit().map_err(|e| e.to_string())?;
            return Ok(prior);
        }
        "pending" => {}
        _ => return Err("Dispatch already admitted; use native Ticket Stop or recovery.".into()),
    }
    let now = storage::now();
    let changed = tx.execute(
        "UPDATE sa_headless_dispatch_requests
         SET state='rejected',rejection='cancelled by local operator',updated_at=?2
         WHERE id=?1 AND ticket_id=?3 AND expected_revision=?4 AND state='pending'",
        params![prior.id,now,ticket_id,revision],
    ).map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("Dispatch request was already settled or changed.".into());
    }
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'headless_dispatch_rejected',?2,?3)",
        params![ticket_id,format!("Dispatch request {} rejected: cancelled by local operator",prior.id),now],
    ).map_err(|e| e.to_string())?;
    let request = by_key(store, ticket_id, key)?.ok_or("Dispatch request was not persisted.")?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(request)
}

pub(crate) fn headless_cancel(
    database_path: &std::path::Path, ticket_id: &str, revision: i64, key: &str,
) -> Result<String> {
    let store = open_headless_transition_store(database_path)?;
    let request = cancel(&store, ticket_id, revision, key)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "dispatchRequest": request,
        "providerDispatchedByCommand": false,
        "grantIssued": false,
        "externalEffectReplayed": false,
    })).map_err(|e| e.to_string())
}

/// Bounded FIFO snapshot: one occupied checkout must not prevent an
/// independently authorized Demand from reaching native admission.
pub(super) fn pending_batch(store: &Store) -> Result<Vec<DispatchRequest>> {
    let mut statement = store.db.prepare(
        &format!("{SELECT} WHERE state='pending' ORDER BY created_at,id LIMIT 200"),
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map([], row).map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
}

/// Rejection-only host filter for Desktop queue selection and recovery.
/// A historical CLI intent cannot gain Desktop authority merely by reopening
/// the application. A Coordinator continuation must have its own durable
/// enqueue receipt and the admitted Desktop origin on the same Ticket.
/// Final admission still recalculates the exact continuation key and checks
/// the current revision, assignment, mandate and consumption CAS.
const DESKTOP_PENDING_AUTHORITY: &str = "
    EXISTS(SELECT 1 FROM sa_desktop_plan_dispatch d
           WHERE d.request_id=sa_headless_dispatch_requests.id)
    OR EXISTS(SELECT 1 FROM sa_desktop_source_dispatch d
              WHERE d.request_id=sa_headless_dispatch_requests.id)
    OR EXISTS(SELECT 1 FROM sa_desktop_manual_dispatch d
              WHERE d.request_id=sa_headless_dispatch_requests.id)
    OR (sa_headless_dispatch_requests.request_key LIKE 'coordinator-next.%'
        AND sa_headless_dispatch_requests.kind='coordinated'
        AND EXISTS(SELECT 1 FROM sa_audit queued
            WHERE queued.ticket_id=sa_headless_dispatch_requests.ticket_id
              AND queued.kind='coordinator_continuation_queued'
              AND queued.detail=sa_headless_dispatch_requests.id)
        AND EXISTS(SELECT 1 FROM sa_native_coordinator_continuation c
            JOIN sa_headless_dispatch_requests initial ON initial.id=c.initial_request_id
              AND initial.ticket_id=c.ticket_id
            WHERE c.ticket_id=sa_headless_dispatch_requests.ticket_id AND c.desktop_allowed=1
              AND initial.kind='retry' AND initial.state='admitted'
              AND ((initial.request_key='manual-create.initial' AND EXISTS(
                    SELECT 1 FROM sa_desktop_manual_dispatch desktop WHERE desktop.request_id=initial.id))
                OR (initial.request_key='source-create.initial' AND EXISTS(
                    SELECT 1 FROM sa_desktop_source_dispatch source WHERE source.request_id=initial.id)))))";

/// Retire unconsumed legacy non-Desktop intents before selecting the live
/// Desktop queue. Preserve admitted receipts and Ticket revisions; the user
/// may explicitly recover the original Demand without inheriting old consent.
pub(super) fn reconcile_desktop_pending(store: &Store) -> Result<()> {
    super::require_desktop_execution()?;
    let obsolete = format!("state='pending' AND NOT ({DESKTOP_PENDING_AUTHORITY})");
    let present: bool = store.db.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM sa_headless_dispatch_requests WHERE {obsolete})"),
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !present { return Ok(()); }
    let tx = Transaction::new_unchecked(
        &store.db, rusqlite::TransactionBehavior::Immediate,
    ).map_err(|e| e.to_string())?;
    let now = storage::now();
    tx.execute(
        &format!("INSERT INTO sa_audit(ticket_id,kind,detail,at)
         SELECT ticket_id,'headless_dispatch_rejected',
         'Dispatch request ' || id || ' rejected: Desktop authorization required',?1
         FROM sa_headless_dispatch_requests WHERE {obsolete}"),
        [now],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        &format!("UPDATE sa_headless_dispatch_requests
         SET state='rejected',rejection='Desktop authorization required',updated_at=?1
         WHERE {obsolete}"),
        [now],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

/// Desktop consumes only dispatches explicitly authorized on Desktop.
/// A serve process cannot consume any SuperAgent intent. The unfiltered
/// branch remains for historical native receipt inspection/tests.
pub(super) fn pending_for_host(store: &Store, desktop_only: bool) -> Result<Vec<DispatchRequest>> {
    if crate::headless::active() || globally_paused(store)? { return Ok(Vec::new()); }
    if !desktop_only { return pending_batch(store); }
    let mut stmt = store.db.prepare(&format!(
        "{SELECT} WHERE state='pending' AND ({DESKTOP_PENDING_AUTHORITY})
         ORDER BY created_at,id LIMIT 200"
    )).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], row).map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
}

#[cfg(test)]
pub(super) fn next_pending(store: &Store) -> Result<Option<DispatchRequest>> {
    Ok(pending_batch(store)?.into_iter().next())
}

pub(super) fn is_current(request: &DispatchRequest, now: i64) -> bool {
    request.created_at > 0 && now >= request.created_at
        && now.saturating_sub(request.created_at) < MAX_REQUEST_AGE_MS
}

/// Source-specific initial dispatch consent is bounded by its exact Observe
/// activation until an Assignment is admitted. Historical provenance and a
/// later, independently authorized manual dispatch are not source authority.
fn require_current_initial_source_dispatch(
    tx: &Transaction<'_>, request: &DispatchRequest, ticket: &Ticket,
) -> Result<()> {
    let bound: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_audit
         WHERE ticket_id=?1 AND kind='source_dispatch_authorized' AND detail=?2)",
        params![ticket.id,request.id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !bound {
        // The reserved native key cannot become ordinary manual authority
        // when its independent authorization receipt is missing or damaged.
        if request.request_key == OBSERVED_INITIAL_KEY {
            return Err("Initial source dispatch authorization receipt missing or changed; explicit recovery required.".into());
        }
        return Ok(());
    }
    let current: bool = tx.query_row(
        "SELECT EXISTS(
         SELECT 1 FROM sa_audit a
         JOIN sa_tickets t ON t.id=a.ticket_id
         JOIN sa_event_sources src ON src.orchestration_id=t.orchestration_id
         JOIN sa_event_decisions d ON d.source_id=src.id
           AND d.policy_revision=src.policy_revision
         JOIN sa_event_occurrences occurrence ON occurrence.source_id=d.source_id
           AND occurrence.delivery_id=d.delivery_id
         JOIN sa_source_repository_identity repo ON repo.source_id=src.id
         JOIN sa_source_actor_identity actor ON actor.source_id=src.id
         WHERE a.ticket_id=?1 AND a.kind IN ('source_issue_admitted','source_pull_admitted')
           AND a.detail=src.id||' / '||d.delivery_id||' / '||src.policy_revision||' / '||t.policy_revision
           AND repo.repository_id>0 AND actor.actor_id>0
           AND ((a.kind='source_issue_admitted'
                 AND d.event_kind IN ('issues.opened','issues.reopened','issues.assigned')
                 AND d.subject_key LIKE 'issue:%')
             OR (a.kind='source_pull_admitted'
                 AND d.event_kind IN ('pull_request.opened','pull_request.reopened','pull_request.assigned')
                 AND d.subject_key LIKE 'pull:%'))
           AND EXISTS(SELECT 1 FROM sa_audit subject
             WHERE subject.ticket_id=t.id
               AND subject.kind=CASE a.kind WHEN 'source_issue_admitted'
                 THEN 'source_issue_subject' ELSE 'source_pull_subject' END
               AND subject.detail=CAST(repo.repository_id AS TEXT)||' / '||d.subject_key)
           AND src.mode='observe' AND d.decision='observed_permitted'
           AND d.repository=src.repository COLLATE NOCASE
           AND d.actor=src.actor_filter COLLATE NOCASE AND d.event_kind=src.event_kind
           AND d.at>=repo.attested_at AND d.at>=actor.attested_at
           AND occurrence.occurred_at>0 AND src.last_sequence>=d.sequence
           AND EXISTS(SELECT 1 FROM sa_source_thread_links link
             WHERE link.source_id=src.id AND link.ticket_id=t.id AND link.subject_key=d.subject_key)
           AND NOT EXISTS(SELECT 1 FROM sa_event_decisions newer
             WHERE newer.source_id=src.id AND newer.sequence>src.last_sequence)
           AND NOT EXISTS(SELECT 1 FROM sa_source_history_gaps gap
             WHERE gap.source_id=src.id AND gap.cursor_sequence=src.last_sequence
               AND gap.verified_at IS NULL))",
        [&ticket.id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if request.request_key != OBSERVED_INITIAL_KEY || !current {
        return Err("Initial source dispatch authority changed; inspect the Demand before authorizing new work.".into());
    }
    Ok(())
}

/// Reject unconsumed initial dispatches on source policy revocation, or
/// only the exact admitted thread on explicit unlink. The caller owns the
/// transaction; relinking context never restores a consumed authorization.
pub(super) fn reject_initial_source_pending(
    tx: &Transaction<'_>, source_id: &str, link_scope: Option<(&str, &str)>, now: i64,
) -> Result<()> {
    let (ticket_id, subject, reason) = match link_scope {
        Some((ticket, subject)) => (Some(ticket), Some(subject), "Source thread unlinked"),
        None => (None, None, "Source policy changed"),
    };
    // Explicit source revocation also retires the optional no-click continuation.
    // Keep a durable tombstone so unlink/relink cannot revive consent.
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         SELECT DISTINCT opt.ticket_id,'source_continuation_revoked',?6,?2
         FROM sa_native_coordinator_continuation opt
         JOIN sa_desktop_source_dispatch desktop ON desktop.request_id=opt.initial_request_id
         JOIN sa_audit marker ON marker.ticket_id=opt.ticket_id AND marker.kind='source_dispatch_authorized'
              AND marker.detail=opt.initial_request_id
         JOIN sa_audit selection ON selection.ticket_id=opt.ticket_id
         WHERE (?4 IS NULL OR opt.ticket_id=?4)
           AND selection.kind IN ('source_issue_admitted','source_pull_admitted')
           AND substr(selection.detail,1,length(?1)+3)=?1||' / '
           AND (?5 IS NULL OR EXISTS(
             SELECT 1 FROM sa_event_decisions d JOIN sa_tickets t ON t.id=opt.ticket_id
             WHERE d.source_id=?1 AND d.subject_key=?5
               AND selection.detail=?1||' / '||d.delivery_id||' / '||d.policy_revision||' / '||t.policy_revision))
           AND NOT EXISTS(SELECT 1 FROM sa_audit revoked WHERE revoked.ticket_id=opt.ticket_id
                 AND revoked.kind='source_continuation_revoked')
           AND NOT EXISTS(SELECT 1 FROM sa_headless_dispatch_requests consumed
                 WHERE consumed.ticket_id=opt.ticket_id AND consumed.request_key LIKE 'coordinator-next.%'
                   AND consumed.state='admitted')",
        params![source_id,now,OBSERVED_INITIAL_KEY,ticket_id,subject,reason],
    ).map_err(|e| e.to_string())?;
    let predicate = "state='pending' AND (request_key=?3 OR request_key LIKE 'coordinator-next.%')
      AND (?4 IS NULL OR ticket_id=?4) AND EXISTS(
        SELECT 1 FROM sa_audit marker
        JOIN sa_audit selection ON selection.ticket_id=marker.ticket_id
        WHERE marker.ticket_id=sa_headless_dispatch_requests.ticket_id
          AND marker.kind='source_dispatch_authorized'
          AND (marker.detail=sa_headless_dispatch_requests.id OR (
              sa_headless_dispatch_requests.request_key LIKE 'coordinator-next.%'
              AND EXISTS(SELECT 1 FROM sa_native_coordinator_continuation opt
                  WHERE opt.ticket_id=marker.ticket_id AND opt.initial_request_id=marker.detail
                    AND EXISTS(SELECT 1 FROM sa_audit revoked WHERE revoked.ticket_id=opt.ticket_id
                        AND revoked.kind='source_continuation_revoked'))))
          AND selection.kind IN ('source_issue_admitted','source_pull_admitted')
          AND substr(selection.detail,1,length(?1)+3)=?1||' / '
          AND (?5 IS NULL OR EXISTS(
            SELECT 1 FROM sa_event_decisions d JOIN sa_tickets t ON t.id=marker.ticket_id
            WHERE d.source_id=?1 AND d.subject_key=?5
              AND selection.detail=?1||' / '||d.delivery_id||' / '||d.policy_revision||' / '||t.policy_revision)))";
    tx.execute(
        &format!("INSERT INTO sa_audit(ticket_id,kind,detail,at)
          SELECT ticket_id,'headless_dispatch_rejected',
            'Dispatch request '||id||' rejected: '||?6,?2
          FROM sa_headless_dispatch_requests WHERE {predicate}"),
        params![source_id,now,OBSERVED_INITIAL_KEY,ticket_id,subject,reason],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        &format!("UPDATE sa_headless_dispatch_requests
          SET state='rejected',rejection=?6,updated_at=?2
          WHERE {predicate}"),
        params![source_id,now,OBSERVED_INITIAL_KEY,ticket_id,subject,reason],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Validate the same immutable Desktop-origin continuation before preparing
/// a scoped Worker and again when consuming its native Assignment transaction.
/// A queue-selection prefix is not authority: require the exact pending row,
/// its request-specific audit receipt and the freshly derived continuation key.
pub(super) fn require_coordinator_continuation(
    tx: &Transaction<'_>, request: &DispatchRequest, ticket: &Ticket,
    new_assignment: Option<&str>, now: i64,
) -> Result<()> {
    if ticket.state != "queued" || request.ticket_id != ticket.id
        || request.expected_revision != ticket.revision || request.kind != "coordinated"
        || request.state != "pending" || !is_current(request, now)
        || coordinator_continuation_key(tx, ticket, new_assignment)? != request.request_key
    {
        return Err("Coordinator continuation request identity changed.".into());
    }
    let bound: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_headless_dispatch_requests r
         JOIN sa_audit a ON a.ticket_id=r.ticket_id
           AND a.kind='coordinator_continuation_queued' AND a.detail=r.id
         WHERE r.id=?1 AND r.ticket_id=?2 AND r.expected_revision=?3
           AND r.request_key=?4 AND r.kind='coordinated'
           AND r.state='pending' AND r.created_at=?5)",
        params![request.id,ticket.id,ticket.revision,request.request_key,request.created_at],
        |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !bound { return Err("Coordinator continuation receipt missing or changed.".into()); }
    Ok(())
}

/// Called from inside native Assignment admission, after the Assignment and
/// WorkItem binding have been inserted but before commit. A failed CAS rolls
/// back the entire native reservation, not just this request.
pub(super) fn consume(
    tx: &Transaction<'_>, request: &DispatchRequest, ticket: &Ticket,
    assignment_id: &str, now: i64,
) -> Result<()> {
    if global_pause_on(tx)? {
        return Err("Bots are globally paused; dispatch admission denied.".into());
    }
    let expected_kind = match ticket.state.as_str() {
        "blocked" => "retry",
        "queued" => "coordinated",
        _ => return Err("Headless dispatch is not in its requested admission state.".into()),
    };
    if request.ticket_id != ticket.id || request.expected_revision != ticket.revision
        || request.kind != expected_kind || !is_current(request, now)
    {
        return Err("Headless dispatch request is stale, expired or bound to a different Demand.".into());
    }
    require_current_initial_source_dispatch(tx, request, ticket)?;
    let continuation_bound: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1
         AND kind='coordinator_continuation_queued' AND detail=?2)",
        params![ticket.id,request.id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if request.request_key.starts_with(COORDINATOR_NEXT_PREFIX) || continuation_bound {
        require_coordinator_continuation(tx, request, ticket, Some(assignment_id), now)?;
    }
    if request.request_key == MANUAL_INITIAL_KEY {
        let authorized: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1
             AND kind='manual_dispatch_authorized' AND detail=?2)",
            params![ticket.id,request.id], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if !authorized {
            return Err("Initial manual dispatch authorization receipt missing; explicit recovery required.".into());
        }
    }
    if let Some(digest)=checked_plan_binding(tx,request)? {
        let previous=previous_item_attempt(tx,&ticket.id,assignment_id)?;
        if (previous.is_some() && expected_kind!="retry")
            || attempt_plan_digest(&plan_digest(tx,&ticket.id)?,previous.as_deref())!=digest
        {
            return Err("Reviewed WorkItem plan or prior attempt changed; progression authorization is stale.".into());
        }
    }
    let changed = tx.execute(
        "UPDATE sa_headless_dispatch_requests SET state='admitted',assignment_id=?2,updated_at=?3
         WHERE id=?1 AND ticket_id=?4 AND expected_revision=?5 AND kind=?6
           AND state='pending' AND created_at=?7 AND request_key=?8",
        params![request.id,assignment_id,now,ticket.id,ticket.revision,expected_kind,request.created_at,request.request_key],
    ).map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("Headless dispatch request was already settled or changed.".into());
    }
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'headless_dispatch_admitted',?2,?3)",
        params![ticket.id,format!("Dispatch request {} reserved native Assignment {assignment_id}",request.id),now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// An occupied, still-current request can wait. A terminal pre-admission
/// rejection also lets the bounded poll scan continue: it did not reserve
/// an Assignment. An admitted receipt always consumes the poll's admission
/// budget, even if delivery subsequently failed or another host admitted it.
pub(super) fn settle_poll_failure(
    store: &Store, request: &DispatchRequest, reason: &str,
) -> Result<bool> {
    let busy = reason == super::RETRY_WORKER_OCCUPIED
        || reason == super::COORDINATED_WORKER_OCCUPIED
        || reason == super::INITIAL_COORDINATOR_OCCUPIED;
    let rejection = if busy {
        "Explicit headless dispatch request expired; inspect the Demand and confirm a new request."
    } else if matches!(reason,
        "Demand changed before native retry admission; refresh and confirm again."
        | "Only a blocked SuperAgent ticket can be retried manually."
        | "SuperAgent has unresolved external effects; reconcile before retry."
        | "SuperAgent has unresolved external effects; reconcile before coordinated dispatch."
        | "SuperAgent remains disabled or globally paused."
        | "Orchestration or bots are paused; coordinated dispatch denied."
        | "Configured Council reviewers require a native task-bound review."
        | "Configured Council reviewers require native task-bound review."
        | "Original worker or coordinator is unavailable or out of scope."
        | "Original mandate expired, was revoked or differs from current policy."
        | "Coordinator evidence is stale; a worker retry cannot bypass coordination."
        | "Manual worker retry limit reached; create a new authorized ticket."
        | "Manual worker attempt limit reached; no further WorkItem may be dispatched."
        | "Coordinator has not produced a current, dispatchable plan."
        | "A selected bot is unavailable or outside the immutable project scope."
        | "Coordinator plan or original workspace is no longer current."
        | "Coordinator plan cannot extend an expired or revised mandate."
        | "Coordinator dispatch intent is stale or no longer pending."
        | "Initial Coordinator mandate or Demand scope is stale, revoked or unavailable."
        | "Admitted Coordinator is paused."
        | "Multi-member Ticket has no admitted Team profile."
        | "Multi-member Team roster changed since Demand admission; retry denied."
        | "Multi-member Team roster changed since Demand admission; coordinated dispatch denied."
    ) {
        // Exact native literals only. Never retain interpolated errors, raw
        // filesystem paths, provider output, database text or credentials.
        reason
    } else {
        "Native dispatch failed before admission; inspect the Demand and confirm new work."
    };
    poll_after_settlement(store, request, settle_pending(store, request, rejection, busy))
}

/// Rejection is terminal for this key. Return whether the poll may continue
/// without exceeding its one-native-reservation budget.
pub(super) fn reject_pending(store: &Store, request: &DispatchRequest, reason: &str) -> Result<bool> {
    poll_after_settlement(store, request, settle_pending(store, request, reason, false))
}

/// A failed settlement transaction leaves its receipt untouched. Do not let
/// one Ticket's failed audit starve every independent pending intent. Re-read
/// the exact durable identity after rollback; only an unadmitted receipt may
/// allow this poll to continue. Missing/ambiguous evidence remains fail-closed.
fn poll_after_settlement(
    store: &Store, request: &DispatchRequest, settlement: Result<bool>,
) -> Result<bool> {
    let error = match settlement {
        Ok(proceed) => return Ok(proceed),
        Err(error) => error,
    };
    let receipt: Option<(String, Option<String>)> = store.db.query_row(
        "SELECT state,assignment_id FROM sa_headless_dispatch_requests
         WHERE id=?1 AND ticket_id=?2 AND expected_revision=?3 AND kind=?4 AND created_at=?5
           AND request_key=?6",
        params![request.id, request.ticket_id, request.expected_revision, request.kind, request.created_at, request.request_key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().map_err(|e| e.to_string())?;
    match receipt {
        Some((state, None)) if matches!(state.as_str(), "pending" | "rejected") => {
            eprintln!("SuperAgent dispatch settlement failed before native admission; receipt preserved for recovery.");
            Ok(true)
        }
        Some((state, Some(_))) if state == "admitted" => {
            eprintln!("SuperAgent dispatch settlement failed after native admission; stopping this poll.");
            Ok(false)
        }
        _ => Err(error),
    }
}

fn settle_pending(
    store: &Store, request: &DispatchRequest, reason: &str, defer_if_busy: bool,
) -> Result<bool> {
    let tx = Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let now = storage::now();
    // The durable receipt, not a stale in-memory snapshot or a provider
    // error string, decides whether this poll has already reserved work.
    let (state, current_revision): (String, i64) = tx.query_row(
        "SELECT r.state,t.revision FROM sa_headless_dispatch_requests r
         JOIN sa_tickets t ON t.id=r.ticket_id
         WHERE r.id=?1 AND r.ticket_id=?2 AND r.expected_revision=?3
           AND r.kind=?4 AND r.created_at=?5 AND r.request_key=?6",
        params![request.id, request.ticket_id, request.expected_revision, request.kind, request.created_at, request.request_key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).map_err(|e| e.to_string())?;
    match state.as_str() {
        "admitted" | "rejected" => {
            tx.commit().map_err(|e| e.to_string())?;
            return Ok(state == "rejected");
        }
        "pending" => {}
        _ => return Err("Invalid native dispatch receipt state.".into()),
    }
    // A busy result may have been produced before another connection
    // revised the Ticket. It is not permission to retain an obsolete intent.
    // Already admitted receipts above remain immutable across revisions.
    let stale = current_revision != request.expected_revision;
    if defer_if_busy && !stale && is_current(request, now) {
        retire_invalid_authority(&tx, Some(&request.ticket_id), now)?;
        tx.commit().map_err(|e| e.to_string())?;
        return Ok(true);
    }
    let reason = if stale { "Ticket revision changed" } else { reason };
    let detail: String = reason.chars().take(500).collect();
    let changed = tx.execute(
        "UPDATE sa_headless_dispatch_requests SET state='rejected',rejection=?2,updated_at=?3
         WHERE id=?1 AND ticket_id=?4 AND expected_revision=?5 AND state='pending'
           AND kind=?6 AND created_at=?7 AND request_key=?8",
        params![request.id,detail,now,request.ticket_id,request.expected_revision,request.kind,request.created_at,request.request_key],
    ).map_err(|e| e.to_string())?;
    if changed != 1 {
        return Err("Dispatch request was already settled or changed.".into());
    }
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'headless_dispatch_rejected',?2,?3)",
        params![request.ticket_id,format!("Dispatch request {} rejected: {detail}",request.id),now],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}


#[cfg(test)]
mod stale_capacity_tests {
    use super::*;

    #[test]
    fn desktop_recovery_requires_the_exact_queued_continuation_receipt() {
        for tampered in [false, true] {
            let path = std::env::temp_dir().join(format!(
                "sa-desktop-continuation-recovery-{}.sqlite3", storage::id()));
            let mut store = Store::open(&path).unwrap();
            store.db.execute(
                "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/disposable-superagent')",
                [],
            ).unwrap();
            for (id, name) in [("router", "Router"), ("worker", "Builder")] {
                store.db.execute(
                    "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                     VALUES(?1,?2,'project','codex','default','plan',?3,?3)",
                    params![id, name, storage::now()],
                ).unwrap();
            }
            let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
                name: "Desktop continuation recovery".into(),
                coordinator_bot_id: "router".into(), worker_bot_id: "worker".into(),
            }).unwrap();
            store.db.execute(
                "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
                [&cfg.id],
            ).unwrap();
            let cfg = configuration(&store, &cfg.id).unwrap();
            let ticket = super::super::queue_desktop_manual_demand(
                &mut store, &super::super::QueuedManualDemandInput {
                    orchestration_id: cfg.id.clone(), objective: "Inspect checkout".into(),
                    request_key: "desktop-recovery-receipt".into(),
                    expected_team_revision: cfg.policy_revision, worker_bot_id: "worker".into(),
                    coordinated: true, max_worker_attempts: Some(1),
                    max_duration_minutes: None, continue_after_coordinator: true,
                },
            ).unwrap();
            let initial = initial_manual_request(&store, &ticket.id).unwrap().unwrap();
            assert_eq!(pending_for_host(&store, true).unwrap()[0].id, initial.id);
            super::super::prepare_initial_coordinator(&mut store, &initial, false).unwrap();
            let session = super::super::assignment_session(&store, &ticket.id).unwrap().unwrap();
            store.message(&session, "user", "Inspect checkout").unwrap();
            store.message(&session, "assistant", "Inspect the tests").unwrap();
            assert!(crate::bots::gateway::settle_native_turn(&store, &session, true).unwrap());
            let queued = get_ticket(&store, &ticket.id).unwrap();
            let request = pending_for_host(&store, true).unwrap().remove(0);
            assert_eq!(request.expected_revision, queued.revision);
            assert!(request.request_key.starts_with(COORDINATOR_NEXT_PREFIX));

            // Keep the exact key, Ticket, revision and valid origin, but change
            // the unadmitted receipt identity without its native enqueue audit.
            let expected_id = if tampered {
                let foreign = storage::id();
                assert_eq!(store.db.execute(
                    "UPDATE sa_headless_dispatch_requests SET id=?2 WHERE id=?1 AND state='pending'",
                    params![&request.id, &foreign],
                ).unwrap(), 1);
                foreign
            } else {
                request.id.clone()
            };
            let eligible = pending_for_host(&store, true).unwrap();
            if tampered {
                assert!(eligible.is_empty(), "Unbound request must not enter the Desktop queue");
            } else {
                assert_eq!(eligible.len(), 1);
                assert_eq!(eligible[0].id, expected_id);
            }
            reconcile_desktop_pending(&store).unwrap();
            reconcile_desktop_pending(&store).unwrap();
            drop(store);
            let store = Store::open(&path).unwrap();
            reconcile_desktop_pending(&store).unwrap();
            let receipt = by_key(&store, &ticket.id, &request.request_key).unwrap().unwrap();
            assert_eq!(receipt.id, expected_id);
            assert_eq!(receipt.state, if tampered { "rejected" } else { "pending" });
            assert_eq!(receipt.rejection.as_deref(),
                if tampered { Some("Desktop authorization required") } else { None });
            assert_eq!(pending_for_host(&store, true).unwrap().len(), usize::from(!tampered));
            assert_eq!(get_ticket(&store, &ticket.id).unwrap().revision, queued.revision);
            assert_eq!(initial_manual_request(&store, &ticket.id).unwrap().unwrap().state, "admitted");
            assert_eq!(store.db.query_row(
                "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1",
                [&ticket.id], |row| row.get::<_, i64>(0),
            ).unwrap(), 1);
            assert_eq!(store.db.query_row(
                "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
                [&ticket.id], |row| row.get::<_, i64>(0),
            ).unwrap(), i64::from(tampered));
            assert!(!mandate(&store, &ticket.id).unwrap().allowed_side_effects);
        }
    }

    #[test]
    fn poll_failure_persists_only_safe_native_reasons_and_preserves_other_intents() {
        let path = std::env::temp_dir().join(format!("sa-poll-private-error-{}.sqlite3", storage::id()));
        let store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-poll-private-error')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name:"Dispatch privacy".into(), coordinator_bot_id:"router".into(),
            worker_bot_id:"worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let stage = |key: &str| {
            let raw = super::super::headless_queue_demand(&path, &cfg.id, "Inspect source", key).unwrap();
            let view: serde_json::Value = serde_json::from_str(&raw).unwrap();
            enqueue(&store, view["ticketId"].as_str().unwrap(), view["revision"].as_i64().unwrap(), key).unwrap()
        };
        let unknown = stage("unknown-error");
        let known = stage("known-denial");
        let independent = stage("independent");
        let private_error = "Provider failure: synthetic-private-token and /private/foreign-checkout";
        assert!(settle_poll_failure(&store, &unknown, private_error).unwrap());
        assert!(settle_poll_failure(&store, &unknown, private_error).unwrap());
        assert!(settle_poll_failure(&store, &known,
            "SuperAgent has unresolved external effects; reconcile before retry.").unwrap());
        let receipt = by_key(&store, &unknown.ticket_id, &unknown.request_key).unwrap().unwrap();
        assert_eq!(receipt.state, "rejected");
        assert_eq!(receipt.rejection.as_deref(), Some("Native dispatch failed before admission; inspect the Demand and confirm new work."));
        assert_eq!(by_key(&store, &known.ticket_id, &known.request_key).unwrap().unwrap().rejection.as_deref(),
            Some("SuperAgent has unresolved external effects; reconcile before retry."));
        let pending = pending_batch(&store).unwrap();
        assert_eq!(pending.len(),1);
        assert_eq!(pending[0].id,independent.id);
        drop(store);
        let reopened = open_headless_transition_store(&path).unwrap();
        let audit: (i64, i64) = reopened.db.query_row(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN instr(detail,?2)>0 OR instr(detail,?3)>0 THEN 1 ELSE 0 END),0)
             FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
            params![&unknown.ticket_id,"synthetic-private-token","/private/foreign-checkout"],
            |row| Ok((row.get(0)?,row.get(1)?)),
        ).unwrap();
        assert_eq!(audit,(1,0));
        assert_eq!(by_key(&reopened, &unknown.ticket_id, &unknown.request_key).unwrap().unwrap().rejection,
            receipt.rejection);
        assert!(super::super::assignment_session(&reopened,&unknown.ticket_id).unwrap().is_none());
        assert_eq!(get_ticket(&reopened,&unknown.ticket_id).unwrap().revision,unknown.expected_revision);
    }

    #[test]
    fn durable_global_pause_fences_peer_dispatch_and_revokes_live_authority_before_resume() {
        let path = std::env::temp_dir().join(format!("sa-peer-pause-{}.sqlite3", storage::id()));
        let store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-peer-pause')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name:"Peer pause".into(), coordinator_bot_id:"router".into(),
            worker_bot_id:"worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let stage = |key: &str| {
            let raw = super::super::headless_queue_demand(&path, &cfg.id, "Inspect source", key).unwrap();
            let view: serde_json::Value = serde_json::from_str(&raw).unwrap();
            enqueue(&store, view["ticketId"].as_str().unwrap(), view["revision"].as_i64().unwrap(), key).unwrap()
        };
        let live = stage("live");
        let pending = stage("pending");
        let mut peer = open_headless_transition_store(&path).unwrap();
        let mut mismatched = live.clone();
        mismatched.request_key = "different-authorization".into();
        assert!(super::super::retry_blocked_with_request(
            &mut peer, &live.ticket_id, live.expected_revision, false, Some(&mismatched),
        ).is_err());
        assert_eq!(get_ticket(&peer, &live.ticket_id).unwrap().revision, live.expected_revision);
        assert!(super::super::assignment_session(&peer, &live.ticket_id).unwrap().is_none());
        assert_eq!(by_key(&peer, &live.ticket_id, "live").unwrap().unwrap().state, "pending");
        super::super::retry_blocked_with_request(
            &mut peer, &live.ticket_id, live.expected_revision, false, Some(&live),
        ).unwrap();
        let session = super::super::assignment_session(&peer, &live.ticket_id).unwrap().unwrap();
        assert!(super::super::read_only_policy(&peer, &session).unwrap().is_some());

        // A failed retirement audit must not reopen admission in a peer.
        store.db.execute_batch(
            "CREATE TRIGGER fail_peer_pause_audit BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_dispatch_rejected'
             BEGIN SELECT RAISE(ABORT,'test pause audit failure'); END;"
        ).unwrap();
        persist_global_pause(&store, || Ok(())).unwrap();
        assert!(reject_all_pending_for_global_pause(&store).is_err());
        assert!(globally_paused(&peer).unwrap());
        assert!(pending_for_host(&peer, false).unwrap().is_empty());
        assert!(enqueue(&peer, &pending.ticket_id, pending.expected_revision, "fresh-while-paused")
            .unwrap_err().contains("globally paused"));
        assert!(super::super::read_only_policy(&peer, &session).is_err());
        assert!(super::super::headless_queue_demand(&path, &cfg.id, "New work", "paused-intake").is_err());
        let mut resumed = false;
        assert!(resume_global_pause(&store, || { resumed = true; Ok(()) }).is_err());
        assert!(!resumed);
        assert!(globally_paused(&peer).unwrap());
        assert_eq!(by_key(&peer, &pending.ticket_id, "pending").unwrap().unwrap().state, "pending");

        // A different connection must see the same latch even without host recovery.
        drop(peer);
        let peer = open_headless_transition_store(&path).unwrap();
        assert!(globally_paused(&peer).unwrap());
        store.db.execute_batch("DROP TRIGGER fail_peer_pause_audit").unwrap();
        resume_global_pause(&store, || Ok(())).unwrap();
        assert!(!globally_paused(&peer).unwrap());
        assert!(mandate(&peer, &live.ticket_id).unwrap().revoked);
        assert!(super::super::read_only_policy(&peer, &session).is_err());
        assert!(super::super::on_run_finished(&peer, &session, true, "late result").unwrap());
        let late = get_ticket(&peer, &live.ticket_id).unwrap();
        assert_eq!(late.state, "blocked");
        assert!(late.evidence.is_none());
        assert_eq!(by_key(&peer, &pending.ticket_id, "pending").unwrap().unwrap().state, "rejected");
        let fresh = enqueue(&peer, &pending.ticket_id, pending.expected_revision, "fresh-after-resume").unwrap();
        assert_eq!(fresh.state, "pending");
        assert_ne!(fresh.id, pending.id);
        assert_eq!(peer.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='global_pause_authority_revoked'",
            [&live.ticket_id], |row| row.get::<_,i64>(0),
        ).unwrap(), 1);
    }

    #[test]
    fn pause_fence_migration_preserves_explicit_pause_across_repeated_upgrade() {
        let path = std::env::temp_dir().join(format!("sa-pause-migration-{}.sqlite3", storage::id()));
        let store = Store::open(&path).unwrap();
        store.db.execute_batch("DROP TABLE sa_global_pause; PRAGMA user_version=64;").unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(pause_state(&store.db).unwrap(), None);
        persist_global_pause(&store, || Ok(())).unwrap();
        store.db.pragma_update(None, "user_version", 64).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(pause_state(&store.db).unwrap(), Some(true));
        assert_eq!(store.db.pragma_query_value(None, "user_version", |row| row.get::<_,i64>(0)).unwrap(),
            storage::SCHEMA_VERSION);
    }

    #[test]
    fn global_pause_rejects_unconsumed_dispatch_authority_without_replaying_on_resume() {
        let path = std::env::temp_dir().join(format!("sa-dispatch-pause-{}.sqlite3", storage::id()));
        let store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-dispatch-pause')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Global pause".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let stage = |key: &str| {
            let raw = super::super::headless_queue_demand(&path, &cfg.id, "Inspect source", key).unwrap();
            let view: serde_json::Value = serde_json::from_str(&raw).unwrap();
            enqueue(&store, view["ticketId"].as_str().unwrap(), view["revision"].as_i64().unwrap(), key).unwrap()
        };
        let first = stage("pause-first");
        let second = stage("pause-second");
        let cancelled = stage("pause-already-cancelled");
        cancel(&store, &cancelled.ticket_id, cancelled.expected_revision, &cancelled.request_key).unwrap();

        store.db.execute_batch(
            "CREATE TRIGGER fail_global_pause_dispatch_audit BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_dispatch_rejected'
             BEGIN SELECT RAISE(ABORT,'test pause audit failure'); END;"
        ).unwrap();
        assert!(reject_all_pending_for_global_pause(&store).is_err());
        assert_eq!(pending_batch(&store).unwrap().len(), 2);
        store.db.execute_batch("DROP TRIGGER fail_global_pause_dispatch_audit").unwrap();

        reject_all_pending_for_global_pause(&store).unwrap();
        reject_all_pending_for_global_pause(&store).unwrap();
        assert!(pending_batch(&store).unwrap().is_empty());
        for request in [&first, &second] {
            let replay = enqueue(&store, &request.ticket_id, request.expected_revision, &request.request_key).unwrap();
            assert_eq!(replay.id, request.id);
            assert_eq!(replay.state, "rejected");
            assert_eq!(replay.rejection.as_deref(), Some("Bots globally paused"));
            assert_eq!(get_ticket(&store, &request.ticket_id).unwrap().revision, request.expected_revision);
            assert!(!mandate(&store, &request.ticket_id).unwrap().revoked);
            assert_eq!(store.db.query_row(
                "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
                [&request.ticket_id], |row| row.get::<_, i64>(0),
            ).unwrap(), 1);
        }
        assert_eq!(by_key(&store, &cancelled.ticket_id, &cancelled.request_key).unwrap().unwrap().rejection.as_deref(),
            Some("cancelled by local operator"));
        drop(store);
        let reopened = Store::open(&path).unwrap();
        assert!(pending_batch(&reopened).unwrap().is_empty());
        assert_eq!(reopened.db.query_row("SELECT COUNT(*) FROM sa_assignments", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
        // An explicit new key after resume can queue the unchanged read-only
        // Demand; the earlier operator intent cannot be implicitly revived.
        let fresh = enqueue(&reopened, &first.ticket_id, first.expected_revision, "pause-fresh").unwrap();
        assert_eq!(fresh.state, "pending");
        assert_ne!(fresh.id, first.id);
    }

    #[test]
    fn restart_retires_only_obsolete_unadmitted_dispatch_intents() {
        let path = std::env::temp_dir().join(format!("sa-dispatch-restart-{}.sqlite3", storage::id()));
        let store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-dispatch-restart')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Restart recovery".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let stage = |key: &str| {
            let raw = super::super::headless_queue_demand(&path, &cfg.id, "Inspect source", key).unwrap();
            let view: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let id = view["ticketId"].as_str().unwrap();
            enqueue(&store, id, view["revision"].as_i64().unwrap(), key).unwrap()
        };
        let expired = stage("expired");
        let stale = stage("stale");
        let current = stage("current");
        let revoked = stage("revoked");
        let expired_mandate = stage("expired-mandate");
        let cancelled = stage("cancelled");
        let tool_drift = stage("tool-drift");
        let noncanonical_tools = stage("noncanonical-tools");
        let ascii_blank_issuer = stage("ascii-blank-issuer");
        let unicode_blank_issuer = stage("unicode-blank-issuer");
        let unresolved_effect = stage("unresolved-effect");
        let missing_profile = stage("missing-profile");
        let missing_budget = stage("missing-budget");
        let stale_budget = stage("stale-budget");
        let legacy = stage("legacy");
        let mut unbound_manual = stage("unbound-manual");
        let mut unbound_source = stage("unbound-source");
        for (request, reserved) in [(&mut unbound_manual, MANUAL_INITIAL_KEY), (&mut unbound_source, OBSERVED_INITIAL_KEY)] {
            // Emulate a receipt persisted by a legacy writer without native intake consent.
            store.db.execute("UPDATE sa_headless_dispatch_requests SET request_key=?2 WHERE id=?1",
                params![&request.id,reserved]).unwrap();
            request.request_key = reserved.into();
        }
        assert!(initial_manual_request(&store, &unbound_manual.ticket_id).is_err());
        assert!(initial_observed_request(&store, &unbound_source.ticket_id).is_err());
        assert_eq!(store.db.execute(
            "DELETE FROM sa_ticket_attempt_limits WHERE ticket_id=?1",
            [&missing_budget.ticket_id],
        ).unwrap(), 1);
        assert_eq!(store.db.execute(
            "UPDATE sa_ticket_attempt_limits SET policy_revision=policy_revision+1 WHERE ticket_id=?1",
            [&stale_budget.ticket_id],
        ).unwrap(), 1);
        for request in [&missing_profile, &legacy] {
            assert_eq!(store.db.execute(
                "DELETE FROM sa_ticket_profiles WHERE ticket_id=?1",
                [&request.ticket_id],
            ).unwrap(), 1);
        }
        assert_eq!(store.db.execute(
            "DELETE FROM sa_ticket_strategies WHERE ticket_id=?1",
            [&legacy.ticket_id],
        ).unwrap(), 1);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_ticket_strategies WHERE ticket_id=?1",
            [&missing_profile.ticket_id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        store.db.execute(
            "UPDATE sa_mandates SET allowed_tools=?2 WHERE ticket_id=?1",
            params![&tool_drift.ticket_id, r#"["shell"]"#],
        ).unwrap();
        store.db.execute(
            "UPDATE sa_mandates SET allowed_tools=?2 WHERE ticket_id=?1",
            params![&noncanonical_tools.ticket_id, "[ ]"],
        ).unwrap();
        for (request, issuer) in [(&ascii_blank_issuer, "\t\n"), (&unicode_blank_issuer, "\u{2003}\u{00a0}")] {
            store.db.execute(
                "UPDATE sa_mandates SET authorization_id=?2 WHERE ticket_id=?1",
                params![&request.ticket_id, issuer],
            ).unwrap();
        }
        // Simulate persisted receipts from another host or an older writer.
        // Recovery must not turn either receipt into new authority.
        for (request, state) in [(&unresolved_effect, "uncertain"), (&current, "applied")] {
            store.db.execute(
                "INSERT INTO sa_effect_receipts
                 (ticket_id,effect_key,payload_sha256,state,created_at,updated_at)
                 VALUES(?1,'github:fixture',?2,?3,?4,?4)",
                params![&request.ticket_id,"d".repeat(64),state,storage::now()],
            ).unwrap();
        }
        store.db.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1", [&revoked.ticket_id]).unwrap();
        store.db.execute("UPDATE sa_mandates SET expires_at=1 WHERE ticket_id=?1", [&expired_mandate.ticket_id]).unwrap();
        cancel(&store, &cancelled.ticket_id, cancelled.expected_revision, "cancelled").unwrap();
        store.db.execute(
            "UPDATE sa_headless_dispatch_requests SET created_at=1 WHERE id=?1",
            [&expired.id],
        ).unwrap();
        store.db.execute("UPDATE sa_tickets SET revision=revision+1 WHERE id=?1",
            [&stale.ticket_id]).unwrap();

        // A failed audit must not prevent the application from starting or
        // retire only a subset of the obsolete intents.
        store.db.execute_batch(
            "CREATE TRIGGER fail_restart_dispatch_audit BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_dispatch_rejected'
             BEGIN SELECT RAISE(ABORT,'test restart audit failure'); END;"
        ).unwrap();
        drop(store);
        let reopened = Store::open(&path).unwrap();
        assert_eq!(pending_batch(&reopened).unwrap().len(), 16);
        reopened.db.execute_batch("DROP TRIGGER fail_restart_dispatch_audit").unwrap();
        drop(reopened);

        let reopened = Store::open(&path).unwrap();
        for (request, reason) in [
            (&expired, "expired or invalid creation time"),
            (&stale, "Ticket revision changed"),
            (&cancelled, "cancelled by local operator"),
            (&revoked, "Native dispatch authority no longer current"),
            (&expired_mandate, "Native dispatch authority no longer current"),
            (&tool_drift, "Native dispatch authority no longer current"),
            (&noncanonical_tools, "Native dispatch authority no longer current"),
            (&ascii_blank_issuer, "Native dispatch authority no longer current"),
            (&unicode_blank_issuer, "Native dispatch authority no longer current"),
            (&unresolved_effect, "Native dispatch authority no longer current"),
            (&missing_profile, "Native dispatch authority no longer current"),
            (&missing_budget, "Native dispatch authority no longer current"),
            (&stale_budget, "Native dispatch authority no longer current"),
            (&unbound_manual, "Native dispatch authority no longer current"),
            (&unbound_source, "Native dispatch authority no longer current"),
        ] {
            let receipt = by_key(&reopened, &request.ticket_id, &request.request_key).unwrap().unwrap();
            assert_eq!(receipt.id, request.id);
            assert_eq!(receipt.state, "rejected");
            assert_eq!(receipt.rejection.as_deref(), Some(reason));
            assert_eq!(reopened.db.query_row(
                "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
                [&request.ticket_id], |row| row.get::<_, i64>(0),
            ).unwrap(), 1);
        }
        let pending = pending_batch(&reopened).unwrap();
        assert_eq!(pending.len(), 2);
        assert!(pending.iter().any(|request| request.id == current.id));
        assert!(pending.iter().any(|request| request.id == legacy.id));
        assert_eq!(effects::unresolved_count(&reopened, &unresolved_effect.ticket_id).unwrap(), 1);
        assert_eq!(effects::unresolved_count(&reopened, &current.ticket_id).unwrap(), 0);
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_assignments", [], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
        drop(reopened);
        let again = Store::open(&path).unwrap();
        let pending = pending_batch(&again).unwrap();
        assert_eq!(pending.len(), 2);
        assert!(pending.iter().any(|request| request.id == current.id));
        assert!(pending.iter().any(|request| request.id == legacy.id));
        assert_eq!(again.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE kind='headless_dispatch_rejected'",
            [], |row| row.get::<_, i64>(0),
        ).unwrap(), 15);
    }

    #[test]
    fn new_dispatch_denies_drifted_ticket_scope_or_blank_mandate_issuer() {
        let path = std::env::temp_dir().join(format!("sa-dispatch-scope-{}.sqlite3", storage::id()));
        let store = Store::open(&path).unwrap();
        for (id, checkout) in [("project", "/tmp/sa-dispatch-scope"), ("other", "/tmp/sa-dispatch-other")] {
            store.db.execute(
                "INSERT INTO projects(id,name,path) VALUES(?1,?1,?2)",
                params![id,checkout],
            ).unwrap();
        }
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Dispatch scope".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        for (case, mutation) in [
            ("ticket-policy", "UPDATE sa_tickets SET policy_revision=policy_revision+1 WHERE id=?1"),
            ("ticket-project", "UPDATE sa_tickets SET project_id='other' WHERE id=?1"),
            ("missing-issuer", "UPDATE sa_mandates SET authorization_id='' WHERE ticket_id=?1"),
            ("blank-issuer", "UPDATE sa_mandates SET authorization_id='  ' WHERE ticket_id=?1"),
            ("noncanonical-tools", "UPDATE sa_mandates SET allowed_tools='[ ]' WHERE ticket_id=?1"),
        ] {
            let raw = super::super::headless_queue_demand(
                &path, &cfg.id, "Inspect source", case,
            ).unwrap();
            let view: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let id = view["ticketId"].as_str().unwrap();
            let revision = view["revision"].as_i64().unwrap();
            store.db.execute(mutation, [id]).unwrap();
            let audit_before: i64 = store.db.query_row(
                "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1",
                [id], |row| row.get(0),
            ).unwrap();
            assert!(enqueue(&store, id, revision, "denied").is_err(), "{case}");
            assert!(by_key(&store, id, "denied").unwrap().is_none(), "{case}");
            assert_eq!(store.db.query_row(
                "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1",
                [id], |row| row.get::<_, i64>(0),
            ).unwrap(), audit_before, "{case}");
            assert_eq!(store.db.query_row(
                "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1",
                [id], |row| row.get::<_, i64>(0),
            ).unwrap(), 0, "{case}");
            assert_eq!(get_ticket(&store, id).unwrap().revision, revision);
        }

        let raw = super::super::headless_queue_demand(
            &path, &cfg.id, "Inspect source", "valid-scope",
        ).unwrap();
        let view: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let id = view["ticketId"].as_str().unwrap();
        let revision = view["revision"].as_i64().unwrap();
        for reserved in [MANUAL_INITIAL_KEY, OBSERVED_INITIAL_KEY] {
            assert!(enqueue(&store, id, revision, reserved).is_err());
            assert!(by_key(&store, id, reserved).unwrap().is_none());
        }
        let request = enqueue(&store, id, revision, "current").unwrap();
        assert_eq!(request.state, "pending");
        // Idempotent inspection of an existing key is not a new grant,
        // even if the scope subsequently becomes invalid.
        store.db.execute(
            "UPDATE sa_mandates SET authorization_id='' WHERE ticket_id=?1", [id],
        ).unwrap();
        let replay = enqueue(&store, id, revision, "current").unwrap();
        assert_eq!(replay.id, request.id);
        assert_eq!(replay.state, "rejected");
        assert_eq!(replay.rejection.as_deref(), Some("Native dispatch authority no longer current"));
        assert!(enqueue(&store, id, revision, "another").is_err());
        assert!(pending_batch(&store).unwrap().is_empty());
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
            [id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
    }

    #[test]
    fn new_dispatch_retires_unrelated_stale_intents_without_touching_current_requests() {
        let path = std::env::temp_dir().join(format!("sa-stale-capacity-{}.sqlite3", storage::id()));
        let store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-stale-capacity')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Dispatch capacity".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let stage = |key: &str| {
            let raw = super::super::headless_queue_demand(&path, &cfg.id, "Inspect source", key).unwrap();
            let view: serde_json::Value = serde_json::from_str(&raw).unwrap();
            (view["ticketId"].as_str().unwrap().to_owned(), view["revision"].as_i64().unwrap())
        };
        let (stale, stale_rev) = stage("stale-demand");
        let (current, current_rev) = stage("current-demand");
        let (fresh, fresh_rev) = stage("fresh-demand");
        let (cleanup, cleanup_rev) = stage("cleanup-demand");
        let old = enqueue(&store, &stale, stale_rev, "old").unwrap();
        let live = enqueue(&store, &current, current_rev, "live").unwrap();
        // Simulate a legacy writer leaving an obsolete intent behind.
        store.db.execute("UPDATE sa_tickets SET revision=revision+1 WHERE id=?1", [&stale]).unwrap();
        store.db.execute_batch(
            "CREATE TRIGGER fail_stale_audit BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_dispatch_rejected'
             BEGIN SELECT RAISE(ABORT,'test audit failure'); END;"
        ).unwrap();
        // A retry of an existing live key is receipt recovery, not a new
        // reservation. An unrelated failed audit must not hide that receipt.
        let replay = enqueue(&store, &current, current_rev, "live").unwrap();
        assert_eq!(replay.id, live.id);
        assert_eq!(replay.state, "pending");
        assert!(enqueue(&store, &current, current_rev + 1, "live").is_err());
        // The stale request itself still requires its own durable rejection.
        assert!(enqueue(&store, &stale, stale_rev, "old").is_err());
        // A new key cannot skip failed retirement on its own Ticket.
        assert!(enqueue(&store, &stale, stale_rev + 1, "another").is_err());
        assert!(by_key(&store, &stale, "another").unwrap().is_none());
        let next = enqueue(&store, &fresh, fresh_rev, "new").unwrap();
        assert_eq!(next.state, "pending");
        assert_eq!(by_key(&store, &stale, "old").unwrap().unwrap().state, "pending");
        assert_eq!(enqueue(&store, &fresh, fresh_rev, "new").unwrap().id, next.id);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_maintenance_deferred'",
            [&fresh], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
            [&stale], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
        store.db.execute_batch("DROP TRIGGER fail_stale_audit;").unwrap();

        // Healthy maintenance still retires the stale intent on a fresh request.
        enqueue(&store, &cleanup, cleanup_rev, "cleanup").unwrap();
        cancel(&store, &cleanup, cleanup_rev, "cleanup").unwrap();
        let retired = by_key(&store, &stale, "old").unwrap().unwrap();
        assert_eq!(retired.id, old.id);
        assert_eq!(retired.state, "rejected");
        assert_eq!(retired.rejection.as_deref(), Some("Ticket revision changed"));
        assert_eq!(by_key(&store, &current, "live").unwrap().unwrap().id, live.id);
        assert_eq!(by_key(&store, &current, "live").unwrap().unwrap().state, "pending");
        assert_eq!(enqueue(&store, &fresh, fresh_rev, "new").unwrap().id, next.id);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
            [&stale], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id IN (?1,?2,?3)",
            params![stale,current,fresh], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);

        // A delayed busy result from another host must recheck the current
        // Ticket revision, not merely the immutable request's own lifetime.
        assert!(settle_poll_failure(&store, &live, super::super::RETRY_WORKER_OCCUPIED).unwrap());
        assert_eq!(by_key(&store, &current, "live").unwrap().unwrap().state, "pending");
        let other_host = Store::open(&path).unwrap();
        other_host.db.execute(
            "UPDATE sa_tickets SET revision=revision+1 WHERE id=?1", [&current],
        ).unwrap();
        store.db.execute_batch(
            "CREATE TRIGGER fail_busy_audit BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_dispatch_rejected'
             BEGIN SELECT RAISE(ABORT,'test audit failure'); END;"
        ).unwrap();
        // A terminal receipt remains inspectable even while another Ticket
        // cannot settle. Its original rejection is never relabeled.
        let replay = enqueue(&store, &stale, stale_rev, "old").unwrap();
        assert_eq!(replay.id, old.id);
        assert_eq!(replay.rejection.as_deref(), Some("Ticket revision changed"));
        assert!(settle_pending(&store, &live, "test busy settlement", true).is_err());
        // Both host poll paths must continue past a failed rejection only
        // after independently re-reading an unadmitted durable receipt.
        assert!(settle_poll_failure(&store, &live, super::super::RETRY_WORKER_OCCUPIED).unwrap());
        assert!(reject_pending(&store, &live, "test expiry settlement").unwrap());
        assert_eq!(by_key(&store, &current, "live").unwrap().unwrap().state, "pending");
        assert_eq!(by_key(&store, &fresh, "new").unwrap().unwrap().state, "pending");
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
            [&current], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
        let mut mismatched = live.clone();
        mismatched.created_at = live.created_at.saturating_add(1);
        assert!(poll_after_settlement(&store, &mismatched, Err("test settlement failure".into())).is_err());
        store.db.execute_batch("DROP TRIGGER fail_busy_audit;").unwrap();

        // The whole immutable intent identity, not just its id and Ticket
        // revision, is required even when the genuine request is obsolete.
        for field in 0..3 {
            let mut mismatched = live.clone();
            match field {
                0 => mismatched.created_at = live.created_at.saturating_add(1),
                1 => mismatched.kind = "coordinated".into(),
                _ => mismatched.request_key = "different-authorization".into(),
            }
            assert!(settle_poll_failure(&store, &mismatched, super::super::RETRY_WORKER_OCCUPIED).is_err());
            assert!(reject_pending(&store, &mismatched, "wrong intent").is_err());
            assert_eq!(by_key(&store, &current, "live").unwrap().unwrap().state, "pending");
            assert_eq!(store.db.query_row(
                "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
                [&current], |row| row.get::<_, i64>(0),
            ).unwrap(), 0);
        }

        assert!(settle_poll_failure(&store, &live, super::super::RETRY_WORKER_OCCUPIED).unwrap());
        assert!(settle_poll_failure(&other_host, &live, super::super::RETRY_WORKER_OCCUPIED).unwrap());
        let reopened = Store::open_read_only(&path).unwrap();
        let receipt = by_key(&reopened, &current, "live").unwrap().unwrap();
        assert_eq!(receipt.state, "rejected");
        assert_eq!(receipt.rejection.as_deref(), Some("Ticket revision changed"));
        assert_eq!(pending_batch(&reopened).unwrap()[0].id, next.id);
        // A delayed busy result must also retire an unconsumed request whose
        // mandate was revoked without changing the Ticket revision.
        store.db.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1", [&fresh]).unwrap();
        assert!(settle_poll_failure(&store, &next, super::super::RETRY_WORKER_OCCUPIED).unwrap());
        let revoked = by_key(&store, &fresh, "new").unwrap().unwrap();
        assert_eq!(revoked.state, "rejected");
        assert_eq!(revoked.rejection.as_deref(), Some("Native dispatch authority no longer current"));
        assert!(settle_poll_failure(&store, &next, super::super::RETRY_WORKER_OCCUPIED).unwrap());
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
            [&fresh], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='headless_dispatch_rejected'",
            [&current], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1",
            [&current], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
    }

    #[test]
    fn reviewed_plan_digest_binds_join_dependencies_and_rejects_legacy_authority() {
        let path = std::env::temp_dir().join(format!("sa-plan-join-authority-{}.sqlite3", storage::id()));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-plan-join')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Join authority".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        store.db.execute(
            "INSERT INTO sa_team_attempt_limits(orchestration_id,max_worker_attempts) VALUES(?1,3)
             ON CONFLICT(orchestration_id) DO UPDATE SET max_worker_attempts=3",
            [&cfg.id],
        ).unwrap();
        let (ticket, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Inspect joined components", "join-authority", false, false, true,
        ).unwrap();
        assert!(!launched);
        // Reproduce the pre-v64 digest exactly, rather than inventing a
        // malformed receipt. The compatibility check covers a real old plan.
        let legacy_digest = |store: &Store| {
            let mut items = super::super::work_items::list(store, &ticket.id, 100).unwrap().0
                .into_iter().map(|w| (w.id, w.parent_id, w.summary, w.worker_bot_id,
                    w.routing_reason, None::<String>)).collect::<Vec<_>>();
            items.sort_by(|a,b| a.0.cmp(&b.0));
            format!("{:x}", Sha256::digest(serde_json::to_vec(&items).unwrap()))
        };
        let roots = super::super::work_items::decode_plan(
            r#"[{"requestKey":"a","summary":"Inspect A"},{"requestKey":"b","summary":"Inspect B"}]"#,
        ).unwrap();
        let roots = super::super::work_items::plan_batch(&store, &ticket.id, ticket.revision, &roots).unwrap();
        assert_eq!(plan_digest(&store.db, &ticket.id).unwrap(), legacy_digest(&store));
        let join = super::super::work_items::decode_plan(
            r#"[{"requestKey":"join","summary":"Join evidence","parentRequestKey":"a","dependencyRequestKeys":["b"]}]"#,
        ).unwrap();
        let revision = get_ticket(&store, &ticket.id).unwrap().revision;
        let join = super::super::work_items::plan_batch(&store, &ticket.id, revision, &join).unwrap();
        let revision = get_ticket(&store, &ticket.id).unwrap().revision;
        let old_digest = legacy_digest(&store);
        let current = plan_digest(&store.db, &ticket.id).unwrap();
        assert_ne!(current, old_digest);

        // An intent created by an older executable omitted the extra edge.
        // Recreate that valid historical format, with no invented grant.
        let old = enqueue(&store, &ticket.id, revision, "legacy-join").unwrap();
        let tx = store.db.unchecked_transaction().unwrap();
        bind_plan(&tx, &old, &old_digest, None, false, storage::now()).unwrap();
        tx.commit().unwrap();
        assert!(super::super::retry_blocked_with_request(
            &mut store, &ticket.id, revision, false, Some(&old),
        ).is_err());
        assert_eq!(get_ticket(&store, &ticket.id).unwrap().revision, revision);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1",
            [&ticket.id], |r| r.get::<_, i64>(0),
        ).unwrap(), 0);
        cancel(&store, &ticket.id, revision, "legacy-join").unwrap();

        // A lost binding must not turn reviewed execution into an ordinary
        // manual dispatch or permit replay under a different mode. The audit
        // receipt survives the missing sidecar; no Assignment may be created.
        let lost = enqueue_plan(&store, &ticket.id, revision, "lost-binding").unwrap();
        // The healthy schema must prevent this deletion. Then inject a
        // damaged historical database in the disposable fixture only, and
        // restore the production trigger before exercising native admission.
        assert!(store.db.execute(
            "DELETE FROM sa_headless_plan_dispatch WHERE request_id=?1", [&lost.id],
        ).is_err());
        let damage = store.db.unchecked_transaction().unwrap();
        damage.execute_batch("DROP TRIGGER sa_headless_plan_dispatch_immutable_delete;").unwrap();
        assert_eq!(damage.execute(
            "DELETE FROM sa_headless_plan_dispatch WHERE request_id=?1", [&lost.id],
        ).unwrap(), 1);
        damage.execute_batch(PLAN_SCHEMA).unwrap();
        damage.commit().unwrap();
        assert!(reviewed_dispatch_scope(&store, Some(&lost)).is_err());
        assert!(enqueue(&store, &ticket.id, revision, "lost-binding").is_err());
        assert!(super::super::retry_blocked_with_request(
            &mut store, &ticket.id, revision, false, Some(&lost),
        ).is_err());
        assert_eq!(get_ticket(&store, &ticket.id).unwrap().revision, revision);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1",
            [&ticket.id], |r| r.get::<_, i64>(0),
        ).unwrap(), 0);
        cancel(&store, &ticket.id, revision, "lost-binding").unwrap();

        // A separate ordinary operator intent does not inherit the damaged
        // reviewed receipt, and remains explicitly cancellable.
        let ordinary = enqueue(&store, &ticket.id, revision, "ordinary").unwrap();
        assert!(matches!(reviewed_dispatch_scope(&store, Some(&ordinary)).unwrap(),
            ReviewedDispatchScope::Unbound));
        cancel(&store, &ticket.id, revision, "ordinary").unwrap();

        // Fresh explicit authorization pins the complete graph. Both root
        // attempts must settle and be accepted before the join is reserved.
        let mut request = enqueue_desktop_plan(&store, &ticket.id, revision, "reviewed-join").unwrap();
        assert_eq!(binding(&store.db, &request.id).unwrap().as_deref(), Some(current.as_str()));
        for _ in 0..2 {
            let (_, _, _, packet) = super::super::retry_blocked_with_request(
                &mut store, &ticket.id, request.expected_revision, false, Some(&request),
            ).unwrap();
            assert!(roots.iter().any(|root| packet.contains(root.id.as_str())));
            let session = super::super::assignment_session(&store, &ticket.id).unwrap().unwrap();
            assert!(super::super::on_run_finished(&store, &session, true, "Root evidence").unwrap());
            let waiting = get_ticket(&store, &ticket.id).unwrap();
            super::super::accept(&store, &ticket.id, waiting.revision).unwrap();
            request = pending_for_ticket(&store, &ticket.id).unwrap().unwrap();
            assert_eq!(binding(&store.db, &request.id).unwrap().as_deref(), Some(current.as_str()));
        }
        let (_, _, _, packet) = super::super::retry_blocked_with_request(
            &mut store, &ticket.id, request.expected_revision, false, Some(&request),
        ).unwrap();
        assert!(packet.contains(join[0].id.as_str()));
        assert!(!mandate(&store, &ticket.id).unwrap().allowed_side_effects);
        let reopened = Store::open_read_only(&path).unwrap();
        assert_eq!(plan_digest(&reopened.db, &ticket.id).unwrap(), current);
    }

    #[test]
    fn reviewed_plan_acceptance_survives_failed_continuation_binding() {
        let path = std::env::temp_dir().join(format!("sa-plan-binding-failure-{}.sqlite3", storage::id()));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-plan-isolation')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Plan isolation".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let (ticket, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Inspect two components", "isolated-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let root = super::super::work_items::plan(
            &store, &ticket.id, ticket.revision, "root", "Inspect root", None,
        ).unwrap();
        let child = super::super::work_items::plan(
            &store, &ticket.id, get_ticket(&store, &ticket.id).unwrap().revision,
            "child", "Inspect child", Some(&root.id),
        ).unwrap();
        let revision = get_ticket(&store, &ticket.id).unwrap().revision;
        let request = enqueue_desktop_plan(&store, &ticket.id, revision, "reviewed").unwrap();
        super::super::retry_blocked_with_request(
            &mut store, &ticket.id, revision, false, Some(&request),
        ).unwrap();
        let session = super::super::assignment_session(&store, &ticket.id).unwrap().unwrap();
        assert!(super::super::on_run_finished(&store, &session, true, "Root evidence").unwrap());
        let waiting = get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(waiting.state, "waiting_approval");

        store.db.execute_batch(
            "CREATE TRIGGER fail_next_binding BEFORE INSERT ON sa_headless_plan_dispatch
             WHEN NEW.previous_request_id IS NOT NULL
             BEGIN SELECT RAISE(ABORT,'test continuation binding failure'); END;
             CREATE TRIGGER fail_pause_audit BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_plan_progression_paused'
             BEGIN SELECT RAISE(ABORT,'test continuation pause audit failure'); END;"
        ).unwrap();

        // Without a durable pause receipt, acceptance must remain atomic.
        assert!(super::super::accept(&store, &ticket.id, waiting.revision).is_err());
        assert_eq!(get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        assert_eq!(get_ticket(&store, &ticket.id).unwrap().state, "waiting_approval");
        assert!(pending_for_ticket(&store, &ticket.id).unwrap().is_none());
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_work_item_acceptances WHERE item_id=?1",
            [&root.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);

        store.db.execute_batch("DROP TRIGGER fail_pause_audit;").unwrap();
        let accepted = super::super::accept(&store, &ticket.id, waiting.revision).unwrap();
        assert_eq!(accepted.state, "blocked");
        assert_eq!(accepted.revision, waiting.revision + 1);
        assert!(super::super::accept(&store, &ticket.id, waiting.revision).is_err());
        let reopened = Store::open_read_only(&path).unwrap();
        assert!(pending_for_ticket(&reopened, &ticket.id).unwrap().is_none());
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_headless_dispatch_requests WHERE ticket_id=?1",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1
             AND kind='headless_plan_progression_paused'",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        let items = super::super::work_items::list(&reopened, &ticket.id, 100).unwrap().0;
        assert!(items.iter().any(|item| item.id == root.id && item.state == "accepted"));
        assert!(items.iter().any(|item| item.id == child.id && item.state == "planned"));
        drop(reopened);

        // Explicit recovery can enqueue the remaining reviewed item, without
        // duplicating the already accepted parent or inheriting a new grant.
        store.db.execute_batch("DROP TRIGGER fail_next_binding;").unwrap();
        let next = enqueue_desktop_plan(&store, &ticket.id, accepted.revision, "recover").unwrap();
        assert_ne!(next.id, request.id);
        let (_, _, _, packet) = super::super::retry_blocked_with_request(
            &mut store, &ticket.id, accepted.revision, false, Some(&next),
        ).unwrap();
        assert!(packet.contains(child.id.as_str()));
        assert!(!mandate(&store, &ticket.id).unwrap().allowed_side_effects);
    }

    #[test]
    fn reviewed_plan_acceptance_survives_failed_same_ticket_maintenance() {
        let path = std::env::temp_dir().join(format!("sa-plan-maintenance-failure-{}.sqlite3", storage::id()));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-plan-isolation')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Plan isolation".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let (ticket, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Inspect two components", "isolated-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let root = super::super::work_items::plan(
            &store, &ticket.id, ticket.revision, "root", "Inspect root", None,
        ).unwrap();
        let child = super::super::work_items::plan(
            &store, &ticket.id, get_ticket(&store, &ticket.id).unwrap().revision,
            "child", "Inspect child", Some(&root.id),
        ).unwrap();
        let revision = get_ticket(&store, &ticket.id).unwrap().revision;
        let request = enqueue_desktop_plan(&store, &ticket.id, revision, "reviewed").unwrap();
        super::super::retry_blocked_with_request(
            &mut store, &ticket.id, revision, false, Some(&request),
        ).unwrap();
        let session = super::super::assignment_session(&store, &ticket.id).unwrap().unwrap();
        assert!(super::super::on_run_finished(&store, &session, true, "Root evidence").unwrap());
        let waiting = get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(waiting.state, "waiting_approval");

        // Simulate a legacy writer leaving a stale pending intent for this
        // Demand. Its failed cleanup must not undo verified human acceptance.
        let stale_id = storage::id();
        let now = storage::now();
        store.db.execute(
            "INSERT INTO sa_headless_dispatch_requests
             (id,ticket_id,request_key,expected_revision,kind,state,created_at,updated_at)
             VALUES(?1,?2,'stale-maintenance',?3,'retry','pending',?4,?4)",
            params![&stale_id,&ticket.id,waiting.revision-1,now],
        ).unwrap();
        store.db.execute_batch(
            "CREATE TRIGGER fail_same_ticket_maintenance BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_dispatch_rejected'
             BEGIN SELECT RAISE(ABORT,'test dispatch maintenance failure'); END;
             CREATE TRIGGER fail_pause_audit BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_plan_progression_paused'
             BEGIN SELECT RAISE(ABORT,'test continuation pause audit failure'); END;"
        ).unwrap();

        assert!(super::super::accept(&store, &ticket.id, waiting.revision).is_err());
        assert_eq!(get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        assert_eq!(get_ticket(&store, &ticket.id).unwrap().state, "waiting_approval");
        store.db.execute_batch("DROP TRIGGER fail_pause_audit;").unwrap();
        let accepted = super::super::accept(&store, &ticket.id, waiting.revision).unwrap();
        assert_eq!(accepted.state, "blocked");
        assert_eq!(accepted.revision, waiting.revision + 1);
        assert!(super::super::accept(&store, &ticket.id, waiting.revision).is_err());
        let reopened = Store::open_read_only(&path).unwrap();
        assert_eq!(pending_for_ticket(&reopened, &ticket.id).unwrap().unwrap().id, stale_id);
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1
             AND kind='headless_plan_progression_paused'",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        let items = super::super::work_items::list(&reopened, &ticket.id, 100).unwrap().0;
        assert!(items.iter().any(|item| item.id == root.id && item.state == "accepted"));
        assert!(items.iter().any(|item| item.id == child.id && item.state == "planned"));
        drop(reopened);

        store.db.execute_batch("DROP TRIGGER fail_same_ticket_maintenance;").unwrap();
        let next = enqueue_desktop_plan(&store, &ticket.id, accepted.revision, "recover").unwrap();
        assert_ne!(next.id, request.id);
        assert_eq!(by_key(&store, &ticket.id, "stale-maintenance").unwrap().unwrap().state, "rejected");
        let (_, _, _, packet) = super::super::retry_blocked_with_request(
            &mut store, &ticket.id, accepted.revision, false, Some(&next),
        ).unwrap();
        assert!(packet.contains(child.id.as_str()));
        assert!(!mandate(&store, &ticket.id).unwrap().allowed_side_effects);
    }

    #[test]
    fn reviewed_plan_continues_despite_unrelated_stale_dispatch_audit_failure() {
        let path = std::env::temp_dir().join(format!("sa-plan-isolation-{}.sqlite3", storage::id()));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-plan-isolation')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Plan isolation".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let (ticket, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Inspect two components", "isolated-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let root = super::super::work_items::plan(
            &store, &ticket.id, ticket.revision, "root", "Inspect root", None,
        ).unwrap();
        let child = super::super::work_items::plan(
            &store, &ticket.id, get_ticket(&store, &ticket.id).unwrap().revision,
            "child", "Inspect child", Some(&root.id),
        ).unwrap();
        let revision = get_ticket(&store, &ticket.id).unwrap().revision;
        let request = enqueue_desktop_plan(&store, &ticket.id, revision, "reviewed").unwrap();
        super::super::retry_blocked_with_request(
            &mut store, &ticket.id, revision, false, Some(&request),
        ).unwrap();
        let session = super::super::assignment_session(&store, &ticket.id).unwrap().unwrap();
        assert!(super::super::on_run_finished(&store, &session, true, "Root evidence").unwrap());
        let waiting = get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(waiting.state, "waiting_approval");

        let (other, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Independent work", "other-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let stale = enqueue(&store, &other.id, other.revision, "other-request").unwrap();
        store.db.execute(
            "UPDATE sa_tickets SET revision=revision+1 WHERE id=?1", [&other.id],
        ).unwrap();
        store.db.execute_batch(
            "CREATE TRIGGER fail_unrelated_rejection BEFORE INSERT ON sa_audit
             WHEN NEW.kind='headless_dispatch_rejected'
             BEGIN SELECT RAISE(ABORT,'test unrelated audit failure'); END;"
        ).unwrap();

        let accepted = super::super::accept(&store, &ticket.id, waiting.revision).unwrap();
        assert_eq!(accepted.state, "blocked");
        assert_eq!(accepted.revision, waiting.revision + 1);
        assert!(super::super::accept(&store, &ticket.id, waiting.revision).is_err());
        let reopened = Store::open_read_only(&path).unwrap();
        let pending = pending_for_host(&reopened, true).unwrap();
        assert_eq!(pending.len(), 1);
        let next = &pending[0];
        assert_eq!(next.ticket_id, ticket.id);
        assert_eq!(next.expected_revision, accepted.revision);
        assert_ne!(next.id, request.id);
        assert_eq!(pending_for_ticket(&reopened, &other.id).unwrap().unwrap().id, stale.id);
        let items = super::super::work_items::list(&reopened, &ticket.id, 100).unwrap().0;
        assert!(items.iter().any(|item| item.id == root.id && item.state == "accepted"));
        assert!(items.iter().any(|item| item.id == child.id && item.state == "planned"));
        drop(reopened);
        let (_, _, _, packet) = super::super::retry_blocked_with_request(
            &mut store, &ticket.id, accepted.revision, false, Some(next),
        ).unwrap();
        assert!(packet.contains(child.id.as_str()));
        assert!(!mandate(&store, &ticket.id).unwrap().allowed_side_effects);
        assert_eq!(pending_for_ticket(&store, &other.id).unwrap().unwrap().id, stale.id);
    }


    #[test]
    fn admitted_reviewed_plan_keeps_continuation_capacity_under_queue_pressure() {
        let path = std::env::temp_dir().join(format!("sa-plan-capacity-{}.sqlite3", storage::id()));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-plan-capacity')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Plan capacity".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let (ticket, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Inspect two components", "capacity-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let root = super::super::work_items::plan(
            &store, &ticket.id, ticket.revision, "root", "Inspect root", None,
        ).unwrap();
        let child = super::super::work_items::plan(
            &store, &ticket.id, get_ticket(&store, &ticket.id).unwrap().revision,
            "child", "Inspect child", Some(&root.id),
        ).unwrap();
        let revision = get_ticket(&store, &ticket.id).unwrap().revision;
        let request = enqueue_desktop_plan(&store, &ticket.id, revision, "reviewed").unwrap();
        assert_eq!(dispatch_slots_used(&store.db, storage::now()).unwrap(), 1);
        super::super::retry_blocked_with_request(
            &mut store, &ticket.id, revision, false, Some(&request),
        ).unwrap();
        assert_eq!(dispatch_slots_used(&store.db, storage::now()).unwrap(), 1);
        let session = super::super::assignment_session(&store, &ticket.id).unwrap().unwrap();
        assert!(super::super::on_run_finished(&store, &session, true, "Root evidence").unwrap());
        let waiting = get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(waiting.state, "waiting_approval");
        assert_eq!(dispatch_slots_used(&store.db, storage::now()).unwrap(), 1);
        // An expired mandate does not retain continuation capacity. This
        // read-side check never changes a receipt or grants execution.
        assert_eq!(dispatch_slots_used(&store.db, i64::MAX).unwrap(), 0);

        for index in 0..(MAX_DISPATCH_SLOTS - 1) {
            let (other, launched) = super::super::admit_role_with_staging(
                &mut store, &cfg.id, "Independent queued work", &format!("queued-{index}"),
                false, false, true,
            ).unwrap();
            assert!(!launched);
            enqueue(&store, &other.id, other.revision, "dispatch").unwrap();
        }
        let (overflow, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Additional independent work", "overflow",
            false, false, true,
        ).unwrap();
        assert!(!launched);
        assert_eq!(dispatch_slots_used(&store.db, storage::now()).unwrap(), MAX_DISPATCH_SLOTS);
        let error = enqueue(&store, &overflow.id, overflow.revision, "dispatch").unwrap_err();
        assert!(error.contains("dispatch capacity"));
        assert!(pending_for_ticket(&store, &overflow.id).unwrap().is_none());

        // The human decision consumes the existing chain slot in the same
        // transaction; unrelated queue pressure cannot steal that slot.
        let accepted = super::super::accept(&store, &ticket.id, waiting.revision).unwrap();
        assert_eq!(accepted.state, "blocked");
        let next = pending_for_ticket(&store, &ticket.id).unwrap().unwrap();
        assert_eq!(next.expected_revision, accepted.revision);
        assert_ne!(next.id, request.id);
        assert_eq!(dispatch_slots_used(&store.db, storage::now()).unwrap(), MAX_DISPATCH_SLOTS);
        assert!(super::super::accept(&store, &ticket.id, waiting.revision).is_err());
        let (_, _, _, packet) = super::super::retry_blocked_with_request(
            &mut store, &ticket.id, accepted.revision, false, Some(&next),
        ).unwrap();
        assert!(packet.contains(child.id.as_str()));
        // Last planned attempt has no successor to reserve. Release the
        // slot for an independent Demand without accepting the last result.
        assert_eq!(dispatch_slots_used(&store.db, storage::now()).unwrap(), MAX_DISPATCH_SLOTS - 1);
        enqueue(&store, &overflow.id, overflow.revision, "dispatch").unwrap();
        assert_eq!(dispatch_slots_used(&store.db, storage::now()).unwrap(), MAX_DISPATCH_SLOTS);
        assert!(!mandate(&store, &ticket.id).unwrap().allowed_side_effects);
    }

    #[test]
    fn exhausted_worker_budget_rejects_new_dispatch_but_preserves_receipts_and_other_demands() {
        let path = std::env::temp_dir().join(format!("sa-dispatch-budget-{}.sqlite3", storage::id()));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-dispatch-budget')",
            [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let cfg = super::super::create_configuration(&store, super::super::NewOrchestration {
            name: "Dispatch budget".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        let bounded = super::super::roster::set_worker_attempt_limit(
            &store, &cfg.id, cfg.policy_revision, 1,
        ).unwrap();
        let cfg = super::super::change_enabled(
            &store, &cfg.id, bounded.policy_revision, true,
        ).unwrap();
        let (ticket, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Inspect source", "budgeted-demand", false, false, true,
        ).unwrap();
        assert!(!launched);
        super::super::work_items::plan(
            &store, &ticket.id, ticket.revision, "root", "Inspect root", None,
        ).unwrap();
        let revision = get_ticket(&store, &ticket.id).unwrap().revision;
        let original = enqueue_desktop_plan(&store, &ticket.id, revision, "first").unwrap();
        let (running, _, _, _) = super::super::retry_blocked_with_request(
            &mut store, &ticket.id, revision, false, Some(&original),
        ).unwrap();
        super::super::fail_launch(&store, &running, "test provider unavailable").unwrap();
        let exhausted = get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(exhausted.state, "failed");
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='worker_launch_budget_exhausted'",
            [&ticket.id], |r| r.get::<_, i64>(0),
        ).unwrap(), 1);
        let audit_before: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1",
            [&ticket.id], |r| r.get(0),
        ).unwrap();

        assert!(enqueue(&store, &ticket.id, exhausted.revision, "retry").unwrap_err()
            .contains("Only a blocked or queued Demand"));
        assert!(enqueue_plan(&store, &ticket.id, exhausted.revision, "cli-plan").is_err());
        assert!(enqueue_desktop_plan(&store, &ticket.id, exhausted.revision, "desktop-plan").is_err());
        assert!(pending_batch(&store).unwrap().is_empty());
        assert_eq!(get_ticket(&store, &ticket.id).unwrap().revision, exhausted.revision);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1",
            [&ticket.id], |r| r.get::<_, i64>(0),
        ).unwrap(), audit_before);
        let replay = enqueue_desktop_plan(&store, &ticket.id, revision, "first").unwrap();
        assert_eq!(replay.id, original.id);
        assert_eq!(replay.state, "admitted");
        // Even an ambiguous failure after a committed reservation must stop
        // the current poll instead of spending another admission budget.
        assert!(!poll_after_settlement(&store, &original,
            Err("test failure after reservation".into())).unwrap());

        // A spent Ticket must not consume queue capacity or another Demand's budget.
        let (other, launched) = super::super::admit_role_with_staging(
            &mut store, &cfg.id, "Inspect another component", "independent-demand", false, false, true,
        ).unwrap();
        assert!(!launched);
        let next = enqueue(&store, &other.id, other.revision, "independent").unwrap();
        assert_eq!(pending_batch(&store).unwrap()[0].id, next.id);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1",
            [&ticket.id], |r| r.get::<_, i64>(0),
        ).unwrap(), 1);
    }

}
