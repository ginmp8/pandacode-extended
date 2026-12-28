//! Bind the externally admitted receipt to the native turn transaction, not
//! to prompt text. UI commands, retries and background workers do not inherit
//! this task-local capability; a crash after commit replays the same turn ID.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;

#[derive(Clone, Debug)]
pub(crate) struct TurnClaim {
    pub client_id: String,
    pub task_id: String,
    pub project_id: String,
    pub receipt_key: String,
    pub payload_hash: String,
    pub previous_turn_id: i64,
    /// First-party guidance captured before native turn admission, not prompt text.
    pub saver_context: String,
    /// Number of newly imported inline images supplied to native admission,
    /// not proof of provider delivery or subsequent attachment persistence.
    pub attachment_images_supplied: usize,
}

tokio::task_local! {
    pub(crate) static MCP_TURN_CLAIM: TurnClaim;
}

pub(crate) fn saver_context_for(task_id: &str) -> Option<String> {
    MCP_TURN_CLAIM.try_with(|claim| {
        (claim.task_id == task_id).then(|| claim.saver_context.clone())
    }).ok().flatten()
}

pub(crate) fn latest_turn(db: &Connection, task_id: &str) -> Result<i64, String> {
    db.query_row(
        "SELECT COALESCE(MAX(id),0) FROM messages WHERE session_id=?1 AND role IN ('user','coordination')",
        [task_id], |row| row.get(0)
    ).map_err(|error| error.to_string())
}

fn validate(db: &Connection, claim: &TurnClaim, task_id: &str) -> Result<(), String> {
    if claim.task_id != task_id {
        return Err("task_not_owned: MCP turn claim does not match the native task.".into());
    }
    let owner: Option<(String, String, String, bool)> = db.query_row(
        "SELECT s.project_id,s.mode,s.provider,EXISTS(SELECT 1 FROM architect_teams WHERE session_id=s.id)
         FROM sessions s JOIN local_mcp_tasks t ON t.session_id=s.id
         WHERE s.id=?1 AND t.client_id=?2 AND t.project_id=s.project_id",
        params![task_id,claim.client_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))
    ).optional().map_err(|error| error.to_string())?;
    let Some((project, mode, provider, has_team)) = owner else {
        return Err("task_not_owned: the admitted MCP task no longer belongs to this client.".into());
    };
    if project != claim.project_id {
        return Err("project_not_granted: the MCP task changed projects before admission.".into());
    }
    super::authorization::authorize(db, &claim.client_id, "submitTurn", Some(&project), mode == "full")?;
    super::authorization::validate_mcp_provider_mode(&provider, &mode)?;
    if has_team {
        super::authorization::authorize(db,&claim.client_id, "teams", Some(&project), mode == "full")?;
    }
    if latest_turn(db, task_id)? != claim.previous_turn_id {
        return Err("task_not_pending: a different native turn was admitted first.".into());
    }
    let pending: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_mcp_receipts WHERE client_id=?1 AND operation='submit_turn'
         AND receipt_key=?2 AND payload_hash=?3 AND state='pending')",
        params![claim.client_id,claim.receipt_key,claim.payload_hash], |row| row.get(0)
    ).map_err(|error| error.to_string())?;
    if !pending {
        return Err("receipt_pending: the native launch no longer has its exact pending receipt.".into());
    }
    Ok(())
}

pub(crate) fn validate_current(db: &Connection, task_id: &str) -> Result<(), String> {
    MCP_TURN_CLAIM.try_with(|claim| validate(db, claim, task_id)).unwrap_or(Ok(()))
}

/// The caller owns the same transaction as the user-message insertion and
/// session status update. Acceptance is not proof of harness startup.
pub(crate) fn record_current(db: &Connection, task_id: &str, message_id: i64) -> Result<(), String> {
    MCP_TURN_CLAIM.try_with(|claim| {
        if claim.task_id != task_id { return Err("MCP turn claim task mismatch.".into()); }
        let result = json!({"taskId":task_id,"turnId":message_id.to_string(),"status":"accepted",
            "saverContextSuppliedBytes":claim.saver_context.len(),
            "attachmentImagesSupplied":claim.attachment_images_supplied}).to_string();
        let changed = db.execute(
            "UPDATE local_mcp_receipts SET state='complete',result=?4,updated_at=?5
             WHERE client_id=?1 AND operation='submit_turn' AND receipt_key=?2 AND payload_hash=?3 AND state='pending'",
            params![claim.client_id,claim.receipt_key,claim.payload_hash,result,crate::storage::now()]
        ).map_err(|error| error.to_string())?;
        if changed != 1 { return Err("MCP turn receipt changed during native admission.".into()); }
        Ok(())
    }).unwrap_or(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;

    #[tokio::test]
    async fn receipt_commits_with_native_message_and_rejects_competing_claim() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) = super::super::pairing::store::issue_pending(&mut store.db, "Paired", 1).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')", []).unwrap();
        store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1", [&client]).unwrap();
        store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'submitTurns')", [&client]).unwrap();
        let task = store.create_session("p","codex","model","ask").unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)", params![task.id,client]).unwrap();
        for key in ["first","competing"] {
            store.db.execute(
                "INSERT INTO local_mcp_receipts(client_id,operation,receipt_key,payload_hash,state,result,created_at,updated_at)
                 VALUES(?1,'submit_turn',?2,'hash','pending',NULL,0,0)", params![client,key]).unwrap();
        }
        let claim = TurnClaim { client_id:client.clone(),task_id:task.id.clone(),project_id:"p".into(),
            receipt_key:"first".into(),payload_hash:"hash".into(),previous_turn_id:0,saver_context:"saver bytes!".into(),attachment_images_supplied:2 };
        let turn = MCP_TURN_CLAIM.scope(claim.clone(), async {
            assert_eq!(saver_context_for(&task.id).as_deref(), Some("saver bytes!"));
            assert!(saver_context_for("unrelated").is_none());
            store.begin_task_turn(&task.id, "request\naugmented saver context")
        }).await.unwrap();
        assert!(saver_context_for(&task.id).is_none());
        let result: String = store.db.query_row("SELECT result FROM local_mcp_receipts WHERE client_id=?1 AND receipt_key='first'",
            [&client], |row| row.get(0)).unwrap();
        let result: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(result["turnId"], turn.to_string());
        assert_eq!(result["status"], "accepted");
        assert_eq!(result["saverContextSuppliedBytes"], 12);
        assert_eq!(result["attachmentImagesSupplied"],2);
        store.finish_task_turn(&task.id,true,false).unwrap();
        let mut competing = claim;
        competing.receipt_key = "competing".into();
        assert!(MCP_TURN_CLAIM.scope(competing, async {
            store.begin_task_turn(&task.id, "different prompt")
        }).await.is_err());
        assert_eq!(latest_turn(&store.db,&task.id).unwrap(), turn);
        let state: String = store.db.query_row("SELECT state FROM local_mcp_receipts WHERE client_id=?1 AND receipt_key='competing'",
            [&client], |row| row.get(0)).unwrap();
        assert_eq!(state,"pending");
    }
}
