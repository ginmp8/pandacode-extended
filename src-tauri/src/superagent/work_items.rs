//! Operator-authored WorkItem plans and native manual attempt receipts.
//! Planning alone grants no provider execution, tool authority or Council approval.
use crate::{storage::{self, Store}, Result};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_work_items (
 id TEXT PRIMARY KEY,
 ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 request_key TEXT NOT NULL,
 parent_id TEXT REFERENCES sa_work_items(id) ON DELETE RESTRICT,
 summary TEXT NOT NULL CHECK(length(summary) BETWEEN 1 AND 1000),
 state TEXT NOT NULL DEFAULT 'planned' CHECK(state='planned'),
 actor TEXT NOT NULL CHECK(actor='local-user'),
 created_at INTEGER NOT NULL,
 UNIQUE(ticket_id,request_key),
 CHECK(parent_id IS NULL OR parent_id<>id)
);
CREATE INDEX IF NOT EXISTS sa_work_items_ticket ON sa_work_items(ticket_id,created_at,id);
CREATE TRIGGER IF NOT EXISTS sa_work_item_parent_same_ticket
 BEFORE INSERT ON sa_work_items
 WHEN NEW.parent_id IS NOT NULL AND NOT EXISTS(
   SELECT 1 FROM sa_work_items parent
   WHERE parent.id=NEW.parent_id AND parent.ticket_id=NEW.ticket_id
 )
 BEGIN SELECT RAISE(ABORT,'WorkItem parent must belong to the same Demand'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_parent_update_same_ticket
 BEFORE UPDATE OF parent_id,ticket_id ON sa_work_items
 WHEN NEW.ticket_id<>OLD.ticket_id OR NEW.parent_id IS NOT OLD.parent_id
 BEGIN SELECT RAISE(ABORT,'WorkItem ancestry is immutable and Demand-scoped'); END;
"#;

/// Immutable, task-scoped operator cancellation receipts. This is an additive
/// migration because original planned WorkItems must keep their evidence and
/// original schema CHECK constraint without rewriting historical rows.
pub(crate) const CANCELLATION_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_work_item_cancellations (
 item_id TEXT PRIMARY KEY REFERENCES sa_work_items(id) ON DELETE RESTRICT,
 ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 request_key TEXT NOT NULL,
 cancelled_at INTEGER NOT NULL CHECK(cancelled_at>0),
 UNIQUE(ticket_id,request_key)
);
CREATE TRIGGER IF NOT EXISTS sa_work_item_cancel_same_ticket
 BEFORE INSERT ON sa_work_item_cancellations
 WHEN NOT EXISTS(SELECT 1 FROM sa_work_items w
                 WHERE w.id=NEW.item_id AND w.ticket_id=NEW.ticket_id)
 BEGIN SELECT RAISE(ABORT,'WorkItem cancellation must match its Demand'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_cancel_immutable_update
 BEFORE UPDATE ON sa_work_item_cancellations
 BEGIN SELECT RAISE(ABORT,'WorkItem cancellation evidence is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_cancel_immutable_delete
 BEFORE DELETE ON sa_work_item_cancellations
 BEGIN SELECT RAISE(ABORT,'WorkItem cancellation evidence is immutable'); END;
"#;


/// Append-only native WorkItem execution receipts; no authority is inferred
/// from historical prompt-only context.
pub(crate) const EXECUTION_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_work_item_attempts (
 assignment_id TEXT PRIMARY KEY REFERENCES sa_assignments(id) ON DELETE RESTRICT,
 item_id TEXT NOT NULL REFERENCES sa_work_items(id) ON DELETE RESTRICT,
 ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 confirmed_revision INTEGER NOT NULL CHECK(confirmed_revision>=0)
);
CREATE INDEX IF NOT EXISTS sa_work_item_attempts_item ON sa_work_item_attempts(item_id);
CREATE TABLE IF NOT EXISTS sa_work_item_acceptances (
 item_id TEXT PRIMARY KEY REFERENCES sa_work_items(id) ON DELETE RESTRICT,
 assignment_id TEXT NOT NULL UNIQUE REFERENCES sa_work_item_attempts(assignment_id) ON DELETE RESTRICT,
 accepted_revision INTEGER NOT NULL CHECK(accepted_revision>=0),
 accepted_at INTEGER NOT NULL CHECK(accepted_at>0)
);
CREATE TRIGGER IF NOT EXISTS sa_work_item_attempt_guard
 BEFORE INSERT ON sa_work_item_attempts
 WHEN NOT EXISTS(
   SELECT 1 FROM sa_work_items w
   JOIN sa_assignments a ON a.id=NEW.assignment_id AND a.ticket_id=w.ticket_id
   JOIN sa_tickets t ON t.id=w.ticket_id
   WHERE w.id=NEW.item_id AND w.ticket_id=NEW.ticket_id
     AND t.active_assignment_id=a.id AND t.state='running'
     AND t.revision=NEW.confirmed_revision+1 AND a.state='running'
     AND a.bot_id=t.worker_bot_id
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances c WHERE c.item_id=w.id)
     AND (w.parent_id IS NULL OR EXISTS(
         SELECT 1 FROM sa_work_item_acceptances p WHERE p.item_id=w.parent_id))
 )
 BEGIN SELECT RAISE(ABORT,'WorkItem attempt must match its active native Worker and ready plan'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_acceptance_guard
 BEFORE INSERT ON sa_work_item_acceptances
 WHEN NOT EXISTS(
   SELECT 1 FROM sa_work_item_attempts b
   JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
   JOIN sa_tickets t ON t.id=b.ticket_id
   WHERE b.item_id=NEW.item_id AND b.assignment_id=NEW.assignment_id
     AND t.state='waiting_approval' AND t.revision=NEW.accepted_revision
     AND a.state='finished' AND a.bot_id=t.worker_bot_id
     AND a.result=t.evidence AND length(trim(a.result))>0
     AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=t.id)
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=b.item_id)
 )
 BEGIN SELECT RAISE(ABORT,'WorkItem acceptance requires current native Worker evidence'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_attempt_immutable_update
 BEFORE UPDATE ON sa_work_item_attempts
 BEGIN SELECT RAISE(ABORT,'WorkItem attempt evidence is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_attempt_immutable_delete
 BEFORE DELETE ON sa_work_item_attempts
 BEGIN SELECT RAISE(ABORT,'WorkItem attempt evidence is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_acceptance_immutable_update
 BEFORE UPDATE ON sa_work_item_acceptances
 BEGIN SELECT RAISE(ABORT,'WorkItem acceptance evidence is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_acceptance_immutable_delete
 BEFORE DELETE ON sa_work_item_acceptances
 BEGIN SELECT RAISE(ABORT,'WorkItem acceptance evidence is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_cancel_unattempted
 BEFORE INSERT ON sa_work_item_cancellations
 WHEN EXISTS(SELECT 1 FROM sa_work_item_attempts b WHERE b.item_id=NEW.item_id)
 BEGIN SELECT RAISE(ABORT,'Attempted WorkItems cannot be cancelled as unexecuted plans'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_completion_guard
 BEFORE UPDATE OF state ON sa_tickets
 WHEN NEW.state='completed' AND OLD.state<>'completed' AND EXISTS(
   SELECT 1 FROM sa_work_items w WHERE w.ticket_id=NEW.id
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id)
 )
 BEGIN SELECT RAISE(ABORT,'Demand has unresolved WorkItems'); END;
"#;

/// New WorkItem acceptances must carry an exact content digest. Historical
/// v67 receipts are retained without manufacturing retrospective evidence.
pub(crate) const ACCEPTANCE_DIGEST_SCHEMA: &str = r#"
CREATE TRIGGER IF NOT EXISTS sa_work_item_acceptance_digest_required
 BEFORE INSERT ON sa_work_item_acceptances
 WHEN NEW.evidence_sha256 IS NULL
   OR length(NEW.evidence_sha256)<>64
   OR NEW.evidence_sha256 GLOB '*[^0-9a-f]*'
 BEGIN SELECT RAISE(ABORT,'New WorkItem acceptance requires a SHA-256 evidence digest'); END;
"#;

pub(super) fn evidence_digest(evidence: &str) -> String {
    format!("{:x}", Sha256::digest(evidence.as_bytes()))
}

pub(super) fn evidence_matches(evidence: &str, expected: Option<&str>) -> bool {
    // Legacy receipts remain readable under their original correlation
    // contract. Only newly issued acceptances prove exact accepted bytes.
    expected.is_none_or(|digest| evidence_digest(evidence) == digest)
}

/// Operator-reviewed routing rationale; never a grant or an autonomous reassignment.
pub(crate) const ROUTING_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_work_item_routes (
 item_id TEXT PRIMARY KEY REFERENCES sa_work_items(id) ON DELETE RESTRICT,
 worker_bot_id TEXT NOT NULL CHECK(length(worker_bot_id) BETWEEN 1 AND 128),
 routing_reason TEXT NOT NULL CHECK(length(trim(routing_reason)) BETWEEN 1 AND 512)
);
CREATE TRIGGER IF NOT EXISTS sa_work_item_route_guard
 BEFORE INSERT ON sa_work_item_routes
 WHEN NOT EXISTS(
   SELECT 1 FROM sa_work_items w JOIN sa_tickets t ON t.id=w.ticket_id
   WHERE w.id=NEW.item_id AND t.worker_bot_id=NEW.worker_bot_id
     AND t.state IN ('queued','blocked') AND t.active_assignment_id IS NULL
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_attempts b WHERE b.item_id=w.id)
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)
 )
 BEGIN SELECT RAISE(ABORT,'WorkItem route must match its selected native Worker and unexecuted plan'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_route_immutable_update
 BEFORE UPDATE ON sa_work_item_routes
 BEGIN SELECT RAISE(ABORT,'WorkItem route is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_route_immutable_delete
 BEFORE DELETE ON sa_work_item_routes
 BEGIN SELECT RAISE(ABORT,'WorkItem route is immutable'); END;
"#;


/// Version 59 keeps the original Ticket's default Worker immutable. An
/// operator-reviewed WorkItem route may authorize another frozen same-project
/// Worker for that item only. The attempt receipt, not live bot configuration
/// or provider output, resolves the exact recipient at every later boundary.
pub(crate) const MULTI_WORKER_SCHEMA: &str = r#"
DROP TRIGGER IF EXISTS sa_work_item_route_guard;
DROP TRIGGER IF EXISTS sa_work_item_attempt_guard;
DROP TRIGGER IF EXISTS sa_work_item_acceptance_guard;
CREATE VIEW IF NOT EXISTS sa_assignment_worker_authority AS
 SELECT a.id AS assignment_id,
   CASE WHEN b.assignment_id IS NULL THEN t.worker_bot_id
        WHEN w.id IS NULL THEN NULL
        ELSE COALESCE(r.worker_bot_id,t.worker_bot_id) END AS worker_bot_id
 FROM sa_assignments a JOIN sa_tickets t ON t.id=a.ticket_id
 LEFT JOIN sa_work_item_attempts b ON b.assignment_id=a.id
 LEFT JOIN sa_work_items w ON w.id=b.item_id AND w.ticket_id=t.id AND b.ticket_id=t.id
 LEFT JOIN sa_work_item_routes r ON r.item_id=w.id;
CREATE TRIGGER IF NOT EXISTS sa_work_item_route_guard
 BEFORE INSERT ON sa_work_item_routes
 WHEN NOT EXISTS(
   SELECT 1 FROM sa_work_items w JOIN sa_tickets t ON t.id=w.ticket_id
   JOIN sa_ticket_profiles p ON p.ticket_id=t.id AND p.policy_revision=t.policy_revision
   JOIN json_each(p.profiles_json) member
   WHERE w.id=NEW.item_id
     AND json_extract(member.value,'$.botId')=NEW.worker_bot_id
     AND json_extract(member.value,'$.role')='worker'
     AND json_extract(member.value,'$.projectId')=t.project_id
     AND t.state IN ('queued','blocked') AND t.active_assignment_id IS NULL
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_attempts b WHERE b.item_id=w.id)
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)
 )
 BEGIN SELECT RAISE(ABORT,'WorkItem route must match its selected native Worker and unexecuted plan'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_attempt_guard
 BEFORE INSERT ON sa_work_item_attempts
 WHEN NOT EXISTS(
   SELECT 1 FROM sa_work_items w
   JOIN sa_assignments a ON a.id=NEW.assignment_id AND a.ticket_id=w.ticket_id
   JOIN sa_tickets t ON t.id=w.ticket_id
   WHERE w.id=NEW.item_id AND w.ticket_id=NEW.ticket_id
     AND t.active_assignment_id=a.id AND t.state='running'
     AND t.revision=NEW.confirmed_revision+1 AND a.state='running'
     AND a.bot_id=COALESCE((SELECT r.worker_bot_id FROM sa_work_item_routes r
                             WHERE r.item_id=w.id),t.worker_bot_id)
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances c WHERE c.item_id=w.id)
     AND (w.parent_id IS NULL OR EXISTS(
         SELECT 1 FROM sa_work_item_acceptances p WHERE p.item_id=w.parent_id))
 )
 BEGIN SELECT RAISE(ABORT,'WorkItem attempt must match its active native Worker and ready plan'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_acceptance_guard
 BEFORE INSERT ON sa_work_item_acceptances
 WHEN NOT EXISTS(
   SELECT 1 FROM sa_work_item_attempts b
   JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
   JOIN sa_tickets t ON t.id=b.ticket_id
   WHERE b.item_id=NEW.item_id AND b.assignment_id=NEW.assignment_id
     AND t.state='waiting_approval' AND t.revision=NEW.accepted_revision
     AND a.state='finished' AND a.bot_id=COALESCE(
         (SELECT r.worker_bot_id FROM sa_work_item_routes r WHERE r.item_id=b.item_id),
         t.worker_bot_id)
     AND a.result=t.evidence AND length(trim(a.result))>0
     AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=t.id)
     AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=b.item_id)
 )
 BEGIN SELECT RAISE(ABORT,'WorkItem acceptance requires current native Worker evidence'); END;
"#;


/// Immutable additional dependency sets extend the legacy single parent
/// without rewriting any historical plan. Only already sealed same-Demand
/// predecessors may be referenced; this keeps native plan insertion acyclic.
pub(crate) const DEPENDENCY_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_work_item_dependency_sets (
 item_id TEXT PRIMARY KEY REFERENCES sa_work_items(id) ON DELETE RESTRICT,
 dependencies_json TEXT NOT NULL CHECK(json_valid(dependencies_json)
   AND json_type(dependencies_json)='array' AND json_array_length(dependencies_json)<=15)
);
INSERT INTO sa_work_item_dependency_sets(item_id,dependencies_json)
 SELECT w.id,'[]' FROM sa_work_items w
 WHERE NOT EXISTS(SELECT 1 FROM sa_work_item_dependency_sets d WHERE d.item_id=w.id);
CREATE TRIGGER IF NOT EXISTS sa_work_item_dependencies_guard
 BEFORE INSERT ON sa_work_item_dependency_sets
 WHEN EXISTS(
   SELECT 1 FROM json_each(NEW.dependencies_json) j
   WHERE j.type<>'text' OR NOT EXISTS(
     SELECT 1 FROM sa_work_items w
     JOIN sa_work_items p ON p.id=j.value AND p.ticket_id=w.ticket_id
     JOIN sa_work_item_dependency_sets d ON d.item_id=p.id
     WHERE w.id=NEW.item_id AND p.id<>w.id AND p.id IS NOT w.parent_id
       AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=p.id)
   )
 ) OR (SELECT COUNT(DISTINCT value) FROM json_each(NEW.dependencies_json))
       <>json_array_length(NEW.dependencies_json)
 BEGIN SELECT RAISE(ABORT,'WorkItem dependency must be unique, sealed and Demand-scoped'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_dependencies_immutable_update
 BEFORE UPDATE ON sa_work_item_dependency_sets
 BEGIN SELECT RAISE(ABORT,'WorkItem dependencies are immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_dependencies_immutable_delete
 BEFORE DELETE ON sa_work_item_dependency_sets
 BEGIN SELECT RAISE(ABORT,'WorkItem dependencies are immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_work_item_additional_dependency_attempt_guard
 BEFORE INSERT ON sa_work_item_attempts
 WHEN EXISTS(
   SELECT 1 FROM sa_work_item_dependency_sets d, json_each(d.dependencies_json) j
   WHERE d.item_id=NEW.item_id AND NOT EXISTS(
     SELECT 1 FROM sa_work_item_acceptances v
     JOIN sa_work_item_attempts b ON b.assignment_id=v.assignment_id AND b.item_id=v.item_id
     JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
     WHERE v.item_id=j.value AND b.ticket_id=NEW.ticket_id
       AND a.state='finished' AND length(trim(a.result))>0
   )
 )
 BEGIN SELECT RAISE(ABORT,'WorkItem attempt requires all accepted native dependency evidence'); END;
"#;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all="camelCase")]
pub struct WorkItem {
    pub id: String,
    pub ticket_id: String,
    pub request_key: String,
    pub parent_id: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependency_ids: Vec<String>,
    pub summary: String,
    pub state: String,
    pub created_at: i64,
    /// Durable native cancellation receipt, separate from the immutable plan.
    pub cancelled_at: Option<i64>,
    /// Latest real native attempt; an attempt is not accepted delivery.
    pub assignment_id: Option<String>,
    /// State of the same latest native attempt, not acceptance of the plan.
    pub assignment_state: Option<String>,
    pub worker_bot_id: Option<String>,
    pub routing_reason: Option<String>,
}

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkItem> {
    Ok(WorkItem {
        id:row.get(0)?,ticket_id:row.get(1)?,request_key:row.get(2)?,
        parent_id:row.get(3)?,summary:row.get(4)?,state:row.get(5)?,
        created_at:row.get(6)?,cancelled_at:row.get(7)?,assignment_id:row.get(8)?,
        worker_bot_id:row.get(9)?,routing_reason:row.get(10)?,
        assignment_state:row.get(12)?,
        dependency_ids:serde_json::from_str(&row.get::<_, String>(11)?)
            .map_err(|e|rusqlite::Error::FromSqlConversionFailure(11,rusqlite::types::Type::Text,Box::new(e)))?,
    })
}

pub(super) fn list(store:&Store,ticket_id:&str,limit:i64)->Result<(Vec<WorkItem>,bool)> {
    if !(1..=100).contains(&limit) {
        return Err("WorkItem page size must be between 1 and 100.".into());
    }
    let mut statement=store.db.prepare(
        "SELECT w.id,w.ticket_id,w.request_key,w.parent_id,w.summary,
                CASE WHEN c.item_id IS NOT NULL THEN 'cancelled'
                     WHEN EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id)
                     THEN 'accepted' ELSE w.state END,w.created_at,c.cancelled_at,
                (SELECT b.assignment_id FROM sa_work_item_attempts b
                 JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
                 WHERE b.item_id=w.id AND b.ticket_id=w.ticket_id
                 ORDER BY a.attempt DESC,a.id DESC LIMIT 1),
                r.worker_bot_id,r.routing_reason,
                COALESCE((SELECT d.dependencies_json FROM sa_work_item_dependency_sets d WHERE d.item_id=w.id),'[]'),
                (SELECT a.state FROM sa_work_item_attempts b
                 JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
                 WHERE b.item_id=w.id AND b.ticket_id=w.ticket_id
                 ORDER BY a.attempt DESC,a.id DESC LIMIT 1)
         FROM sa_work_items w LEFT JOIN sa_work_item_cancellations c ON c.item_id=w.id
         LEFT JOIN sa_work_item_routes r ON r.item_id=w.id
         WHERE w.ticket_id=?1 ORDER BY w.created_at,w.id LIMIT ?2",
    ).map_err(|e|e.to_string())?;
    let mut items=statement.query_map(params![ticket_id,limit+1],from_row)
        .map_err(|e|e.to_string())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|e|e.to_string())?;
    let truncated=items.len()>limit as usize;
    items.truncate(limit as usize);
    Ok((items,truncated))
}

/// A trusted local-user planning action only. No session, assignment, grant,
/// side effect, task completion, or child provider is created here. A stable
/// request key is a receipt: replay never increments the Ticket revision.
pub(super) fn plan(
    store:&Store,ticket_id:&str,expected_revision:i64,request_key:&str,
    summary:&str,parent_id:Option<&str>,
)->Result<WorkItem> {
    Ok(plan_with_revision(store,ticket_id,expected_revision,request_key,summary,parent_id)?.0)
}

/// Capture the operator receipt and its observed Ticket revision in the
/// same transaction; a detached writer must not acknowledge a later mutation.
fn plan_with_revision(
    store:&Store,ticket_id:&str,expected_revision:i64,request_key:&str,
    summary:&str,parent_id:Option<&str>,
)->Result<(WorkItem,i64)> {
    let tx = rusqlite::Transaction::new_unchecked(
        &store.db, rusqlite::TransactionBehavior::Immediate,
    ).map_err(|e|e.to_string())?;
    let item = plan_in_transaction(store, &tx, ticket_id, expected_revision,
        request_key, summary, PlanMetadata { parent_id, route: None, dependencies: &[] })?;
    let revision = super::get_ticket(store,ticket_id)?.revision;
    tx.commit().map_err(|e|e.to_string())?;
    Ok((item,revision))
}

struct PlanMetadata<'a> {
    parent_id: Option<&'a str>,
    route: Option<(&'a str, &'a str)>,
    dependencies: &'a [String],
}

fn plan_in_transaction(
    store: &Store, tx: &rusqlite::Transaction<'_>, ticket_id: &str,
    expected_revision: i64, request_key: &str, summary: &str, metadata: PlanMetadata<'_>,
) -> Result<WorkItem> {
    let PlanMetadata { parent_id, route, dependencies } = metadata;
    let summary=summary.trim();
    if request_key.is_empty() || request_key.len()>128
        || !request_key.bytes().all(|c|c.is_ascii_alphanumeric() || matches!(c,b'-'|b'_'|b'.'))
        || summary.is_empty() || summary.len()>1000
        || summary.chars().any(char::is_control)
        || expected_revision<0
    {
        return Err("WorkItem requires a bounded summary, request key and Ticket revision.".into());
    }
    if parent_id.is_some_and(|id|id.is_empty() || id.len()>128
        || !id.bytes().all(|c|c.is_ascii_alphanumeric() || matches!(c,b'-'|b'_'))) {
        return Err("Invalid parent WorkItem identity.".into());
    }
    if dependencies.len() > 15 {
        return Err("WorkItem supports at most 15 additional dependency keys.".into());
    }
    let mut unique_dependencies = std::collections::BTreeSet::new();
    if dependencies.iter().any(|id| Some(id.as_str()) == parent_id || !unique_dependencies.insert(id)) {
        return Err("WorkItem dependencies must be unique.".into());
    }
    let route = route.map(|(worker, reason)| (worker, reason.trim()));
    if route.is_some_and(|(worker, reason)| worker.is_empty() || worker.len() > 128
        || !worker.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || reason.is_empty() || reason.len() > 512 || reason.chars().any(char::is_control)) {
        return Err("WorkItem routing requires a bounded Worker ID and rationale.".into());
    }
    let previous=tx.query_row(
        "SELECT w.id,w.ticket_id,w.request_key,w.parent_id,w.summary,
                CASE WHEN c.item_id IS NOT NULL THEN 'cancelled'
                     WHEN EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id)
                     THEN 'accepted' ELSE w.state END,w.created_at,c.cancelled_at,
                (SELECT b.assignment_id FROM sa_work_item_attempts b
                 JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
                 WHERE b.item_id=w.id AND b.ticket_id=w.ticket_id
                 ORDER BY a.attempt DESC,a.id DESC LIMIT 1),
                r.worker_bot_id,r.routing_reason,
                COALESCE((SELECT d.dependencies_json FROM sa_work_item_dependency_sets d WHERE d.item_id=w.id),'[]'),
                (SELECT a.state FROM sa_work_item_attempts b
                 JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
                 WHERE b.item_id=w.id AND b.ticket_id=w.ticket_id
                 ORDER BY a.attempt DESC,a.id DESC LIMIT 1)
         FROM sa_work_items w LEFT JOIN sa_work_item_cancellations c ON c.item_id=w.id
         LEFT JOIN sa_work_item_routes r ON r.item_id=w.id
         WHERE w.ticket_id=?1 AND w.request_key=?2",
        params![ticket_id,request_key],from_row,
    ).optional().map_err(|e|e.to_string())?;
    if let Some(item)=previous {
        if item.summary!=summary || item.parent_id.as_deref()!=parent_id
            || item.dependency_ids.len()!=dependencies.len()
            || item.dependency_ids.iter().collect::<std::collections::BTreeSet<_>>()!=unique_dependencies
            || item.worker_bot_id.as_deref()!=route.map(|(worker, _)| worker)
            || item.routing_reason.as_deref()!=route.map(|(_, reason)| reason) {
            return Err("WorkItem request key is already bound to another plan.".into());
        }
        return Ok(item);
    }
    let ticket=super::get_ticket(store,ticket_id)?;
    if !matches!(ticket.state.as_str(),"blocked"|"queued")
        || ticket.active_assignment_id.is_some() || ticket.actor!="local-user"
    {
        return Err("Only blocked or queued local Demands without an active assignment can be planned.".into());
    }
    if ticket.revision != expected_revision {
        return Err("Demand revision changed; planning denied.".into());
    }
    // A staged or failed Coordinator must settle its original native
    // attempt before an operator can add a WorkItem. Initial Coordinator
    // admission explicitly requires an empty plan; an early insert would
    // otherwise strand its recovery and invalidate pending dispatch receipts.
    // Existing identical request-key replays remain read-only above.
    let coordinated: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1
           AND (kind='coordinator_staged' OR
                (kind='admitted' AND detail='manual readonly coordinator reserved')))",
        [ticket_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if coordinated {
        let config = super::configuration(store, &ticket.orchestration_id)?;
        let coordinator = crate::bots::get(store, &config.coordinator_bot_id)?;
        if !super::coordinator_plan_current(
            store, ticket_id, &coordinator.id, &coordinator.project_id,
        )? {
            return Err("Wait for successful native Coordinator evidence before planning WorkItems.".into());
        }
    }
    // Adding new executable planning intent requires the original live
    // Mandate, even when an operator supplies the latest Ticket revision.
    // Off -> On must not reactivate a historical Demand. The immediate
    // transaction serializes this check with policy revocation and the plan
    // mutation; identical request-key replays above remain read-only.
    if !super::read_only_mandate_scope_current(store, ticket_id, storage::now())? {
        return Err("Original Demand mandate expired, was revoked or differs from current Team policy; new WorkItem planning denied.".into());
    }
    // An unreviewed structured Coordinator plan cannot be resolved by an
    // implicit default Worker, including the single-item planning endpoint.
    // Identical historical request-key replays already returned above.
    if route.is_none() && super::unreviewed_coordinator_plan(store, &ticket)? {
        return Err("Review each Coordinator WorkItem with an explicit Worker ID and routing rationale.".into());
    }
    // A new multi-worker plan item must never implicitly select the original
    // default Worker. Keep exact historical replays above and single-worker
    // legacy plans compatible; explicit routes still require native admission.
    if route.is_none() && super::roster::ticket_profile(store, ticket_id)?
        .is_some_and(|profile| profile.members.iter().filter(|member| member.role == "worker").count() > 1)
    {
        return Err("Multi-worker plans require an explicit Worker ID and routing rationale for each new WorkItem.".into());
    }
    if let Some((worker, _)) = route {
        if super::roster::ticket_profile(store, ticket_id)?.is_none() {
            return Err("WorkItem routing requires an admitted Team profile.".into());
        }
        let config = super::configuration(store, &ticket.orchestration_id)?;
        super::direct_team_member(store, &config, worker)?;
        super::roster::require_current_profile(store, ticket_id, "worker", worker)?;
        super::roster::require_current_worker_skill_pin(store, ticket_id, worker)?;
    } else {
        // Legacy single-Worker plans still create new execution intent.
        // Apply the same current membership/profile checks as explicit routes;
        // only exact historical replays may bypass current availability.
        let worker = super::ticket_worker(store, ticket_id)?;
        let config = super::configuration(store, &ticket.orchestration_id)?;
        super::direct_team_member(store, &config, &worker)?;
        super::roster::require_current_profile(store, ticket_id, "worker", &worker)?;
        super::roster::require_current_worker_skill_pin(store, ticket_id, &worker)?;
    }
    // Each remaining non-cancelled, unaccepted item needs at least one
    // more native Worker attempt. Failed attempts count too. Reserve this
    // capacity in the same transaction as the plan revision, using the
    // immutable Ticket budget rather than the Team's mutable preferences.
    let budget = super::roster::ticket_worker_attempt_limit(store, ticket_id)?;
    let (used, pending): (i64, i64) = tx.query_row(
        "SELECT
           (SELECT COUNT(*) FROM sa_assignments a JOIN sa_tickets t
            ON t.id=a.ticket_id JOIN sa_orchestrations o ON o.id=t.orchestration_id
            WHERE t.id=?1 AND a.bot_id<>o.coordinator_bot_id),
           (SELECT COUNT(*) FROM sa_work_items w WHERE w.ticket_id=?1
            AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)
            AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id))",
        [ticket_id], |row| Ok((row.get(0)?, row.get(1)?)),
    ).map_err(|e| e.to_string())?;
    if pending >= budget.saturating_sub(used) {
        return Err("WorkItem plan exceeds remaining native Worker attempt budget; cancel an unexecuted item or create a new authorized Demand.".into());
    }
    // Every dependency is an execution prerequisite, not just the legacy
    // parent. Never persist a new plan that can never become ready because
    // an additional predecessor was cancelled or belongs to another Demand.
    for dependency in parent_id.into_iter().chain(dependencies.iter().map(String::as_str)) {
        let valid:bool=tx.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM sa_work_items w
                LEFT JOIN sa_work_item_cancellations c ON c.item_id=w.id
                WHERE w.id=?1 AND w.ticket_id=?2 AND c.item_id IS NULL)",
            params![dependency,ticket_id],|row|row.get(0),
        ).map_err(|e|e.to_string())?;
        if !valid {
            return Err("Dependency WorkItem is cancelled or does not belong to this Demand.".into());
        }
    }
    let now=storage::now();
    let id=storage::id();
    let updated=tx.execute(
        "UPDATE sa_tickets SET revision=revision+1,updated_at=?3
         WHERE id=?1 AND revision=?2 AND state IN ('blocked','queued')
           AND actor='local-user' AND source='manual'
           AND active_assignment_id IS NULL
           AND NOT EXISTS(SELECT 1 FROM sa_assignments a
                          WHERE a.ticket_id=sa_tickets.id AND a.state='running')
           AND NOT EXISTS(SELECT 1 FROM sa_demand_archives a
                          WHERE a.ticket_id=sa_tickets.id)
           AND NOT EXISTS(SELECT 1 FROM sa_effect_receipts e
                          WHERE e.ticket_id=sa_tickets.id AND e.state!='applied')
           AND (SELECT COUNT(*) FROM sa_work_items w
                WHERE w.ticket_id=sa_tickets.id)<100",
        params![ticket_id,expected_revision,now],
    ).map_err(|e|e.to_string())?;
    if updated!=1 {
        return Err("Demand revision, state, archive or effect policy changed; planning denied.".into());
    }
    super::headless_dispatch::reject_stale_pending(tx, ticket_id, now)?;
    tx.execute(
        "INSERT INTO sa_work_items
         (id,ticket_id,request_key,parent_id,summary,state,actor,created_at)
         VALUES(?1,?2,?3,?4,?5,'planned','local-user',?6)",
        params![id,ticket_id,request_key,parent_id,summary,now],
    ).map_err(|e|e.to_string())?;
    tx.execute(
        "INSERT INTO sa_work_item_dependency_sets(item_id,dependencies_json) VALUES(?1,?2)",
        params![id,serde_json::to_string(dependencies).map_err(|e|e.to_string())?],
    ).map_err(|e|e.to_string())?;
    if let Some((worker, reason)) = route {
        tx.execute(
            "INSERT INTO sa_work_item_routes(item_id,worker_bot_id,routing_reason) VALUES(?1,?2,?3)",
            params![id,worker,reason],
        ).map_err(|e|e.to_string())?;
    }
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'work_item_planned',?2,?3)",
        params![ticket_id,format!("Operator planned WorkItem {id}; no provider dispatched"),now],
    ).map_err(|e|e.to_string())?;
    tx.query_row(
        "SELECT w.id,w.ticket_id,w.request_key,w.parent_id,w.summary,
                CASE WHEN c.item_id IS NOT NULL THEN 'cancelled'
                     WHEN EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id)
                     THEN 'accepted' ELSE w.state END,w.created_at,c.cancelled_at,
                (SELECT b.assignment_id FROM sa_work_item_attempts b
                 JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
                 WHERE b.item_id=w.id AND b.ticket_id=w.ticket_id
                 ORDER BY a.attempt DESC,a.id DESC LIMIT 1),
                r.worker_bot_id,r.routing_reason,
                COALESCE((SELECT d.dependencies_json FROM sa_work_item_dependency_sets d WHERE d.item_id=w.id),'[]'),
                (SELECT a.state FROM sa_work_item_attempts b
                 JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
                 WHERE b.item_id=w.id AND b.ticket_id=w.ticket_id
                 ORDER BY a.attempt DESC,a.id DESC LIMIT 1)
         FROM sa_work_items w LEFT JOIN sa_work_item_cancellations c ON c.item_id=w.id
         LEFT JOIN sa_work_item_routes r ON r.item_id=w.id
         WHERE w.id=?1",
        [&id],from_row,
    ).map_err(|e|e.to_string())
}


