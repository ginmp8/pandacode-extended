//! Frozen source-DDL regression, not a downgraded v71 database.
//! The common tables below are a reduced harness; full historical Store
//! migration requires separate tests against source-built old profiles.
use super::*;

fn legacy_v47() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;
        CREATE TABLE projects(id TEXT PRIMARY KEY,name TEXT,path TEXT);
        CREATE TABLE sessions(id TEXT PRIMARY KEY,project_id TEXT,provider TEXT,model TEXT,mode TEXT,status TEXT);
        CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT,role TEXT,content TEXT);
        CREATE TABLE bots(id TEXT PRIMARY KEY,name TEXT,project_id TEXT,provider TEXT,model TEXT,
            mode TEXT,role TEXT,instructions TEXT,goals TEXT,soul TEXT,reasoning_effort TEXT,
            backup_models TEXT,fallback_mode TEXT,while_working TEXT,show_plan INTEGER,
            skills TEXT,mcp TEXT,memory_version INTEGER);").unwrap();
    db.execute_batch(include_str!("fixtures/official-v47-superagent.sql")).unwrap();
    db.pragma_update(None, "user_version", 47_i64).unwrap();
    db
}

#[test]
fn exact_roster_v47_is_recognized_but_unknown_or_downgraded_profiles_are_not() {
    let db = legacy_v47();
    assert_eq!(classify(&db).unwrap(), Lineage::OfficialRosterV47);
    assert!(super::super::require_reconciled_superagent_lineage(&db).is_err());
    // All negative controls begin with exact historical DDL; mutate only one
    // feature, and keep the accepted official #151 path unchanged.
    for ddl in [
        "DROP TABLE sa_ticket_profiles;",
        "DROP TRIGGER sa_project_lease_update;",
        "CREATE TRIGGER unrelated_name AFTER INSERT ON sa_tickets BEGIN SELECT 1; END;",
        "ALTER TABLE sa_effect_receipts ADD COLUMN uncertainty_reason TEXT;",
        "CREATE TABLE sa_effect_grants(id TEXT);",
        "CREATE TABLE sa_demand_plans(id TEXT);",
        "CREATE TABLE pandacode_reconciled_schema(id INTEGER PRIMARY KEY,family TEXT);",
        "DROP TABLE sa_ticket_profiles; CREATE VIEW SA_TICKET_PROFILES AS SELECT 1 AS ticket_id;",
    ] {
        let invalid = legacy_v47();
        invalid.execute_batch(ddl).unwrap();
        assert_eq!(classify(&invalid), Err(INCOMPATIBLE.into()), "{ddl}");
    }
}

#[test]
fn roster_v47_replays_absent_authority_tables_without_fabricating_observe_identity() {
    let mut db = legacy_v47();
    db.execute_batch("INSERT INTO projects VALUES('project','Fixture','/fixture');
        INSERT INTO sa_orchestrations VALUES('orch','Fixture','coordinator','worker','project',0,1,1,1);
        INSERT INTO sa_tickets(id,orchestration_id,request_key,objective,actor,source,project_id,
            worker_bot_id,policy_revision,state,revision,created_at,updated_at)
            VALUES('ticket','orch','request','Historical objective','local-user','manual','project',
                'worker',1,'completed',1,1,1);
        INSERT INTO sa_mandates(ticket_id,actor,authorization_id,policy_revision,project_id,expires_at,
            revoked,allowed_tools,allowed_side_effects,created_at)
            VALUES('ticket','local-user','historical',1,'project',100,1,'[]',0,1);
        INSERT INTO sa_ticket_profiles VALUES('ticket',1,'[]',1);
        INSERT INTO sa_effect_receipts VALUES('ticket','old-effect','historical-digest','applied',1,1);
        INSERT INTO sa_event_sources VALUES('source','orch','owner/repo','trusted-bot','issues.opened',
            'observe',2,5000072001,1,2);
        INSERT INTO sa_event_decisions VALUES('source','delivery','owner/repo','trusted-bot','issues.opened',
            'issue:42',5000072001,'observed_permitted',2,2);").unwrap();
    let tx = db.transaction().unwrap();
    let lineage = classify(&tx).unwrap();
    assert_eq!(lineage, Lineage::OfficialRosterV47);
    upgrade_official(&tx, 47, lineage == Lineage::OfficialRosterV47).unwrap();
    crate::superagent::migrate_original_admission_bindings(&tx, false).unwrap();
    stamp(&tx).unwrap();
    tx.pragma_update(None, "user_version", SCHEMA_VERSION).unwrap();
    tx.commit().unwrap();
    assert_eq!(classify(&db).unwrap(), Lineage::Reconciled);
    for table in ["sa_worker_write_grants", "sa_worker_write_receipts", "sa_effect_grants",
                  "sa_source_repository_identity", "sa_auto_source_grants", "sa_assignments"] {
        let count: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "{table}");
    }
    assert_eq!(db.query_row("SELECT last_sequence FROM sa_event_sources WHERE id='source'", [],
        |r| r.get::<_,i64>(0)).unwrap(), 5_000_072_001);
    assert_eq!(db.query_row("SELECT decision FROM sa_event_decisions WHERE source_id='source' AND delivery_id='delivery'", [],
        |r| r.get::<_,String>(0)).unwrap(), "observed_permitted");
    assert_eq!(db.query_row("SELECT profiles_json FROM sa_ticket_profiles WHERE ticket_id='ticket'", [],
        |r| r.get::<_,String>(0)).unwrap(), "[]");
    assert_eq!(db.query_row("SELECT revoked FROM sa_mandates WHERE ticket_id='ticket'", [],
        |r| r.get::<_,i64>(0)).unwrap(), 1);
    assert_eq!(db.query_row("SELECT state FROM sa_effect_receipts WHERE ticket_id='ticket' AND effect_key='old-effect'", [],
        |r| r.get::<_,String>(0)).unwrap(), "applied");
    assert_eq!(db.query_row("SELECT source_kind FROM sa_ticket_team_snapshots WHERE ticket_id='ticket'", [],
        |r| r.get::<_,String>(0)).unwrap(), "legacy-backfill");
    assert_eq!(db.query_row("SELECT original_admission_assignment_id FROM sa_tickets WHERE id='ticket'", [],
        |r| r.get::<_,Option<String>>(0)).unwrap(), None);
    assert_eq!(db.query_row("PRAGMA integrity_check", [], |r| r.get::<_,String>(0)).unwrap(), "ok");
    assert_eq!(db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_,i64>(0)).unwrap(), 0);
}

#[test]
fn downgraded_reconciled_store_is_rejected_before_wal_or_recovery() {
    for version in [39_i64, 41, 47] {
        let dir = std::env::temp_dir().join(format!("panda-stamped-downgrade-{}", crate::storage::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("profile.sqlite3");
        drop(super::super::Store::open(&path).unwrap());
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("PRAGMA journal_mode=DELETE;").unwrap();
            // Intentional invalid downgrade: this is a negative control only.
            db.pragma_update(None, "user_version", version).unwrap();
        }
        let bytes = std::fs::read(&path).unwrap();
        assert!(matches!(super::super::Store::open(&path), Err(ref e) if e == INCOMPATIBLE));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        {
            let db = Connection::open(&path).unwrap();
            assert_eq!(db.pragma_query_value(None, "journal_mode", |r| r.get::<_,String>(0)).unwrap(), "delete");
            assert_eq!(db.pragma_query_value(None, "user_version", |r| r.get::<_,i64>(0)).unwrap(), version);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
