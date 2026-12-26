use super::*;

fn previous_schema(db: &Connection) {
    db.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE local_mcp_clients (
            id TEXT PRIMARY KEY, display_name TEXT NOT NULL,
            granted INTEGER NOT NULL DEFAULT 0 CHECK(granted IN (0,1)),
            global_scope INTEGER NOT NULL DEFAULT 0 CHECK(global_scope IN (0,1)),
            first_seen INTEGER NOT NULL, last_seen INTEGER NOT NULL
         );
         CREATE TABLE local_mcp_receipts (
            client_id TEXT NOT NULL REFERENCES local_mcp_clients(id) ON DELETE CASCADE,
            operation TEXT NOT NULL, receipt_key TEXT NOT NULL, result TEXT NOT NULL,
            PRIMARY KEY(client_id, operation, receipt_key)
         );",
    )
    .unwrap();
}

fn put_receipt(db: &Connection, id: &str, result: &str) {
    db.execute(
        "INSERT INTO local_mcp_receipts VALUES(?1,'submit_turn','same-key',?2)",
        params![id, result],
    )
    .unwrap();
}

fn receipt(db: &Connection, id: &str) -> Option<String> {
    db.query_row(
        "SELECT result FROM local_mcp_receipts WHERE client_id=?1
         AND operation='submit_turn' AND receipt_key='same-key'",
        [id],
        |row| row.get(0),
    )
    .optional()
    .unwrap()
}

struct ScratchDb(std::path::PathBuf);
impl ScratchDb {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "pandacode-test-pairings-{}.sqlite",
            uuid::Uuid::new_v4()
        )))
    }
}
impl Drop for ScratchDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn settings_enrollment_returns_only_a_committed_ungranted_identity() {
    let mut db = Connection::open_in_memory().unwrap();
    previous_schema(&db);
    let tx = db.transaction().unwrap();
    install_schema(&tx).unwrap();
    tx.commit().unwrap();
    assert!(issue_pending(&mut db, " ", 10).is_err());
    let count: i64 = db.query_row("SELECT COUNT(*) FROM local_mcp_pairings", [], |r| r.get(0)).unwrap();
    assert_eq!(count, 0);