/// An operator-reviewed dependency plan. It may be prepared from Coordinator
/// advice, but this document has no execution or permission fields.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PlannedWorkItemInput {
    request_key: String,
    summary: String,
    parent_request_key: Option<String>,
    #[serde(default)]
    dependency_request_keys: Vec<String>,
    worker_bot_id: Option<String>,
    routing_reason: Option<String>,
}

pub(super) const MAX_PLAN_BYTES: usize = 16 * 1024;

pub(crate) fn decode_plan(text: &str) -> Result<Vec<PlannedWorkItemInput>> {
    if text.len() > MAX_PLAN_BYTES {
        return Err("WorkItem plan exceeds the native 16 KiB limit.".into());
    }
    serde_json::from_str(text)
        .map_err(|_| "WorkItem plan must be a JSON array of requestKey, summary and optional parentRequestKey, dependencyRequestKeys and paired workerBotId/routingReason.".into())
}

/// Check the shape and admitted routing of an advisory Coordinator response.
/// No inserts, reservations or authority changes are allowed on this read path.
pub(super) fn validate_coordinator_proposal(
    store: &Store, ticket: &super::Ticket, config: &super::Orchestration,
    inputs: &[PlannedWorkItemInput],
) -> Result<()> {
    let budget = super::roster::ticket_worker_attempt_limit(store, &ticket.id)?;
    if inputs.is_empty() || inputs.len() > 16 || inputs.len() as i64 > budget {
        return Err("Coordinator proposal exceeds the admitted Worker attempt budget.".into());
    }
    let mut keys = std::collections::BTreeSet::new();
    for input in inputs {
        let key = input.request_key.as_str();
        let summary = input.summary.trim();
        let mut dependencies = std::collections::BTreeSet::new();
        if key.is_empty() || key.len() > 128
            || !key.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            || summary.is_empty() || summary.len() > 1000 || summary.chars().any(char::is_control)
            || input.parent_request_key.as_deref().is_some_and(|parent| !keys.contains(parent))
            || input.dependency_request_keys.len() > 15
            || input.dependency_request_keys.iter().any(|dependency| {
                !keys.contains(dependency.as_str()) || input.parent_request_key.as_deref()==Some(dependency.as_str())
                    || !dependencies.insert(dependency.as_str())
            })
            || !keys.insert(key)
        {
            return Err("Invalid or unordered Coordinator WorkItem proposal.".into());
        }
        let (Some(worker), Some(reason)) = (
            input.worker_bot_id.as_deref(), input.routing_reason.as_deref(),
        ) else {
            return Err("Coordinator proposals must identify an admitted Worker and rationale.".into());
        };
        let reason = reason.trim();
        if worker.is_empty() || worker.len() > 128
            || !worker.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            || reason.is_empty() || reason.len() > 512 || reason.chars().any(char::is_control)
        {
            return Err("Invalid Coordinator Worker route.".into());
        }
        super::direct_team_member(store, config, worker)?;
        super::roster::require_current_profile(store, &ticket.id, "worker", worker)?;
        super::roster::require_current_worker_skill_pin(store, &ticket.id, worker)?;
    }
    Ok(())
}

