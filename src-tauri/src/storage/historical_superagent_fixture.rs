//! Frozen historical SuperAgent domain schemas over a fresh common Store prefix.
//! Unlike downstamping a current Store, no post-historical SuperAgent object is
//! created before reopening. Full historical binaries remain separate acceptance.
use super::*;

pub(crate) struct Fixture {
    dir: PathBuf,
}

impl Fixture {
    pub(crate) fn new(version: i64) -> Self {
        let fixture = Self {
            dir: std::env::temp_dir().join(format!("pandacode-historical-sa-{}", id())),
        };
        std::fs::create_dir(&fixture.dir).unwrap();
        let sql = match version {
            // 384df0fafe557b5be782662f107cb84983d6f203 (v39)
            39 => concat!(include_str!("fixtures/early-superagent-core.sql"),
                          include_str!("fixtures/v39-superagent-lease.sql")),
            // 22ae14de5b3c3a2d6a727dfd9ed671a109393d33 (v41)
            41 => concat!(include_str!("fixtures/early-superagent-core.sql"),
                          include_str!("fixtures/v41-superagent-lease.sql"),
                          include_str!("fixtures/v41-superagent-events.sql")),
            // 6643edfd204c30ab1df7152adc8ddad394ad2643 (v47)
            47 => include_str!("fixtures/official-v47-superagent.sql"),
            _ => panic!("Unsupported historical fixture version {version}"),
        };
        let db = fixture.connection();
        assert_eq!(Store::migrate_inner(&db, Some((version, sql))).unwrap(), version);
        assert_eq!(db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), version);
        assert!(!db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='pandacode_reconciled_schema')",
            [], |r| r.get::<_,bool>(0)).unwrap());
        assert_eq!(superagent_schema::classify(&db).unwrap(), if version == 47 {
            superagent_schema::Lineage::OfficialRosterV47
        } else { superagent_schema::Lineage::Legacy });
        fixture
    }

    pub(crate) fn path(&self) -> PathBuf { self.dir.join("historical.sqlite3") }

    pub(crate) fn connection(&self) -> Connection {
        let db = Connection::open(self.path()).unwrap();
        schema_v38::register_recovery_utf8(&db).unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        db
    }
}

impl Drop for Fixture {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

#[test]
fn legacy_core_repair_does_not_recreate_missing_mandates() {
    let fixture = Fixture::new(39);
    let db = fixture.connection();
    db.execute_batch("DROP TABLE sa_mandates;").unwrap();
    drop(db);
    assert!(matches!(Store::open(&fixture.path()), Err(ref e) if e == superagent_schema::INCOMPATIBLE));
    let db = fixture.connection();
    assert_eq!(db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), 39);
    for table in ["sa_mandates", "sa_council_targets", "pandacode_reconciled_schema"] {
        assert!(!db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1)",
            [table], |r| r.get::<_,bool>(0)).unwrap());
    }
}
