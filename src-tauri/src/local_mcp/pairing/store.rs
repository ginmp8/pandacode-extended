//! Persistence for the owner-controlled pairing flow. None of these functions
//! enables the listener or grants a client any MCP capabilities.

use super::{is_lower_hex, ID_PREFIX};
#[cfg(any(target_os = "windows", test))]
use super::{AuthenticatedClient, Pairing};
#[cfg(any(target_os = "windows", test))]
use rusqlite::params;
use rusqlite::{Connection, OptionalExtension, Transaction};

const PAIRING_SCHEMA: &str = "CREATE TABLE local_mcp_pairings(
            client_id TEXT PRIMARY KEY NOT NULL
                REFERENCES local_mcp_clients(id) ON DELETE CASCADE,
            verifier BLOB NOT NULL
                CHECK(typeof(verifier)='blob' AND length(verifier)=32),
            revoked INTEGER NOT NULL DEFAULT 0 CHECK(revoked IN (0,1))
        );";

/// Run in the caller's versioned migration after the clients table exists.
/// Replaying the same definition keeps existing pairings and their receipts.
pub fn install_schema(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    let existing = tx.query_row(
        "SELECT type, sql FROM main.sqlite_schema WHERE name='local_mcp_pairings' COLLATE NOCASE",
        [],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
    ).optional()?;

    match existing {
        None => tx.execute_batch(PAIRING_SCHEMA),
        Some((kind, Some(definition)))
            if kind == "table"
                && definition.split_ascii_whitespace().eq(PAIRING_SCHEMA
                    .trim_end_matches(';')
                    .split_ascii_whitespace()) =>
        {
            Ok(())
        }
        Some(_) => Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_SCHEMA),
            Some(
                "The existing local MCP pairing table is incompatible with this migration.".into(),
            ),
        )),
    }
}

/// The caller must commit before returning the credential to the paired client.
/// This creates a pending client and does not copy any prior grant or receipt.
#[cfg(any(target_os = "windows", test))]
fn issue(
    tx: &mut Transaction<'_>,
    display_name: &str,
    now: i64,
) -> Result<(String, String), String> {
    let display_name = display_name.trim();
    if display_name.is_empty()
        || display_name.chars().count() > 80
        || display_name.chars().any(char::is_control)
        || now < 0
    {
        return Err("Invalid MCP pairing display name or timestamp.".into());
    }
    let (pairing, proof) = Pairing::issue();
    let pair = tx.savepoint().map_err(|error| error.to_string())?;
    pair.execute(
        "INSERT INTO local_mcp_clients(id,display_name,granted,global_scope,first_seen,last_seen)
         VALUES(?1,?2,0,0,?3,?3)",
        params![pairing.id(), display_name, now],
    )
    .map_err(|error| error.to_string())?;
    pair.execute(
        "INSERT INTO local_mcp_pairings(client_id,verifier) VALUES(?1,?2)",
        params![pairing.id(), pairing.verifier().as_slice()],
    )
    .map_err(|error| error.to_string())?;
    pair.commit().map_err(|error| error.to_string())?;
    Ok((pairing.id().to_owned(), proof))
}

/// Issue and commit before releasing the newly generated proof to desktop Settings.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn issue_pending(
    db: &mut Connection,
    display_name: &str,
    now: i64,
) -> Result<(String, String), String> {
    let mut transaction = db.transaction().map_err(|_| "Could not start MCP enrollment.")?;
    let pairing = issue(&mut transaction, display_name, now)?;
    transaction.commit().map_err(|_| "Could not commit MCP enrollment.")?;
    Ok(pairing)
}

/// Construct a principal from a current record and proof, not from the requested ID.
#[cfg(any(target_os = "windows", test))]
pub fn authenticate(
    db: &Connection,
    id: &str,
    proof: &str,
) -> rusqlite::Result<Option<AuthenticatedClient>> {
    if !is_paired_id(id) {
        return Ok(None);
    }
    let verifier = db
        .query_row(
            "SELECT p.verifier FROM local_mcp_pairings p
         JOIN local_mcp_clients c ON c.id=p.client_id
         WHERE p.client_id=?1 AND p.revoked=0",
            [id],
            |row| row.get::<_, [u8; 32]>(0),
        )
        .optional()?;
    Ok(verifier
        .and_then(|value| Pairing::restore(id, value, false))
        .and_then(|pairing| pairing.authenticate(proof)))
}

/// Recheck this for every admission in the same protected section as grant
/// validation. Legacy IDs and missing records cannot activate a cached principal.
pub fn is_active(db: &Connection, id: &str) -> rusqlite::Result<bool> {
    if !is_paired_id(id) {
        return Ok(false);
    }
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM local_mcp_pairings p
         JOIN local_mcp_clients c ON c.id=p.client_id
         WHERE p.client_id=?1 AND p.revoked=0)",
        [id],
        |row| row.get(0),
    )
}

/// Revoke the credential and disable its grant without deleting receipt history.
/// The native caller must also stop dispatch and settle affected active work.
pub fn revoke(tx: &mut Transaction<'_>, id: &str) -> rusqlite::Result<bool> {
    if !is_paired_id(id) {
        return Ok(false);
    }
    let pair = tx.savepoint()?;
    let updated = pair.execute(
        "UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1 AND revoked=0",
        [id],
    )?;
    if updated > 0 {
        pair.execute(
            "UPDATE local_mcp_clients SET granted=0,global_scope=0 WHERE id=?1",
            [id],
        )?;
    }
    pair.commit()?;
    Ok(updated > 0)
}

fn is_paired_id(id: &str) -> bool {
    id.strip_prefix(ID_PREFIX)
        .is_some_and(|suffix| is_lower_hex(suffix, 32))
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
