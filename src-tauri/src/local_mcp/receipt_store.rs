//! Shared transactional receipts. The caller commits the receipt and native state together.
use super::receipt_decision::{decide_receipt, ReceiptDecision};
use crate::storage;
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::Value;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum ReceiptClaim {
    New,
    Replay(Value),
    Pending,
    Conflict,
}

pub fn claim_in(
    transaction: &Transaction<'_>,
    client_id: &str,
    operation: &str,
    key: &str,
    payload_hash: &str,
) -> Result<ReceiptClaim> {
    let row: Option<(String, String, Option<String>)> = transaction.query_row(
        "SELECT payload_hash,state,result FROM local_mcp_receipts WHERE client_id=?1 AND operation=?2 AND receipt_key=?3",
        params![client_id, operation, key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|error| error.to_string())?;
    match decide_receipt(
        payload_hash,
        row.as_ref()
            .map(|(hash, state, result)| (hash.as_str(), state.as_str(), result.as_deref())),
    )? {
        ReceiptDecision::Replay(result) => return Ok(ReceiptClaim::Replay(result)),
        ReceiptDecision::Pending => return Ok(ReceiptClaim::Pending),
        ReceiptDecision::Conflict => return Ok(ReceiptClaim::Conflict),
        ReceiptDecision::Claim => {}
    }
    let now = storage::now();
    transaction.execute("INSERT INTO local_mcp_receipts(client_id,operation,receipt_key,payload_hash,state,result,created_at,updated_at) VALUES(?1,?2,?3,?4,'pending',NULL,?5,?5)", params![client_id, operation, key, payload_hash, now]).map_err(|error| error.to_string())?;
    Ok(ReceiptClaim::New)
}

pub fn complete_in(
    transaction: &Transaction<'_>,
    client_id: &str,
    operation: &str,
    key: &str,
    result: &Value,
) -> Result<()> {
    let result = serde_json::to_string(result).map_err(|error| error.to_string())?;
    let changed = transaction.execute("UPDATE local_mcp_receipts SET state='complete',result=?4,updated_at=?5 WHERE client_id=?1 AND operation=?2 AND receipt_key=?3 AND state='pending'", params![client_id, operation, key, result, storage::now()]).map_err(|error| error.to_string())?;
    if changed != 1 {
        return Err("The durable receipt could not be completed.".into());
    }
    Ok(())
}


/// v71 constrained receipts to the original tools. Rebuild atomically, retaining
/// every pending/completed receipt and adding only the new typed operations.
pub(crate) fn upgrade_v72(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE local_mcp_receipts_v72(
        client_id TEXT NOT NULL REFERENCES local_mcp_clients(id) ON DELETE CASCADE,
        operation TEXT NOT NULL CHECK(operation IN ('create_project','register_project','create_task','submit_turn','cancel_task','add_task_worker','cancel_task_worker')),
        receipt_key TEXT NOT NULL,
        payload_hash TEXT NOT NULL,
        state TEXT NOT NULL CHECK(state IN ('pending','complete')),
        result TEXT CHECK(result IS NULL OR json_valid(result)),
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY(client_id,operation,receipt_key),
        CHECK((state='pending' AND result IS NULL) OR (state='complete' AND result IS NOT NULL))
    );
    INSERT INTO local_mcp_receipts_v72 SELECT client_id,operation,receipt_key,payload_hash,state,result,created_at,updated_at FROM local_mcp_receipts;
    DROP TABLE local_mcp_receipts;
    ALTER TABLE local_mcp_receipts_v72 RENAME TO local_mcp_receipts;")
        .map_err(|error| error.to_string())
}

/// Extend receipts for the native worktree attachment without changing existing records.
pub(crate) fn upgrade_v73(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE local_mcp_receipts_v73(
        client_id TEXT NOT NULL REFERENCES local_mcp_clients(id) ON DELETE CASCADE,
        operation TEXT NOT NULL CHECK(operation IN ('create_project','register_project','create_task','submit_turn','cancel_task','add_task_worker','cancel_task_worker','attach_worktree')),
        receipt_key TEXT NOT NULL,
        payload_hash TEXT NOT NULL,
        state TEXT NOT NULL CHECK(state IN ('pending','complete')),
        result TEXT CHECK(result IS NULL OR json_valid(result)),
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY(client_id,operation,receipt_key),
        CHECK((state='pending' AND result IS NULL) OR (state='complete' AND result IS NOT NULL))
    );
    INSERT INTO local_mcp_receipts_v73 SELECT client_id,operation,receipt_key,payload_hash,state,result,created_at,updated_at FROM local_mcp_receipts;
    DROP TABLE local_mcp_receipts;
    ALTER TABLE local_mcp_receipts_v73 RENAME TO local_mcp_receipts;")
        .map_err(|error| error.to_string())
}

/// Preserve existing receipts while admitting exactly the native steering action.
pub(crate) fn upgrade_v75(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE local_mcp_receipts_v75(
        client_id TEXT NOT NULL REFERENCES local_mcp_clients(id) ON DELETE CASCADE,
        operation TEXT NOT NULL CHECK(operation IN ('create_project','register_project','create_task','submit_turn','cancel_task','add_task_worker','cancel_task_worker','attach_worktree','steer_task')),
        receipt_key TEXT NOT NULL,
        payload_hash TEXT NOT NULL,
        state TEXT NOT NULL CHECK(state IN ('pending','complete')),
        result TEXT CHECK(result IS NULL OR json_valid(result)),
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY(client_id,operation,receipt_key),
        CHECK((state='pending' AND result IS NULL) OR (state='complete' AND result IS NOT NULL))
    );
    INSERT INTO local_mcp_receipts_v75 SELECT client_id,operation,receipt_key,payload_hash,state,result,created_at,updated_at FROM local_mcp_receipts;
    DROP TABLE local_mcp_receipts;
    ALTER TABLE local_mcp_receipts_v75 RENAME TO local_mcp_receipts;")
        .map_err(|error| error.to_string())
}

/// New publication grants are opt-in; migration never adds them to existing clients.
pub(crate) fn upgrade_v76(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE local_mcp_client_capabilities_v76(
        client_id TEXT NOT NULL REFERENCES local_mcp_clients(id) ON DELETE CASCADE,
        capability TEXT NOT NULL CHECK(capability IN ('read','manageProjects','createTasks','configureTasks','submitTurns','cancelTasks','teams','fullAccess','commitTasks','pushTasks','draftPullRequests')),
        PRIMARY KEY(client_id,capability)
    );
    INSERT INTO local_mcp_client_capabilities_v76 SELECT client_id,capability FROM local_mcp_client_capabilities;
    DROP TABLE local_mcp_client_capabilities;
    ALTER TABLE local_mcp_client_capabilities_v76 RENAME TO local_mcp_client_capabilities;
    CREATE TABLE local_mcp_receipts_v76(
        client_id TEXT NOT NULL REFERENCES local_mcp_clients(id) ON DELETE CASCADE,
        operation TEXT NOT NULL CHECK(operation IN ('create_project','register_project','create_task','submit_turn','cancel_task','add_task_worker','cancel_task_worker','attach_worktree','steer_task','stage_task_files','commit_task','push_task','create_draft_pr')),
        receipt_key TEXT NOT NULL,
        payload_hash TEXT NOT NULL,
        state TEXT NOT NULL CHECK(state IN ('pending','complete')),
        result TEXT CHECK(result IS NULL OR json_valid(result)),
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY(client_id,operation,receipt_key),
        CHECK((state='pending' AND result IS NULL) OR (state='complete' AND result IS NOT NULL))
    );
    INSERT INTO local_mcp_receipts_v76 SELECT client_id,operation,receipt_key,payload_hash,state,result,created_at,updated_at FROM local_mcp_receipts;
    DROP TABLE local_mcp_receipts;
    ALTER TABLE local_mcp_receipts_v76 RENAME TO local_mcp_receipts;")
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn v72_keeps_old_receipts_and_admits_only_typed_new_operations() {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE local_mcp_clients(id TEXT PRIMARY KEY);
            INSERT INTO local_mcp_clients VALUES('client');
            CREATE TABLE local_mcp_client_capabilities(client_id TEXT,capability TEXT,PRIMARY KEY(client_id,capability));
            INSERT INTO local_mcp_client_capabilities VALUES('client','fullAccess');
            CREATE TABLE local_mcp_receipts(client_id TEXT,operation TEXT,receipt_key TEXT,payload_hash TEXT,state TEXT,result TEXT,created_at INTEGER,updated_at INTEGER);
            INSERT INTO local_mcp_receipts VALUES('client','submit_turn','old','hash','complete','{\"turnId\":\"42\"}',1,2);
            INSERT INTO local_mcp_receipts VALUES('client','cancel_task','pending','hash','pending',NULL,3,3);").unwrap();
        let tx = db.transaction().unwrap();
        upgrade_v72(&tx).unwrap();
        assert_eq!(claim_in(&tx,"client","submit_turn","old","hash").unwrap(),
            ReceiptClaim::Replay(serde_json::json!({"turnId":"42"})));
        assert_eq!(claim_in(&tx,"client","cancel_task","pending","hash").unwrap(),ReceiptClaim::Pending);
        assert_eq!(claim_in(&tx,"client","add_task_worker","new","hash").unwrap(),ReceiptClaim::New);
        complete_in(&tx,"client","add_task_worker","new",&serde_json::json!({"workerIds":["worker"]})).unwrap();
        assert!(claim_in(&tx,"client","raw_shell","denied","hash").is_err());
        upgrade_v73(&tx).unwrap();
        assert_eq!(claim_in(&tx,"client","submit_turn","old","hash").unwrap(),
            ReceiptClaim::Replay(serde_json::json!({"turnId":"42"})));
        assert_eq!(claim_in(&tx,"client","cancel_task","pending","hash").unwrap(),ReceiptClaim::Pending);
        assert_eq!(claim_in(&tx,"client","attach_worktree","attach","hash").unwrap(),ReceiptClaim::New);
        assert_eq!(claim_in(&tx,"client","attach_worktree","attach","hash").unwrap(),ReceiptClaim::Pending);
        complete_in(&tx,"client","attach_worktree","attach",&serde_json::json!({"branch":"pandacode/a"})).unwrap();
        assert_eq!(claim_in(&tx,"client","attach_worktree","attach","hash").unwrap(),
            ReceiptClaim::Replay(serde_json::json!({"branch":"pandacode/a"})));
        assert_eq!(claim_in(&tx,"client","attach_worktree","attach","different").unwrap(),ReceiptClaim::Conflict);
        assert!(claim_in(&tx,"client","raw_shell","denied","hash").is_err());
        upgrade_v75(&tx).unwrap();
        assert_eq!(claim_in(&tx,"client","attach_worktree","attach","hash").unwrap(),
            ReceiptClaim::Replay(serde_json::json!({"branch":"pandacode/a"})));
        assert_eq!(claim_in(&tx,"client","steer_task","steer","hash").unwrap(),ReceiptClaim::New);
        assert_eq!(claim_in(&tx,"client","steer_task","steer","hash").unwrap(),ReceiptClaim::Pending);
        complete_in(&tx,"client","steer_task","steer",&serde_json::json!({"steerId":"native"})).unwrap();
        assert_eq!(claim_in(&tx,"client","steer_task","steer","hash").unwrap(),ReceiptClaim::Replay(serde_json::json!({"steerId":"native"})));
        assert_eq!(claim_in(&tx,"client","steer_task","steer","different").unwrap(),ReceiptClaim::Conflict);
        upgrade_v76(&tx).unwrap();
        let grants: i64 = tx.query_row("SELECT COUNT(*) FROM local_mcp_client_capabilities WHERE client_id='client'",[],|r|r.get(0)).unwrap();
        assert_eq!(grants,1);
        assert_eq!(claim_in(&tx,"client","steer_task","steer","hash").unwrap(),ReceiptClaim::Replay(serde_json::json!({"steerId":"native"})));
        for operation in ["stage_task_files","commit_task","push_task","create_draft_pr"] {
            assert_eq!(claim_in(&tx,"client",operation,"delivery","hash").unwrap(),ReceiptClaim::New);
        }
        assert!(claim_in(&tx,"client","raw_shell","denied","hash").is_err());
        tx.commit().unwrap();
    }
}
