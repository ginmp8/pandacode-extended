//! Official SuperAgent migration tail, adapted from the extended/development
//! v70 lineage. The Store owns the outer transaction and final schema stamp.
use super::{Connection, Result, SCHEMA_VERSION};

pub(super) const INCOMPATIBLE: &str = "This profile uses the unified SuperAgent schema with an unrecognized or incomplete layout. Use its matching PandaCode build.";
const FAMILY: &str = "extended-superagent-council-v72";
const PREVIOUS_FAMILY: &str = "extended-superagent-council-v71";

fn has_python_runner_preference_schema(db: &Connection) -> Result<bool> {
    Ok(has_columns(db, "sa_python_runner_preferences", &[
        "worktree_fingerprint","scope_fingerprint","preference","qualifying_tasks","observed_at",
    ])? && has_columns(db, "sa_python_runner_evidence", &[
        "worktree_fingerprint","scope_fingerprint","task_fingerprint",
        "default_missing_pytest","venv_pytest_passed","observed_at",
    ])? && has_columns(db, "sa_python_runner_hint_deliveries", &[
        "worktree_fingerprint","scope_fingerprint","task_fingerprint","delivered_at",
    ])?)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lineage { Legacy, Official, OfficialRosterV47, Reconciled }

impl Lineage {
    pub(super) fn is_official(self) -> bool {
        matches!(self, Self::Official | Self::OfficialRosterV47)
    }
}

fn has_columns(db: &Connection, table: &str, columns: &[&str]) -> Result<bool> {
    let table_exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1 COLLATE BINARY)",
        [table], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !table_exists { return Ok(false); }
    let mut stmt = db.prepare("SELECT name FROM pragma_table_info(?1)").map_err(|e| e.to_string())?;
    let rows = stmt.query_map([table], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
    let actual = rows.collect::<rusqlite::Result<std::collections::HashSet<_>>>().map_err(|e| e.to_string())?;
    Ok(columns.iter().all(|name| actual.contains(*name)))
}

fn has_all(db: &Connection, required: &[(&str, &[&str])]) -> Result<bool> {
    for (table, columns) in required {
        if !has_columns(db, table, columns)? { return Ok(false); }
    }
    Ok(true)
}

const CORE: &[(&str, &[&str])] = &[
    ("projects", &["id", "name", "path"]),
    ("sessions", &["id", "project_id", "provider", "model", "mode", "status"]),
    ("messages", &["id", "session_id", "role", "content"]),
    ("sa_orchestrations", &["id", "name", "coordinator_bot_id", "worker_bot_id", "project_id"]),
    ("sa_tickets", &["id", "orchestration_id", "request_key", "project_id", "state", "revision"]),
    ("sa_mandates", &["ticket_id", "authorization_id", "policy_revision", "revoked"]),
    ("sa_assignments", &["id", "ticket_id", "session_id", "state", "attempt"]),
    ("sa_council_targets", &["ticket_id", "assignment_id", "session_id", "artifact_sha256"]),
    ("sa_audit", &["ticket_id", "kind", "detail", "at"]),
    ("sa_effect_receipts", &["ticket_id", "effect_key", "payload_sha256", "state"]),
];
const WRITE: &[(&str, &[&str])] = &[
    ("sa_worker_write_grants", &["id", "ticket_id", "assignment_id", "session_id", "allowed_paths", "revoked"]),
    ("sa_worker_write_receipts", &["id", "grant_id", "ticket_id", "assignment_id", "content_sha256", "state"]),
];
const ROSTER: &[(&str, &[&str])] = &[
    ("sa_team_roles", &["orchestration_id", "role", "position", "bot_id"]),
    ("sa_check_run_results", &["source_id", "delivery_id", "conclusion", "head_sha"]),
];
const TEAMS: &[(&str, &[&str])] = &[
    ("sa_team_versions", &["orchestration_id", "version", "snapshot_json", "snapshot_sha256"]),
    ("sa_team_version_members", &["orchestration_id", "team_version", "role", "ordinal", "bot_id"]),
    ("sa_ticket_team_snapshots", &["ticket_id", "orchestration_id", "team_version", "snapshot_json", "snapshot_sha256"]),
];
const COUNCIL: &[(&str, &[&str])] = &[
    ("sa_council_requests", &["id", "ticket_id", "assignment_id", "cycle_id", "reviewer_policy_sha256", "artifact_sha256", "state"]),
    ("sa_council_finalizations", &["id", "request_id", "ticket_id", "assignment_id", "cycle_id", "verdict"]),
];
const EFFECTS: &[(&str, &[&str])] = &[
    ("sa_effect_grants", &["ticket_id", "effect_key", "ticket_revision", "repository", "payload_sha256"]),
];
const V70: &[(&str, &[&str])] = &[
    ("sa_event_sources", &["id", "orchestration_id", "repository", "policy_revision"]),
    ("sa_event_decisions", &["source_id", "delivery_id", "decision"]),
    ("sa_source_thread_links", &["source_id", "subject_key", "ticket_id"]),
    ("sa_source_repository_identity", &["source_id", "repository_id"]),
    ("sa_worker_write_grants", &["project_root"]),
    ("sa_effect_receipts", &["uncertainty_reason", "readback_state", "remote_comment_id", "remote_comment_url", "remote_author_login"]),
    ("sa_council_requests", &["workspace_sha256", "workspace_snapshot_id", "workspace_snapshot_sha256"]),
    ("sa_council_finalizations", &["workspace_sha256", "workspace_snapshot_id", "workspace_snapshot_sha256"]),
    ("sa_demand_plans", &["ticket_id", "team_version", "plan_sha256", "state"]),
    ("sa_work_items", &["id", "ticket_id", "item_key", "state", "requires_write"]),
    ("sa_work_dependencies", &["ticket_id", "item_key", "depends_on"]),
    ("sa_work_item_write_scopes", &["item_id", "allowed_paths", "root_ticket_revision"]),
    ("sa_demand_write_scopes", &["ticket_id", "checkout_root", "allowed_paths"]),
    ("sa_work_item_evidence_receipts", &["item_id", "child_ticket_id", "assignment_id", "evidence_sha256", "approval_kind"]),
    ("sa_auto_source_grants", &["source_id", "source_revision", "repository", "authorized_at"]),
    ("sa_auto_intake", &["source_id", "delivery_id", "state", "ticket_id"]),
    ("sa_auto_native_scopes", &["source_id", "source_revision", "checkout_root", "allowed_paths"]),
    ("sa_subagent_policies", &["root_ticket_id", "team_version", "root_ticket_revision"]),
    ("sa_subagent_nodes", &["id", "root_ticket_id", "parent_ticket_id", "request_sha256", "state"]),
    ("sa_headless_retry_requests", &["request_id", "ticket_id", "requested_revision", "state"]),
    ("sa_demand_test_grants", &["ticket_id", "command", "manifest_sha256"]),
    ("sa_demand_test_runs", &["ticket_id", "plan_sha256", "worker_proofs_sha256", "command"]),
    ("sa_demand_test_attempts", &["ticket_id", "attempt", "worker_proofs_sha256"]),
    ("sa_native_worker_test_receipts", &["assignment_id", "tool_id", "ticket_id", "state"]),
    ("sa_demand_archives", &["ticket_id", "archived_at", "archived_by"]),
    ("bot_capability_preferences", &["bot_id", "visibility", "declared_summary"]),
];

/// v39/v41 writers did not create the advisory Council target table. The
/// later v42/v43 writers added it to SCHEMA but did not replay SCHEMA when
/// upgrading an existing v39/v41 Store. Restore only this additive core gap.
/// The caller has classified the legacy lineage and holds the migration lock.
pub(super) fn restore_early_council_target(db: &Connection) -> Result<()> {
    if db.is_autocommit() { return Err(INCOMPATIBLE.into()); }
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='sa_council_targets' COLLATE NOCASE)",
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if exists { return Ok(()); }
    // Do not silently recreate missing historical Tickets, mandates or audit.
    for (table, columns) in CORE {
        if *table != "sa_council_targets" && !has_columns(db, table, columns)? {
            return Err(INCOMPATIBLE.into());
        }
    }
    // Reuse the canonical IF NOT EXISTS DDL; creates an empty advisory table,
    // never a review, verdict, grant or original-admission identity.
    db.execute_batch(crate::superagent::SCHEMA).map_err(|e| e.to_string())
}

