//! Local desktop consent and one-shot native reservation; no launch surface.

use super::{assignment_thread_current, coordinator_plan_current, effects, execution_permitted};
use crate::{feature_controls, storage::Store, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};

const PENDING_MS: i64 = 5 * 60 * 1000;
const MAX_PENDING: i64 = 200;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_coordinator_continuations (
 ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 coordinator_assignment_id TEXT NOT NULL UNIQUE REFERENCES sa_assignments(id) ON DELETE RESTRICT,
 worker_bot_id TEXT NOT NULL,
 mandate_digest TEXT NOT NULL CHECK(length(mandate_digest)=64),
 state TEXT NOT NULL CHECK(state IN ('authorized','pending','claimed','retired')),
 queued_revision INTEGER,
 advice_digest TEXT,
 expires_at INTEGER NOT NULL,
 worker_assignment_id TEXT UNIQUE REFERENCES sa_assignments(id) ON DELETE RESTRICT,
 CHECK((state='authorized' AND queued_revision IS NULL AND advice_digest IS NULL AND worker_assignment_id IS NULL)
    OR (state IN ('pending','claimed') AND queued_revision IS NOT NULL AND advice_digest IS NOT NULL AND length(advice_digest)=64
       AND (worker_assignment_id IS NOT NULL)=(state='claimed'))
    OR (state='retired' AND worker_assignment_id IS NULL))
);
CREATE INDEX IF NOT EXISTS sa_coordinator_continuations_pending
 ON sa_coordinator_continuations(expires_at,ticket_id) WHERE state='pending';
