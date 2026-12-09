//! Historical revision-bound headless retry receipts.
//!
//! The desktop-only runtime never claims or replays a legacy headless intent.

use super::effects;
use crate::{storage::{self, Store}, Result};
use rusqlite::params;
use serde::Serialize;
use std::path::Path;

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_headless_retry_requests (
    request_id TEXT PRIMARY KEY,
    ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
    requested_revision INTEGER NOT NULL CHECK(requested_revision>=0),
    state TEXT NOT NULL CHECK(state IN (
        'queued','claimed','dispatched','uncertain','rejected'
    )),
    requested_at INTEGER NOT NULL,
    claimed_at INTEGER,
    finished_at INTEGER,
    UNIQUE(ticket_id,requested_revision)
);
CREATE INDEX IF NOT EXISTS sa_headless_retry_pending
    ON sa_headless_retry_requests(state,requested_at,request_id);
"#;
const MAX_RETRY_REQUESTS: i64 = 10000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RetryReceipt {
    pub ticket_id: String,
    pub requested_revision: i64,
    pub state: String,
    pub requested_at: i64,
    pub claimed_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub provider_completed: bool,
    pub automatic_replay_permitted: bool,
}

fn receipt(store: &Store, ticket_id: &str, expected_revision: i64) -> Result<RetryReceipt> {
    store.db.query_row(
        "SELECT ticket_id,requested_revision,state,requested_at,claimed_at,finished_at
         FROM sa_headless_retry_requests WHERE ticket_id=?1 AND requested_revision=?2",
        params![ticket_id,expected_revision],
        |row| {
            let state: String = row.get(2)?;
            Ok(RetryReceipt {
                ticket_id: row.get(0)?,
                requested_revision: row.get(1)?,
                provider_completed: false,
                automatic_replay_permitted: false,
                state,
                requested_at: row.get(3)?,
                claimed_at: row.get(4)?,
                finished_at: row.get(5)?,
            })
        },
    ).map_err(|_| "Headless retry request not found.".into())
}

/// CLI read-only status. No Store::open recovery and no native task admission.
pub(crate) fn inspect(database_path: &Path, ticket_id: &str, expected_revision: i64) -> Result<String> {
    let store = Store::open_read_only(database_path)?;
    serde_json::to_string_pretty(&receipt(&store,ticket_id,expected_revision)?)
        .map_err(|error|error.to_string())
}

/// Explicit local operator request only. A replay of the same revision returns
/// the existing receipt; it can never create a second provider attempt.
pub(crate) fn request(database_path: &Path, ticket_id: &str, expected_revision: i64) -> Result<String> {
    let store = super::open_headless_transition_store(database_path)?;
    let _fence = effects::lock_dispatch(database_path)?;
    let tx = store.db.unchecked_transaction().map_err(|error|error.to_string())?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_headless_retry_requests
          WHERE ticket_id=?1 AND requested_revision=?2)",
        params![ticket_id,expected_revision], |row|row.get(0),
    ).map_err(|error|error.to_string())?;
    if exists {
        return serde_json::to_string_pretty(&receipt(&store,ticket_id,expected_revision)?)
            .map_err(|error|error.to_string());
    }
    let ticket = super::get_ticket(&store,ticket_id)?;
    if ticket.revision != expected_revision || ticket.state != "blocked" {
        return Err("Only the current blocked Ticket revision may request a headless retry.".into());
    }
    let team = super::configuration(&store,&ticket.orchestration_id)?;
    let mandate = super::mandate(&store,ticket_id)?;
    if !team.enabled || crate::feature_controls::get().bots_paused
        || mandate.revoked || mandate.expires_at <= storage::now()
        || mandate.policy_revision != ticket_team_revision(&store,ticket_id)?
        || mandate.project_id != team.project_id
        || mandate.actor != ticket.actor
        || mandate.allowed_side_effects || !mandate.allowed_tools.is_empty()
    {
        return Err("Headless retry requires a current, unrevoked read-only native mandate.".into());
    }
    let unresolved = effects::unresolved_count(&store,ticket_id)?;
    if unresolved != 0 {
        return Err("Unresolved external effects require manual reconciliation before retry.".into());
    }
    let total: i64 = tx.query_row(
        "SELECT COUNT(*) FROM sa_headless_retry_requests",[],|row|row.get(0),
    ).map_err(|error|error.to_string())?;
    if total >= MAX_RETRY_REQUESTS {
        return Err("Headless retry receipt limit reached; operator maintenance required.".into());
    }
    tx.execute(
        "INSERT INTO sa_headless_retry_requests(
           request_id,ticket_id,requested_revision,state,requested_at)
         VALUES(?1,?2,?3,'queued',?4)",
        params![storage::id(),ticket_id,expected_revision,storage::now()],
    ).map_err(|error|error.to_string())?;
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at)
         VALUES(?1,'headless_retry_requested','local operator requested read-only retry',?2)",
        params![ticket_id,storage::now()],
    ).map_err(|error|error.to_string())?;
    tx.commit().map_err(|error|error.to_string())?;
    serde_json::to_string_pretty(&receipt(&store,ticket_id,expected_revision)?)
        .map_err(|error|error.to_string())
}

fn ticket_team_revision(store: &Store, ticket_id: &str) -> Result<i64> {
    Ok(super::ticket_team_snapshot(store,ticket_id)?.policy.policy_revision)
}
