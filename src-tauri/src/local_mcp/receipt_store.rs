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