/// Apply an ordered, bounded plan atomically through the same native policy,
/// budget, revision and immutable request-key checks as individual planning.
/// Existing identical keys are read-only receipts, including on stale replay.
pub(super) fn plan_batch(
    store: &Store, ticket_id: &str, expected_revision: i64,
    inputs: &[PlannedWorkItemInput],
) -> Result<Vec<WorkItem>> {
    Ok(plan_batch_with_revision(store,ticket_id,expected_revision,inputs)?.0)
}

fn plan_batch_with_revision(
    store: &Store, ticket_id: &str, expected_revision: i64,
    inputs: &[PlannedWorkItemInput],
) -> Result<(Vec<WorkItem>,i64)> {
    let tx = rusqlite::Transaction::new_unchecked(
        &store.db, rusqlite::TransactionBehavior::Immediate,
    ).map_err(|e|e.to_string())?;
    let result = plan_batch_in_transaction(store, &tx, ticket_id, expected_revision, inputs)?;
    tx.commit().map_err(|e|e.to_string())?;
    Ok(result)
}

fn plan_batch_in_transaction(
    store: &Store, tx: &rusqlite::Transaction<'_>, ticket_id: &str, expected_revision: i64,
    inputs: &[PlannedWorkItemInput],
) -> Result<(Vec<WorkItem>,i64)> {
    if inputs.is_empty() || inputs.len() > 16 || expected_revision < 0 {
        return Err("A WorkItem plan must contain 1 to 16 items and a valid revision.".into());
    }
    // Freeze the review requirement before the first insert. Otherwise an
    // explicitly routed first item would hide the pending review from later
    // items in this same transaction and permit an implicit default route.
    let ticket = super::get_ticket(store, ticket_id)?;
    if inputs.iter().any(|input| input.worker_bot_id.is_none() || input.routing_reason.is_none())
        && super::unreviewed_coordinator_plan(store, &ticket)?
    {
        return Err("Review each Coordinator WorkItem with an explicit Worker ID and routing rationale.".into());
    }
    let batch_keys: std::collections::BTreeSet<_> =
        inputs.iter().map(|input| input.request_key.as_str()).collect();
    if batch_keys.len() != inputs.len() {
        return Err("Duplicate WorkItem key in dependency plan.".into());
    }
    let mut revision = expected_revision;
    let mut keys = std::collections::BTreeMap::<String, String>::new();
    let mut items = Vec::with_capacity(inputs.len());
    for input in inputs {
        // An extension may reference an already persisted same-Demand
        // parent without replaying its entire original plan. A parent
        // included in this batch must still precede its child.
        let resolve_key = |key: &str| -> Result<String> {
            if let Some(id) = keys.get(key) {
                Ok(id.clone())
            } else if batch_keys.contains(key) {
                Err("WorkItem dependency key must precede its child in the same plan.".into())
            } else {
                tx.query_row(
                    "SELECT id FROM sa_work_items WHERE ticket_id=?1 AND request_key=?2",
                    params![ticket_id, key], |row| row.get::<_, String>(0),
                ).optional().map_err(|e| e.to_string())?
                    .ok_or_else(|| "WorkItem dependency must identify an existing WorkItem in this Demand.".into())
            }
        };
        if input.dependency_request_keys.len() > 15 {
            return Err("WorkItem supports at most 15 additional dependency keys.".into());
        }
        let parent = input.parent_request_key.as_deref().map(&resolve_key).transpose()?;
        let dependencies = input.dependency_request_keys.iter()
            .map(|key| resolve_key(key)).collect::<Result<Vec<_>>>()?;
        let route = match (input.worker_bot_id.as_deref(), input.routing_reason.as_deref()) {
            (None, None) => None,
            (Some(worker), Some(reason)) => Some((worker, reason)),
            _ => return Err("WorkItem route requires both workerBotId and routingReason.".into()),
        };
        let before = super::get_ticket(store, ticket_id)?.revision;
        let item = plan_in_transaction(store, tx, ticket_id, revision,
            &input.request_key, &input.summary, PlanMetadata { parent_id: parent.as_deref(), route, dependencies: &dependencies })?;
        let after = super::get_ticket(store, ticket_id)?.revision;
        // An idempotent receipt cannot refresh a stale caller's authority
        // for the next, genuinely new item.
        if before != after {
            revision = after;
        }
        keys.insert(input.request_key.clone(), item.id.clone());
        items.push(item);
    }
    let receipt_revision = super::get_ticket(store,ticket_id)?.revision;
    Ok((items,receipt_revision))
}

/// Explicitly review and authorize the initial plan in one transaction.
/// A queue failure rolls back the entire plan; an exact replay only returns
/// existing receipts. Existing plans use the separate progression operation.
pub(super) fn plan_and_dispatch(
    store: &Store, ticket_id: &str, expected_revision: i64, request_key: &str,
    inputs: &[PlannedWorkItemInput], desktop: bool, continue_on_failure: bool,
) -> Result<(Vec<WorkItem>, super::headless_dispatch::DispatchRequest)> {
    let tx = rusqlite::Transaction::new_unchecked(
        &store.db, rusqlite::TransactionBehavior::Immediate,
    ).map_err(|e|e.to_string())?;
    let result = plan_and_dispatch_in_transaction(
        store, &tx, ticket_id, expected_revision, request_key, inputs, (desktop, continue_on_failure),
    )?;
    tx.commit().map_err(|e|e.to_string())?;
    Ok(result)
}

fn plan_and_dispatch_in_transaction(
    store: &Store, tx: &rusqlite::Transaction<'_>, ticket_id: &str,
    expected_revision: i64, request_key: &str, inputs: &[PlannedWorkItemInput],
    (desktop, continue_on_failure): (bool, bool),
) -> Result<(Vec<WorkItem>, super::headless_dispatch::DispatchRequest)> {
    if inputs.is_empty() || inputs.len() > 16 || expected_revision < 0
        || ticket_id.is_empty() || ticket_id.len() > 128
        || !ticket_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("An initial plan requires a bounded Ticket ID, 1 to 16 WorkItems and a valid revision.".into());
    }
    let planned_revision = expected_revision.checked_add(inputs.len() as i64)
        .ok_or("Invalid initial plan revision.")?;
    let key = super::headless_dispatch::combined_plan_key(request_key)?;
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM sa_work_items WHERE ticket_id=?1", [ticket_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    let request = if let Some(prior) = super::headless_dispatch::existing_combined_plan(
        store, tx, ticket_id, planned_revision, &key, desktop, continue_on_failure,
    )? {
        if count != inputs.len() as i64 {
            return Err("Initial plan changed; inspect its existing dispatch receipt.".into());
        }
        for input in inputs {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sa_work_items WHERE ticket_id=?1 AND request_key=?2)",
                params![ticket_id, &input.request_key], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            if !exists { return Err("Initial plan replay does not match persisted keys.".into()); }
        }
        let (items, _) = plan_batch_in_transaction(store, tx, ticket_id, expected_revision, inputs)?;
        return Ok((items, prior));
    } else {
        let ticket = super::get_ticket(store, ticket_id)?;
        if count != 0 || ticket.revision != expected_revision {
            return Err("Initial plan requires an empty plan at the exact observed Ticket revision.".into());
        }
        super::headless_dispatch::require_no_live_pending(store, &ticket)?;
        let (items, revision) = plan_batch_in_transaction(store, tx, ticket_id, expected_revision, inputs)?;
        if revision != planned_revision {
            return Err("Initial plan revision did not advance for every item.".into());
        }
        let request = super::headless_dispatch::enqueue_combined_plan(
            store, tx, ticket_id, revision, &key, desktop, continue_on_failure,
        )?;
        (items, request)
    };
    Ok(request)
}