fn canonical_shape(db: &Connection) -> Result<bool> {
    for group in [CORE, WRITE, ROSTER, TEAMS, COUNCIL, EFFECTS, V70] {
        if !has_all(db, group)? { return Ok(false); }
    }
    Ok(true)
}

/// PR #150's read-only roster writer (6643edfd204c30ab1df7152adc8ddad394ad2643)
/// used v47 for checkout leases, not PR #151's write/effect schema. Recognize
/// only its frozen domain layout, including the original constraints, indexes,
/// and both lease triggers. Unknown/mixed shapes still take the existing guard.
/// This is schema recognition, not proof of admission or authority from rows.
fn historical_roster_v47(db: &Connection) -> Result<bool> {
    use sha2::{Digest, Sha256};
    let mut stmt = db.prepare(
        "SELECT type,name,sql FROM sqlite_schema WHERE (substr(lower(name),1,3)='sa_' OR substr(lower(tbl_name),1,3)='sa_')
         AND NOT (type='index' AND sql IS NULL AND substr(name,1,17)='sqlite_autoindex_')
         ORDER BY type COLLATE BINARY,name COLLATE BINARY",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |row| Ok((
        row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?,
    ))).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    for row in rows {
        let (kind, name, Some(sql)) = row.map_err(|e| e.to_string())? else { return Ok(false); };
        let normalized = sql.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        hasher.update(format!("{kind}:{name}:{normalized}\n"));
    }
    // Derived from the eight SQL constants in the pinned historical writer;
    // the test fixture freezes those constants, rather than downgrading v71.
    Ok(format!("{:x}", hasher.finalize()) ==
        "4850597437dfe434e8d43d79844fc5292b3505018982d192a94cfd226dc12912")
}

