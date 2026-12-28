use super::*;
use super::super::{authorization::authorize, pairing::store as pairing};
use serde_json::{from_value, json};

fn fixture() -> (Connection, String) {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;
        CREATE TABLE projects (id TEXT PRIMARY KEY);
        INSERT INTO projects VALUES ('first'), ('second');
        CREATE TABLE local_mcp_clients (
            id TEXT PRIMARY KEY, display_name TEXT NOT NULL, granted INTEGER NOT NULL,
            global_scope INTEGER NOT NULL, first_seen INTEGER NOT NULL, last_seen INTEGER NOT NULL
        );
        CREATE TABLE local_mcp_client_capabilities (
            client_id TEXT REFERENCES local_mcp_clients(id), capability TEXT,
            PRIMARY KEY(client_id, capability)
        );
        CREATE TABLE local_mcp_client_projects (
            client_id TEXT REFERENCES local_mcp_clients(id), project_id TEXT REFERENCES projects(id),
            PRIMARY KEY(client_id,project_id)
        );
        CREATE TABLE local_mcp_receipts (client_id TEXT REFERENCES local_mcp_clients(id), receipt TEXT);
    ").unwrap();
    let tx = db.transaction().unwrap();
    pairing::install_schema(&tx).unwrap();
    tx.commit().unwrap();
    let (client, _) = pairing::issue_pending(&mut db, "Fixture", 1).unwrap();
    (db, client)
}

fn for_projects(ids: &[&str]) -> OwnerProjectScope {
    OwnerProjectScope::SelectedProjects { project_ids: ids.iter().map(|id| (*id).into()).collect() }
}

#[test]
fn scope_is_required_and_selected_scope_never_defaults_to_all() {
    for invalid in [
        json!({}),
        json!({"projectIds":[]}),
        json!({"projectScope":"all_projects","projectIds":[]}),
        json!({"projectScope":"selected_projects"}),
    ] {
        assert!(from_value::<OwnerProjectScope>(invalid).is_err());
    }
    let (db, client) = fixture();
    let empty = from_value(json!({"projectScope":"selected_projects","projectIds":[]})).unwrap();
    assert!(replace(&db, &client, &["read".into()], &empty).is_err());
    assert!(authorize(&db, &client, "read", None, false).is_err());
}

#[test]
fn selected_grants_can_replace_all_without_widening_or_erasing_receipts() {
    let (db, client) = fixture();
    let caps = ["createTasks".into()];
    replace(&db, &client, &caps, &OwnerProjectScope::AllProjects {}).unwrap();
    assert!(authorize(&db, &client, "createTask", Some("second"), false).is_ok());
    db.execute("INSERT INTO local_mcp_receipts VALUES(?1,'keep')", [&client]).unwrap();

    let narrow = for_projects(&["first", "first"]);
    assert!(narrow.removes_projects(true, &[]));
    assert!(narrow.removes_projects(false, &["first".into(), "second".into()]));
    assert!(!narrow.removes_projects(false, &["first".into()]));
    replace(&db, &client, &caps, &narrow).unwrap();
    assert!(authorize(&db, &client, "createTask", Some("first"), false).is_ok());
    assert!(authorize(&db, &client, "createTask", Some("second"), false).is_err());
    let receipt: String = db.query_row("SELECT receipt FROM local_mcp_receipts WHERE client_id=?1",
        [&client], |row| row.get(0)).unwrap();
    assert_eq!(receipt, "keep");
}

#[test]
fn invalid_grants_do_not_change_an_existing_valid_selection() {
    let (db, client) = fixture();
    let caps = ["createTasks".into()];
    replace(&db, &client, &caps, &for_projects(&["first"])).unwrap();
    assert!(replace(&db, &client, &caps, &for_projects(&["second", "missing"])).is_err());
    assert!(replace(&db, &client, &["manageProjects".into()], &for_projects(&["first"])).is_err());
    assert!(replace(&db, &client, &["unknownCapability".into()], &OwnerProjectScope::AllProjects {}).is_err());
    assert!(authorize(&db, &client, "createTask", Some("first"), false).is_ok());
    assert!(authorize(&db, &client, "createTask", Some("second"), false).is_err());
}

#[test]
fn revoked_or_unpaired_identity_cannot_receive_a_grant() {
    let (mut db, client) = fixture();
    let tx = db.transaction().unwrap();
    let mut tx = tx;
    assert!(pairing::revoke(&mut tx, &client).unwrap());
    tx.commit().unwrap();
    for id in [client.as_str(), "legacy-adapter"] {
        assert!(replace(&db, id, &["read".into()], &OwnerProjectScope::AllProjects {}).is_err());
        assert!(authorize(&db, id, "read", None, false).is_err());
    }
}

#[test]
fn full_access_is_explicit_client_scoped_and_revocable() {
    let (mut db, first) = fixture();
    let (second, _) = pairing::issue_pending(&mut db, "Second fixture", 2).unwrap();
    let generic = ["createTasks".into(), "configureTasks".into(), "submitTurns".into()];
    let mut full = generic.to_vec();
    full.push("fullAccess".into());
    replace(&db, &first, &full, &for_projects(&["first"])).unwrap();
    replace(&db, &second, &generic, &OwnerProjectScope::AllProjects {}).unwrap();
    for action in ["createTask", "configureTasks", "submitTurn"] {
        assert!(authorize(&db, &first, action, Some("first"), true).is_ok());
        assert!(authorize(&db, &first, action, Some("second"), true)
            .is_err_and(|error| error.starts_with("project_not_granted:")));
        assert!(authorize(&db, &second, action, Some("first"), true)
            .is_err_and(|error| error.starts_with("full_access_denied:")));
    }
    replace(&db, &first, &["fullAccess".into()], &for_projects(&["first"])).unwrap();
    assert!(authorize(&db, &first, "submitTurn", Some("first"), true).is_err());
    assert!(authorize(&db, &first, "read", Some("first"), false).is_err());
    replace(&db, &first, &generic, &for_projects(&["first"])).unwrap();
    assert!(authorize(&db, &first, "submitTurn", Some("first"), false).is_ok());
    assert!(authorize(&db, &first, "submitTurn", Some("first"), true)
        .is_err_and(|error| error.starts_with("full_access_denied:")));
    replace(&db, &first, &full, &for_projects(&["first"])).unwrap();
    let mut tx = db.transaction().unwrap();
    assert!(pairing::revoke(&mut tx, &first).unwrap());
    tx.commit().unwrap();
    assert!(authorize(&db, &first, "submitTurn", Some("first"), true)
        .is_err_and(|error| error.starts_with("client_not_granted:")));
}

#[test]
fn publication_requires_separate_owner_grants_and_project_scope() {
    let (db, client) = fixture();
    let generic = ["createTasks".into(), "submitTurns".into(), "fullAccess".into()];
    replace(&db,&client,&generic,&for_projects(&["first"])).unwrap();
    for capability in ["commitTasks","pushTasks","draftPullRequests"] {
        assert!(authorize(&db,&client,capability,Some("first"),false).is_err());
    }
    replace(&db,&client,&["commitTasks".into()],&for_projects(&["first"])).unwrap();
    assert!(authorize(&db,&client,"commitTasks",Some("first"),false).is_ok());
    assert!(authorize(&db,&client,"commitTasks",Some("second"),false).is_err());
    assert!(authorize(&db,&client,"pushTasks",Some("first"),false).is_err());
    assert!(authorize(&db,&client,"draftPullRequests",Some("first"),false).is_err());
}