pub(crate) fn headless_plan_and_dispatch(
    database_path: &std::path::Path, ticket_id: &str, expected_revision: i64,
    request_key: &str, inputs: &[PlannedWorkItemInput], continue_on_failure: bool,
) -> Result<String> {
    let store = super::open_headless_transition_store(database_path)?;
    let (items, request) = plan_and_dispatch(&store, ticket_id, expected_revision, request_key, inputs, false, continue_on_failure)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "items": items, "dispatchRequest": request,
        "continueOnFailure": continue_on_failure,
        "humanAcceptanceStillRequired": true, "providerDispatchedByCommand": false,
        "grantIssued": false, "externalEffectReplayed": false,
    })).map_err(|e| e.to_string())
}

/// Explicit local confirmation of the exact native Coordinator proposal.
/// Re-read it under the write transaction that persists the WorkItems and
/// dispatch intent. Stale confirmations must inspect the current Demand.
pub(crate) fn headless_accept_coordinator_plan(
    database_path: &std::path::Path, ticket_id: &str, expected_revision: i64,
    request_key: &str, assignment_id: &str, proposal_sha256: &str,
    continue_on_failure: bool,
) -> Result<String> {
    let store = super::open_headless_transition_store(database_path)?;
    let receipt = accept_coordinator_plan(&store, ticket_id, expected_revision,
        request_key, assignment_id, proposal_sha256, (false, continue_on_failure))?;
    serde_json::to_string_pretty(&receipt).map_err(|e| e.to_string())
}

/// A lost Desktop confirmation response must not force a second plan or
/// dispatch. Recover only the original, immutable confirmation identity;
/// this branch reads current receipt state without restoring any authority.
fn replay_desktop_coordinator_confirmation(
    store: &Store, tx: &rusqlite::Transaction<'_>, ticket_id: &str,
    expected_revision: i64, request_key: &str,
    (assignment_id, proposal_sha256): (&str, &str), continue_on_failure: bool,
) -> Result<Option<serde_json::Value>> {
    let key = super::headless_dispatch::combined_plan_key(request_key)?;
    let prior: Option<(String, i64)> = tx.query_row(
        "SELECT id,expected_revision FROM sa_headless_dispatch_requests
         WHERE ticket_id=?1 AND request_key=?2",
        params![ticket_id, &key], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((request_id, dispatch_revision)) = prior else { return Ok(None); };
    let request = super::headless_dispatch::existing_combined_plan(
        store, tx, ticket_id, dispatch_revision, &key, true, continue_on_failure,
    )?.ok_or("Original Desktop dispatch receipt is unavailable.")?;
    let mut stmt = tx.prepare(
        "SELECT detail FROM sa_audit WHERE ticket_id=?1 AND kind='coordinator_proposal_confirmed'
         AND CASE WHEN json_valid(detail) THEN
             json_extract(detail,'$.dispatchRequestId')=?2 ELSE 0 END LIMIT 2",
    ).map_err(|e| e.to_string())?;
    let records = stmt.query_map(params![ticket_id, &request_id], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?;
    if records.len() != 1 {
        return Err("Original Coordinator confirmation receipt is missing or ambiguous.".into());
    }
    let receipt: serde_json::Value = serde_json::from_str(&records[0])
        .map_err(|e| e.to_string())?;
    if request.id != request_id
        || receipt["assignmentId"].as_str() != Some(assignment_id)
        || receipt["proposalSha256"].as_str() != Some(proposal_sha256)
        || receipt["ticketRevision"].as_i64() != Some(expected_revision)
        || receipt["desktop"].as_bool() != Some(true)
        || receipt["continueOnFailure"].as_bool() != Some(continue_on_failure)
    {
        return Err("Coordinator confirmation key is bound to another authorization.".into());
    }
    // Historical receipts without this ordered membership cannot prove the
    // exact response, so retain their previous fail-closed behavior.
    let item_ids: Vec<String> = serde_json::from_value(receipt["itemIds"].clone())
        .map_err(|_| "Original confirmation item identities are unavailable; inspect the Demand.")?;
    if item_ids.is_empty() || item_ids.len() > 16
        || expected_revision.checked_add(item_ids.len() as i64) != Some(dispatch_revision)
    {
        return Err("Original Coordinator confirmation receipt has invalid item identities.".into());
    }
    let (items, truncated) = list(store, ticket_id, 100)?;
    if truncated {
        return Err("Original confirmation exceeds the native WorkItem inspection limit.".into());
    }
    let mut by_id: std::collections::HashMap<_, _> =
        items.into_iter().map(|item| (item.id.clone(), item)).collect();
    let mut ordered = Vec::with_capacity(item_ids.len());
    for id in item_ids {
        ordered.push(by_id.remove(&id).ok_or(
            "Original confirmed WorkItem is missing or duplicated; inspect the Demand.",
        )?);
    }
    Ok(Some(serde_json::json!({
        "items": ordered, "dispatchRequest": request, "continueOnFailure": continue_on_failure,
        "humanAcceptanceStillRequired": true, "providerDispatchedByCommand": false,
        "grantIssued": false, "externalEffectReplayed": false, "replayed": true,
    })))
}

/// Desktop and detached callers share the same native proposal and revision
/// checks. Host and continuation authority remain explicit, not inferred.
pub(super) fn accept_coordinator_plan(
    store: &Store, ticket_id: &str, expected_revision: i64, request_key: &str,
    assignment_id: &str, proposal_sha256: &str,
    (desktop, continue_on_failure): (bool, bool),
) -> Result<serde_json::Value> {
    let tx = rusqlite::Transaction::new_unchecked(
        &store.db, rusqlite::TransactionBehavior::Immediate,
    ).map_err(|e| e.to_string())?;
    // The exact Desktop replay only reads a previously committed receipt.
    // A different key/identity still requires a fresh current proposal.
    if desktop {
        if let Some(receipt) = replay_desktop_coordinator_confirmation(
            store, &tx, ticket_id, expected_revision, request_key,
            (assignment_id, proposal_sha256), continue_on_failure,
        )? {
            tx.commit().map_err(|e| e.to_string())?;
            return Ok(receipt);
        }
    }
    let ticket = super::get_ticket(store, ticket_id)?;
    if ticket.revision != expected_revision {
        return Err("Coordinator proposal revision changed; inspect the current Demand.".into());
    }
    let grant = super::mandate(store, ticket_id)?;
    let proposal = super::coordinator_plan_proposal(store, &ticket, &grant)?
        .ok_or("No current Coordinator proposal is available for confirmation.")?;
    if proposal.assignment_id != assignment_id
        || proposal.proposal_sha256 != proposal_sha256
    {
        return Err("Coordinator proposal identity changed; inspect and review it again.".into());
    }
    let inputs = decode_plan(&proposal.plan_json)?;
    let (items, request) = plan_and_dispatch_in_transaction(
        store, &tx, ticket_id, expected_revision, request_key, &inputs, (desktop, continue_on_failure),
    )?;
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'coordinator_proposal_confirmed',?2,?3)",
        params![ticket_id, serde_json::json!({
            "assignmentId": assignment_id, "ticketRevision": expected_revision,
            "proposalSha256": proposal_sha256, "dispatchRequestId": &request.id,
            "desktop": desktop, "continueOnFailure": continue_on_failure,
            "itemIds": items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
        }).to_string(), storage::now()],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "items": items, "dispatchRequest": request, "continueOnFailure": continue_on_failure,
        "humanAcceptanceStillRequired": true, "providerDispatchedByCommand": false,
        "grantIssued": false, "externalEffectReplayed": false, "replayed": false,
    }))
}

pub(crate) fn headless_plan_batch(
    database_path: &std::path::Path, ticket_id: &str, expected_revision: i64,
    inputs: &[PlannedWorkItemInput],
) -> Result<String> {
    let store = super::open_headless_transition_store(database_path)?;
    let (items,revision) = plan_batch_with_revision(&store, ticket_id, expected_revision, inputs)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "ticketId": ticket_id, "revision": revision,
        "items": items.iter().map(|item| serde_json::json!({
            "workItemId": item.id, "requestKey": item.request_key,
            "parentId": item.parent_id, "dependencyIds": item.dependency_ids, "state": item.state,
            "workerBotId": item.worker_bot_id, "routingReason": item.routing_reason,
        })).collect::<Vec<_>>(),
        "providerDispatched": false, "grantIssued": false, "externalEffectReplayed": false,
    })).map_err(|e|e.to_string())
}

/// A trusted local operator cancels only an unexecuted WorkItem plan. The
/// immutable original plan, child lineage, Ticket and audit history survive.
/// No Worker, provider, Council or remote action is invoked. Same-key replay
/// is read-only even when the original Ticket revision has subsequently moved.
pub(super) fn cancel(
    store:&Store,ticket_id:&str,expected_revision:i64,item_id:&str,request_key:&str,
)->Result<WorkItem> {
    Ok(cancel_with_revision(store,ticket_id,expected_revision,item_id,request_key)?.0)
}

fn cancel_with_revision(
    store:&Store,ticket_id:&str,expected_revision:i64,item_id:&str,request_key:&str,
)->Result<(WorkItem,i64)> {
    if expected_revision<0 || item_id.is_empty() || item_id.len()>128
        || !item_id.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'))
        || request_key.is_empty() || request_key.len()>128
        || !request_key.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'|b'.'))
    {
        return Err("WorkItem cancellation requires a valid item, request key and Ticket revision.".into());
    }
    // Branch cancellation owns these internal receipt namespaces. A leaf
    // request must never impersonate an atomic branch or one of its children.
    if request_key.starts_with("branch.") || request_key.starts_with("branch-child.") {
        return Err("WorkItem cancellation request key uses a reserved branch receipt namespace.".into());
    }
    let tx=rusqlite::Transaction::new_unchecked(
        &store.db, rusqlite::TransactionBehavior::Immediate,
    ).map_err(|e|e.to_string())?;
    let result=cancel_in_transaction(store,&tx,ticket_id,expected_revision,item_id,request_key)?;
    tx.commit().map_err(|e|e.to_string())?;
    Ok(result)
}

fn cancel_in_transaction(
    store:&Store,tx:&rusqlite::Transaction<'_>,ticket_id:&str,expected_revision:i64,
    item_id:&str,request_key:&str,
)->Result<(WorkItem,i64)> {
    let previous:Option<(WorkItem,Option<String>)>=tx.query_row(
        "SELECT w.id,w.ticket_id,w.request_key,w.parent_id,w.summary,
                CASE WHEN c.item_id IS NOT NULL THEN 'cancelled'
                     WHEN EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id)
                     THEN 'accepted' ELSE w.state END,w.created_at,c.cancelled_at,
                (SELECT b.assignment_id FROM sa_work_item_attempts b
                 JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
                 WHERE b.item_id=w.id AND b.ticket_id=w.ticket_id
                 ORDER BY a.attempt DESC,a.id DESC LIMIT 1),
                r.worker_bot_id,r.routing_reason,
                COALESCE((SELECT d.dependencies_json FROM sa_work_item_dependency_sets d WHERE d.item_id=w.id),'[]'),
                (SELECT a.state FROM sa_work_item_attempts b
                 JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
                 WHERE b.item_id=w.id AND b.ticket_id=w.ticket_id
                 ORDER BY a.attempt DESC,a.id DESC LIMIT 1),c.request_key
         FROM sa_work_items w LEFT JOIN sa_work_item_cancellations c ON c.item_id=w.id
         LEFT JOIN sa_work_item_routes r ON r.item_id=w.id
         WHERE w.id=?1 AND w.ticket_id=?2",
        params![item_id,ticket_id],
        |row|Ok((from_row(row)?,row.get(13)?)),
    ).optional().map_err(|e|e.to_string())?;
    let (item,prior_key)=previous.ok_or("WorkItem does not belong to this Demand.")?;
    if item.state=="cancelled" {
        if prior_key.as_deref()==Some(request_key) {
            let revision=super::get_ticket(store,ticket_id)?.revision;
            return Ok((item,revision));
        }
        return Err("WorkItem was already cancelled by another operator request.".into());
    }
    if item.state != "planned" || item.assignment_id.is_some() {
        return Err("An attempted WorkItem is not an unexecuted plan; use native Demand recovery or Stop.".into());
    }
    let now=storage::now();
    let changed=tx.execute(
        "UPDATE sa_tickets SET revision=revision+1,updated_at=?3
         WHERE id=?1 AND revision=?2 AND state IN ('blocked','queued')
           AND actor='local-user' AND source='manual'
           AND active_assignment_id IS NULL
           AND NOT EXISTS(SELECT 1 FROM sa_assignments a
                          WHERE a.ticket_id=sa_tickets.id AND a.state='running')
           AND NOT EXISTS(SELECT 1 FROM sa_demand_archives a
                          WHERE a.ticket_id=sa_tickets.id)
           AND NOT EXISTS(SELECT 1 FROM sa_effect_receipts e
                          WHERE e.ticket_id=sa_tickets.id AND e.state!='applied')
           AND EXISTS(SELECT 1 FROM sa_work_items w
                      WHERE w.id=?4 AND w.ticket_id=sa_tickets.id
                        AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c
                                       WHERE c.item_id=w.id))
           AND NOT EXISTS(
               SELECT 1 FROM sa_work_items child
               LEFT JOIN sa_work_item_cancellations canceled ON canceled.item_id=child.id
               WHERE child.ticket_id=sa_tickets.id AND (child.parent_id=?4 OR EXISTS(
                 SELECT 1 FROM sa_work_item_dependency_sets d, json_each(d.dependencies_json) j
                 WHERE d.item_id=child.id AND j.value=?4))
                 AND canceled.item_id IS NULL)",
        params![ticket_id,expected_revision,now,item_id],
    ).map_err(|e|e.to_string())?;
    if changed!=1 {
        return Err("Demand revision, state, active child or effect policy changed; cancellation denied.".into());
    }
    super::headless_dispatch::reject_stale_pending(tx, ticket_id, now)?;
    tx.execute(
        "INSERT INTO sa_work_item_cancellations(item_id,ticket_id,request_key,cancelled_at)
         VALUES(?1,?2,?3,?4)",
        params![item_id,ticket_id,request_key,now],
    ).map_err(|e|e.to_string())?;
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'work_item_cancelled',?2,?3)",
        params![ticket_id,
            format!("Operator cancelled planned WorkItem {item_id}; no provider dispatched"),
            now],
    ).map_err(|e|e.to_string())?;
    let revision=super::get_ticket(store,ticket_id)?.revision;
    Ok((WorkItem{state:"cancelled".into(),cancelled_at:Some(now),..item},revision))
}