fn recognized_official(db: &Connection, version: i64) -> Result<bool> {
    if !(44..=70).contains(&version) || !has_all(db, CORE)? { return Ok(false); }
    if version <= 45 {
        // The official migrations explicitly distinguish the #150 roster
        // and #151 scoped-write installations at these reused versions.
        return Ok(has_all(db, WRITE)? || has_all(db, ROSTER)?);
    }
    if !has_all(db, EFFECTS)? { return Ok(false); }
    if version < 48 { return has_all(db, WRITE); }
    if !has_all(db, TEAMS)? || (version >= 49 && !has_all(db, COUNCIL)?) {
        return Ok(false);
    }
    if version == 70 { return canonical_shape(db); }
    Ok(true)
}

/// Read-only lineage selection. Marker-only, colliding and unknown profiles
/// still fail before startup changes their journal mode or dispatch state.
pub(super) fn classify(db: &Connection) -> Result<Lineage> {
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|e| e.to_string())?;
    let stamped: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='pandacode_reconciled_schema' COLLATE NOCASE)",
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if stamped {
        if version < 71 || !has_columns(db, "pandacode_reconciled_schema", &["id","family"])? {
            return Err(INCOMPATIBLE.into());
        }
        let valid: bool = db.query_row(
            "SELECT count(*)=1 AND COALESCE(max(id=1 AND family=?1),0)=1 FROM pandacode_reconciled_schema",
            [if version==71 {PREVIOUS_FAMILY} else {FAMILY}], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        let has_consent=has_columns(db,"sa_auto_source_grants",&["team_consent_sha256"])?;
        let has_python=has_python_runner_preference_schema(db)?;
        if !valid || (version <= SCHEMA_VERSION && !canonical_shape(db)?)
            || (version==71 && has_consent) || (version==72 && !has_consent)
            || (version>=73 && (!has_consent || !has_python))
            || (version<73 && has_python) {
            return Err(INCOMPATIBLE.into());
        }
        return Ok(Lineage::Reconciled);
    }
    if !super::contains_unified_superagent_markers(db)? {
        if (50..=SCHEMA_VERSION).contains(&version) { return Err(INCOMPATIBLE.into()); }
        return Ok(Lineage::Legacy);
    }
    let collision: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE lower(name) IN ('sa_team_versions','sa_team_version_members','sa_council_requests','sa_council_finalizations','sa_worker_write_grants','sa_worker_write_receipts','sa_effect_grants','sa_team_roles','sa_check_run_results','sa_ticket_profiles','sa_ticket_team_snapshots','sa_source_repository_identity','sa_demand_plans','sa_work_items','sa_work_dependencies','sa_work_item_write_scopes','sa_demand_write_scopes','sa_work_item_evidence_receipts','sa_work_item_evidence_receipts_v66','sa_legacy_work_items_151','sa_auto_source_grants','sa_auto_intake','sa_auto_native_scopes','sa_subagent_policies','sa_subagent_nodes','sa_headless_retry_requests','sa_demand_test_grants','sa_demand_test_runs','sa_demand_test_attempts','sa_native_worker_test_receipts','sa_demand_archives','sa_python_runner_preferences','sa_python_runner_evidence','sa_python_runner_hint_deliveries')
         AND (type<>'table' OR name<>lower(name)))
         OR EXISTS(SELECT 1 FROM sqlite_schema WHERE name='sa_work_item_evidence_receipts_v66' COLLATE NOCASE)",
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if collision { return Err(INCOMPATIBLE.into()); }
    if version == 47 && has_all(db, CORE)? && historical_roster_v47(db)? {
        return Ok(Lineage::OfficialRosterV47);
    }
    if !recognized_official(db, version)? { return Err(INCOMPATIBLE.into()); }
    Ok(Lineage::Official)
}

