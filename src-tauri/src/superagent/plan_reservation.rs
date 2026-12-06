//! Desktop-only native acceptance and one-shot reservation of a reviewed DAG.
//! A receipt does not create an Assignment, lease, Council verdict or grant.
//! There is deliberately no IPC, timer, provider launch or external effect here.

use super::approved_plan::{
    accept_reviewed_plan, freeze_reviewable_plan, AcceptedPlan, FrozenPlan, PlanBinding, PlanDigest,
};
use rusqlite::{params, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, String>;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_approved_work_item_plans (
  ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
  ticket_revision INTEGER NOT NULL CHECK(ticket_revision>=0),
  coordinator_assignment_id TEXT NOT NULL REFERENCES sa_assignments(id) ON DELETE RESTRICT,
  review_sha256 BLOB NOT NULL CHECK(typeof(review_sha256)='blob' AND length(review_sha256)=32),
  plan_bytes BLOB NOT NULL CHECK(typeof(plan_bytes)='blob' AND length(plan_bytes) BETWEEN 1 AND 16384),
  item_count INTEGER NOT NULL CHECK(item_count BETWEEN 1 AND 16),
  accepted_at INTEGER NOT NULL,
  UNIQUE(ticket_id,review_sha256)
);
CREATE TABLE IF NOT EXISTS sa_approved_work_item_reservations (
  ticket_id TEXT PRIMARY KEY,
  review_sha256 BLOB NOT NULL CHECK(typeof(review_sha256)='blob' AND length(review_sha256)=32),
  reserved_at INTEGER NOT NULL,
  FOREIGN KEY(ticket_id,review_sha256)
    REFERENCES sa_approved_work_item_plans(ticket_id,review_sha256) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_no_update BEFORE UPDATE ON sa_approved_work_item_plans
 BEGIN SELECT RAISE(ABORT,'Approved WorkItem plan records are immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_no_delete BEFORE DELETE ON sa_approved_work_item_plans
 BEGIN SELECT RAISE(ABORT,'Approved WorkItem plan records cannot be deleted'); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_reservation_no_update BEFORE UPDATE ON sa_approved_work_item_reservations
 BEGIN SELECT RAISE(ABORT,'WorkItem plan reservation records are immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_reservation_no_delete BEFORE DELETE ON sa_approved_work_item_reservations
 BEGIN SELECT RAISE(ABORT,'WorkItem plan reservation records cannot be deleted'); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_audit AFTER INSERT ON sa_approved_work_item_plans
 BEGIN INSERT INTO sa_audit(ticket_id,kind,detail,at)
  VALUES(NEW.ticket_id,'work_item_plan_approved',lower(hex(NEW.review_sha256)),NEW.accepted_at); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_reservation_audit AFTER INSERT ON sa_approved_work_item_reservations
 BEGIN INSERT INTO sa_audit(ticket_id,kind,detail,at)
  VALUES(NEW.ticket_id,'work_item_plan_reserved',lower(hex(NEW.review_sha256)),NEW.reserved_at); END;
";

/// Backend-only snapshot supplied by the authenticated open desktop caller.
/// Resolve and verify the physical checkout, OID, ownership and runtime policy
/// before constructing this; none of these values come from model or IPC JSON.
/// The existing main-window/mandate/provider/lease guards remain mandatory.
pub(super) struct DesktopContext<'a> {
    pub(super) project_id: &'a str,
    pub(super) checkout_identity_sha256: PlanDigest,
    pub(super) checkout_commit: &'a str,
    pub(super) max_work_items: u8,
    pub(super) bots_paused: bool,
    pub(super) now: i64,
}

fn digest(s: &[u8]) -> PlanDigest {
    Sha256::digest(s).into()
}

fn mandate_digest(seed: &str, project: &str, revision: i64, expires_at: i64) -> PlanDigest {
    let mut hash = Sha256::new();
    hash.update(b"pandacode.superagent.work-item-review-mandate.v1");
    for field in [seed.as_bytes(), project.as_bytes(), &revision.to_be_bytes(), &expires_at.to_be_bytes()] {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field);
    }
    hash.finalize().into()
}

/// Read exact native evidence and mandate identity within the caller's
/// transaction. This is only valid for the first original settled main-window
/// Coordinator, not a direct Worker, a detached callback or a later retry.
pub(super) fn current_binding(
    tx: &Transaction<'_>, ticket_id: &str, ctx: &DesktopContext<'_>,
) -> Result<PlanBinding> {
    if ctx.bots_paused {
        return Err("Bots are paused; native WorkItem plan approval is unavailable.".into());
    }
    let row = tx.query_row(
        "SELECT t.revision,t.policy_revision,a.id,a.result,t.project_id,t.worker_bot_id,
                m.authorization_id,m.expires_at
         FROM sa_tickets t
         JOIN sa_mandates m ON m.ticket_id=t.id
         JOIN sa_orchestrations o ON o.id=t.orchestration_id
         JOIN sa_assignments a ON a.id=t.original_admission_assignment_id AND a.ticket_id=t.id
         JOIN bots coordinator ON coordinator.id=a.bot_id AND coordinator.id=o.coordinator_bot_id
         JOIN sessions cs ON cs.id=a.session_id AND cs.project_id=coordinator.project_id
         JOIN bots worker ON worker.id=t.worker_bot_id AND worker.id=o.worker_bot_id
         WHERE t.id=?1 AND t.project_id=?2 AND t.source='manual' AND t.actor='local-user'
           AND t.state='queued' AND t.active_assignment_id IS NULL
           AND t.created_at<=?3 AND o.enabled=1 AND m.revoked=0 AND m.expires_at>?3
           AND m.allowed_tools='[]' AND m.allowed_side_effects=0 AND m.actor=t.actor
           AND t.project_id=m.project_id AND t.project_id=o.project_id AND t.project_id=worker.project_id
           AND t.policy_revision=o.policy_revision AND t.policy_revision=m.policy_revision
           AND coordinator.paused=0 AND worker.paused=0
           AND a.attempt=1 AND a.state='finished' AND t.evidence=a.result AND length(trim(a.result))>0
           AND NOT EXISTS(SELECT 1 FROM sa_assignments other WHERE other.ticket_id=t.id AND other.id<>a.id)
           AND NOT EXISTS(SELECT 1 FROM sa_coordinator_continuations c WHERE c.ticket_id=t.id
                AND (c.state='claimed' OR
                     (c.state='pending' AND c.queued_revision=t.revision AND c.expires_at>?3)))
           AND EXISTS(SELECT 1 FROM bot_threads th WHERE th.bot_id=a.bot_id AND th.channel_id='superagent'
                AND th.external_id=t.id AND th.session_id=a.session_id)
           AND EXISTS(SELECT 1 FROM sa_audit audit WHERE audit.ticket_id=t.id AND audit.kind='admitted'
                AND audit.detail='manual readonly coordinator reserved')
           AND EXISTS(SELECT 1 FROM sa_audit audit WHERE audit.ticket_id=t.id AND audit.kind='coordinator_planned'
                AND audit.detail='queued')",
        params![ticket_id, ctx.project_id, ctx.now],
        |r| Ok((r.get::<_,i64>(0)?, r.get::<_,i64>(1)?, r.get::<_,String>(2)?,
                r.get::<_,String>(3)?, r.get::<_,String>(4)?, r.get::<_,String>(5)?,
                r.get::<_,String>(6)?, r.get::<_,i64>(7)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((revision, policy, coordinator_assignment_id, evidence, project_id, worker_bot_id, seed, expires_at)) = row else {
        return Err("No current native read-only Coordinator evidence meets this WorkItem plan approval.".into());
    };
    if seed.len()!=64 || !seed.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err("This native mandate does not have a current private authorization identity.".into());
    }
    Ok(PlanBinding {
        ticket_id: ticket_id.to_owned(),
        ticket_revision: revision,
        policy_revision: policy,
        mandate_sha256: mandate_digest(&seed, &project_id, policy, expires_at),
        coordinator_assignment_id,
        // This baseline stores evidence with the Ticket revision atomically.
        evidence_revision: revision,
        evidence_sha256: digest(evidence.as_bytes()),
        project_id,
        checkout_identity_sha256: ctx.checkout_identity_sha256,
        checkout_commit: ctx.checkout_commit.to_owned(),
        worker_bot_id,
        max_work_items: ctx.max_work_items,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Acceptance {
    Recorded,
    IdenticalReplay,
}

fn map_plan_error(error: super::approved_plan::PlanError) -> String {
    format!("Native WorkItem plan review rejected: {error:?}.")
}

/// Call only from an explicit authenticated desktop review action, within an
/// IMMEDIATE transaction. An identical, still-current receipt is idempotent;
/// a changed payload cannot overwrite a prior acceptance, even after review.
pub(super) fn persist_reviewed_plan(
    tx: &Transaction<'_>, ticket_id: &str, raw: &[u8], frozen: &FrozenPlan,
    reviewed_sha256: PlanDigest, ctx: &DesktopContext<'_>,
) -> Result<Acceptance> {
    let binding = current_binding(tx, ticket_id, ctx)?;
    let accepted = accept_reviewed_plan(raw, frozen, &binding, reviewed_sha256)
        .map_err(map_plan_error)?;
    let item_count = accepted.work_items().len() as i64;
    let inserted = tx.execute(
        "INSERT INTO sa_approved_work_item_plans
         (ticket_id,ticket_revision,coordinator_assignment_id,review_sha256,plan_bytes,item_count,accepted_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(ticket_id) DO NOTHING",
        params![ticket_id,binding.ticket_revision,binding.coordinator_assignment_id,
                reviewed_sha256.as_slice(),raw,item_count,ctx.now],
    ).map_err(|e| e.to_string())?;
    if inserted == 1 {
        return Ok(Acceptance::Recorded);
    }
    let identical: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_approved_work_item_plans WHERE ticket_id=?1
          AND ticket_revision=?2 AND coordinator_assignment_id=?3 AND review_sha256=?4
          AND plan_bytes=?5 AND item_count=?6)",
        params![ticket_id,binding.ticket_revision,binding.coordinator_assignment_id,
                reviewed_sha256.as_slice(),raw,item_count],
        |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if identical { Ok(Acceptance::IdenticalReplay) }
    else { Err("An immutable reviewed plan is already recorded for this Ticket.".into()) }
}

/// Reserve the exact approved metadata once, still without creating an
/// Assignment or launching a provider. The caller must commit before it
/// reports success. Existing native admission must recheck authorization and
/// checkout identity before any future actual work; this receipt is not a grant.
pub(super) fn reserve_reviewed_plan(
    tx: &Transaction<'_>, ticket_id: &str, reviewed_sha256: PlanDigest, ctx: &DesktopContext<'_>,
) -> Result<AcceptedPlan> {
    let binding = current_binding(tx, ticket_id, ctx)?;
    let row: Option<(Vec<u8>,i64)> = tx.query_row(
        "SELECT plan_bytes,item_count FROM sa_approved_work_item_plans
         WHERE ticket_id=?1 AND ticket_revision=?2 AND coordinator_assignment_id=?3
           AND review_sha256=?4 AND accepted_at<=?5",
        params![ticket_id,binding.ticket_revision,binding.coordinator_assignment_id,
                reviewed_sha256.as_slice(),ctx.now],
        |r| Ok((r.get(0)?,r.get(1)?)),
    ).optional().map_err(|e| e.to_string())?;
    let (raw, item_count) = row.ok_or("No exact current reviewed WorkItem plan was recorded.")?;
    let frozen = freeze_reviewable_plan(&raw, &binding).map_err(map_plan_error)?;
    let accepted = accept_reviewed_plan(&raw, &frozen, &binding, reviewed_sha256)
        .map_err(map_plan_error)?;
    if accepted.work_items().len() as i64 != item_count {
        return Err("Stored WorkItem plan no longer matches its review receipt.".into());
    }
    let reserved = tx.execute(
        "INSERT INTO sa_approved_work_item_reservations(ticket_id,review_sha256,reserved_at)
         SELECT p.ticket_id,p.review_sha256,?3 FROM sa_approved_work_item_plans p
         WHERE p.ticket_id=?1 AND p.review_sha256=?2
         ON CONFLICT(ticket_id) DO NOTHING",
        params![ticket_id,reviewed_sha256.as_slice(),ctx.now],
    ).map_err(|e| e.to_string())?;
    if reserved != 1 {
        return Err("This reviewed WorkItem plan already has a native reservation.".into());
    }
    Ok(accepted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{Connection, TransactionBehavior};
    use std::path::Path;
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn context() -> DesktopContext<'static> {
        DesktopContext {
            project_id: "p",
            checkout_identity_sha256: [1;32],
            checkout_commit: "1111111111111111111111111111111111111111",
            max_work_items: 3,
            bots_paused: false,
            now: 5,
        }
    }

    fn fixture(db: &Connection) {
        db.execute_batch(super::super::SCHEMA).unwrap();
        db.execute_batch(super::super::continuation::SCHEMA).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db.execute_batch("
          CREATE TABLE bots(id TEXT PRIMARY KEY,project_id TEXT,paused INTEGER);
          CREATE TABLE sessions(id TEXT PRIMARY KEY,project_id TEXT);
          CREATE TABLE bot_threads(bot_id TEXT,channel_id TEXT,external_id TEXT,session_id TEXT);
          INSERT INTO bots VALUES('router','p',0),('worker','p',0);
          INSERT INTO sessions VALUES('session','p');
          INSERT INTO bot_threads VALUES('router','superagent','ticket','session');
          INSERT INTO sa_orchestrations
            (id,name,coordinator_bot_id,worker_bot_id,project_id,enabled,policy_revision,created_at,updated_at)
            VALUES('team','Team','router','worker','p',1,2,1,1);
          INSERT INTO sa_tickets
            (id,orchestration_id,request_key,objective,actor,source,project_id,worker_bot_id,policy_revision,
             state,revision,original_admission_assignment_id,evidence,created_at,updated_at)
            VALUES('ticket','team','native-key','Inspect','local-user','manual','p','worker',2,
                   'queued',1,'first','Inspect the documented behavior',1,3);
          INSERT INTO sa_mandates(ticket_id,actor,authorization_id,policy_revision,project_id,expires_at,created_at)
            VALUES('ticket','local-user',printf('%064d',1),2,'p',1000,1);
          INSERT INTO sa_assignments(id,ticket_id,bot_id,session_id,state,attempt,result,created_at,updated_at)
            VALUES('first','ticket','router','session','finished',1,'Inspect the documented behavior',1,3);
          INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES
            ('ticket','admitted','manual readonly coordinator reserved',1),
            ('ticket','coordinator_planned','queued',3);
        ").unwrap();
    }

    const PLAN: &[u8] = br#"[{"requestKey":"inspect","summary":"Inspect contract","workerBotId":"worker","routingReason":"Admitted worker"}]"#;
    const CHANGED: &[u8] = br#"[{"requestKey":"inspect","summary":"Different plan","workerBotId":"worker","routingReason":"Admitted worker"}]"#;

    fn open(path: &Path) -> Connection {
        let db = Connection::open(path).unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db
    }

    fn persist(db: &mut Connection) -> PlanDigest {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        let ctx = context();
        let frozen = freeze_reviewable_plan(PLAN, &current_binding(&tx,"ticket",&ctx).unwrap()).unwrap();
        let sha = frozen.review_sha256();
        assert_eq!(persist_reviewed_plan(&tx,"ticket",PLAN,&frozen,sha,&ctx).unwrap(), Acceptance::Recorded);
        tx.commit().unwrap();
        sha
    }

    #[test]
    fn acceptance_is_exact_idempotent_and_does_not_launch_or_replace() {
        let mut db = open(Path::new(":memory:"));
        fixture(&db);
        let sha=persist(&mut db);
        let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        let ctx=context();
        let binding=current_binding(&tx,"ticket",&ctx).unwrap();
        let exact=freeze_reviewable_plan(PLAN,&binding).unwrap();
        assert_eq!(persist_reviewed_plan(&tx,"ticket",PLAN,&exact,sha,&ctx).unwrap(),
                   Acceptance::IdenticalReplay);
        let changed=freeze_reviewable_plan(CHANGED,&binding).unwrap();
        assert!(persist_reviewed_plan(&tx,"ticket",CHANGED,&exact,sha,&ctx).is_err());
        assert!(persist_reviewed_plan(&tx,"ticket",CHANGED,&changed,changed.review_sha256(),&ctx).is_err());
        assert!(tx.execute("UPDATE sa_approved_work_item_plans SET accepted_at=5 WHERE ticket_id='ticket'",[]).is_err());
        assert!(tx.execute("DELETE FROM sa_approved_work_item_plans WHERE ticket_id='ticket'",[]).is_err());
        let count:i64=tx.query_row("SELECT COUNT(*) FROM sa_assignments",[],|r|r.get(0)).unwrap();
        let audits:i64=tx.query_row("SELECT COUNT(*) FROM sa_audit WHERE kind='work_item_plan_approved'",[],|r|r.get(0)).unwrap();
        assert_eq!((count,audits),(1,1));
        tx.commit().unwrap();
    }

    #[test]
    fn stale_evidence_checkout_or_revoked_mandate_cannot_reserve() {
        for drift in [
            "UPDATE sa_mandates SET revoked=1",
            "UPDATE sa_mandates SET allowed_side_effects=1",
            "UPDATE sa_mandates SET expires_at=4",
            "UPDATE sa_mandates SET expires_at=1001",
            "UPDATE sa_tickets SET revision=2",
            "UPDATE sa_tickets SET evidence='changed'; UPDATE sa_assignments SET result='changed'",
            "DELETE FROM bot_threads",
            "UPDATE bots SET project_id='other' WHERE id='worker'",
        ] {
            let mut db=open(Path::new(":memory:"));
            fixture(&db);
            let sha=persist(&mut db);
            db.execute_batch(drift).unwrap();
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
            assert!(reserve_reviewed_plan(&tx,"ticket",sha,&context()).is_err(),"{drift}");
        }
        let mut db=open(Path::new(":memory:"));
        fixture(&db);
        let sha=persist(&mut db);
        let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        let ctx=DesktopContext {checkout_identity_sha256:[2;32],..context()};
        assert!(reserve_reviewed_plan(&tx,"ticket",sha,&ctx).is_err());
        let paused=DesktopContext {bots_paused:true,..context()};
        assert!(reserve_reviewed_plan(&tx,"ticket",sha,&paused).is_err());
        assert!(reserve_reviewed_plan(&tx,"ticket",[0;32],&context()).is_err());
    }

    #[test]
    fn active_continuation_and_reviewed_dag_cannot_reserve_the_same_ticket() {
        let mut db=open(Path::new(":memory:"));
        fixture(&db);
        let sha=persist(&mut db);

        db.execute("INSERT INTO sa_coordinator_continuations
          (ticket_id,coordinator_assignment_id,worker_bot_id,mandate_digest,state,expires_at)
          VALUES('ticket','first','worker',printf('%064d',1),'authorized',50)",[]).unwrap();
        let ctx=context();
        let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        // Settled structured advice can leave consent without a queued intent;
        // there is no competing native automatic launch in that state.
        assert!(current_binding(&tx,"ticket",&ctx).is_ok());
        tx.rollback().unwrap();

        db.execute("UPDATE sa_coordinator_continuations SET state='pending',
            queued_revision=1,advice_digest=printf('%064d',2) WHERE ticket_id='ticket'",[]).unwrap();
        let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        assert!(reserve_reviewed_plan(&tx,"ticket",sha,&ctx).is_err());
        // The old continuation has its own shorter expiry, not the mandate's.
        let expired=DesktopContext { now:50, ..context() };
        assert!(current_binding(&tx,"ticket",&expired).is_ok());
        tx.rollback().unwrap();

        db.execute("UPDATE sa_coordinator_continuations SET state='retired' WHERE ticket_id='ticket'",[]).unwrap();
        let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
        assert!(reserve_reviewed_plan(&tx,"ticket",sha,&ctx).is_ok());
        tx.commit().unwrap();
        assert_eq!(db.query_row("SELECT state FROM sa_coordinator_continuations WHERE ticket_id='ticket'",
            [],|r|r.get::<_,String>(0)).unwrap(),"retired");
    }

    #[test]
    fn sqlite_two_consumers_only_one_committed_reservation_after_reopen() {
        let nonce=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let path=std::env::temp_dir().join(format!("pandacode-plan-reservation-{}-{nonce}.sqlite3",std::process::id()));
        let mut db=open(&path);
        fixture(&db);
        let sha=persist(&mut db);
        drop(db);

        let barrier=Arc::new(Barrier::new(2));
        let mut threads=Vec::new();
        for _ in 0..2 {
            let path=path.clone();
            let barrier=Arc::clone(&barrier);
            threads.push(std::thread::spawn(move || {
                let mut db=open(&path);
                barrier.wait();
                let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).unwrap();
                let outcome=reserve_reviewed_plan(&tx,"ticket",sha,&context())
                    .map(|approved| approved.work_items().len());
                tx.commit().unwrap();
                outcome
            }));
        }

        let outcomes:Vec<_>=threads.into_iter().map(|thread|thread.join().unwrap()).collect();
        assert_eq!(outcomes.iter().filter(|result| **result==Ok(1)).count(),1);
        assert_eq!(outcomes.iter().filter(|result| result.as_ref().is_err_and(
            |err| err.contains("already has a native reservation"))).count(),1);
        let db=open(&path);
        let receipts:i64=db.query_row("SELECT COUNT(*) FROM sa_approved_work_item_reservations",[],|r|r.get(0)).unwrap();
        let audits:i64=db.query_row("SELECT COUNT(*) FROM sa_audit WHERE kind='work_item_plan_reserved'",[],|r|r.get(0)).unwrap();
        let assignments:i64=db.query_row("SELECT COUNT(*) FROM sa_assignments",[],|r|r.get(0)).unwrap();
        assert_eq!((receipts,audits,assignments),(1,1,1));
        drop(db);
        std::fs::remove_file(&path).unwrap();
    }
}