/// Cancel one explicitly reviewed unexecuted branch, including all transitive
/// dependents (parent and join edges), without touching independent plans.
/// The exact Ticket revision and the existing leaf guard remain authoritative.
pub(super) fn cancel_branch(
    store:&Store,ticket_id:&str,expected_revision:i64,item_id:&str,request_key:&str,
)->Result<WorkItem> {
    Ok(cancel_branch_with_revision(store,ticket_id,expected_revision,item_id,request_key)?.0)
}

fn cancel_branch_with_revision(
    store:&Store,ticket_id:&str,expected_revision:i64,item_id:&str,request_key:&str,
)->Result<(WorkItem,i64)> {
    if expected_revision<0 || item_id.is_empty() || item_id.len()>128
        || !item_id.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'))
        || request_key.is_empty() || request_key.len()>128
        || !request_key.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'|b'.'))
    {
        return Err("WorkItem branch cancellation requires a valid item, request key and Ticket revision.".into());
    }
    let tx=rusqlite::Transaction::new_unchecked(
        &store.db,rusqlite::TransactionBehavior::Immediate,
    ).map_err(|e|e.to_string())?;
    let (items,truncated)=list(store,ticket_id,100)?;
    if truncated { return Err("WorkItem branch exceeds the native plan limit.".into()); }
    let root=items.iter().find(|item|item.id==item_id)
        .ok_or("WorkItem does not belong to this Demand.")?;
    // Separate the single-item and branch idempotency namespaces. The root
    // receipt is last in the same transaction; it proves all children committed.
    let digest=evidence_digest(request_key);
    let root_key=format!("branch.{digest}");
    if root.state=="cancelled" {
        let result=cancel_in_transaction(store,&tx,ticket_id,expected_revision,item_id,&root_key)?;
        tx.commit().map_err(|e|e.to_string())?;
        return Ok(result);
    }
    if super::get_ticket(store,ticket_id)?.revision!=expected_revision {
        return Err("Demand revision changed; branch cancellation denied.".into());
    }
    let mut selected=std::collections::BTreeSet::from([item_id]);
    loop {
        let before=selected.len();
        for item in items.iter().filter(|item|item.state!="cancelled") {
            if item.parent_id.as_deref().is_some_and(|id|selected.contains(id))
                || item.dependency_ids.iter().any(|id|selected.contains(id.as_str()))
            {
                selected.insert(item.id.as_str());
            }
        }
        if selected.len()==before { break; }
    }
    let mut remaining:Vec<_>=items.iter().filter(|item|selected.contains(item.id.as_str())).collect();
    if remaining.iter().any(|item|item.state!="planned" || item.assignment_id.is_some()) {
        return Err("Branch includes an attempted or accepted WorkItem; use native recovery or Stop.".into());
    }
    let mut revision=expected_revision;
    let mut index=0;
    // Child-first ordering is required by the existing native cancellation
    // guard. A malformed cycle cannot be cancelled by bypassing that guard.
    while remaining.len()>1 {
        let leaf=remaining.iter().position(|item|item.id!=item_id && !remaining.iter().any(|other|
            other.parent_id.as_deref()==Some(item.id.as_str())
                || other.dependency_ids.iter().any(|id|id==&item.id)))
            .ok_or("WorkItem branch contains a dependency cycle.")?;
        let item=remaining.remove(leaf);
        let key=format!("branch-child.{digest}.{index}");
        revision=cancel_in_transaction(store,&tx,ticket_id,revision,&item.id,&key)?.1;
        index+=1;
    }
    let result=cancel_in_transaction(store,&tx,ticket_id,revision,item_id,&root_key)?;
    tx.commit().map_err(|e|e.to_string())?;
    Ok(result)
}


/// Bind one ready plan inside the native Assignment admission transaction.
pub(super) fn bind_attempt(
    store: &Store, ticket_id: &str, assignment_id: &str, item_id: &str, revision: i64,
) -> Result<()> {
    store.db.execute(
        "INSERT INTO sa_work_item_attempts(assignment_id,item_id,ticket_id,confirmed_revision)
         VALUES(?1,?2,?3,?4)",
        params![assignment_id,item_id,ticket_id,revision],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// A completed Demand must retain the correlated evidence of every accepted
/// WorkItem, not only the last Worker result. Independent work may still
/// progress while earlier evidence is unavailable, but it cannot finalize
/// the entire plan. Reuse the dependency evidence predicate.
/// A reviewed dependency is usable only while its entire ancestor closure
/// retains native accepted evidence. UNION deduplicates shared predecessors
/// in a diamond and terminates even for malformed cyclic legacy data.
/// The caller holds the same bounded plan/admission or acceptance snapshot.
pub(super) fn dependencies_have_evidence(store: &Store, ticket_id: &str, item_id: &str) -> Result<bool> {
    let exists: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_work_items WHERE id=?1 AND ticket_id=?2)",
        params![item_id, ticket_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !exists { return Ok(false); }
    let mut stmt = store.db.prepare(
        "WITH RECURSIVE edges(item_id,dependency_id) AS (
            SELECT id,parent_id FROM sa_work_items WHERE ticket_id=?1 AND parent_id IS NOT NULL
            UNION
            SELECT w.id,j.value FROM sa_work_items w
            JOIN sa_work_item_dependency_sets d ON d.item_id=w.id
            CROSS JOIN json_each(d.dependencies_json) j WHERE w.ticket_id=?1
         ), ancestors(id) AS (
            SELECT dependency_id FROM edges WHERE item_id=?2
            UNION
            SELECT e.dependency_id FROM edges e JOIN ancestors p ON e.item_id=p.id
         ), reach(origin,id) AS (
            SELECT e.item_id,e.dependency_id FROM edges e JOIN ancestors p ON e.item_id=p.id
            UNION
            SELECT r.origin,e.dependency_id FROM reach r JOIN edges e ON e.item_id=r.id
         )
         SELECT p.id,a.result,v.evidence_sha256,
                EXISTS(SELECT 1 FROM reach r WHERE r.origin=r.id) FROM ancestors p
         LEFT JOIN sa_work_items w ON w.id=p.id AND w.ticket_id=?1
           AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)
         LEFT JOIN sa_work_item_acceptances v ON v.item_id=w.id
         LEFT JOIN sa_work_item_attempts b ON b.assignment_id=v.assignment_id
           AND b.item_id=w.id AND b.ticket_id=w.ticket_id
         LEFT JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
           AND a.state='finished' AND length(trim(a.result))>0
           AND EXISTS(SELECT 1 FROM sa_assignment_worker_authority authority
                          WHERE authority.assignment_id=a.id AND authority.worker_bot_id=a.bot_id)
           AND NOT EXISTS(SELECT 1 FROM sa_work_item_routes route
                          WHERE route.item_id=w.id AND route.worker_bot_id<>a.bot_id)",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![ticket_id, item_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?, row.get::<_, bool>(3)?))
    }).map_err(|e| e.to_string())?;
    for row in rows {
        let (ancestor, result, digest, cyclic) = row.map_err(|e| e.to_string())?;
        if cyclic || ancestor == item_id || !result.as_deref().is_some_and(|evidence| evidence_matches(evidence, digest.as_deref())) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn require_complete_accepted_evidence(store: &Store, ticket_id: &str) -> Result<()> {
    let (items, truncated) = list(store, ticket_id, 100)?;
    if truncated {
        return Err("Demand WorkItem plan exceeds the native acceptance limit.".into());
    }
    for item in items.iter().filter(|item| item.state == "accepted") {
        if super::accepted_work_item_evidence(store, ticket_id, &item.id)?.is_none() {
            return Err("An accepted WorkItem has no correlated native evidence; recover it before completing the Demand.".into());
        }
        // A previous acceptance does not prove that the persisted dependency
        // graph is still valid. Recheck every accepted branch, including
        // branches unrelated to the last Worker, before final settlement.
        if !dependencies_have_evidence(store, ticket_id, &item.id)? {
            return Err("An accepted WorkItem has invalid dependency evidence; recover it before completing the Demand.".into());
        }
    }
    Ok(())
}

/// Accept only the exact item bound to the already validated Worker evidence.
/// Return whether another item remains. Historical prompt-only context is not
/// a binding and can never be promoted to accepted WorkItems.
pub(super) fn accept_current_attempt(
    store: &Store, ticket_id: &str, session_id: &str, revision: i64, now: i64,
) -> Result<bool> {
    let pending = || -> Result<bool> {
        store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sa_work_items w WHERE w.ticket_id=?1
             AND NOT EXISTS(SELECT 1 FROM sa_work_item_cancellations c WHERE c.item_id=w.id)
             AND NOT EXISTS(SELECT 1 FROM sa_work_item_acceptances v WHERE v.item_id=w.id))",
            [ticket_id], |row| row.get(0),
        ).map_err(|e| e.to_string())
    };
    let binding: Option<(String,String,String)> = store.db.query_row(
        "SELECT b.item_id,b.assignment_id,a.result FROM sa_work_item_attempts b
         JOIN sa_assignments a ON a.id=b.assignment_id AND a.ticket_id=b.ticket_id
         WHERE b.ticket_id=?1 AND a.session_id=?2 AND a.state='finished'
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=?1)",
        params![ticket_id,session_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((item_id,assignment_id,result)) = binding else {
        if pending()? {
            return Err("Current Worker evidence has no individual WorkItem binding; reject it and dispatch a current item.".into());
        }
        require_complete_accepted_evidence(store, ticket_id)?;
        return Ok(false);
    };
    // A predecessor's accepted receipt is not sufficient if its native
    // evidence disappeared after dispatch. Recheck both the legacy parent
    // and additional dependencies before accepting even an intermediate
    // WorkItem; otherwise a downstream continuation could trust stale work.
    let (items, truncated) = list(store, ticket_id, 100)?;
    if truncated {
        return Err("Demand WorkItem plan exceeds the native acceptance limit.".into());
    }
    if !items.iter().any(|item| item.id == item_id) {
        return Err("Current Worker evidence has no matching WorkItem in this Demand.".into());
    }
    if !dependencies_have_evidence(store, ticket_id, &item_id)? {
        return Err("WorkItem dependency has no correlated native evidence; recover it before accepting dependent work.".into());
    }
    store.db.execute(
        "INSERT INTO sa_work_item_acceptances(item_id,assignment_id,accepted_revision,accepted_at,evidence_sha256)
         VALUES(?1,?2,?3,?4,?5)",
        params![item_id,assignment_id,revision,now,evidence_digest(&result)],
    ).map_err(|e| e.to_string())?;
    store.db.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,'work_item_human_accepted',?2,?3)",
        params![ticket_id,serde_json::json!({
            "workItemId":item_id,"assignmentId":assignment_id,"acceptedRevision":revision,
        }).to_string(),now],
    ).map_err(|e| e.to_string())?;
    let more_items = pending()?;
    if !more_items {
        require_complete_accepted_evidence(store, ticket_id)?;
    }
    Ok(more_items)
}

/// Headless operators share Desktop WorkItem policy and Ticket CAS without
/// invoking startup recovery on a concurrently running PandaCode host.
pub(crate) fn headless_plan(
    database_path:&std::path::Path, ticket_id:&str, expected_revision:i64,
    request_key:&str, summary:&str, parent_id:Option<&str>,
)->Result<String> {
    let store=super::open_headless_transition_store(database_path)?;
    let (item,revision)=plan_with_revision(&store,ticket_id,expected_revision,request_key,summary,parent_id)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "ticketId":item.ticket_id,"workItemId":item.id,"state":item.state,
        "parentId":item.parent_id,"revision":revision,
        "providerDispatched":false,"grantIssued":false,"externalEffectReplayed":false,
    })).map_err(|e|e.to_string())
}

/// A cancelled plan preserves the original WorkItem, immutable receipt and
/// audit; no Worker, external effect or Council review is dispatched.
pub(crate) fn headless_cancel(
    database_path:&std::path::Path, ticket_id:&str, expected_revision:i64,
    item_id:&str, request_key:&str,
)->Result<String> {
    let store=super::open_headless_transition_store(database_path)?;
    let (item,revision)=cancel_with_revision(&store,ticket_id,expected_revision,item_id,request_key)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "ticketId":item.ticket_id,"workItemId":item.id,"state":item.state,
        "revision":revision,
        "providerDispatched":false,"grantIssued":false,"externalEffectReplayed":false,
    })).map_err(|e|e.to_string())
}

pub(crate) fn headless_cancel_branch(
    database_path:&std::path::Path, ticket_id:&str, expected_revision:i64,
    item_id:&str, request_key:&str,
)->Result<String> {
    let store=super::open_headless_transition_store(database_path)?;
    let (item,revision)=cancel_branch_with_revision(&store,ticket_id,expected_revision,item_id,request_key)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "ticketId":item.ticket_id,"workItemId":item.id,"state":item.state,
        "revision":revision,"includeDependents":true,
        "providerDispatched":false,"grantIssued":false,"externalEffectReplayed":false,
    })).map_err(|e|e.to_string())
}

#[cfg(test)]
mod headless_tests {
    use super::*;
    use crate::superagent::{self, NewOrchestration};