/// Stamp only after both lineages' DDL has succeeded, inside the outer
/// migration transaction. Unknown/incomplete canonical shapes roll back.
pub(super) fn stamp(db: &Connection) -> Result<()> {
    if db.is_autocommit() || !canonical_shape(db)?
        || !has_columns(db,"sa_auto_source_grants",&["team_consent_sha256"])?
        || !has_python_runner_preference_schema(db)? {
        return Err("Incomplete reconciled SuperAgent/Council schema.".into());
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS pandacode_reconciled_schema(
        id INTEGER PRIMARY KEY CHECK(id=1), family TEXT NOT NULL);")
        .map_err(|e| e.to_string())?;
    let row: (i64,String) = db.query_row(
        "SELECT count(*),COALESCE(MAX(family),'') FROM pandacode_reconciled_schema",
        [], |r| Ok((r.get(0)?, r.get(1)?)),
    ).map_err(|e| e.to_string())?;
    match row {
        (0,_) => {
            let inserted=db.execute("INSERT INTO pandacode_reconciled_schema(id,family) VALUES(1,?1)",
                [FAMILY]).map_err(|e| e.to_string())?;
            if inserted!=1 {return Err("Unexpected reconciliation marker during upgrade.".into());}
        }
        (1,family) if family==FAMILY => {}
        (1,family) if family==PREVIOUS_FAMILY => {
            let changed=db.execute(
                "UPDATE pandacode_reconciled_schema SET family=?1 WHERE id=1 AND family=?2",
                [FAMILY,PREVIOUS_FAMILY]).map_err(|e| e.to_string())?;
            if changed!=1 {return Err("Unexpected reconciliation marker during upgrade.".into());}
        }
        _ => return Err("Unexpected reconciliation marker during upgrade.".into()),
    }
    Ok(())
}

/// The old grant does not acquire authority from the migration. NULL remains
/// revocable legacy evidence; only a newly confirmed native dialog can pin it.
pub(super) fn upgrade_auto_consent(db:&Connection)->Result<()> {
    if db.is_autocommit() {return Err("Auto consent migration requires a transaction.".into());}
    if !has_columns(db,"sa_auto_source_grants",&["team_consent_sha256"])? {
        db.execute_batch("ALTER TABLE sa_auto_source_grants ADD COLUMN team_consent_sha256 TEXT
            CHECK(team_consent_sha256 IS NULL OR length(team_consent_sha256)=64);")
            .map_err(|e|e.to_string())?;
    }
    Ok(())
}


/// Replays the official migration history without lowering user_version.
/// The caller must identify the lineage and initialize the common v43 tables.
/// The roster-only v47 flag is captured by classify under the same writer lock,
/// before the Store adds any reconciliation sidecars.
pub(super) fn upgrade_official(migration: &Connection, version: i64, roster_only_v47: bool) -> Result<()> {
    if migration.is_autocommit() || !(0..=70).contains(&version)
        || (roster_only_v47 && (version != 47 || has_all(migration, WRITE)? || has_all(migration, EFFECTS)?))
    {
        return Err("Invalid official SuperAgent migration transaction.".into());
    }
    if version == 70 { return Ok(()); }
    // PR #150 previously used schema versions 44/45 for the Team roster
    // and observed Check Runs. PR #151 used the same numbers for write
    // grants. Detect actual schema ownership instead of trusting only
    // PRAGMA user_version; this migration never authorizes an effect.
    if (44..=45).contains(&version) {
        let prior_roster: bool = migration.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='sa_team_roles')",
            [], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if prior_roster {
            migration.execute_batch(crate::superagent::write_grants::SCHEMA)
                .map_err(|e| e.to_string())?;
            let has_root: bool = migration.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sa_worker_write_grants') WHERE name='project_root')",
                [], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            if !has_root {
                migration.execute_batch(
                    "ALTER TABLE sa_worker_write_grants ADD COLUMN project_root TEXT NOT NULL DEFAULT '';")
                    .map_err(|e| e.to_string())?;
            }
            // Existing read-only Teams must not gain a live file-write
            // grant through the migration, even when the table exists.
            migration.execute_batch(
                "UPDATE sa_worker_write_grants SET revoked=1,
                 revoked_at=COALESCE(revoked_at,created_at)
                 WHERE revoked=0 AND project_root='';")
                .map_err(|e| e.to_string())?;
        }
    }
    if version < 44 || roster_only_v47 {
        // Worker file-write grants and per-write receipts are separate
        // from the immutable read-only mandate. Existing tickets remain
        // read-only unless a user explicitly grants an active worker.
        migration.execute_batch(crate::superagent::write_grants::SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    if version < 45 || roster_only_v47 {
        // Persist the exact canonical checkout captured at grant issue.
        // Older v44 grants did not bind a root, so revoke them instead
        // of silently widening them to the path currently on disk.
        let has_project_root: bool = migration.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sa_worker_write_grants') WHERE name='project_root')",
            [], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if !has_project_root {
            migration.execute_batch(
                "ALTER TABLE sa_worker_write_grants ADD COLUMN project_root TEXT NOT NULL DEFAULT '';",
            ).map_err(|e| e.to_string())?;
        }
        migration.execute_batch(
            "UPDATE sa_worker_write_grants SET revoked=1,revoked_at=COALESCE(revoked_at,created_at) WHERE revoked=0 AND project_root='';\n\
             ",
        ).map_err(|e| e.to_string())?;
    }
    if version < 46 || roster_only_v47 {
        migration.execute_batch(crate::superagent::effects::GRANT_SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    if version < 47 || roster_only_v47 {
        // Keep only bounded outcome metadata beside the original exact
        // grant; never duplicate the comment body in a receipt.
        for (name, definition) in [
            ("uncertainty_reason", "TEXT CHECK(uncertainty_reason IS NULL OR length(uncertainty_reason)<=64)"),
            ("readback_state", "TEXT CHECK(readback_state IS NULL OR readback_state IN ('not_attempted','exact','missing','conflict','unavailable'))"),
            ("remote_comment_id", "TEXT CHECK(remote_comment_id IS NULL OR length(remote_comment_id)<=128)"),
            ("remote_comment_url", "TEXT CHECK(remote_comment_url IS NULL OR length(remote_comment_url)<=2048)"),
            ("remote_author_login", "TEXT CHECK(remote_author_login IS NULL OR length(remote_author_login)<=128)"),
        ] {
            let exists: bool = migration.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sa_effect_receipts') WHERE name=?1)",
                [name], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            if !exists {
                migration.execute_batch(&format!("ALTER TABLE sa_effect_receipts ADD COLUMN {name} {definition};"))
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    if version < 48 {
        // S2 Team versions preserve ordered roles independently from
        // the legacy coordinator/worker projection. Every historical
        // Ticket receives one immutable effective-policy snapshot.
        migration.execute_batch(crate::superagent::TEAM_SCHEMA)
            .map_err(|e| e.to_string())?;
        crate::superagent::migrate_team_versions(migration)?;
    }
    if version < 49 {
        // S3 stores exact required-Council request and finalization
        // identities independently from the advisory legacy target.
        migration.execute_batch(crate::superagent::COUNCIL_SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    if version < 50 {
        // Independent addenda from the companion Teams and authenticated
        // GitHub Observe branch. Both are additive, and neither grants
        // a worker tools or enables an imported Team.
        migration.execute_batch(crate::superagent::roster::SCHEMA)
            .map_err(|e| e.to_string())?;
        migration.execute_batch(crate::superagent::events::CHECK_RESULT_SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    // PR #151's independent schema 50/51 used these numbers for Council
    // snapshots, while the unified branch used v50 for roster/check metadata.
    // Ensure both previously released/draft database layouts acquire the
    // additive tables before the new Council migrations.
    migration.execute_batch(crate::superagent::roster::SCHEMA)
        .map_err(|e| e.to_string())?;
    migration.execute_batch(crate::superagent::events::CHECK_RESULT_SCHEMA)
        .map_err(|e| e.to_string())?;
    if version < 51 {
        // Bind required Council reviews to the authorized workspace
        // tree, including writes made by the admitted worker.
        for (table, definition) in [
            ("sa_council_requests", "TEXT CHECK(workspace_sha256 IS NULL OR length(workspace_sha256)=64)"),
            ("sa_council_finalizations", "TEXT CHECK(workspace_sha256 IS NULL OR length(workspace_sha256)=64)"),
        ] {
            let exists: bool = migration.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name='workspace_sha256')",
                [table], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            if !exists {
                migration.execute_batch(&format!(
                    "ALTER TABLE {table} ADD COLUMN workspace_sha256 {definition};"
                )).map_err(|e| e.to_string())?;
            }
        }
        // Existing databases already have the S3 trigger without the
        // workspace field. Recreate it with the complete immutable identity.
        migration.execute_batch("DROP TRIGGER IF EXISTS sa_council_request_identity_immutable;")
            .map_err(|e| e.to_string())?;
        migration.execute_batch(crate::superagent::COUNCIL_SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    if version < 52 {
        // S3 Council reviews bind an app-managed immutable workspace
        // snapshot identity and digest before reviewer dispatch.
        for (table, columns) in [
            ("sa_council_requests", [
                ("workspace_snapshot_id", "TEXT"),
                ("workspace_snapshot_sha256", "TEXT CHECK(workspace_snapshot_sha256 IS NULL OR length(workspace_snapshot_sha256)=64)"),
            ]),
            ("sa_council_finalizations", [
                ("workspace_snapshot_id", "TEXT"),
                ("workspace_snapshot_sha256", "TEXT CHECK(workspace_snapshot_sha256 IS NULL OR length(workspace_snapshot_sha256)=64)"),
            ]),
        ] {
            for (name, definition) in columns {
                let exists: bool = migration.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
                    rusqlite::params![table,name], |row| row.get(0),
                ).map_err(|e| e.to_string())?;
                if !exists {
                    migration.execute_batch(&format!(
                        "ALTER TABLE {table} ADD COLUMN {name} {definition};"
                    )).map_err(|e| e.to_string())?;
                }
            }
        }
        migration.execute_batch("DROP TRIGGER IF EXISTS sa_council_request_identity_immutable;")
            .map_err(|e| e.to_string())?;
        migration.execute_batch(crate::superagent::COUNCIL_SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    // PR #151 also published a v52/v53 WorkItem layout under the
    // same table name. Archive those original rows and their foreign
    // keys *before* creating the unified native scheduler tables.
    // This is idempotent for the already-authoritative item_key layout.
    archive_legacy_superagent_work_items(migration)?;
    migration.execute_batch(crate::superagent::scheduler::SCHEMA)
        .map_err(|e| e.to_string())?;
    if version < 53 {
        // Demand-first dependency plans use only the frozen Team and
        // existing native Ticket/Mandate/Assignment authorization.
        // Historical Tickets remain unchanged and have no implicit plan.
        migration.execute_batch(crate::superagent::scheduler::SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    if version < 54 {
        // The Coordinator may flag a required file write, but only a
        // separate local-user decision grants exact file paths. Keep
        // v53 databases upgradeable without rewriting their plans.
        let already:bool=migration.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sa_work_items')
             WHERE name='requires_write')",
            [],|row|row.get(0),
        ).map_err(|e|e.to_string())?;
        if !already {
            migration.execute_batch(
                "ALTER TABLE sa_work_items ADD COLUMN requires_write INTEGER
                 NOT NULL DEFAULT 0 CHECK(requires_write IN (0,1));"
            ).map_err(|e|e.to_string())?;
        }
        migration.execute_batch(crate::superagent::scheduler::WRITE_SCOPES_SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 55 {
        // Authenticated GitHub Auto is a separate exact-source local
        // grant over existing Observe receipts, never ambient access.
        migration.execute_batch(crate::superagent::auto::SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 56 {
        // One root-authorized, depth-bounded native subagent lineage.
        // Historical Teams and Tickets do not gain implicit children.
        migration.execute_batch(crate::superagent::subagents::SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 57 {
        // Existing installations used project-ID-only native leases.
        // Replace the triggers transactionally; different project IDs
        // may still address the same physical checkout.
        migration.execute_batch(
            "DROP TRIGGER IF EXISTS sa_project_lease_insert;
             DROP TRIGGER IF EXISTS sa_project_lease_update;",
        ).map_err(|e| e.to_string())?;
        migration.execute_batch(crate::superagent::PROJECT_LEASE)
            .map_err(|e| e.to_string())?;
    }
    if version < 58 {
        // Durable one-shot retry intents are never provider authority.
        migration.execute_batch(crate::superagent::headless_dispatch::SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 59 {
        // Sidecar native evidence links retain the authoritative
        // executable DAG schema and all historical task snapshots.
        migration.execute_batch(crate::superagent::scheduler::evidence::SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 60 {
        // Bind authenticated GitHub Observe to immutable numeric
        // repository IDs without inventing identity for old receipts.
        // An owner/name may be deleted and reused by a different repo.
        // Different source branches previously used schema v59 for
        // different additive tables. Reconcile both idempotently so
        // an installed user can move between those builds safely.
        migration.execute_batch(crate::superagent::scheduler::evidence::SCHEMA)
            .map_err(|e|e.to_string())?;
        migration.execute_batch(crate::superagent::events::REPOSITORY_ID_SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 61 {
        // PR #150 and #151 used overlapping schema version ranges.
        // A database from the newer lineage can therefore already be
        // above v45 while still missing the Worker write tables. Reconcile
        // them before startup recovery queries the receipt table.
        migration.execute_batch(crate::superagent::write_grants::SCHEMA)
            .map_err(|e| e.to_string())?;
        let has_project_root: bool = migration.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sa_worker_write_grants') WHERE name='project_root')",
            [], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if !has_project_root {
            migration.execute_batch(
                "ALTER TABLE sa_worker_write_grants ADD COLUMN project_root TEXT NOT NULL DEFAULT '';",
            ).map_err(|e| e.to_string())?;
        }
        // A legacy grant without its exact checkout root cannot safely
        // retain write authority after this schema reconciliation.
        migration.execute_batch(
            "UPDATE sa_worker_write_grants SET revoked=1,
             revoked_at=COALESCE(revoked_at,created_at)
             WHERE revoked=0 AND project_root='';
             ",
        ).map_err(|e| e.to_string())?;
    }
    if version < 62 {
        // An initial manual Demand scope is a durable separate
        // consent, not a migration of existing read-only Mandates.
        migration.execute_batch(crate::superagent::scheduler::DEMAND_WRITE_SCOPES_SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 63 {
        migration.execute_batch(crate::superagent::scheduler::test_runner::SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 64 {
        // v63 databases already have the single-current-result table.
        // Add immutable failed-attempt history without replaying tests.
        migration.execute_batch(crate::superagent::scheduler::test_runner::SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 65 {
        // Existing failure receipts have no attributable Worker proof
        // identity. Keep them, but never infer retry permission from
        // mutable Git state or backfill unverified evidence.
        for (table,statement) in [
            ("sa_demand_test_runs",
             "ALTER TABLE sa_demand_test_runs ADD COLUMN worker_proofs_sha256 TEXT NOT NULL DEFAULT '';"),
            ("sa_demand_test_attempts",
             "ALTER TABLE sa_demand_test_attempts ADD COLUMN worker_proofs_sha256 TEXT NOT NULL DEFAULT '';"),
        ] {
            let present:bool=migration.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1)
                 WHERE name='worker_proofs_sha256')",
                [table],|row|row.get(0),
            ).map_err(|e|e.to_string())?;
            if !present {
                migration.execute_batch(statement).map_err(|e|e.to_string())?;
            }
        }
    }
    if version < 66 {
        // Source-level execution consent is an immutable, explicit
        // local-user scope. Old read-only Auto grants are not promoted.
        migration.execute_batch(crate::superagent::auto::scope::SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    if version < 67 {
        // Native Full Access provider completion is not an independent
        // human/Council approval. Expand the existing immutable receipt
        // kind without rewriting previously issued historical verdicts.
        migration.execute_batch(
            "ALTER TABLE sa_work_item_evidence_receipts
                 RENAME TO sa_work_item_evidence_receipts_v66;
             CREATE TABLE sa_work_item_evidence_receipts(
               item_id TEXT PRIMARY KEY REFERENCES sa_work_items(id) ON DELETE RESTRICT,
               child_ticket_id TEXT NOT NULL UNIQUE REFERENCES sa_tickets(id) ON DELETE RESTRICT,
               assignment_id TEXT NOT NULL UNIQUE REFERENCES sa_assignments(id) ON DELETE RESTRICT,
               evidence_sha256 TEXT NOT NULL CHECK(length(evidence_sha256)=64),
               approval_kind TEXT NOT NULL CHECK(approval_kind IN (
                 'human_accepted','council_passed','council_human_accepted','native_worker_finished')),
               reviewed_at INTEGER NOT NULL CHECK(reviewed_at>0),
               recorded_at INTEGER NOT NULL CHECK(recorded_at>0)
             );
             INSERT INTO sa_work_item_evidence_receipts
               (item_id,child_ticket_id,assignment_id,evidence_sha256,
                approval_kind,reviewed_at,recorded_at)
             SELECT item_id,child_ticket_id,assignment_id,evidence_sha256,
                    approval_kind,reviewed_at,recorded_at
             FROM sa_work_item_evidence_receipts_v66;
             DROP TABLE sa_work_item_evidence_receipts_v66;"
        ).map_err(|e| e.to_string())?;
        migration.execute_batch(crate::superagent::scheduler::evidence::SCHEMA)
            .map_err(|e| e.to_string())?;
    }
    if version < 68 {
        // New proof data only; never a second native tool grant.
        migration.execute_batch(crate::superagent::scheduler::test_runner::SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 69 {
        // UI deletion is reversible and audit-preserving. An existing
        // Demand remains fully recorded with its native evidence.
        migration.execute_batch(crate::superagent::demand_archive::SCHEMA)
            .map_err(|e|e.to_string())?;
    }
    if version < 70 {
        // Per-bot, user-controlled disclosure: no change to task authority.
        crate::bots::discovery::upgrade(migration)?;
    }
    migration.execute_batch(crate::superagent::scheduler::python_runner_preference::SCHEMA)
        .map_err(|e| e.to_string())?;

    Ok(())
}

/// Archive the independent PR #151 WorkItem layout without deleting rows
/// or remapping historical assignments to a newly authorized native plan.
/// The caller holds the schema migration transaction.
fn archive_legacy_superagent_work_items(db: &Connection) -> Result<()> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
         WHERE type='table' AND name='sa_work_items')",
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !exists { return Ok(()); }
    let (item_key,id,objective,state,ticket_id): (bool,bool,bool,bool,bool) =
        db.query_row(
            "SELECT
                EXISTS(SELECT 1 FROM pragma_table_info('sa_work_items') WHERE name='item_key'),
                EXISTS(SELECT 1 FROM pragma_table_info('sa_work_items') WHERE name='id'),
                EXISTS(SELECT 1 FROM pragma_table_info('sa_work_items') WHERE name='objective'),
                EXISTS(SELECT 1 FROM pragma_table_info('sa_work_items') WHERE name='state'),
                EXISTS(SELECT 1 FROM pragma_table_info('sa_work_items') WHERE name='ticket_id')",
            [], |row| Ok((
                row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,
            )),
        ).map_err(|e| e.to_string())?;
    if item_key && ticket_id { return Ok(()); }
    if !id || !objective || !state || !ticket_id || item_key {
        return Err("Unrecognized sa_work_items layout: refuse destructive cross-branch migration.".into());
    }
    let archived: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master
         WHERE type='table' AND name='sa_legacy_work_items_151')",
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if archived {
        return Err("PR #151 WorkItem archive already exists; reconcile manually before migration.".into());
    }
    db.execute_batch("ALTER TABLE sa_work_items RENAME TO sa_legacy_work_items_151;")
        .map_err(|e| format!("Could not preserve PR #151 WorkItems during migration: {e}"))?;
    Ok(())
}

// Keep historical #163 continuation and plan records as storage only.
// No legacy record confers authority to the official SuperAgent runtime.
pub(super) const LEGACY_CONTINUATION_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_coordinator_continuations (
 ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 coordinator_assignment_id TEXT NOT NULL UNIQUE REFERENCES sa_assignments(id) ON DELETE RESTRICT,
 worker_bot_id TEXT NOT NULL,
 mandate_digest TEXT NOT NULL CHECK(length(mandate_digest)=64),
 state TEXT NOT NULL CHECK(state IN ('authorized','pending','claimed','retired')),
 queued_revision INTEGER,
 advice_digest TEXT,
 expires_at INTEGER NOT NULL,
 worker_assignment_id TEXT UNIQUE REFERENCES sa_assignments(id) ON DELETE RESTRICT,
 CHECK((state='authorized' AND queued_revision IS NULL AND advice_digest IS NULL AND worker_assignment_id IS NULL)
    OR (state IN ('pending','claimed') AND queued_revision IS NOT NULL AND advice_digest IS NOT NULL AND length(advice_digest)=64
       AND (worker_assignment_id IS NOT NULL)=(state='claimed'))
    OR (state='retired' AND worker_assignment_id IS NULL))
);
CREATE INDEX IF NOT EXISTS sa_coordinator_continuations_pending
 ON sa_coordinator_continuations(expires_at,ticket_id) WHERE state='pending';
CREATE TRIGGER IF NOT EXISTS sa_coordinator_continuation_identity
 BEFORE UPDATE ON sa_coordinator_continuations
 WHEN NEW.ticket_id IS NOT OLD.ticket_id
   OR NEW.coordinator_assignment_id IS NOT OLD.coordinator_assignment_id
   OR NEW.worker_bot_id IS NOT OLD.worker_bot_id OR NEW.mandate_digest IS NOT OLD.mandate_digest
   OR NEW.expires_at>OLD.expires_at
   OR (OLD.state='authorized' AND NEW.state NOT IN ('pending','retired'))
   OR (OLD.state='pending' AND (NEW.state NOT IN ('claimed','retired')
      OR NEW.queued_revision IS NOT OLD.queued_revision OR NEW.advice_digest IS NOT OLD.advice_digest))
   OR OLD.state IN ('claimed','retired')
 BEGIN SELECT RAISE(ABORT,'Coordinator continuation authority is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_coordinator_continuation_no_delete
 BEFORE DELETE ON sa_coordinator_continuations
 BEGIN SELECT RAISE(ABORT,'Coordinator continuation authority cannot be deleted'); END;
";

pub(super) const LEGACY_PLAN_RESERVATION_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sa_approved_work_item_plans (
  ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
  ticket_revision INTEGER NOT NULL CHECK(ticket_revision>=0),
  coordinator_assignment_id TEXT NOT NULL REFERENCES sa_assignments(id) ON DELETE RESTRICT,
  review_sha256 BLOB NOT NULL CHECK(typeof(review_sha256)='blob' AND length(review_sha256)=32),
  plan_bytes BLOB NOT NULL CHECK(typeof(plan_bytes)='blob' AND length(plan_bytes) BETWEEN 1 AND 16384),
  item_count INTEGER NOT NULL CHECK(item_count BETWEEN 1 AND 16),
  accepted_at INTEGER NOT NULL,
  UNIQUE(ticket_id,review_sha256)
);
CREATE TABLE IF NOT EXISTS sa_approved_work_item_reservations (
  ticket_id TEXT PRIMARY KEY,
  review_sha256 BLOB NOT NULL CHECK(typeof(review_sha256)='blob' AND length(review_sha256)=32),
  reserved_at INTEGER NOT NULL,
  FOREIGN KEY(ticket_id,review_sha256)
    REFERENCES sa_approved_work_item_plans(ticket_id,review_sha256) ON DELETE RESTRICT
);
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_no_update BEFORE UPDATE ON sa_approved_work_item_plans
 BEGIN SELECT RAISE(ABORT,'Approved WorkItem plan records are immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_no_delete BEFORE DELETE ON sa_approved_work_item_plans
 BEGIN SELECT RAISE(ABORT,'Approved WorkItem plan records cannot be deleted'); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_reservation_no_update BEFORE UPDATE ON sa_approved_work_item_reservations
 BEGIN SELECT RAISE(ABORT,'WorkItem plan reservation records are immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_reservation_no_delete BEFORE DELETE ON sa_approved_work_item_reservations
 BEGIN SELECT RAISE(ABORT,'WorkItem plan reservation records cannot be deleted'); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_audit AFTER INSERT ON sa_approved_work_item_plans
 BEGIN INSERT INTO sa_audit(ticket_id,kind,detail,at)
  VALUES(NEW.ticket_id,'work_item_plan_approved',lower(hex(NEW.review_sha256)),NEW.accepted_at); END;
CREATE TRIGGER IF NOT EXISTS sa_approved_plan_reservation_audit AFTER INSERT ON sa_approved_work_item_reservations
 BEGIN INSERT INTO sa_audit(ticket_id,kind,detail,at)
  VALUES(NEW.ticket_id,'work_item_plan_reserved',lower(hex(NEW.review_sha256)),NEW.reserved_at); END;
";

#[cfg(test)]
#[path = "superagent_schema_v47_tests.rs"]
mod historical_v47_tests;

#[cfg(test)]
mod auto_consent_migration_tests {
    use super::*;

    #[test]
    fn previous_source_grant_stays_unbound_and_revocable_after_consent_upgrade() {
        // Freeze the actual old grant table shape, not a down-stamped new Store.
        let mut db=Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sa_auto_source_grants (
            source_id TEXT PRIMARY KEY, source_revision INTEGER NOT NULL,
            repository TEXT NOT NULL, actor_filter TEXT NOT NULL, event_kind TEXT NOT NULL,
            operator_login TEXT NOT NULL, max_daily_tasks INTEGER NOT NULL,
            authorized_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
            last_polled_at INTEGER NOT NULL DEFAULT 0, revoked_at INTEGER);
            INSERT INTO sa_auto_source_grants(source_id,source_revision,repository,actor_filter,
                event_kind,operator_login,max_daily_tasks,authorized_at,expires_at)
            VALUES('old',1,'owner/repo','contributor','issues.opened','owner',2,10,20);").unwrap();
        let tx=db.transaction().unwrap();
        upgrade_auto_consent(&tx).unwrap();
        upgrade_auto_consent(&tx).unwrap();
        tx.commit().unwrap();
        let row:(Option<String>,Option<i64>,i64)=db.query_row(
            "SELECT team_consent_sha256,revoked_at,max_daily_tasks FROM sa_auto_source_grants WHERE source_id='old'",
            [],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(row,(None,None,2));
        assert!(db.execute("UPDATE sa_auto_source_grants SET team_consent_sha256='invalid'",[]).is_err());
        db.execute("UPDATE sa_auto_source_grants SET revoked_at=15 WHERE source_id='old'",[]).unwrap();
        assert_eq!(db.query_row("SELECT revoked_at FROM sa_auto_source_grants WHERE source_id='old'",[],|r|r.get::<_,i64>(0)).unwrap(),15);
    }
}