    let (id, proof) = issue_pending(&mut db, " Dedicated client ", 10).unwrap();
    let row: (String, bool, bool, Vec<u8>) = db.query_row(
        "SELECT c.display_name, c.granted, c.global_scope, p.verifier
         FROM local_mcp_clients c JOIN local_mcp_pairings p ON p.client_id = c.id WHERE c.id=?1",
        [&id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).unwrap();
    assert_eq!(row.0, "Dedicated client");
    assert!(!row.1 && !row.2);
    assert_eq!(row.3.len(), 32);
    assert_ne!(row.3.as_slice(), proof.as_bytes());
    assert_eq!(authenticate(&db, &id, &proof).unwrap().unwrap().id(), id);
}

#[test]
fn pairings_and_receipt_namespaces_survive_reopening_sqlite() {
    let file = ScratchDb::new();
    let mut db = Connection::open(&file.0).unwrap();
    previous_schema(&db);
    db.execute(
        "INSERT INTO local_mcp_clients VALUES('legacy-adapter','Legacy',1,1,0,0)",
        [],
    )
    .unwrap();
    put_receipt(&db, "legacy-adapter", "legacy-task");
    let mut tx = db.transaction().unwrap();
    install_schema(&tx).unwrap();
    let (a, proof_a) = issue(&mut tx, "Client A", 10).unwrap();
    let (b, proof_b) = issue(&mut tx, "Client B", 10).unwrap();
    assert_eq!(
        tx.query_row(
            "SELECT granted,global_scope FROM local_mcp_clients WHERE id=?1",
            [&a],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        )
        .unwrap(),
        (0, 0)
    );
    let first = authenticate(&tx, &a, &proof_a).unwrap().unwrap();
    put_receipt(&tx, first.id(), "task-a");
    tx.commit().unwrap();
    drop(db);

    let reopened = Connection::open(&file.0).unwrap();
    assert!(authenticate(&reopened, &b, &proof_a).unwrap().is_none());
    assert!(authenticate(&reopened, &a, &proof_b).unwrap().is_none());
    let second = authenticate(&reopened, &b, &proof_b).unwrap().unwrap();
    assert_eq!(receipt(&reopened, second.id()), None);
    put_receipt(&reopened, second.id(), "task-b");
    let reconnect = authenticate(&reopened, &a, &proof_a).unwrap().unwrap();
    assert_eq!(
        receipt(&reopened, reconnect.id()).as_deref(),
        Some("task-a")
    );
    assert_eq!(receipt(&reopened, second.id()).as_deref(), Some("task-b"));
    assert!(!is_active(&reopened, "legacy-adapter").unwrap());
    assert_eq!(
        receipt(&reopened, "legacy-adapter").as_deref(),
        Some("legacy-task")
    );
}

#[test]
fn rollback_and_revocation_preserve_legacy_and_existing_receipts() {
    let mut db = Connection::open_in_memory().unwrap();
    previous_schema(&db);
    {
        let mut tx = db.transaction().unwrap();
        install_schema(&tx).unwrap();
        issue(&mut tx, "Discarded", 5).unwrap();
        tx.rollback().unwrap();
    }
    assert_eq!(
        db.query_row("SELECT count(*) FROM local_mcp_clients", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(is_active(&db, "paired-v1:00000000000000000000000000000000").is_err());
    let mut tx = db.transaction().unwrap();
    install_schema(&tx).unwrap();
    let (id, proof) = issue(&mut tx, "Owner granted elsewhere", 10).unwrap();
    put_receipt(&tx, &id, "original-task");
    tx.execute(
        "UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",
        [&id],
    )
    .unwrap();
    tx.commit().unwrap();

    let cached = authenticate(&db, &id, &proof).unwrap().unwrap();
    assert!(is_active(&db, cached.id()).unwrap());
    let mut tx = db.transaction().unwrap();
    assert!(revoke(&mut tx, &id).unwrap());
    assert!(!revoke(&mut tx, &id).unwrap());
    tx.commit().unwrap();
    assert!(!is_active(&db, cached.id()).unwrap());
    assert!(authenticate(&db, &id, &proof).unwrap().is_none());
    assert_eq!(receipt(&db, &id).as_deref(), Some("original-task"));
    assert_eq!(
        db.query_row(
            "SELECT granted,global_scope FROM local_mcp_clients WHERE id=?1",
            [&id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        )
        .unwrap(),
        (0, 0)
    );
}

#[test]
fn partially_created_schema_and_invalid_enrollment_fail_closed() {
    let mut db = Connection::open_in_memory().unwrap();
    previous_schema(&db);
    db.execute("CREATE TABLE local_mcp_pairings(id TEXT)", [])
        .unwrap();
    let tx = db.transaction().unwrap();
    assert!(
        install_schema(&tx).is_err(),
        "conflicting pre-existing table must not be accepted"
    );
    tx.rollback().unwrap();
    db.execute("DROP TABLE local_mcp_pairings", []).unwrap();
    let mut tx = db.transaction().unwrap();
    install_schema(&tx).unwrap();
    assert!(issue(&mut tx, "  ", 10).is_err());
    assert!(issue(&mut tx, "a\ncontrol", 10).is_err());
    assert!(issue(&mut tx, "valid label", -1).is_err());
    assert_eq!(
        tx.query_row("SELECT count(*) FROM local_mcp_clients", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(!revoke(&mut tx, "legacy-adapter").unwrap());
}

#[test]
fn failed_verifier_insert_does_not_leave_a_half_enrolled_client() {
    let mut db = Connection::open_in_memory().unwrap();
    previous_schema(&db);
    let mut tx = db.transaction().unwrap();
    install_schema(&tx).unwrap();
    tx.execute_batch(
        "CREATE TRIGGER reject_verifier BEFORE INSERT ON local_mcp_pairings
        BEGIN SELECT RAISE(ABORT, 'fixture abort'); END;",
    )
    .unwrap();
    assert!(issue(&mut tx, "Discarded", 10).is_err());
    tx.commit().unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM local_mcp_clients", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn migration_replay_keeps_existing_pairings_revocation_and_receipts() {
    let mut db = Connection::open_in_memory().unwrap();
    previous_schema(&db);
    let mut tx = db.transaction().unwrap();
    install_schema(&tx).unwrap();
    let (active, active_proof) = issue(&mut tx, "Active", 10).unwrap();
    let (revoked, revoked_proof) = issue(&mut tx, "Revoked", 10).unwrap();
    assert!(revoke(&mut tx, &revoked).unwrap());
    put_receipt(&tx, &active, "active-task");
    put_receipt(&tx, &revoked, "revoked-task");
    tx.commit().unwrap();

    let tx = db.transaction().unwrap();
    install_schema(&tx).expect("migration replay should keep the canonical table");
    tx.commit().unwrap();
    assert_eq!(
        authenticate(&db, &active, &active_proof)
            .unwrap()
            .unwrap()
            .id(),
        active
    );
    assert!(authenticate(&db, &revoked, &revoked_proof)
        .unwrap()
        .is_none());
    assert_eq!(receipt(&db, &active).as_deref(), Some("active-task"));
    assert_eq!(receipt(&db, &revoked).as_deref(), Some("revoked-task"));
}

#[test]
fn matching_columns_without_constraints_are_not_an_installed_pairing_schema() {
    let mut db = Connection::open_in_memory().unwrap();
    previous_schema(&db);
    db.execute_batch(
        "CREATE TABLE local_mcp_pairings (
        client_id TEXT PRIMARY KEY NOT NULL, verifier BLOB NOT NULL,
        revoked INTEGER NOT NULL DEFAULT 0
    );",
    )
    .unwrap();
    let tx = db.transaction().unwrap();
    assert!(install_schema(&tx).is_err());
    tx.rollback().unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM local_mcp_pairings", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