CREATE TRIGGER IF NOT EXISTS sa_coordinator_continuation_identity
 BEFORE UPDATE ON sa_coordinator_continuations
 WHEN NEW.ticket_id IS NOT OLD.ticket_id
   OR NEW.coordinator_assignment_id IS NOT OLD.coordinator_assignment_id
   OR NEW.worker_bot_id IS NOT OLD.worker_bot_id OR NEW.mandate_digest IS NOT OLD.mandate_digest
   OR NEW.expires_at>OLD.expires_at
   OR (OLD.state='authorized' AND NEW.state NOT IN ('pending','retired'))
   OR (OLD.state='pending' AND (NEW.state NOT IN ('claimed','retired')
      OR NEW.queued_revision IS NOT OLD.queued_revision OR NEW.advice_digest IS NOT OLD.advice_digest))
   OR OLD.state IN ('claimed','retired')
 BEGIN SELECT RAISE(ABORT,'Coordinator continuation authority is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_coordinator_continuation_no_delete
 BEFORE DELETE ON sa_coordinator_continuations
 BEGIN SELECT RAISE(ABORT,'Coordinator continuation authority cannot be deleted'); END;
";

fn digest(data: &str) -> String {
    let bytes: [u8; 32] = Sha256::digest(data.as_bytes()).into();
    super::digest_hex(&bytes)
}

/// Count a slot while the original Coordinator is running, and keep it
/// through the exact queued Worker intent. Expired or stale scopes do not
/// make new work wait. This is capacity accounting, not worker authority.
const LIVE_SLOTS_SQL: &str = "
 SELECT COUNT(*) FROM sa_coordinator_continuations c
 JOIN sa_tickets t ON t.id=c.ticket_id AND t.worker_bot_id=c.worker_bot_id
 JOIN sa_mandates m ON m.ticket_id=t.id AND m.project_id=t.project_id
 JOIN sa_orchestrations o ON o.id=t.orchestration_id AND o.project_id=t.project_id
 JOIN sa_assignments a ON a.id=c.coordinator_assignment_id AND a.ticket_id=t.id
 WHERE c.expires_at>?1 AND m.expires_at>?1
   AND t.original_admission_assignment_id=a.id AND a.attempt=1
   AND a.bot_id=o.coordinator_bot_id AND o.worker_bot_id=t.worker_bot_id AND o.enabled=1
   AND m.actor=t.actor AND m.revoked=0 AND m.allowed_tools='[]' AND m.allowed_side_effects=0
   AND t.source='manual' AND t.actor='local-user'
   AND t.policy_revision=o.policy_revision AND t.policy_revision=m.policy_revision
   AND ((c.state='authorized' AND a.state='running' AND t.state='running'
         AND t.active_assignment_id=a.id)
     OR (c.state='pending' AND a.state='finished' AND t.state='queued'
         AND t.active_assignment_id IS NULL AND t.revision=c.queued_revision))";

fn live_slots(db: &Connection, now: i64) -> Result<i64> {
    db.query_row(LIVE_SLOTS_SQL, [now], |r| r.get(0)).map_err(|e| e.to_string())
}

/// Called only inside the original confirmed desktop Coordinator admission,
/// after Ticket, Mandate, assignment and admission audit have been inserted.
pub(super) fn record_opt_in(tx: &Transaction<'_>, ticket_id: &str, now: i64) -> Result<()> {
    let (assignment, worker, seed, expires): (String, String, String, i64) = tx.query_row(
        "SELECT a.id,t.worker_bot_id,m.authorization_id,m.expires_at
         FROM sa_tickets t JOIN sa_mandates m ON m.ticket_id=t.id
         JOIN sa_orchestrations o ON o.id=t.orchestration_id
         JOIN sa_assignments a ON a.id=t.original_admission_assignment_id AND a.ticket_id=t.id
         WHERE t.id=?1 AND t.source='manual' AND t.actor='local-user' AND t.state='running'
           AND t.active_assignment_id=a.id AND a.attempt=1 AND a.state='running'
           AND a.bot_id=o.coordinator_bot_id AND o.worker_bot_id=t.worker_bot_id AND o.enabled=1
           AND t.project_id=o.project_id AND t.project_id=m.project_id
           AND t.policy_revision=o.policy_revision AND t.policy_revision=m.policy_revision
           AND m.actor=t.actor AND m.revoked=0 AND m.expires_at>?2
           AND m.allowed_tools='[]' AND m.allowed_side_effects=0
           AND EXISTS(SELECT 1 FROM sa_audit audit WHERE audit.ticket_id=t.id AND audit.kind='admitted'
                       AND audit.detail='manual readonly coordinator reserved')",
        params![ticket_id, now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("No current original read-only Coordinator admission can grant continuation.")?;
    if !super::valid_task_client_hex(&seed) {
        return Err("Original native mandate lacks a current private authorization identity.".into());
    }
    if live_slots(tx, now)? >= MAX_PENDING {
        return Err("Desktop continuation capacity is full; retry when a reservation is released.".into());
    }
    tx.execute(
        "INSERT INTO sa_coordinator_continuations
          (ticket_id,coordinator_assignment_id,worker_bot_id,mandate_digest,state,expires_at)
         VALUES(?1,?2,?3,?4,'authorized',?5)",
        params![ticket_id, assignment, worker, digest(&seed), expires],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn require_same_opt_in(db: &Connection, ticket_id: &str, requested: bool) -> Result<()> {
    let available: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='sa_coordinator_continuations')",
        [], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if !available {
        return if requested { Err("Native continuation storage is unavailable.".into()) } else { Ok(()) };
    }
    let opted_in: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_coordinator_continuations WHERE ticket_id=?1)",
        [ticket_id], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if opted_in != requested {
        return Err("Manual request key cannot change its original Coordinator continuation consent.".into());
    }
    Ok(())
}

fn bounded_plain_advice(text: &str) -> bool {
    let input = text.trim();
    !input.is_empty() && input.chars().count() <= 4096
        && !input.contains(['\0', '\u{feff}'])
        && !input.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with(['[', '{']) || line.starts_with("\x60\x60\x60")
                || line.starts_with("~~~")
        })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Intent {
    pub(super) ticket_id: String,
    pub(super) revision: i64,
    advice_digest: String,
    expires_at: i64,
}

/// Never creates authority. Run after the existing audited transition to queued,
/// using the full, untruncated response. false leaves the existing manual path.
pub(super) fn enqueue_settled(
    tx: &Transaction<'_>, ticket_id: &str, assignment_id: &str, full_advice: &str, now: i64,
) -> Result<bool> {
    if !bounded_plain_advice(full_advice) { return Ok(false); }
    let text = full_advice.trim();
    let changed = tx.execute(
        "UPDATE sa_coordinator_continuations SET state='pending',advice_digest=?3,
          queued_revision=(SELECT revision FROM sa_tickets WHERE id=?1),
          expires_at=MIN(expires_at,?4)
         WHERE ticket_id=?1 AND coordinator_assignment_id=?2 AND state='authorized' AND expires_at>?5
           AND EXISTS(SELECT 1 FROM sa_tickets t JOIN sa_assignments a
                  ON a.id=t.original_admission_assignment_id AND a.ticket_id=t.id
               WHERE t.id=?1 AND t.state='queued' AND t.active_assignment_id IS NULL
                 AND a.id=?2 AND a.attempt=1 AND a.state='finished'
                 AND a.result=?6 AND t.evidence=?6 AND t.worker_bot_id=sa_coordinator_continuations.worker_bot_id
                 AND NOT EXISTS(SELECT 1 FROM sa_assignments other WHERE other.ticket_id=t.id AND other.id<>a.id)
                 AND EXISTS(SELECT 1 FROM sa_audit proof WHERE proof.ticket_id=t.id
                       AND proof.kind='coordinator_planned' AND proof.detail='queued'))",
        params![ticket_id, assignment_id, digest(text), now.saturating_add(PENDING_MS), now, text],
    ).map_err(|e| e.to_string())?;
    Ok(changed == 1)
}

/// Bounded host read. Stale, stopped, expired or manually superseded work
/// cannot starve later rows. A returned descriptor is not launch authority.
pub(super) fn pending(db: &Connection, now: i64) -> Result<Vec<Intent>> {
    let mut stmt = db.prepare(
        "SELECT c.ticket_id,c.queued_revision,c.advice_digest,c.expires_at
         FROM sa_coordinator_continuations c JOIN sa_tickets t ON t.id=c.ticket_id
         WHERE c.state='pending' AND c.expires_at>?1 AND t.state='queued'
           AND t.revision=c.queued_revision AND t.active_assignment_id IS NULL
         ORDER BY c.expires_at,c.ticket_id LIMIT ?2",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![now,MAX_PENDING], |r| Ok(Intent {
        ticket_id:r.get(0)?, revision:r.get(1)?, advice_digest:r.get(2)?, expires_at:r.get(3)?,
    })).map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
}