    #[test]
    fn headless_work_item_plan_and_cancel_share_native_revision_and_restart_safety() {
        let path=std::env::temp_dir().join(format!(
            "pandacode-headless-work-items-{}.sqlite3",storage::id(),
        ));
        let mut store=Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/headless-workitem-test')",[],
        ).unwrap();
        for id in ["router","worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config=superagent::create_configuration(&store,NewOrchestration {
            name:"Headless plans".into(),coordinator_bot_id:"router".into(),
            worker_bot_id:"worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        let (ticket,launched)=superagent::admit_role_with_staging(
            &mut store,&config.id,"Plan without dispatch","headless-plan",false,false,true,
        ).unwrap();
        assert!(!launched);
        let assignments_before=superagent::assignments(&store,&ticket.id,100).unwrap().len();
        let root:serde_json::Value=serde_json::from_str(&headless_plan(
            &path,&ticket.id,ticket.revision,"root","Prepare change",None,
        ).unwrap()).unwrap();
        assert_eq!(root["state"],"planned");
        assert_eq!(root["providerDispatched"],false);
        assert_eq!(root["grantIssued"],false);
        let root_id=root["workItemId"].as_str().unwrap().to_owned();
        let replay:serde_json::Value=serde_json::from_str(&headless_plan(
            &path,&ticket.id,ticket.revision,"root","Prepare change",None,
        ).unwrap()).unwrap();
        assert_eq!(replay["workItemId"],root["workItemId"]);
        assert_eq!(replay["revision"],root["revision"]);
        assert!(headless_plan(&path,&ticket.id,ticket.revision,
            "stale","Change after revision",None).is_err());
        let next=root["revision"].as_i64().unwrap();
        let child:serde_json::Value=serde_json::from_str(&headless_plan(
            &path,&ticket.id,next,"child","Verify change",Some(&root_id),
        ).unwrap()).unwrap();
        assert_eq!(child["parentId"].as_str(),Some(root_id.as_str()));
        let current=child["revision"].as_i64().unwrap();
        assert!(headless_cancel(&path,&ticket.id,current,&root_id,"cancel-root").is_err());
        assert!(headless_cancel(&path,&ticket.id,current+1,
            child["workItemId"].as_str().unwrap(),"stale").is_err());
        let child_id=child["workItemId"].as_str().unwrap();
        let cancelled:serde_json::Value=serde_json::from_str(&headless_cancel(
            &path,&ticket.id,current,child_id,"cancel-child",
        ).unwrap()).unwrap();
        assert_eq!(cancelled["state"],"cancelled");
        let replay_cancel:serde_json::Value=serde_json::from_str(&headless_cancel(
            &path,&ticket.id,current,child_id,"cancel-child",
        ).unwrap()).unwrap();
        assert_eq!(replay_cancel["revision"],cancelled["revision"]);
        assert!(headless_cancel(&path,&ticket.id,current,child_id,"another-key").is_err());
        let root_cancel:serde_json::Value=serde_json::from_str(&headless_cancel(
            &path,&ticket.id,cancelled["revision"].as_i64().unwrap(),&root_id,"cancel-root",
        ).unwrap()).unwrap();
        assert_eq!(root_cancel["state"],"cancelled");
        assert_eq!(superagent::assignments(&store,&ticket.id,100).unwrap().len(),assignments_before);
        assert!(!superagent::mandate(&store,&ticket.id).unwrap().allowed_side_effects);
        drop(store);
        let reopened=Store::open_read_only(&path).unwrap();
        let plans=list(&reopened,&ticket.id,100).unwrap().0;
        assert_eq!(plans.len(),2);
        assert!(plans.iter().all(|item|item.state=="cancelled"));
    }


    #[test]
    fn planned_branch_cancellation_is_atomic_dependency_scoped_and_replay_safe() {
        let path = std::env::temp_dir().join(format!(
            "pandacode-headless-cancel-branch-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/headless-cancel-branch')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Cancel branch".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        superagent::roster::set_worker_attempt_limit(&store, &config.id, config.policy_revision, 4).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store, &config.id, "Inspect independent work", "cancel-branch", false, false, true,
        ).unwrap();
        assert!(!launched);
        // Four items admitted under the original native budget, including an indirect join.
        let inputs = decode_plan(r#"[{"requestKey":"root","summary":"Root"},{"requestKey":"child","summary":"Child","parentRequestKey":"root"},{"requestKey":"independent","summary":"Independent"},{"requestKey":"join","summary":"Join","dependencyRequestKeys":["child","independent"]}]"#).unwrap();
        let items = plan_batch(&store, &ticket.id, ticket.revision, &inputs).unwrap();
        let revision = superagent::get_ticket(&store, &ticket.id).unwrap().revision;
        let root = &items[0].id;
        assert!(cancel(&store, &ticket.id, revision, root, "leaf-only").is_err());
        assert!(headless_cancel_branch(&path, &ticket.id, revision-1, root, "branch").is_err());
        // A detached leaf caller cannot reserve the internal branch receipt
        // identities and later impersonate an atomic cancellation.
        let branch_digest=evidence_digest("branch");
        let root_key=format!("branch.{branch_digest}");
        let child_key=format!("branch-child.{branch_digest}.0");
        assert!(headless_cancel(&path,&ticket.id,revision,&items[2].id,&root_key).is_err());
        assert!(cancel(&store,&ticket.id,revision,&items[3].id,&child_key).is_err());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().revision,revision);
        assert!(list(&store,&ticket.id,100).unwrap().0.iter().all(|i| i.state=="planned"));
        let pending=superagent::headless_dispatch::enqueue_plan(&store,&ticket.id,revision,"original-dispatch").unwrap();
        store.db.execute_batch(
            "CREATE TRIGGER test_cancel_branch_failure BEFORE INSERT ON sa_audit
             WHEN NEW.kind='work_item_cancelled' AND
               (SELECT COUNT(*) FROM sa_work_item_cancellations WHERE ticket_id=NEW.ticket_id)>1
             BEGIN SELECT RAISE(ABORT,'test cancellation audit failure'); END;"
        ).unwrap();
        assert!(headless_cancel_branch(&path, &ticket.id, revision, root, "branch").is_err());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, revision);
        assert!(list(&store, &ticket.id, 100).unwrap().0.iter().all(|i| i.state=="planned"));
        assert_eq!(superagent::headless_dispatch::next_pending(&store).unwrap().unwrap().id,pending.id);
        store.db.execute_batch("DROP TRIGGER test_cancel_branch_failure").unwrap();
        let result: serde_json::Value = serde_json::from_str(
            &headless_cancel_branch(&path, &ticket.id, revision, root, "branch").unwrap(),
        ).unwrap();
        assert_eq!(result["workItemId"].as_str(), Some(root.as_str()));
        assert_eq!(result["revision"], revision+3);
        assert_eq!(result["providerDispatched"], false);
        assert_eq!(result["grantIssued"], false);
        let current = list(&store, &ticket.id, 100).unwrap().0;
        for item in &current {
            assert_eq!(item.state, if item.request_key=="independent" {"planned"} else {"cancelled"});
        }
        assert!(superagent::headless_dispatch::next_pending(&store).unwrap().is_none());
        assert!(headless_cancel_branch(&path, &ticket.id, revision+3, &items[2].id, "branch").is_err());
        assert!(headless_cancel(&path,&ticket.id,revision,root,&root_key).is_err());
        // Dependency sets are unordered for replay, just as they are for the
        // reviewed native dispatch digest. No cancelled branch is reopened.
        let reordered=decode_plan(r#"[{"requestKey":"root","summary":"Root"},{"requestKey":"child","summary":"Child","parentRequestKey":"root"},{"requestKey":"independent","summary":"Independent"},{"requestKey":"join","summary":"Join","dependencyRequestKeys":["independent","child"]}]"#).unwrap();
        let replayed=plan_batch(&store,&ticket.id,revision,&reordered).unwrap();
        assert_eq!(replayed[3].id,items[3].id);
        assert_eq!(replayed[3].dependency_ids,items[3].dependency_ids);
        assert_eq!(replayed[3].state,"cancelled");
        let changed=decode_plan(r#"[{"requestKey":"join","summary":"Join","dependencyRequestKeys":["root","independent"]}]"#).unwrap();
        assert!(plan_batch(&store,&ticket.id,revision+3,&changed).is_err());
        let duplicate=decode_plan(r#"[{"requestKey":"join","summary":"Join","dependencyRequestKeys":["child","child"]}]"#).unwrap();
        assert!(plan_batch(&store,&ticket.id,revision+3,&duplicate).is_err());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, revision+3);
        assert!(superagent::assignments(&store, &ticket.id, 100).unwrap().is_empty());
        assert!(!superagent::mandate(&store, &ticket.id).unwrap().allowed_side_effects);
        drop(store);
        let replay: serde_json::Value = serde_json::from_str(
            &headless_cancel_branch(&path, &ticket.id, revision, root, "branch").unwrap(),
        ).unwrap();
        assert_eq!(replay, result);
    }

    #[test]
    fn final_acceptance_requires_evidence_from_every_accepted_work_item() {
        let path = std::env::temp_dir().join(format!(
            "sa-final-plan-evidence-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-final-plan-evidence')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id, storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Final plan evidence".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store, &config.id, "Inspect independent components", "final-plan-evidence",
            false, false, true,
        ).unwrap();
        assert!(!launched);
        let items = plan_batch(&store, &ticket.id, ticket.revision,
            &decode_plan(r#"[{"requestKey":"first","summary":"Inspect component one"},{"requestKey":"second","summary":"Inspect component two"}]"#).unwrap(),
        ).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| item.assignment_state.is_none()));
        let revision = superagent::get_ticket(&store, &ticket.id).unwrap().revision;
        superagent::retry_blocked_at_revision(&mut store, &ticket.id, revision, false).unwrap();
        let running = list(&store, &ticket.id, 100).unwrap().0;
        assert_eq!(running.iter().filter(|item| item.assignment_state.as_deref() == Some("running")).count(), 1);
        assert_eq!(running.iter().filter(|item| item.assignment_state.is_none()).count(), 1);
        assert!(running.iter().all(|item| item.state == "planned"));
        let first_session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        assert!(superagent::on_run_finished(&store, &first_session, true, "First evidence").unwrap());
        let evidence_ready = list(&store, &ticket.id, 100).unwrap().0;
        assert_eq!(evidence_ready.iter().filter(|item| item.assignment_state.as_deref() == Some("finished")).count(), 1);
        assert!(evidence_ready.iter().all(|item| item.state == "planned"), "Provider settlement is not human acceptance");
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        let blocked = superagent::accept(&store, &ticket.id, waiting.revision).unwrap();
        assert_eq!(blocked.state, "blocked");
        let accepted_item = list(&store, &ticket.id, 100).unwrap().0.into_iter()
            .find(|item| item.state == "accepted").unwrap();

        // A nonempty replacement is not the result the operator accepted.
        // The immutable acceptance receipt alone must not imply final delivery.
        assert_eq!(store.db.query_row(
            "SELECT evidence_sha256 FROM sa_work_item_acceptances WHERE item_id=?1",
            [&accepted_item.id], |row| row.get::<_, String>(0),
        ).unwrap(), evidence_digest("First evidence"));
        assert_eq!(store.db.execute(
            "UPDATE sa_assignments SET result='Replacement evidence' WHERE session_id=?1", [&first_session],
        ).unwrap(), 1);
        assert!(superagent::accepted_work_item_evidence(&store, &ticket.id, &accepted_item.id)
            .unwrap().is_none());
        drop(store);
        let mut store = Store::open(&path).unwrap();
        superagent::retry_blocked_at_revision(&mut store, &ticket.id, blocked.revision, false).unwrap();
        let second_session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        assert_ne!(first_session, second_session);
        assert!(superagent::on_run_finished(&store, &second_session, true, "Second evidence").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap_err()
            .contains("An accepted WorkItem has no correlated native evidence"));
        let unchanged = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(unchanged.revision, waiting.revision);
        assert_eq!(unchanged.state, "waiting_approval");
        let persisted = list(&store, &ticket.id, 100).unwrap().0;
        assert_eq!(persisted.iter().filter(|item| item.state == "accepted").count(), 1);
        assert!(persisted.iter().all(|item| item.assignment_state.as_deref() == Some("finished")));
        assert!(persisted.iter().any(|item| item.id == accepted_item.id && item.state == "accepted"));
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='human_accepted'",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);

        // Missing evidence also remains a hard failure.
        store.db.execute(
            "UPDATE sa_assignments SET result='' WHERE session_id=?1", [&first_session],
        ).unwrap();
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap_err()
            .contains("An accepted WorkItem has no correlated native evidence"));
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        // Restoring the original evidence in this isolated fixture permits
        // the same explicit operator approval, without replaying either Worker.
        store.db.execute(
            "UPDATE sa_assignments SET result='First evidence' WHERE session_id=?1", [&first_session],
        ).unwrap();
        // The accepted bytes are still present, but a restored Assignment
        // now claims another bot. Historical evidence must retain its
        // immutable Worker authority even when the final item is independent.
        // Use a non-Coordinator identity to exercise the WorkItem fence, not
        // the earlier Coordinator provenance guard.
        store.db.execute(
            "UPDATE sa_assignments SET bot_id='unselected' WHERE session_id=?1", [&first_session],
        ).unwrap();
        assert!(superagent::accepted_work_item_evidence(&store, &ticket.id, &accepted_item.id)
            .unwrap().is_none());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap_err()
            .contains("An accepted WorkItem has no correlated native evidence"));
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        store.db.execute(
            "UPDATE sa_assignments SET bot_id='worker' WHERE session_id=?1", [&first_session],
        ).unwrap();
        // Even with all individual result digests intact, an already accepted
        // branch with a missing or cyclic predecessor is not a valid delivery.
        // First prove the live schema rejects mutation. Only the disposable
        // fixture may bypass this trigger to model a damaged legacy database.
        assert!(store.db.execute(
            "UPDATE sa_work_item_dependency_sets SET dependencies_json='[]' WHERE item_id=?1",
            [&accepted_item.id],
        ).unwrap_err().to_string().contains("WorkItem dependencies are immutable"));
        store.db.execute_batch("DROP TRIGGER sa_work_item_dependencies_immutable_update;").unwrap();
        for dependency in ["missing-predecessor", accepted_item.id.as_str()] {
            let dependencies = serde_json::to_string(&[dependency]).unwrap();
            assert_eq!(store.db.execute(
                "UPDATE sa_work_item_dependency_sets SET dependencies_json=?2 WHERE item_id=?1",
                params![&accepted_item.id, dependencies],
            ).unwrap(), 1);
            assert!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap_err()
                .contains("An accepted WorkItem has invalid dependency evidence"));
            let unchanged = superagent::get_ticket(&store, &ticket.id).unwrap();
            assert_eq!(unchanged.revision, waiting.revision);
            assert_eq!(unchanged.state, "waiting_approval");
            assert_eq!(list(&store, &ticket.id, 100).unwrap().0.iter()
                .filter(|item| item.state == "accepted").count(), 1);
            assert_eq!(store.db.query_row(
                "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='human_accepted'",
                [&ticket.id], |row| row.get::<_, i64>(0),
            ).unwrap(), 0);
        }
        // Restore the original graph, not a replacement acceptance receipt.
        store.db.execute(
            "UPDATE sa_work_item_dependency_sets SET dependencies_json='[]' WHERE item_id=?1",
            [&accepted_item.id],
        ).unwrap();
        store.db.execute_batch(
            "CREATE TRIGGER sa_work_item_dependencies_immutable_update
             BEFORE UPDATE ON sa_work_item_dependency_sets
             BEGIN SELECT RAISE(ABORT,'WorkItem dependencies are immutable'); END;",
        ).unwrap();
        assert_eq!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap().state, "completed");
        assert_eq!(superagent::assignments(&store, &ticket.id, 10).unwrap().len(), 2);
        assert!(list(&store, &ticket.id, 100).unwrap().0.iter().all(|item| item.state == "accepted"));
        assert!(!superagent::mandate(&store, &ticket.id).unwrap().allowed_side_effects);
    }


    #[test]
    fn intermediate_join_acceptance_rechecks_all_native_predecessor_evidence() {
        let path = std::env::temp_dir().join(format!(
            "sa-join-acceptance-evidence-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-join-acceptance')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Join acceptance".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        store.db.execute(
            "INSERT INTO sa_team_attempt_limits(orchestration_id,max_worker_attempts) VALUES(?1,4)
             ON CONFLICT(orchestration_id) DO UPDATE SET max_worker_attempts=4",
            [&config.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store, &config.id, "Inspect joined components", "join-acceptance",
            false, false, true,
        ).unwrap();
        assert!(!launched);
        let items = plan_batch(&store, &ticket.id, ticket.revision, &decode_plan(
            r#"[{"requestKey":"a","summary":"Inspect A"},{"requestKey":"b","summary":"Inspect B"},{"requestKey":"join","summary":"Join evidence","parentRequestKey":"a","dependencyRequestKeys":["b"]},{"requestKey":"verify","summary":"Verify join","parentRequestKey":"join"}]"#,
        ).unwrap()).unwrap();
        for _ in 0..2 {
            let revision = superagent::get_ticket(&store, &ticket.id).unwrap().revision;
            superagent::retry_blocked_at_revision(&mut store, &ticket.id, revision, false).unwrap();
            let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
            assert!(superagent::on_run_finished(&store, &session, true, "Root evidence").unwrap());
            let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
            assert_eq!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap().state, "blocked");
        }
        let roots = list(&store, &ticket.id, 100).unwrap().0;
        assert_eq!(roots.iter().filter(|item| item.state == "accepted").count(), 2);
        let revision = superagent::get_ticket(&store, &ticket.id).unwrap().revision;
        superagent::retry_blocked_at_revision(&mut store, &ticket.id, revision, false).unwrap();
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        assert!(superagent::on_run_finished(&store, &session, true, "Join evidence").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        for predecessor in &items[..2] {
            let assignment = roots.iter().find(|item| item.id == predecessor.id)
                .unwrap().assignment_id.as_deref().unwrap();
            assert_eq!(store.db.execute(
                "UPDATE sa_assignments SET result='' WHERE id=?1", [assignment],
            ).unwrap(), 1);
            assert!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap_err()
                .contains("WorkItem dependency has no correlated native evidence"));
            let unchanged = superagent::get_ticket(&store, &ticket.id).unwrap();
            assert_eq!(unchanged.revision, waiting.revision);
            assert_eq!(unchanged.state, "waiting_approval");
            assert_eq!(list(&store, &ticket.id, 100).unwrap().0.iter()
                .filter(|item| item.state == "accepted").count(), 2);
            assert_eq!(store.db.execute(
                "UPDATE sa_assignments SET result='Root evidence' WHERE id=?1", [assignment],
            ).unwrap(), 1);
        }
        // A cycle wholly among accepted predecessors must also block this
        // join, even though the join is not itself part of the cycle and each
        // predecessor still has its original native evidence.
        store.db.execute_batch("DROP TRIGGER sa_work_item_dependencies_immutable_update;").unwrap();
        for (from, to) in [(&items[0].id, &items[1].id), (&items[1].id, &items[0].id)] {
            assert_eq!(store.db.execute(
                "UPDATE sa_work_item_dependency_sets SET dependencies_json=?2 WHERE item_id=?1",
                params![from, serde_json::to_string(&[to]).unwrap()],
            ).unwrap(), 1);
        }
        assert!(!dependencies_have_evidence(&store, &ticket.id, &items[2].id).unwrap());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap_err()
            .contains("WorkItem dependency has no correlated native evidence"));
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        assert_eq!(list(&store, &ticket.id, 100).unwrap().0.iter()
            .filter(|item| item.state == "accepted").count(), 2);
        for item in &items[..2] {
            store.db.execute(
                "UPDATE sa_work_item_dependency_sets SET dependencies_json='[]' WHERE item_id=?1",
                [&item.id],
            ).unwrap();
        }
        store.db.execute_batch(
            "CREATE TRIGGER sa_work_item_dependencies_immutable_update
             BEFORE UPDATE ON sa_work_item_dependency_sets
             BEGIN SELECT RAISE(ABORT,'WorkItem dependencies are immutable'); END;",
        ).unwrap();
        let blocked = superagent::accept(&store, &ticket.id, waiting.revision).unwrap();
        assert_eq!(blocked.state, "blocked");
        let accepted = list(&store, &ticket.id, 100).unwrap().0;
        assert_eq!(accepted.iter().filter(|item| item.state == "accepted").count(), 3);
        assert!(accepted.iter().any(|item| item.id == items[2].id && item.state == "accepted"));
        assert_eq!(superagent::assignments(&store, &ticket.id, 100).unwrap().len(), 3);
        assert!(!superagent::mandate(&store, &ticket.id).unwrap().allowed_side_effects);
    }

    #[test]
    fn indirect_predecessor_loss_blocks_descendant_admission_and_intermediate_acceptance() {
        let path = std::env::temp_dir().join(format!(
            "sa-transitive-acceptance-evidence-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/sa-transitive-acceptance')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Transitive acceptance".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        store.db.execute(
            "INSERT INTO sa_team_attempt_limits(orchestration_id,max_worker_attempts) VALUES(?1,4)
             ON CONFLICT(orchestration_id) DO UPDATE SET max_worker_attempts=4",
            [&config.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store, &config.id, "Inspect dependent components", "join-acceptance",
            false, false, true,
        ).unwrap();
        assert!(!launched);
        let items = plan_batch(&store, &ticket.id, ticket.revision, &decode_plan(
            r#"[{"requestKey":"root","summary":"Inspect root"},{"requestKey":"child","summary":"Use root evidence","dependencyRequestKeys":["root"]},{"requestKey":"verify","summary":"Verify child","parentRequestKey":"child"},{"requestKey":"deliver","summary":"Deliver evidence","parentRequestKey":"verify"}]"#,
        ).unwrap()).unwrap();
        for _ in 0..2 {
            let revision = superagent::get_ticket(&store, &ticket.id).unwrap().revision;
            superagent::retry_blocked_at_revision(&mut store, &ticket.id, revision, false).unwrap();
            let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
            assert!(superagent::on_run_finished(&store, &session, true, "Root evidence").unwrap());
            let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
            assert_eq!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap().state, "blocked");
        }
        let blocked = superagent::get_ticket(&store, &ticket.id).unwrap();
        let roots = list(&store, &ticket.id, 100).unwrap().0;
        assert_eq!(roots.iter().filter(|item| item.state == "accepted").count(), 2);
        let root_attempt = roots.iter().find(|item| item.id == items[0].id)
            .unwrap().assignment_id.as_deref().unwrap();

        // A direct parent still has valid evidence, but its own prerequisite
        // has been replaced. No new native assignment or Ticket revision is allowed.
        store.db.execute("UPDATE sa_assignments SET result='Changed root evidence' WHERE id=?1", [root_attempt]).unwrap();
        assert!(superagent::next_work_item(&store, &ticket.id).is_err());
        assert!(superagent::retry_blocked_at_revision(
            &mut store, &ticket.id, blocked.revision, false,
        ).is_err());
        assert_eq!(superagent::assignments(&store, &ticket.id, 100).unwrap().len(), 2);
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, blocked.revision);
        // Missing native evidence must still fail the same checks.
        store.db.execute("UPDATE sa_assignments SET result='' WHERE id=?1", [root_attempt]).unwrap();
        assert!(superagent::next_work_item(&store, &ticket.id).is_err());
        assert!(superagent::retry_blocked_at_revision(
            &mut store, &ticket.id, blocked.revision, false,
        ).is_err());
        assert_eq!(superagent::assignments(&store, &ticket.id, 100).unwrap().len(), 2);
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, blocked.revision);
        store.db.execute("UPDATE sa_assignments SET result='Root evidence' WHERE id=?1", [root_attempt]).unwrap();

        // A matching digest cannot authorize an Assignment whose historical
        // Worker identity no longer matches the immutable native receipt.
        store.db.execute("UPDATE sa_assignments SET bot_id='unselected' WHERE id=?1", [root_attempt]).unwrap();
        assert!(superagent::next_work_item(&store, &ticket.id).is_err());
        assert!(superagent::retry_blocked_at_revision(
            &mut store, &ticket.id, blocked.revision, false,
        ).is_err());
        assert_eq!(superagent::assignments(&store, &ticket.id, 100).unwrap().len(), 2);
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, blocked.revision);
        store.db.execute("UPDATE sa_assignments SET bot_id='worker' WHERE id=?1", [root_attempt]).unwrap();

        // The same ancestor can disappear after admission. Verify is an
        // intermediate item, so the final-demand evidence check is not enough.
        superagent::retry_blocked_at_revision(&mut store, &ticket.id, blocked.revision, false).unwrap();
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        assert!(superagent::on_run_finished(&store, &session, true, "Verification evidence").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        store.db.execute("UPDATE sa_assignments SET bot_id='unselected' WHERE id=?1", [root_attempt]).unwrap();
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap_err()
            .contains("WorkItem dependency has no correlated native evidence"));
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        store.db.execute("UPDATE sa_assignments SET bot_id='worker' WHERE id=?1", [root_attempt]).unwrap();
        store.db.execute("UPDATE sa_assignments SET result='' WHERE id=?1", [root_attempt]).unwrap();
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap_err()
            .contains("WorkItem dependency has no correlated native evidence"));
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        assert_eq!(list(&store, &ticket.id, 100).unwrap().0.iter()
            .filter(|item| item.state == "accepted").count(), 2);
        store.db.execute("UPDATE sa_assignments SET result='Root evidence' WHERE id=?1", [root_attempt]).unwrap();
        assert_eq!(superagent::accept(&store, &ticket.id, waiting.revision).unwrap().state, "blocked");
        assert_eq!(superagent::next_work_item(&store, &ticket.id).unwrap().unwrap().id, items[3].id);
        assert!(!superagent::mandate(&store, &ticket.id).unwrap().allowed_side_effects);
    }

    #[test]
    fn legacy_acceptance_digest_schema_upgrade_is_additive_and_restart_safe() {
        let path = std::env::temp_dir().join(format!("sa-legacy-evidence-pin-{}.sqlite3", storage::id()));
        {
            let store = Store::open(&path).unwrap();
            // Simulate a v67 schema before the new evidence digest column.
            store.db.execute_batch(
                "DROP TRIGGER sa_work_item_acceptance_digest_required;
                 ALTER TABLE sa_work_item_acceptances DROP COLUMN evidence_sha256;
                 PRAGMA user_version=67;",
            ).unwrap();
        }
        let store = Store::open(&path).unwrap();
        let column: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sa_work_item_acceptances') WHERE name='evidence_sha256')",
            [], |row| row.get(0),
        ).unwrap();
        assert!(column);
        assert!(evidence_matches("legacy evidence", None));
        assert!(!evidence_matches("replacement", Some(&evidence_digest("original"))));
        assert!(evidence_matches("original", Some(&evidence_digest("original"))));
        drop(store);
        let reopened = Store::open_read_only(&path).unwrap();
        assert_eq!(reopened.db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(),
            storage::SCHEMA_VERSION);
    }


    #[test]
    fn work_item_mutation_receipts_preserve_the_revision_observed_in_the_transaction() {
        let path = std::env::temp_dir().join(format!(
            "pandacode-work-item-revision-receipt-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/work-item-revision-receipt')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name:"Revision receipts".into(), coordinator_bot_id:"router".into(),
            worker_bot_id:"worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store,&config.id,"Plan without dispatch","revision-receipt",false,false,true,
        ).unwrap();
        assert!(!launched);
        let (root, root_revision) = plan_with_revision(
            &store,&ticket.id,ticket.revision,"root","Prepare change",None,
        ).unwrap();
        assert_eq!(root_revision,ticket.revision+1);
        // A separate detached operator commits another mutation before the
        // first caller would have performed its old post-commit revision read.
        let child:serde_json::Value = serde_json::from_str(&headless_plan(
            &path,&ticket.id,root_revision,"child","Verify change",Some(&root.id),
        ).unwrap()).unwrap();
        let child_revision = child["revision"].as_i64().unwrap();
        let child_id = child["workItemId"].as_str().unwrap();
        assert_eq!(child_revision,root_revision+1);
        assert!(cancel(&store,&ticket.id,root_revision,child_id,"stale-child").is_err());

        let (cancelled, cancel_revision) = cancel_with_revision(
            &store,&ticket.id,child_revision,child_id,"cancel-child",
        ).unwrap();
        assert_eq!(cancelled.state,"cancelled");
        assert_eq!(cancel_revision,child_revision+1);
        let root_cancel:serde_json::Value = serde_json::from_str(&headless_cancel(
            &path,&ticket.id,cancel_revision,&root.id,"cancel-root",
        ).unwrap()).unwrap();
        let current = root_cancel["revision"].as_i64().unwrap();
        assert_eq!(current,cancel_revision+1);
        assert!(plan(&store,&ticket.id,cancel_revision,"stale-plan","Stale plan",None).is_err());

        let inputs = decode_plan(r#"[{"requestKey":"new-root","summary":"New plan"},{"requestKey":"new-child","summary":"Check plan","parentRequestKey":"new-root"}]"#).unwrap();
        let (batch,batch_revision) = plan_batch_with_revision(
            &store,&ticket.id,current,&inputs,
        ).unwrap();
        assert_eq!(batch_revision,current+2);
        let last:serde_json::Value = serde_json::from_str(&headless_cancel(
            &path,&ticket.id,batch_revision,&batch[1].id,"cancel-new-child",
        ).unwrap()).unwrap();
        let latest = last["revision"].as_i64().unwrap();
        assert_eq!(latest,batch_revision+1);
        assert!(cancel(&store,&ticket.id,batch_revision,&batch[0].id,"stale-root").is_err());

        // A replay still returns the currently observed revision with the
        // original receipt, but creates no WorkItem, attempt or new revision.
        let (replayed,replay_revision) = plan_batch_with_revision(
            &store,&ticket.id,current,&inputs,
        ).unwrap();
        assert_eq!(replayed[0].id,batch[0].id);
        assert_eq!(replayed[1].state,"cancelled");
        assert_eq!(replay_revision,latest);
        let (cancel_replay,cancel_replay_revision) = cancel_with_revision(
            &store,&ticket.id,child_revision,child_id,"cancel-child",
        ).unwrap();
        assert_eq!(cancel_replay.id,cancelled.id);
        assert_eq!(cancel_replay_revision,latest);
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().revision,latest);
        assert!(superagent::assignments(&store,&ticket.id,100).unwrap().is_empty());
        assert!(!superagent::mandate(&store,&ticket.id).unwrap().allowed_side_effects);
    }

    #[test]
    fn pending_coordinator_cannot_be_stranded_by_premature_work_item_planning() {
        let path = std::env::temp_dir().join(format!(
            "pandacode-coordinator-plan-fence-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/coordinator-plan-fence')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Coordinator plan fence".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging_member(
            &mut store, &config.id, "Inspect checkout", "staged-coordinator-plan", false,
            superagent::ManualAdmissionOptions { requested_worker_attempt_limit: None,
                requested_duration_minutes: None,
                coordinate: true, headless_staging: true, selected_worker_id: Some("worker"),
                expected_team_revision: None,
            },
        ).unwrap();
        assert!(!launched);
        let id = &ticket.id;
        let plan = decode_plan(r#"[{"requestKey":"root","summary":"Inspect","workerBotId":"worker","routingReason":"Admitted Worker"}]"#).unwrap();
        let assert_denied = |store: &Store, revision: i64| {
            assert!(headless_plan(&path, id, revision, "early", "Premature plan", None)
                .unwrap_err().contains("Coordinator evidence"));
            assert!(plan_batch(store, id, revision, &plan)
                .unwrap_err().contains("Coordinator evidence"));
            assert!(list(store, id, 100).unwrap().0.is_empty());
            assert_eq!(superagent::get_ticket(store, id).unwrap().revision, revision);
            assert!(superagent::initial_coordinator_pending(store, id).unwrap());
        };
        assert_denied(&store, ticket.revision);
        let (running, _, _) = superagent::prepare_initial_coordinator_at_revision(
            &mut store, id, ticket.revision, false, None,
        ).unwrap();
        superagent::fail_launch(&store, &running, "Gateway launch failed").unwrap();
        let blocked = superagent::get_ticket(&store, id).unwrap();
        assert_denied(&store, blocked.revision);
        let (_, _, _) = superagent::prepare_initial_coordinator_at_revision(
            &mut store, id, blocked.revision, false, None,
        ).unwrap();
        let session = superagent::assignment_session(&store, id).unwrap().unwrap();
        assert!(superagent::on_run_finished(&store, &session, true,
            r#"[{"requestKey":"root","summary":"Inspect","workerBotId":"worker","routingReason":"Admitted Worker"}]"#,
        ).unwrap());
        let queued = superagent::get_ticket(&store, id).unwrap();
        let saved = plan_batch(&store, id, queued.revision, &plan).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].worker_bot_id.as_deref(), Some("worker"));
        assert_eq!(superagent::assignments(&store, id, 100).unwrap().len(), 2);
        assert!(!superagent::mandate(&store, id).unwrap().allowed_side_effects);
        assert_eq!(plan_batch(&store, id, queued.revision, &plan).unwrap()[0].id, saved[0].id);
    }

    #[test]
    fn implicit_single_worker_plan_requires_current_admitted_worker() {
        let path = std::env::temp_dir().join(format!(
            "pandacode-plan-worker-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/plan-worker')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Single Worker plan".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        superagent::change_enabled(&store, &config.id, config.policy_revision, true).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store, &config.id, "Inspect components", "implicit-worker-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let id = &ticket.id;
        let root = plan(&store, id, ticket.revision, "root", "Inspect root", None).unwrap();
        let revision = superagent::get_ticket(&store, id).unwrap().revision;
        let extension = decode_plan(r#"[{"requestKey":"child","summary":"Inspect child","parentRequestKey":"root"}]"#).unwrap();
        // A plan extension is new execution intent, not a historical receipt.
        store.db.execute("UPDATE bots SET paused=1 WHERE id='worker'", []).unwrap();
        assert!(plan_batch(&store, id, revision, &extension).unwrap_err().contains("paused"));
        assert!(headless_plan_batch(&path, id, revision, &extension).unwrap_err().contains("paused"));
        assert_eq!(plan(&store, id, ticket.revision, "root", "Inspect root", None).unwrap().id, root.id);
        store.db.execute("UPDATE bots SET paused=0,model='changed-model' WHERE id='worker'", []).unwrap();
        assert!(plan_batch(&store, id, revision, &extension).unwrap_err().contains("changed after Demand admission"));
        assert_eq!(superagent::get_ticket(&store, id).unwrap().revision, revision);
        assert_eq!(list(&store, id, 100).unwrap().0.len(), 1);
        assert!(superagent::assignments(&store, id, 100).unwrap().is_empty());
        drop(store);
        let store = Store::open(&path).unwrap();
        assert!(headless_plan_batch(&path, id, revision, &extension).is_err());
        store.db.execute("UPDATE bots SET model='default' WHERE id='worker'", []).unwrap();
        let child = plan_batch(&store, id, revision, &extension).unwrap();
        assert_eq!(child[0].parent_id.as_deref(), Some(root.id.as_str()));
        assert_eq!(list(&store, id, 100).unwrap().0.len(), 2);
        assert!(superagent::assignments(&store, id, 100).unwrap().is_empty());
        assert!(!superagent::mandate(&store, id).unwrap().allowed_side_effects);
    }

    #[test]
    fn revoked_or_expired_mandate_cannot_extend_work_item_plan() {
        let path = std::env::temp_dir().join(format!(
            "pandacode-plan-mandate-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/plan-mandate')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Plan mandate".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        let enabled = superagent::change_enabled(&store, &config.id, config.policy_revision, true).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store, &config.id, "Inspect authorized scope", "mandate-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let id = &ticket.id;
        let root = plan(&store, id, ticket.revision, "root", "Inspect root", None).unwrap();
        let revision = superagent::get_ticket(&store, id).unwrap().revision;
        let next = decode_plan(r#"[{"requestKey":"another","summary":"Inspect another item"}]"#).unwrap();
        let original_issuer = superagent::mandate(&store, id).unwrap().authorization_id;
        for invalid in ["\t", "\n", "\u{2003}"] {
            store.db.execute("UPDATE sa_mandates SET authorization_id=?2 WHERE ticket_id=?1",
                params![id, invalid]).unwrap();
            assert!(plan_batch(&store, id, revision, &next).unwrap_err().contains("mandate expired"));
            assert_eq!(superagent::get_ticket(&store, id).unwrap().revision, revision);
            assert_eq!(list(&store, id, 100).unwrap().0.len(), 1);
            assert_eq!(plan(&store, id, ticket.revision, "root", "Inspect root", None).unwrap().id, root.id);
        }
        store.db.execute("UPDATE sa_mandates SET authorization_id=?2 WHERE ticket_id=?1",
            params![id, original_issuer]).unwrap();
        let expiry = superagent::mandate(&store, id).unwrap().expires_at;
        store.db.execute("UPDATE sa_mandates SET expires_at=?2 WHERE ticket_id=?1",
            params![id, storage::now()-1]).unwrap();
        assert!(plan_batch(&store, id, revision, &next).unwrap_err().contains("mandate expired"));
        assert_eq!(superagent::get_ticket(&store, id).unwrap().revision, revision);
        store.db.execute("UPDATE sa_mandates SET expires_at=?2 WHERE ticket_id=?1",
            params![id, expiry]).unwrap();
        let disabled = superagent::change_enabled(&store, &config.id, enabled.policy_revision, false).unwrap();
        let revoked = superagent::get_ticket(&store, id).unwrap();
        assert!(superagent::mandate(&store, id).unwrap().revoked);
        assert!(plan(&store, id, revoked.revision, "new", "Denied after Off", None)
            .unwrap_err().contains("mandate expired"));
        assert_eq!(plan(&store, id, ticket.revision, "root", "Inspect root", None).unwrap().id, root.id);
        superagent::change_enabled(&store, &config.id, disabled.policy_revision, true).unwrap();
        drop(store);
        let reopened = Store::open(&path).unwrap();
        assert!(headless_plan_batch(&path, id, revoked.revision, &next)
            .unwrap_err().contains("mandate expired"));
        assert_eq!(superagent::get_ticket(&reopened, id).unwrap().revision, revoked.revision);
        assert_eq!(list(&reopened, id, 100).unwrap().0.len(), 1);
        assert!(superagent::assignments(&reopened, id, 100).unwrap().is_empty());
        assert!(superagent::mandate(&reopened, id).unwrap().revoked);
    }

    #[test]
    fn desktop_and_headless_plan_payloads_share_bounded_strict_decoding() {
        let valid = r#"[{"requestKey":"root","summary":"Inspect"}]"#;
        assert_eq!(decode_plan(valid).unwrap()[0].request_key, "root");
        assert!(decode_plan(&" ".repeat(16 * 1024 + 1)).is_err());
        assert!(decode_plan(r#"[{"requestKey":"root","summary":"Inspect","allowedSideEffects":true}]"#).is_err());
        assert!(decode_plan("not JSON").is_err());
    }

    #[test]
    fn headless_dependency_plan_is_atomic_and_replay_does_not_refresh_authority() {
        let path = std::env::temp_dir().join(format!(
            "pandacode-headless-plan-batch-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/headless-plan-batch')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Batch plans".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store, &config.id, "Plan dependency work", "batch-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let input = |key: &str, parent: Option<&str>| PlannedWorkItemInput {
            request_key: key.into(), summary: format!("Inspect {key}"),
            parent_request_key: parent.map(str::to_owned),
            dependency_request_keys: Vec::new(),
            worker_bot_id: None, routing_reason: None,
        };
        let invalid = [input("root", None), input("child", Some("foreign"))];
        assert!(headless_plan_batch(&path, &ticket.id, ticket.revision, &invalid).is_err());
        assert!(list(&store, &ticket.id, 100).unwrap().0.is_empty());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, ticket.revision);
        let valid = [input("root", None), input("child", Some("root"))];
        // Desktop applies to the live store. Detached CLI replays the exact
        // same keys and must return the already committed native identities.
        let desktop = plan_batch(&store, &ticket.id, ticket.revision, &valid).unwrap();
        assert_eq!(desktop[1].parent_id.as_deref(), Some(desktop[0].id.as_str()));
        let result: serde_json::Value = serde_json::from_str(
            &headless_plan_batch(&path, &ticket.id, ticket.revision, &valid).unwrap(),
        ).unwrap();
        assert_eq!(result["items"][0]["workItemId"], desktop[0].id);
        assert_eq!(result["items"][1]["workItemId"], desktop[1].id);
        assert_eq!(result["items"][1]["parentId"], result["items"][0]["workItemId"]);
        assert_eq!(result["grantIssued"], false);
        assert_eq!(result["providerDispatched"], false);
        let revision = result["revision"].as_i64().unwrap();
        assert_eq!(revision, ticket.revision + 2);
        let replay: serde_json::Value = serde_json::from_str(
            &headless_plan_batch(&path, &ticket.id, ticket.revision, &valid).unwrap(),
        ).unwrap();
        assert_eq!(replay, result);
        let extension = [input("root", None), input("third", Some("root"))];
        assert!(headless_plan_batch(&path, &ticket.id, ticket.revision, &extension).is_err());
        let duplicate = [input("root", None), input("root", None)];
        assert!(headless_plan_batch(&path, &ticket.id, revision, &duplicate).is_err());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, revision);
        assert!(superagent::assignments(&store, &ticket.id, 100).unwrap().is_empty());
        assert!(!superagent::mandate(&store, &ticket.id).unwrap().allowed_side_effects);
        drop(store);
        let reopened = Store::open_read_only(&path).unwrap();
        let items = list(&reopened, &ticket.id, 100).unwrap().0;
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| item.state == "planned"));
    }

    #[test]
    fn reviewed_batch_can_extend_persisted_dependencies_without_replaying_parent() {
        let path = std::env::temp_dir().join(format!(
            "pandacode-headless-plan-extension-{}.sqlite3", storage::id(),
        ));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Disposable','/tmp/headless-plan-batch')", [],
        ).unwrap();
        for id in ["router", "worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Batch plans".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&config.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role_with_staging(
            &mut store, &config.id, "Plan dependency work", "extension-plan", false, false, true,
        ).unwrap();
        assert!(!launched);
        let input = |key: &str, parent: Option<&str>| PlannedWorkItemInput {
            request_key: key.into(), summary: format!("Inspect {key}"),
            parent_request_key: parent.map(str::to_owned),
            dependency_request_keys: Vec::new(),
            worker_bot_id: None, routing_reason: None,
        };
        let root = plan_batch(&store, &ticket.id, ticket.revision, &[input("root", None)])
            .unwrap().remove(0);
        let revision = superagent::get_ticket(&store, &ticket.id).unwrap().revision;
        let extension = [input("child", Some("root"))];
        assert!(headless_plan_batch(&path, &ticket.id, ticket.revision, &extension).is_err());
        let forward = [input("child", Some("root")), input("root", None)];
        assert!(headless_plan_batch(&path, &ticket.id, revision, &forward).is_err());
        let foreign = [input("child", Some("foreign"))];
        assert!(headless_plan_batch(&path, &ticket.id, revision, &foreign).is_err());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, revision);
        assert_eq!(list(&store, &ticket.id, 100).unwrap().0.len(), 1);
        let receipt: serde_json::Value = serde_json::from_str(
            &headless_plan_batch(&path, &ticket.id, revision, &extension).unwrap(),
        ).unwrap();
        assert_eq!(receipt["items"][0]["parentId"], root.id);
        assert_eq!(receipt["providerDispatched"], false);
        let current = receipt["revision"].as_i64().unwrap();
        assert_eq!(current, revision + 1);
        let child = plan_batch(&store, &ticket.id, revision, &extension).unwrap().remove(0);
        assert_eq!(child.id, receipt["items"][0]["workItemId"]);
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, current);
        cancel(&store, &ticket.id, current, &child.id, "cancel-child").unwrap();
        cancel(&store, &ticket.id, current + 1, &root.id, "cancel-root").unwrap();
        let rejected = [input("another-child", Some("root"))];
        assert!(headless_plan_batch(&path, &ticket.id, current + 2, &rejected).is_err());
        // Additional dependency edges must obey the same cancellation fence
        // as the legacy parent edge. A batch must roll back even its earlier
        // independent insert when a later item references cancelled work.
        let mut additional = input("join", None);
        additional.dependency_request_keys = vec!["root".into()];
        let invalid = [input("independent", None), additional];
        let error = headless_plan_batch(&path, &ticket.id, current + 2, &invalid).unwrap_err();
        assert!(error.to_string().contains("Dependency WorkItem"));
        assert_eq!(list(&store, &ticket.id, 100).unwrap().0.len(), 2);
        // Existing idempotent plan receipts remain readable after cancellation.
        let replay = plan_batch(&store, &ticket.id, revision, &extension).unwrap();
        assert_eq!(replay[0].id, child.id);
        assert_eq!(replay[0].state, "cancelled");
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, current + 2);
        assert!(superagent::assignments(&store, &ticket.id, 100).unwrap().is_empty());
        assert!(!superagent::mandate(&store, &ticket.id).unwrap().allowed_side_effects);
        drop(store);
        let reopened = Store::open_read_only(&path).unwrap();
        let persisted = list(&reopened, &ticket.id, 100).unwrap().0;
        assert_eq!(persisted.len(), 2);
        assert!(persisted.iter().all(|item| item.state == "cancelled"));
    }
}