/// Remove only this exact pending authorization from the host queue. The
/// manual path can instead win the existing Ticket CAS in its own reservation.
pub(super) fn retire(tx: &Transaction<'_>, intent: &Intent) -> Result<bool> {
    let changed = tx.execute(
        "UPDATE sa_coordinator_continuations SET state='retired'
         WHERE ticket_id=?1 AND queued_revision=?2 AND advice_digest=?3 AND expires_at=?4 AND state='pending'",
        params![intent.ticket_id, intent.revision, intent.advice_digest, intent.expires_at],
    ).map_err(|e| e.to_string())?;
    Ok(changed == 1)
}

/// Must run in the same IMMEDIATE transaction as the existing native Worker
/// reservation, after its assignment is inserted and before advancing the
/// Ticket revision. This does not replace any existing native launch guard.
pub(super) fn claim(
    store: &Store, tx: &Transaction<'_>, intent: &Intent, worker_assignment_id: &str, now: i64,
) -> Result<()> {
    if !execution_permitted(true, feature_controls::get().bots_paused)
        || effects::unresolved_count(store, &intent.ticket_id)? != 0
    {
        return Err("Coordinator continuation blocked by pause or unresolved effects.".into());
    }
    let proof: Option<(String,String,String,String,String,String)> = tx.query_row(
        "SELECT a.bot_id,coordinator.project_id,w.session_id,a.result,m.authorization_id,c.mandate_digest
         FROM sa_coordinator_continuations c
         JOIN sa_tickets t ON t.id=c.ticket_id AND t.original_admission_assignment_id=c.coordinator_assignment_id
         JOIN sa_orchestrations o ON o.id=t.orchestration_id
         JOIN sa_mandates m ON m.ticket_id=t.id
         JOIN sa_assignments a ON a.id=c.coordinator_assignment_id AND a.ticket_id=t.id
         JOIN bots coordinator ON coordinator.id=a.bot_id AND coordinator.id=o.coordinator_bot_id
         JOIN sessions cs ON cs.id=a.session_id AND cs.project_id=coordinator.project_id
         JOIN sa_assignments w ON w.id=?5 AND w.ticket_id=t.id AND w.bot_id=c.worker_bot_id
         JOIN bots worker ON worker.id=w.bot_id AND worker.project_id=t.project_id
         JOIN sessions ws ON ws.id=w.session_id AND ws.project_id=t.project_id
         WHERE c.ticket_id=?1 AND c.state='pending' AND c.queued_revision=?2
           AND c.advice_digest=?3 AND c.expires_at=?4 AND c.expires_at>?6
           AND t.state='queued' AND t.revision=?2 AND t.active_assignment_id IS NULL
           AND t.source='manual' AND t.actor='local-user' AND t.evidence=a.result
           AND o.enabled=1 AND o.project_id=t.project_id AND o.worker_bot_id=c.worker_bot_id
           AND t.worker_bot_id=c.worker_bot_id AND coordinator.paused=0 AND worker.paused=0
           AND m.revoked=0 AND m.expires_at>?6 AND m.actor=t.actor AND m.project_id=t.project_id
           AND m.policy_revision=o.policy_revision AND t.policy_revision=m.policy_revision
           AND m.allowed_tools='[]' AND m.allowed_side_effects=0
           AND a.attempt=1 AND a.state='finished' AND w.attempt=2 AND w.state='running'
           AND NOT EXISTS(SELECT 1 FROM sa_assignments other
                WHERE other.ticket_id=t.id AND other.id NOT IN (a.id,w.id))
           AND EXISTS(SELECT 1 FROM sa_audit proof WHERE proof.ticket_id=t.id
                AND proof.kind='coordinator_planned' AND proof.detail='queued')",
        params![intent.ticket_id,intent.revision,intent.advice_digest,intent.expires_at,worker_assignment_id,now],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((coordinator,project,session,advice,seed,mandate_digest)) = proof else {
        return Err("Coordinator continuation does not match the current native reservation.".into());
    };
    if !bounded_plain_advice(&advice) || digest(&advice)!=intent.advice_digest
        || digest(&seed)!=mandate_digest
        || !coordinator_plan_current(store, &intent.ticket_id, &coordinator, &project)?
        || !assignment_thread_current(store, &session, &intent.ticket_id)?
    {
        return Err("Coordinator continuation evidence, authorization or original workspace changed.".into());
    }
    let changed = tx.execute(
        "UPDATE sa_coordinator_continuations SET state='claimed',worker_assignment_id=?5
         WHERE ticket_id=?1 AND queued_revision=?2 AND advice_digest=?3 AND expires_at=?4
           AND state='pending' AND expires_at>?6",
        params![intent.ticket_id,intent.revision,intent.advice_digest,intent.expires_at,worker_assignment_id,now],
    ).map_err(|e| e.to_string())?;
    if changed != 1 { return Err("Coordinator continuation was already settled.".into()); }
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,'coordinator_continuation_claimed',?2,?3)",
        params![intent.ticket_id,worker_assignment_id,now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Exact active assignment provenance, not a bot, thread label, or role guess.
#[cfg(test)]
fn active_claim_for_session(store: &Store, session: &str) -> Result<Option<String>> {
    store.db.query_row(
        "SELECT a.id FROM sa_coordinator_continuations c
         JOIN sa_assignments a ON a.id=c.worker_assignment_id AND a.ticket_id=c.ticket_id
         JOIN sa_tickets t ON t.id=c.ticket_id AND t.active_assignment_id=a.id
         WHERE c.state='claimed' AND a.state='running' AND t.state='running' AND a.session_id=?1",
        [session], |row| row.get(0),
    ).optional().map_err(|error| error.to_string())
}

pub(crate) fn active_assignment_for_session(store: &Store, session: &str) -> Result<Option<String>> {
    store.db.query_row(
        "SELECT a.id FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id AND t.active_assignment_id=a.id
         WHERE a.state='running' AND t.state='running' AND a.session_id=?1",
        [session], |row| row.get(0),
    ).optional().map_err(|error| error.to_string())
}

/// The desktop owns all active SuperAgent attempts, including explicit
/// dispatch. Pending, non-running work is not interrupted or replayed.
pub(super) fn interrupt_desktop_assignments(store: &Store) -> Result<()> {
    let tx = store.db.unchecked_transaction().map_err(|error| error.to_string())?;
    let targets: Vec<(String, String, bool)> = {
        let mut statement = tx.prepare(
            "SELECT t.id,a.id,EXISTS(
                 SELECT 1 FROM sa_coordinator_continuations c
                 WHERE c.ticket_id=t.id AND c.worker_assignment_id=a.id AND c.state='claimed'
             ) FROM sa_assignments a
             JOIN sa_tickets t ON t.id=a.ticket_id AND t.active_assignment_id=a.id
             WHERE a.state='running' AND t.state='running'",
        ).map_err(|error| error.to_string())?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(|error| error.to_string())?;
        rows.collect::<rusqlite::Result<_>>().map_err(|error| error.to_string())?
    };
    let now = crate::storage::now();
    for (ticket, assignment, automatic) in targets {
        let mandate = tx.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1", [&ticket])
            .map_err(|error| error.to_string())?;
        let worker = tx.execute(
            "UPDATE sa_assignments SET state='interrupted',updated_at=?2
             WHERE id=?1 AND ticket_id=?3 AND state='running'", params![assignment,now,ticket],
        ).map_err(|error| error.to_string())?;
        let owner = tx.execute(
            "UPDATE sa_tickets SET state='interrupted',active_assignment_id=NULL,revision=revision+1,updated_at=?2
             WHERE id=?1 AND state='running' AND active_assignment_id=?3", params![ticket,now,assignment],
        ).map_err(|error| error.to_string())?;
        if mandate != 1 || worker != 1 || owner != 1 {
            return Err("SuperAgent assignment changed before close settlement.".into());
        }
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,?2,?3,?4)",
            params![ticket,if automatic { "desktop_continuation_interrupted" }
                else { "desktop_assignment_interrupted" },assignment,now],
        ).map_err(|error| error.to_string())?;
    }
    tx.commit().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bots, storage, superagent as sa};
    use rusqlite::TransactionBehavior;

    fn fixture() -> (Store, String) {
        let path=std::env::temp_dir().join(format!("pandacode-continuation-{}.sqlite3",storage::id()));
        let store=Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/disposable-continuation')",[],
        ).unwrap();
        for id in ["router","worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",params![id,storage::now()],
            ).unwrap();
        }
        let cfg=sa::create_configuration(&store,sa::NewOrchestration {
            name:"Read-only continuation".into(),coordinator_bot_id:"router".into(),worker_bot_id:"worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",[&cfg.id],
        ).unwrap();
        (store,cfg.id)
    }

    fn admit_test(store:&mut Store, cfg:&str, key:&str, opt_in:bool) -> (String,String,String) {
        let (ticket,launched)=sa::admit_role(store,cfg,"Inspect checkout",key,false,true).unwrap();
        assert!(launched);
        let assignment=ticket.active_assignment_id.unwrap();
        let session=sa::assignment_session(store,&ticket.id).unwrap().unwrap();
        if opt_in {
            let tx=store.db.unchecked_transaction().unwrap();
            record_opt_in(&tx,&ticket.id,storage::now()).unwrap();
            tx.commit().unwrap();
        }
        (ticket.id,assignment,session)
    }

    fn stage_worker(store:&Store, tx:&Transaction<'_>, id:&str, assignment:&str) {
        let bot=bots::get(store,"worker").unwrap();
        let session=bots::thread_session(store,&bot,sa::CHANNEL,&format!("{id}:worker:2"),"Continuation test").unwrap().0;
        tx.execute(
            "INSERT INTO sa_assignments(id,ticket_id,bot_id,session_id,state,attempt,created_at,updated_at)
             VALUES(?1,?2,'worker',?3,'running',2,?4,?4)",
            params![assignment,id,session,storage::now()],
        ).unwrap();
    }

    #[test]
    fn v45_migration_preserves_history_and_defaults_existing_demands_off() {
        let (mut store,cfg)=fixture();
        let (id,assignment,session)=admit_test(&mut store,&cfg,"legacy",false);
        sa::on_run_finished(&store,&session,true,"Read the regression tests").unwrap();
        store.db.execute_batch(
            "DROP TABLE sa_approved_work_item_reservations;
             DROP TABLE sa_approved_work_item_plans;
             DROP TABLE sa_coordinator_continuations;
             PRAGMA user_version=45;",
        ).unwrap();
        let path=store.path.clone();
        drop(store);
        for _ in 0..2 {
            let migrated=Store::open(&path).unwrap();
            let version:i64=migrated.db.pragma_query_value(None,"user_version",|r|r.get(0)).unwrap();
            assert_eq!(version,storage::SCHEMA_VERSION);
            assert_eq!(sa::get_ticket(&migrated,&id).unwrap().state,"queued");
            assert!(require_same_opt_in(&migrated.db,&id,false).is_ok());
            assert!(require_same_opt_in(&migrated.db,&id,true).is_err());
            let tx=migrated.db.unchecked_transaction().unwrap();
            assert!(!enqueue_settled(&tx,&id,&assignment,"Read the regression tests",storage::now()).unwrap());
            assert!(pending(&tx,storage::now()).unwrap().is_empty());
            tx.commit().unwrap();
        }
    }

    #[test]
    fn persisted_intent_rejects_evidence_drift_and_claims_one_native_worker() {
        let (mut store,cfg)=fixture();
        let (id,assignment,session)=admit_test(&mut store,&cfg,"exact",true);
        assert!(require_same_opt_in(&store.db,&id,true).is_ok());
        assert!(require_same_opt_in(&store.db,&id,false).is_err());
        assert!(store.db.execute(
            "UPDATE sa_coordinator_continuations SET worker_bot_id='router' WHERE ticket_id=?1",[&id],
        ).is_err());
        assert!(sa::on_run_finished(&store,&session,true,"Read the regression tests").unwrap());
        let tx=store.db.unchecked_transaction().unwrap();
        // The production settlement already enqueued the authorization.
        assert!(!enqueue_settled(&tx,&id,&assignment,"Read the regression tests",storage::now()).unwrap());
        let first=pending(&tx,storage::now()).unwrap().pop().unwrap();
        tx.commit().unwrap();
        let path=store.path.clone();
        drop(store);
        let store=Store::open(&path).unwrap();
        let item=pending(&store.db,storage::now()).unwrap().pop().unwrap();
        assert_eq!(item,first);
        assert!(pending(&store.db,item.expires_at).unwrap().is_empty());

        let tx=Transaction::new_unchecked(&store.db,TransactionBehavior::Immediate).unwrap();
        stage_worker(&store,&tx,&id,"attempt-drifted");
        tx.execute("UPDATE sa_tickets SET evidence='substituted' WHERE id=?1",[&id]).unwrap();
        assert!(claim(&store,&tx,&item,"attempt-drifted",storage::now()).is_err());
        tx.rollback().unwrap();

        let tx=Transaction::new_unchecked(&store.db,TransactionBehavior::Immediate).unwrap();
        stage_worker(&store,&tx,&id,"attempt-actual");
        assert!(claim(&store,&tx,&item,"attempt-actual",item.expires_at).is_err());
        assert!(claim(&store,&tx,&item,"attempt-actual",storage::now()).is_ok());
        assert!(claim(&store,&tx,&item,"attempt-actual",storage::now()).is_err());
        assert!(!retire(&tx,&item).unwrap());
        // Production Part B advances the existing Ticket CAS before committing.
        tx.execute("UPDATE sa_tickets SET state='running',active_assignment_id='attempt-actual',
            evidence=NULL,revision=revision+1 WHERE id=?1 AND revision=?2 AND state='queued'",
            params![id,item.revision]).unwrap();
        tx.commit().unwrap();
        assert!(pending(&store.db,storage::now()).unwrap().is_empty());
        let worker=sa::assignment_session(&store,&id).unwrap().unwrap();
        assert!(sa::read_only_policy(&store,&worker).unwrap().is_some());
        assert!(sa::on_run_finished(&store,&worker,true,"Worker evidence").unwrap());
        assert_eq!(sa::get_ticket(&store,&id).unwrap().state,"waiting_approval");
    }

    #[test]
    fn coordinator_slot_survives_settlement_and_full_admission_rolls_back() {
        let (mut store,cfg)=fixture();
        for i in 0..MAX_PENDING {
            let key=format!("reserved-capacity-{i}");
            let (ticket, launched)=sa::admit_role_with_continuation(
                &mut store,&cfg,"Inspect checkout",&key,false,true,true,
            ).unwrap();
            assert!(launched);
            assert_eq!(live_slots(&store.db,storage::now()).unwrap(),i+1);
            let session=sa::assignment_session(&store,&ticket.id).unwrap().unwrap();
            assert!(sa::on_run_finished(&store,&session,true,"Read the regression tests").unwrap());
            assert_eq!(live_slots(&store.db,storage::now()).unwrap(),i+1);
        }
        let rows = |db:&Connection, sql:&str| db.query_row(sql,[],|r|r.get::<_,i64>(0)).unwrap();
        let sessions=rows(&store.db,"SELECT COUNT(*) FROM sessions");
        let error=sa::admit_role_with_continuation(
            &mut store,&cfg,"Inspect checkout","capacity-overflow",false,true,true,
        ).unwrap_err();
        assert!(error.contains("capacity is full"), "{error}");
        assert_eq!(rows(&store.db,"SELECT COUNT(*) FROM sa_tickets"),MAX_PENDING);
        assert_eq!(rows(&store.db,"SELECT COUNT(*) FROM sessions"),sessions);

        let exact=pending(&store.db,storage::now()).unwrap().pop().unwrap();
        let tx=store.db.unchecked_transaction().unwrap();
        assert!(retire(&tx,&exact).unwrap());
        tx.commit().unwrap();
        assert_eq!(live_slots(&store.db,storage::now()).unwrap(),MAX_PENDING-1);
        assert!(sa::admit_role_with_continuation(
            &mut store,&cfg,"Inspect checkout","capacity-overflow",false,true,true,
        ).unwrap().1);
        assert_eq!(live_slots(&store.db,storage::now()).unwrap(),MAX_PENDING);
    }

    #[test]
    fn desktop_close_fences_reserved_worker_and_never_replays_claim() {
        let (mut store,cfg)=fixture();
        let (still_pending,_,pending_coordinator)=admit_test(&mut store,&cfg,"other-pending",true);
        assert!(sa::on_run_finished(&store,&pending_coordinator,true,"Another proposal").unwrap());
        let (claimed,_,coordinator)=admit_test(&mut store,&cfg,"until-close",true);
        assert!(sa::on_run_finished(&store,&coordinator,true,"Inspect test sources").unwrap());
        let intent=pending(&store.db,storage::now()).unwrap().into_iter()
            .find(|item|item.ticket_id==claimed).unwrap();
        let (worker_ticket,_,_,_)=sa::prepare_worker_with_intent(&mut store,&claimed,false,Some(&intent)).unwrap();
        let session=sa::assignment_session(&store,&claimed).unwrap().unwrap();
        let exact_assignment=worker_ticket.active_assignment_id.unwrap();
        assert_eq!(active_claim_for_session(&store,&session).unwrap(),Some(exact_assignment.clone()));
        assert!(active_claim_for_session(&store,&coordinator).unwrap().is_none());

        // No provider has registered yet: this is the claim-to-gateway close barrier.
        interrupt_desktop_assignments(&store).unwrap();
        interrupt_desktop_assignments(&store).unwrap();
        let interrupted=sa::get_ticket(&store,&claimed).unwrap();
        assert_eq!(interrupted.state,"interrupted");
        assert!(interrupted.active_assignment_id.is_none());
        assert!(sa::mandate(&store,&claimed).unwrap().revoked);
        assert!(sa::read_only_policy(&store,&session).is_err());
        assert!(!sa::on_run_finished(&store,&session,true,"Late success").unwrap());
        let record:(String,String)=store.db.query_row(
            "SELECT state,worker_assignment_id FROM sa_coordinator_continuations WHERE ticket_id=?1",
            [&claimed], |row|Ok((row.get(0)?,row.get(1)?)),
        ).unwrap();
        assert_eq!(record,("claimed".into(),exact_assignment));
        let audits:i64=store.db.query_row(
            "SELECT count(*) FROM sa_audit WHERE ticket_id=?1 AND kind='desktop_continuation_interrupted'",
            [&claimed], |row|row.get(0),
        ).unwrap();
        assert_eq!(audits,1);
        let pending_ids:Vec<_>=pending(&store.db,storage::now()).unwrap().into_iter().map(|item|item.ticket_id).collect();
        assert_eq!(pending_ids,vec![still_pending]);
    }

    #[test]
    fn desktop_close_interrupts_manually_dispatched_native_worker() {
        let (mut store,cfg)=fixture();
        let (ticket,_,coordinator)=admit_test(&mut store,&cfg,"manual-worker",true);
        assert!(sa::on_run_finished(&store,&coordinator,true,"Inspect local docs").unwrap());
        let (before,_,_,_)=sa::prepare_coordinated_worker(&mut store,&ticket,false).unwrap();
        let worker=sa::assignment_session(&store,&ticket).unwrap().unwrap();
        assert!(active_claim_for_session(&store,&worker).unwrap().is_none());
        assert_eq!(active_assignment_for_session(&store,&worker).unwrap(),before.active_assignment_id);
        interrupt_desktop_assignments(&store).unwrap();
        interrupt_desktop_assignments(&store).unwrap();
        let after=sa::get_ticket(&store,&ticket).unwrap();
        assert_eq!(after.state,"interrupted");
        assert!(after.active_assignment_id.is_none());
        assert!(sa::mandate(&store,&ticket).unwrap().revoked);
        assert!(!sa::on_run_finished(&store,&worker,true,"Late worker output").unwrap());
        assert!(active_assignment_for_session(&store,&worker).unwrap().is_none());
        let count:i64=store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='desktop_assignment_interrupted'",
            [&ticket], |row|row.get(0),
        ).unwrap();
        assert_eq!(count,1);
    }

    #[test]
    fn structured_and_truncated_responses_stay_manual() {
        for input in ["", "{\"workItems\":[]}", "Notes\n~~~JSON\n{}\n~~~", "Notes\n  [malformed", "\u{feff}{}"] {
            assert!(!bounded_plain_advice(input));
        }
        assert!(!bounded_plain_advice(&"🐼".repeat(4097)));
        assert!(bounded_plain_advice("Inspect the linked tests, then report findings."));
    }
}
