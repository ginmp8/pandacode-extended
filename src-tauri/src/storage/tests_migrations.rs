//! Store tests for schema migrations and restarts (backfills, version upgrades, recovery after
//! reopen), run state on the board, and settings that are locked while a turn runs.
use super::tests_sessions::empty_session;
use super::*;

// These migration tests seed domain rows through the current Store API, then
// reconstruct the legacy lineage before reopening. Lowering user_version alone
// would leave a v71 profile and should be rejected, not migrated.
fn restore_legacy_fixture_lineage(db: &Connection) {
    let effects: i64 = db.query_row("SELECT count(*) FROM sa_effect_receipts", [], |row| row.get(0)).unwrap();
    assert_eq!(effects, 0, "fixture must not discard effect history");
    db.execute_batch("
        PRAGMA foreign_keys=OFF;
        DROP TABLE pandacode_reconciled_schema;
        DROP TRIGGER IF EXISTS sa_worker_write_revoke_mandate;
        DROP TRIGGER IF EXISTS sa_worker_write_revoke_assignment;
        DROP TABLE IF EXISTS sa_council_finalizations;
        DROP TABLE IF EXISTS sa_council_requests;
        DROP TABLE IF EXISTS sa_ticket_team_snapshots;
        DROP TABLE IF EXISTS sa_team_version_members;
        DROP TABLE IF EXISTS sa_team_versions;
        DROP TABLE IF EXISTS sa_worker_write_receipts;
        DROP TABLE IF EXISTS sa_worker_write_grants;
        DROP TABLE IF EXISTS sa_effect_grants;
        DROP TABLE IF EXISTS sa_effect_receipts;
        CREATE TABLE sa_effect_receipts (
          ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
          effect_key TEXT NOT NULL,
          payload_sha256 TEXT NOT NULL,
          state TEXT NOT NULL CHECK(state IN ('pending','uncertain','applied')),
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL,
          PRIMARY KEY(ticket_id,effect_key)
        );
        CREATE INDEX sa_effect_unresolved ON sa_effect_receipts(ticket_id,state)
          WHERE state!='applied';
        DROP TABLE IF EXISTS sa_team_roles;
        DROP TABLE IF EXISTS sa_check_run_results;
        DROP TABLE IF EXISTS sa_source_repository_identity;
        DROP TABLE IF EXISTS sa_work_item_evidence_receipts;
        DROP TABLE IF EXISTS sa_legacy_work_items_151;
        DROP TABLE IF EXISTS sa_work_item_write_scopes;
        DROP TABLE IF EXISTS sa_work_dependencies;
        DROP TABLE IF EXISTS sa_work_items;
        DROP TABLE IF EXISTS sa_demand_plans;
        DROP TABLE IF EXISTS sa_demand_write_scopes;
        DROP TABLE IF EXISTS sa_auto_native_scopes;
        DROP TABLE IF EXISTS sa_auto_intake;
        DROP TABLE IF EXISTS sa_auto_source_grants;
        DROP TABLE IF EXISTS sa_subagent_nodes;
        DROP TABLE IF EXISTS sa_subagent_policies;
        DROP TABLE IF EXISTS sa_headless_retry_requests;
        DROP TABLE IF EXISTS sa_demand_test_attempts;
        DROP TABLE IF EXISTS sa_demand_test_runs;
        DROP TABLE IF EXISTS sa_demand_test_grants;
        DROP TABLE IF EXISTS sa_native_worker_test_receipts;
        DROP TABLE IF EXISTS sa_demand_archives;
        DROP TABLE IF EXISTS sa_python_runner_hint_deliveries;
        DROP TABLE IF EXISTS sa_python_runner_evidence;
        DROP TABLE IF EXISTS sa_python_runner_preferences;
        PRAGMA foreign_keys=ON;
    ").unwrap();
    assert!(!contains_unified_superagent_markers(db).unwrap());
}


#[test]
fn starting_a_task_claims_running_and_message_atomically() {
    let (store, task) = empty_session();
    store.db.execute_batch("CREATE TRIGGER reject_prompt BEFORE INSERT ON messages WHEN NEW.role='user' BEGIN SELECT RAISE(ABORT,'injected storage failure'); END;").unwrap();
    assert!(store.begin_task_turn(&task.id, "Build a game").is_err());
    let unchanged = store.session(&task.id).unwrap();
    assert_eq!(unchanged.task_stage, "pending");
    assert_eq!(unchanged.status, "idle");
    assert_eq!(unchanged.title, "New conversation");
    store
        .db
        .execute_batch("DROP TRIGGER reject_prompt;")
        .unwrap();
    let message_id = store.begin_task_turn(&task.id, "Build a game").unwrap();
    let running = store.session(&task.id).unwrap();
    assert_eq!(running.task_stage, "in_progress");
    assert_eq!(running.status, "running");
    assert_eq!(running.title, "Build a game");
    assert_eq!(store.messages(&task.id, None).unwrap()[0].id, message_id);
    assert!(store.begin_task_turn(&task.id, "Duplicate").is_err());
    assert_eq!(store.messages(&task.id, None).unwrap().len(), 1);
    for status in ["running", "waiting"] {
        store.status(&task.id, status).unwrap();
        for stage in ["pending", "review", "completed"] {
            assert!(store.set_task_stage(&task.id, stage).is_err());
        }
        assert!(store
            .update_task_details(&task.id, "Changed", "Changed")
            .is_err());
    }
}

#[test]
fn successful_runs_go_to_review_but_errors_and_stops_stay_in_progress() {
    let (store, task) = empty_session();
    store.begin_task_turn(&task.id, "Build a game").unwrap();
    store.finish_task_turn(&task.id, false, false).unwrap();
    let failed = store.session(&task.id).unwrap();
    assert_eq!(failed.status, "error");
    assert_eq!(failed.task_stage, "in_progress");
    store.begin_task_turn(&task.id, "Retry").unwrap();
    // Providers intentionally return Ok after a graceful user cancellation.
    store.finish_task_turn(&task.id, true, true).unwrap();
    let stopped = store.session(&task.id).unwrap();
    assert_eq!(stopped.status, "interrupted");
    assert_eq!(stopped.task_stage, "in_progress");
    // Completing a stopped run can be undone back to work in progress.
    store.set_task_stage(&task.id, "completed").unwrap();
    let undone = store.set_task_stage(&task.id, "in_progress").unwrap();
    assert_eq!(undone.task_stage, "in_progress");
    assert!(undone.completed_at.is_none());
    store.begin_task_turn(&task.id, "Finish").unwrap();
    store.finish_task_turn(&task.id, true, false).unwrap();
    let review = store.session(&task.id).unwrap();
    // Undoing a completion puts a stopped run back in progress; nothing else may.
    assert!(store.set_task_stage(&task.id, "in_progress").is_err());
    assert_eq!(review.status, "idle");
    assert_eq!(review.task_stage, "review");
    assert!(review.completed_at.is_none());
    let completed = store.set_task_stage(&task.id, "completed").unwrap();
    assert!(completed.completed_at.is_some());
    assert!(store
        .begin_task_turn(&task.id, "Cannot run completed")
        .is_err());
    assert_eq!(
        store
            .set_task_stage(&task.id, "completed")
            .unwrap()
            .completed_at,
        completed.completed_at
    );
    assert!(store.set_task_stage(&task.id, "in_progress").is_err());
    assert!(store.set_task_stage(&task.id, "unknown").is_err());
    let reopened = store.set_task_stage(&task.id, "review").unwrap();
    assert!(reopened.completed_at.is_none());
    store.begin_task_turn(&task.id, "More feedback").unwrap();
    store.finish_task_turn(&task.id, true, false).unwrap();
    store
        .update(&task.id, None, Some(true), None, None)
        .unwrap();
    assert!(store
        .begin_task_turn(&task.id, "Cannot run archived")
        .is_err());
    assert!(store.set_task_stage(&task.id, "pending").is_err());
}

#[test]
fn settle_archived_completes_archived_tasks_only() {
    let (store, review) = empty_session();
    let done = store.create_session(&review.project_id, "codex", "default", "ask").unwrap();
    let live = store.create_session(&review.project_id, "codex", "default", "ask").unwrap();
    store.set_task_stage(&done.id, "completed").unwrap();
    store
        .db
        .execute("UPDATE sessions SET archived=1,completed_at=5 WHERE id=?1", [&done.id])
        .unwrap();
    store
        .db
        .execute("UPDATE sessions SET archived=1,task_stage='review',updated_at=9,completed_at=NULL WHERE id=?1", [&review.id])
        .unwrap();
    assert_eq!(store.settle_archived().unwrap(), 2);
    let done = store.session(&done.id).unwrap();
    assert!(!done.archived);
    assert_eq!(done.completed_at, Some(5));
    let review = store.session(&review.id).unwrap();
    assert!(!review.archived);
    assert_eq!(review.task_stage, "completed");
    assert_eq!(review.completed_at, Some(9));
    assert_eq!(review.updated_at, 9);
    assert!(!store.session(&live.id).unwrap().archived);
    assert_eq!(store.settle_archived().unwrap(), 0);
}

#[test]
fn a_corrupt_team_row_never_stops_the_store_opening() {
    let directory = std::env::temp_dir().join(format!("pandacode-corrupt-team-{}", id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("store.sqlite");
    drop(Store::open(&path).unwrap());
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA foreign_keys=OFF;
            INSERT INTO architect_teams(session_id,content) VALUES('not-json','{broken'),('bad-worker','{\"status\":\"running\",\"workers\":[\"x\",{\"status\":\"running\"}]}');").unwrap();
    }
    drop(Store::open(&path).unwrap());
    let db = Connection::open(&path).unwrap();
    let broken: String = db.query_row("SELECT content FROM architect_teams WHERE session_id='not-json'", [], |row| row.get(0)).unwrap();
    assert_eq!(broken, "{broken");
    let workers: (String, String) = db.query_row("SELECT json_extract(content,'$.workers[0]'), json_extract(content,'$.workers[1].status') FROM architect_teams WHERE session_id='bad-worker'", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
    assert_eq!((workers.0.as_str(), workers.1.as_str()), ("x", "stopped"));
    let _ = std::fs::remove_dir_all(directory);
}

#[test]
fn board_migration_backfills_history_recovers_runs_and_archives_after_reopen() {
    let directory = std::env::temp_dir().join(format!("pandacode-board-{}", id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("store.sqlite");
    let (empty, answered, running, failed);
    {
        let store = Store::open(&path).unwrap();
        restore_legacy_fixture_lineage(&store.db);
        let project = store.add_project(&directory).unwrap();
        let create = || {
            store
                .create_session(&project.id, "claude", "sonnet", "ask")
                .unwrap()
        };
        empty = create().id;
        answered = create().id;
        running = create().id;
        failed = create().id;
        store
            .message(&answered, "user", "Original requirements")
            .unwrap();
        store.message(&answered, "assistant", "Done").unwrap();
        store.resume(&answered, "keep-resume").unwrap();
        store.status(&running, "waiting").unwrap();
        store.status(&failed, "error").unwrap();
        store
            .db
            .execute_batch(
                "DROP INDEX IF EXISTS sessions_active_goal; ALTER TABLE sessions DROP COLUMN goal_state; ALTER TABLE sessions DROP COLUMN codex_settings; DROP TABLE IF EXISTS running_subagents; DROP TABLE subagents; DROP INDEX sessions_completed_archive;
            ALTER TABLE sessions DROP COLUMN task_stage;
            ALTER TABLE sessions DROP COLUMN task_description;
            ALTER TABLE sessions DROP COLUMN completed_at;
            PRAGMA user_version=7;",
            )
            .unwrap();
    }
    {
        let store = Store::open(&path).unwrap();
        assert_eq!(store.session(&empty).unwrap().task_stage, "pending");
        let migrated = store.session(&answered).unwrap();
        assert_eq!(migrated.task_stage, "review");
        assert_eq!(migrated.task_description, "Original requirements");
        assert_eq!(migrated.resume_id.as_deref(), Some("keep-resume"));
        assert_eq!(store.messages(&answered, None).unwrap().len(), 2);
        let interrupted = store.session(&running).unwrap();
        assert_eq!(interrupted.status, "interrupted");
        assert_eq!(interrupted.task_stage, "in_progress");
        assert_eq!(store.session(&failed).unwrap().task_stage, "in_progress");
        store.set_task_stage(&answered, "completed").unwrap();
        store
            .db
            .execute(
                "UPDATE sessions SET completed_at=?2 WHERE id=?1",
                params![answered, now() - 8 * 24 * 60 * 60 * 1000],
            )
            .unwrap();
    }
    {
        let store = Store::open(&path).unwrap();
        let archived = store.session(&answered).unwrap();
        assert!(!archived.archived);
        assert_eq!(archived.task_stage, "completed");
        assert_eq!(archived.task_description, "Original requirements");
        assert_eq!(store.messages(&answered, None).unwrap().len(), 2);
        assert!(!store.session(&empty).unwrap().archived);
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn reasoning_and_context_migrate_from_v6_and_persist_without_activity_side_effects() {
    let directory = std::env::temp_dir().join(format!("pandacode-context-{}", id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("store.sqlite");
    let sid;
    {
        let store = Store::open(&path).unwrap();
        restore_legacy_fixture_lineage(&store.db);
        let project = store.add_project(&directory).unwrap();
        sid = store
            .create_session(&project.id, "claude", "sonnet", "ask")
            .unwrap()
            .id;
        store
            .message(&sid, "assistant", "Existing response")
            .unwrap();
        store.resume(&sid, "preserved-session").unwrap();
        store
            .db
            .execute_batch(
                "DROP INDEX IF EXISTS sessions_active_goal; ALTER TABLE sessions DROP COLUMN goal_state; ALTER TABLE sessions DROP COLUMN codex_settings; DROP TABLE IF EXISTS running_subagents; DROP TABLE subagents; DROP INDEX sessions_completed_archive;
            ALTER TABLE sessions DROP COLUMN task_stage;
            ALTER TABLE sessions DROP COLUMN task_description;
            ALTER TABLE sessions DROP COLUMN completed_at;
            ALTER TABLE sessions DROP COLUMN reasoning_effort;
            ALTER TABLE sessions DROP COLUMN context_used_tokens;
            ALTER TABLE sessions DROP COLUMN context_window;
            PRAGMA user_version=6;",
            )
            .unwrap();
    }
    let metadata;
    {
        let store = Store::open(&path).unwrap();
        let migrated = store.session(&sid).unwrap();
        assert!(migrated.reasoning_effort.is_none());
        assert!(migrated.context_usage.is_none());
        assert_eq!(store.messages(&sid, None).unwrap().len(), 1);
        store.set_reasoning_effort(&sid, Some("high")).unwrap();
        metadata = store.session(&sid).unwrap();
        store
            .record_context_usage(
                &sid,
                &ContextUsage {
                    used_tokens: 90_000,
                    context_window: Some(200_000),
                },
            )
            .unwrap();
        // Compaction may decrease the latest context; never accumulate it.
        store
            .record_context_usage(
                &sid,
                &ContextUsage {
                    used_tokens: 30_000,
                    context_window: None,
                },
            )
            .unwrap();
        let changed = store.session(&sid).unwrap();
        assert_eq!(
            changed.context_usage.unwrap(),
            ContextUsage {
                used_tokens: 30_000,
                context_window: None,
            }
        );
        assert_eq!(changed.last_response_at, metadata.last_response_at);
        assert_eq!(changed.updated_at, metadata.updated_at);
        assert_eq!(changed.title, metadata.title);
        assert_eq!(changed.status, metadata.status);
        assert_eq!(store.messages(&sid, None).unwrap().len(), 1);
    }
    {
        let store = Store::open(&path).unwrap();
        let reopened = store.session(&sid).unwrap();
        assert_eq!(reopened.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(reopened.context_usage.unwrap().used_tokens, 30_000);
        assert_eq!(reopened.last_response_at, metadata.last_response_at);
        assert_eq!(reopened.updated_at, metadata.updated_at);
        assert_eq!(reopened.resume_id.as_deref(), Some("preserved-session"));
        assert_eq!(
            serde_json::to_value(&store.sessions().unwrap()[0]).unwrap()["contextUsage"]
                ["usedTokens"],
            30_000
        );
        assert_eq!(
            store
                .db
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn reasoning_and_model_changes_are_blocked_while_active_but_context_can_update() {
    let (store, session) = empty_session();
    store
        .set_reasoning_effort(&session.id, Some("high"))
        .unwrap();
    for status in ["running", "waiting"] {
        store.status(&session.id, status).unwrap();
        assert!(store
            .set_reasoning_effort(&session.id, None)
            .unwrap_err()
            .contains("Stop the agent"));
        assert!(store
            .configure(&session.id, "claude", "opus", None)
            .is_err());
        assert!(store
            .update(
                &session.id,
                Some("Must not rename".into()),
                None,
                Some("opus".into()),
                None
            )
            .is_err());
        let before = store.session(&session.id).unwrap();
        assert_eq!(before.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(before.model, "sonnet");
        assert_eq!(before.title, "New conversation");
        store
            .record_context_usage(
                &session.id,
                &ContextUsage {
                    used_tokens: 100,
                    context_window: None,
                },
            )
            .unwrap();
        let after = store.session(&session.id).unwrap();
        assert_eq!(after.status, status);
        assert_eq!(after.updated_at, before.updated_at);
    }
    assert!(store
        .record_context_usage(
            &session.id,
            &ContextUsage {
                used_tokens: u64::MAX,
                context_window: None
            }
        )
        .is_err());
    assert!(store
        .record_context_usage(
            "missing",
            &ContextUsage {
                used_tokens: 0,
                context_window: None
            }
        )
        .is_err());
    store.status(&session.id, "idle").unwrap();
    assert!(store
        .set_reasoning_effort(&session.id, None)
        .unwrap()
        .reasoning_effort
        .is_none());
}

#[test]
fn duration_migration_and_restart_preserve_known_time_without_inventing_interrupted_time() {
    let directory = std::env::temp_dir().join(format!("pandacode-turn-time-{}", id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("store.sqlite");
    let task;
    {
        let store = Store::open(&path).unwrap();
        restore_legacy_fixture_lineage(&store.db);
        let project = store.add_project(&directory).unwrap();
        task = store
            .create_session(&project.id, "claude", "sonnet", "ask")
            .unwrap();
        store.message(&task.id, "user", "Legacy prompt").unwrap();
        store
            .message(&task.id, "assistant", "Legacy response")
            .unwrap();
        store.resume(&task.id, "preserved-resume-id").unwrap();
        store
            .db
            .execute_batch(
                "DROP INDEX IF EXISTS sessions_active_goal; ALTER TABLE sessions DROP COLUMN goal_state; ALTER TABLE sessions DROP COLUMN codex_settings; DROP TABLE IF EXISTS running_subagents; DROP TABLE subagents; DROP INDEX sessions_completed_archive; ALTER TABLE sessions DROP COLUMN task_stage; ALTER TABLE sessions DROP COLUMN task_description; ALTER TABLE sessions DROP COLUMN completed_at; ALTER TABLE sessions DROP COLUMN reasoning_effort; ALTER TABLE sessions DROP COLUMN context_used_tokens; ALTER TABLE sessions DROP COLUMN context_window; ALTER TABLE messages DROP COLUMN turn_duration_ms; PRAGMA user_version=5;",
            )
            .unwrap();
    }
    let (finished, interrupted);
    {
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store
                .db
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        assert!(store
            .messages(&task.id, None)
            .unwrap()
            .iter()
            .all(|message| message.turn_duration_ms.is_none()));
        finished = store
            .start_turn_message(&task.id, "Measured prompt")
            .unwrap();
        store.message(&task.id, "error", "Provider failed").unwrap();
        store.finish_turn(&task.id, finished, 65_321).unwrap();
        interrupted = store
            .start_turn_message(&task.id, "Unfinished prompt")
            .unwrap();
        store.status(&task.id, "running").unwrap();
    }
    {
        let store = Store::open(&path).unwrap();
        let messages = store.message_page(&task.id, None).unwrap().messages;
        assert_eq!(messages.len(), 5);
        assert_eq!(
            messages
                .iter()
                .find(|message| message.id == finished)
                .unwrap()
                .turn_duration_ms,
            Some(65_321)
        );
        assert!(messages
            .iter()
            .find(|message| message.id == interrupted)
            .unwrap()
            .turn_duration_ms
            .is_none());
        assert!(messages[..2]
            .iter()
            .all(|message| message.turn_duration_ms.is_none()));
        assert_eq!(store.session(&task.id).unwrap().status, "interrupted");
        assert_eq!(
            store.session(&task.id).unwrap().resume_id.as_deref(),
            Some("preserved-resume-id")
        );
        assert_eq!(
            serde_json::to_value(messages.last().unwrap()).unwrap()["turnDurationMs"],
            serde_json::Value::Null
        );
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn prompt_activity_backfills_version_18_and_survives_reopen() {
    let dir = std::env::temp_dir().join(format!("pandacode-prompt-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prompt.db");
    let sid;
    {
        let store = Store::open(&path).unwrap();
        restore_legacy_fixture_lineage(&store.db);
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        sid = store.create_session(&project.id, "codex", "", "full").unwrap().id;
        for (role, content, time) in [("user", "Earlier prompt", 100), ("assistant", "Reply", 200), ("user", "Newest prompt", 300), ("coordination", "Worker status", 400), ("user", " ", 500)] {
            store.db.execute("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,?2,?3,?4)", params![sid,role,content,time]).unwrap();
        }
        store.db.execute_batch("DROP INDEX sessions_sidebar; DROP TRIGGER messages_record_prompt; ALTER TABLE sessions DROP COLUMN last_prompt_at; PRAGMA user_version=18;").unwrap();
    }
    {
        let store = Store::open(&path).unwrap();
        let task = store.session(&sid).unwrap();
        assert_eq!(task.last_prompt_at, Some(300));
        assert_eq!(task.last_response_at, Some(200));
        assert_eq!(store.sessions().unwrap()[0].last_prompt_at, Some(300));
        store.db.execute("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'user','Newest send',600)", [&sid]).unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.session(&sid).unwrap().last_prompt_at, Some(600));
    assert_eq!(store.db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The regression behind "no such column: worktree_branch": a database already at
/// version 17 must still receive the branch migration, with its threads intact.
#[test]
fn version_17_database_migrates_to_the_current_schema_and_keeps_threads() {
    let dir = std::env::temp_dir().join(format!("pandacode-previous-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("previous.db");
    let (project_id, task_id) = {
        let store = Store::open(&path).unwrap();
        restore_legacy_fixture_lineage(&store.db);
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store
            .create_session(&project.id, "claude", "sonnet", "full")
            .unwrap();
        store.message(&task.id, "user", "Keep this thread").unwrap();
        store.message(&task.id, "assistant", "It stays").unwrap();
        // Rebuild exactly what the previous release shipped: no branch column, no links.
        store
            .db
            .execute_batch("ALTER TABLE sessions DROP COLUMN worktree_branch; DROP TABLE task_links; PRAGMA user_version=17;")
            .unwrap();
        (project.id, task.id)
    };
    let reopened = Store::open(&path).unwrap();
    assert_eq!(
        reopened
            .db
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    let listed = reopened.sessions().unwrap();
    assert_eq!(listed.len(), 1);
    let task = reopened.session(&task_id).unwrap();
    assert_eq!(task.project_id, project_id);
    assert_eq!(task.worktree_branch, None);
    assert!(task.issue.is_none() && task.pull_request.is_none());
    assert_eq!(reopened.messages(&task_id, None).unwrap().len(), 2);
    // Opening a current database again is a no-op.
    drop(reopened);
    Store::open(&path).unwrap().session(&task_id).unwrap();
}

/// Diagnostic: open a copy of a real database and list its tasks with the current
/// code. `PANDACODE_DB_PATH=/copy/of/kingcode.sqlite3 cargo test -- --ignored --nocapture opens_the_database`
#[test]
#[ignore]
fn opens_the_database_at_pandacode_db_path() {
    let path = PathBuf::from(std::env::var("PANDACODE_DB_PATH").expect("set PANDACODE_DB_PATH to a copy of the database"));
    let store = Store::open(&path).unwrap();
    let version: i64 = store.db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
    let sessions = store.sessions().unwrap();
    let messages: i64 = store.db.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
    println!("user_version={version} projects={} sessions={} (worktrees={}, linked={}) messages={messages}", store.projects().unwrap().len(), sessions.len(), sessions.iter().filter(|s| s.worktree_path.is_some()).count(), sessions.iter().filter(|s| s.issue.is_some() || s.pull_request.is_some()).count());
    for session in sessions.iter().take(5) {
        println!("  {} · {} · {}", session.title, session.provider, if session.archived { "archived" } else { &session.status });
        store.session(&session.id).unwrap();
    }
    // Optionally write the exact IPC payloads so the browser preview can render them.
    if let Ok(dir) = std::env::var("PANDACODE_DUMP_DIR") {
        let dir = PathBuf::from(dir);
        std::fs::write(dir.join("projects.json"), serde_json::to_vec(&store.projects().unwrap()).unwrap()).unwrap();
        std::fs::write(dir.join("sessions.json"), serde_json::to_vec(&sessions).unwrap()).unwrap();
    }
    assert_eq!(version, SCHEMA_VERSION);
}

#[test]
fn schema_version_constant_matches_the_newest_migration_step() {
    let source = concat!(include_str!("../storage.rs"), include_str!("schema_v38.rs"));
    let newest = source
        .match_indices("PRAGMA user_version=")
        .filter_map(|(index, marker)| source[index + marker.len()..].split(|c: char| !c.is_ascii_digit()).next()?.parse::<i64>().ok())
        .max()
        .unwrap();
    assert_eq!(newest, SCHEMA_VERSION, "bump SCHEMA_VERSION with every new migration step");
}

#[test]
fn migration_30_creates_message_attachments_index() {
    let (store, _) = empty_session();
    let version: i64 = store.db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    let table: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='message_attachments')", [], |row| row.get(0)).unwrap();
    let index: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='message_attachments_session_id')", [], |row| row.get(0)).unwrap();
    assert!(table && index);
}

#[test]
fn last_response_backfills_old_schema_and_survives_reopen() {
    let dir = std::env::temp_dir().join(format!("pandacode-migration-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("legacy.db");
    {
        let legacy = Connection::open(&path).unwrap();
        legacy.execute_batch("CREATE TABLE projects(id TEXT PRIMARY KEY,name TEXT NOT NULL,path TEXT NOT NULL UNIQUE);
            CREATE TABLE sessions(id TEXT PRIMARY KEY,project_id TEXT NOT NULL,title TEXT NOT NULL,provider TEXT NOT NULL,model TEXT NOT NULL,mode TEXT NOT NULL,status TEXT NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL,archived INTEGER NOT NULL DEFAULT 0,resume_id TEXT);
            CREATE TABLE messages(id INTEGER PRIMARY KEY AUTOINCREMENT,session_id TEXT NOT NULL,role TEXT NOT NULL,content TEXT NOT NULL,created_at INTEGER NOT NULL);
            PRAGMA user_version=1;
            INSERT INTO projects VALUES ('project','Project','/tmp');
            INSERT INTO sessions VALUES ('answered','project','Old task','claude','sonnet','ask','idle',1000,999999,0,NULL);
            INSERT INTO sessions VALUES ('unanswered','project','Empty task','codex','default','ask','idle',1000,999999,0,NULL);
            INSERT INTO messages(session_id,role,content,created_at) VALUES
              ('answered','assistant','Latest response',6000),
              ('answered','assistant','Older response inserted later',5000),
              ('answered','assistant','',10000),
              ('unanswered','assistant','',10000),
              ('unanswered','user','A prompt',11000);").unwrap();
        for _ in 0..100 {
            legacy.execute("INSERT INTO messages(session_id,role,content,created_at) VALUES ('answered','tool','Later activity',12000)", []).unwrap();
        }
    }
    {
        let store = Store::open(&path).unwrap();
        assert!(store
            .messages("answered", None)
            .unwrap()
            .iter()
            .all(|m| m.role == "tool"));
        assert_eq!(
            store.session("answered").unwrap().last_response_at,
            Some(6000)
        );
        assert_eq!(store.session("unanswered").unwrap().last_response_at, None);
        assert_eq!(
            store
                .db
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        store.db.execute("INSERT INTO messages(session_id,role,content,created_at) VALUES ('answered','assistant','New response',15000)", []).unwrap();
        store.db.execute("INSERT INTO messages(session_id,role,content,created_at) VALUES ('answered','assistant','Older imported response',14000)", []).unwrap();
        assert_eq!(
            store.session("answered").unwrap().last_response_at,
            Some(15000)
        );
        // A reopened current schema must retain the recorded activity even if
        // old transcript rows have been pruned, rather than rerun a backfill.
        store
            .db
            .execute("DELETE FROM messages WHERE session_id='answered'", [])
            .unwrap();
    }
    {
        let reopened = Store::open(&path).unwrap();
        assert_eq!(
            reopened.session("answered").unwrap().last_response_at,
            Some(15000)
        );
        assert_eq!(
            reopened.session("unanswered").unwrap().last_response_at,
            None
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn all_approval_behaviors_persist_across_restart_and_harness_changes() {
    let dir = std::env::temp_dir().join(format!("pandacode-modes-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.db");
    let mut sessions = Vec::new();
    {
        let store = Store::open(&path).unwrap();
        let project = store.add_project(&dir).unwrap();
        for provider in [
            "claude",
            "codex",
            "kimi",
            "glm",
            "opencode",
            "antigravity",
            "grok",
            "mimo",
            "alibaba",
            "pi",
            "deepseek",
            "commandcode",
            "cline",
            "kilo",
            "goose",
            "omp",
            "github-copilot",
            "muse",
            "devin",
            "zcode",
            "hermes",
            "cursor",
        ] {
            for mode in ["ask", "auto", "plan", "full"] {
                let session = store
                    .create_session(&project.id, provider, "default", mode)
                    .unwrap();
                sessions.push((session.id, provider, mode));
            }
        }
    }
    {
        let store = Store::open(&path).unwrap();
        for (sid, provider, mode) in sessions {
            assert_eq!(store.session(&sid).unwrap().mode, mode);
            assert_eq!(
                store
                    .configure(&sid, provider, "other-model", None)
                    .unwrap()
                    .mode,
                mode
            );
            let next_provider = if provider == "codex" {
                "claude"
            } else {
                "codex"
            };
            assert_eq!(
                store
                    .configure(&sid, next_provider, "default", None)
                    .unwrap()
                    .mode,
                mode
            );
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn startup_recovery_uses_schema_advanced_by_another_connection() {
    let directory = std::env::temp_dir().join(format!("pandacode-recovery-version-{}", id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("store.sqlite");
    let store = Store::open(&path).unwrap();
    let project = store.add_project(&directory).unwrap();
    let task = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
    store.begin_task_turn(&task.id, "Work in progress").unwrap();
    let seed = |db: &Connection| db.execute_batch(r#"
        INSERT INTO messages(session_id,role,content,created_at,tool_id) SELECT id,'tool','{"type":"tool_activity","version":1,"status":"running"}',1,'tool' FROM sessions;
        INSERT INTO subagents(session_id,id,content,updated_at) SELECT id,'child','{"status":"waiting","tools":[{"status":"running"}]}',1 FROM sessions;"#).unwrap();
    seed(&store.db);
    drop(store);

    let reopened = Store::open_with_before_recovery(&path, || {
        Connection::open(&path).unwrap().execute_batch(
            &format!("BEGIN IMMEDIATE;
             DROP TRIGGER running_tools_insert;
             DROP TRIGGER running_subagents_insert;
             DELETE FROM running_tools; DELETE FROM running_subagents;
             PRAGMA user_version={};
             COMMIT;", SCHEMA_VERSION + 1),
        ).unwrap();
    }).unwrap();
    assert_eq!(reopened.session(&task.id).unwrap().status, "interrupted");
    assert!(!reopened.trackers_usable);
    let statuses = || -> (String, String, String) {
        reopened.db.query_row("SELECT json_extract(m.content,'$.status'),json_extract(s.content,'$.status'),json_extract(s.content,'$.tools[0].status') FROM messages m JOIN subagents s USING(session_id) WHERE m.tool_id='tool'", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap()
    };
    let finished = ("failed".into(), "stopped".into(), "failed".into());
    assert_eq!(statuses(), finished);
    reopened.db.execute_batch("DELETE FROM messages WHERE role='tool'; DELETE FROM subagents;").unwrap();
    seed(&reopened.db);
    reopened.finish_tools(&task.id).unwrap();
    reopened.finish_subagents(&task.id, "stopped").unwrap();
    assert_eq!(statuses(), finished);
    drop(reopened);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn newer_schema_sidebar_trigger_ranks_published_drafts_without_persistent_ddl() {
    let directory = std::env::temp_dir().join(format!("pandacode-sidebar-version-{}", id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("store.sqlite");
    let store = Store::open(&path).unwrap();
    let project = store.add_project(&directory).unwrap();
    let older = store.create_session(&project.id, "codex", "default", "ask").unwrap();
    store.db.execute_batch(&format!("UPDATE sessions SET sidebar_order=0; PRAGMA user_version={};", SCHEMA_VERSION + 1)).unwrap();
    let objects = |db: &Connection| {
        db.prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name").unwrap()
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?))).unwrap()
            .collect::<rusqlite::Result<Vec<_>>>().unwrap()
    };
    let original_objects = objects(&store.db);
    drop(store);

    let store = Store::open(&path).unwrap();
    let draft = store.create_session(&project.id, "codex", "default", "ask").unwrap();
    store.mark_draft(&draft.id).unwrap();
    store.message(&draft.id, "user", "Publish draft").unwrap();
    assert_eq!(store.session(&draft.id).unwrap().sidebar_order, Some(0));
    assert_eq!(store.session(&older.id).unwrap().sidebar_order, Some(1));
    assert_eq!(objects(&store.db), original_objects);
    drop(store);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn newer_schema_without_sidebar_order_skips_the_sidebar_trigger() {
    let path = std::env::temp_dir().join(format!("pandacode-sidebar-{}.sqlite", id()));
    let store = Store::open(&path).unwrap();
    store.db.execute_batch(
        &format!("DROP INDEX sessions_sidebar; ALTER TABLE sessions DROP COLUMN sidebar_order; PRAGMA user_version={};", SCHEMA_VERSION + 1),
    ).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    let has_temp_trigger: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_temp_master WHERE name='rank_published_draft')", [], |r| r.get(0),
    ).unwrap();
    assert!(!has_temp_trigger);
    drop(store);
    std::fs::remove_file(path).unwrap();
}

/// The Extended main branch used schema 27-32 for different migrations than
/// upstream 0.3.85. Reusing those version numbers must never strand user data
/// behind missing cloud, mirror or bot columns.
#[test]
fn upgrades_extended_v32_database_without_losing_tasks_or_bot_settings() {
    let dir = std::env::temp_dir().join(format!("pandacode-extended-v32-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("legacy.sqlite3");
    let session_id;
    {
        let store = Store::open(&path).unwrap();
        restore_legacy_fixture_lineage(&store.db);
        let project = store.add_project(&dir).unwrap();
        let session = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
        store.message(&session.id, "user", "Keep this task").unwrap();
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at,mcp)
             VALUES('legacy-bot','Keep this bot',?1,'claude','sonnet','auto',1,1,'[\"trusted-server\"]')",
            [&project.id],
        ).unwrap();
        // Reconstruct the columns/tables absent from Extended schema 32,
        // preserving real task and bot records while changing only schema.
        for index in V38_SCHEMA_INDEXES.into_iter().chain(V38_BOT_INDEXES) {
            store.db.execute_batch(&format!("DROP INDEX IF EXISTS {index}")).unwrap();
        }
        store.db.execute_batch("
            DROP TRIGGER extended_channel_council_required_request_insert;
            DROP TRIGGER extended_channel_council_required_link_insert;
            DROP TRIGGER extended_channel_council_required_delivery_insert;
            DROP TABLE extended_channel_council_terminal_receipts;
            DROP TABLE extended_channel_council_required_deliveries;
            DROP TABLE extended_channel_council_required_posts;
            DROP TABLE extended_channel_council_followups;
            DROP TABLE extended_channel_council_acceptances;
            DROP TABLE extended_channel_council_deliveries;
            DROP TABLE extended_channel_council_requests;
            DROP TABLE extended_bot_channel_history_overrides;
            DROP TABLE extended_bot_channel_results;
            DROP TABLE extended_bot_direct_routes;
            DROP TABLE extended_bot_channel_actions;
            DROP TABLE bot_shared_channel_deliveries;
            DROP TABLE bot_shared_channel_messages;
            DROP TABLE bot_shared_channel_members;
            DROP TABLE bot_shared_channels;
            DROP TABLE bot_messages;
            ALTER TABLE bots DROP COLUMN skills;
            DROP TRIGGER IF EXISTS temp.local_provider_requires_local_task;
            ALTER TABLE sessions DROP COLUMN cloud;
            ALTER TABLE sessions DROP COLUMN remote_backfill_base;
            PRAGMA user_version=32;
        ").unwrap();
        session_id = session.id;
    }
    {
        let store = Store::open(&path).unwrap();
        assert_eq!(store.session(&session_id).unwrap().id, session_id);
        assert!(store.sessions().unwrap().iter().any(|s| s.id == session_id),
            "sidebar and Schedules must load legacy tasks");
        assert!(crate::schedules::list(&store, None).unwrap().is_empty());
        let has_column = |table: &str, name: &str| -> bool {
            store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
                params![table, name],
                |row| row.get(0),
            ).unwrap()
        };
        for column in ["cloud", "remote_backfill_base"] {
            assert!(has_column("sessions", column), "missing sessions.{column}");
        }
        assert!(has_column("bots", "skills"), "missing bots.skills");
        let retained: (String, String, String) = store.db.query_row(
            "SELECT name,mcp,skills FROM bots WHERE id='legacy-bot'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(retained, (
            "Keep this bot".into(), "[\"trusted-server\"]".into(), "[]".into()
        ));
        let shared: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='bot_shared_channels')",
            [],
            |row| row.get(0),
        ).unwrap();
        assert!(shared, "new upstream bot tables must be created");
        let version: i64 = store.db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }
    // The schema reconciliation must not need to run again on next start.
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.session(&session_id).unwrap().id, session_id);
    drop(reopened);
    std::fs::remove_dir_all(dir).unwrap();
}


#[test]
fn upgrade_v45_adds_empty_continuation_queue_without_reclassifying_schedules() {
    let dir = std::env::temp_dir().join(format!("pandacode-continuation-migration-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("store.db");
    let store = Store::open(&path).unwrap();
    restore_legacy_fixture_lineage(&store.db);
    let project = store.add_project(&dir).unwrap();
    let session = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
    store.db.execute(
        "INSERT INTO task_schedules(id,session_id,title,prompt,kind,interval_minutes,next_run_at,created_by,saved_remotely,created_at,updated_at)
         VALUES('v45-local',?1,'Local','Keep local','interval',20,500,'user',0,1,1)",
        [&session.id],
    ).unwrap();
    store.db.execute_batch(
        "DROP TABLE sa_coordinator_continuations; PRAGMA user_version=45;",
    ).unwrap();
    drop(store);

    for _ in 0..2 {
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
        assert_eq!(reopened.session(&session.id).unwrap().id, session.id);
        assert_eq!(reopened.db.query_row("SELECT COUNT(*) FROM sa_coordinator_continuations", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(reopened.db.query_row("SELECT saved_remotely FROM task_schedules WHERE id='v45-local'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
    std::fs::remove_dir_all(dir).unwrap();
}


#[test]
fn upgrade_v46_adds_inert_plan_storage_preserving_continuation_reservations() {
    let dir = std::env::temp_dir().join(format!("pandacode-approved-plan-migration-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("store.db");
    let store = Store::open(&path).unwrap();
    restore_legacy_fixture_lineage(&store.db);
    let project = store.add_project(&dir).unwrap();
    let pending_session = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
    let claimed_coordinator = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
    let claimed_worker = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();

    store.db.execute(
        "INSERT INTO sa_orchestrations
          (id,name,coordinator_bot_id,worker_bot_id,project_id,enabled,policy_revision,created_at,updated_at)
         VALUES('v46-team','Migration team','router','worker',?1,1,1,1,1)",
        [&project.id],
    ).unwrap();
    for (ticket, coordinator, status) in [
        ("v46-pending", "v46-pending-coordinator", "queued"),
        ("v46-claimed", "v46-claimed-coordinator", "waiting_approval"),
    ] {
        store.db.execute(
            "INSERT INTO sa_tickets(id,orchestration_id,request_key,objective,actor,source,project_id,
               worker_bot_id,policy_revision,state,revision,original_admission_assignment_id,evidence,created_at,updated_at)
             VALUES(?1,'v46-team',?1,'Read checkout','local-user','manual',?2,'worker',1,?3,2,?4,'Advice',1,1)",
            rusqlite::params![ticket,project.id,status,coordinator],
        ).unwrap();
    }
    for (assignment,ticket,role,session,attempt) in [
        ("v46-pending-coordinator", "v46-pending", "router", pending_session.id, 1),
        ("v46-claimed-coordinator", "v46-claimed", "router", claimed_coordinator.id, 1),
        ("v46-claimed-worker", "v46-claimed", "worker", claimed_worker.id, 2),
    ] {
        store.db.execute(
            "INSERT INTO sa_assignments(id,ticket_id,bot_id,session_id,state,attempt,result,created_at,updated_at)
             VALUES(?1,?2,?3,?4,'finished',?5,'Advice',1,1)",
            rusqlite::params![assignment,ticket,role,session,attempt],
        ).unwrap();
    }
    store.db.execute_batch("
        INSERT INTO sa_coordinator_continuations
          (ticket_id,coordinator_assignment_id,worker_bot_id,mandate_digest,state,
           queued_revision,advice_digest,expires_at,worker_assignment_id)
        VALUES('v46-pending','v46-pending-coordinator','worker',printf('%064d',1),'pending',
                2,printf('%064d',2),400000,NULL),
              ('v46-claimed','v46-claimed-coordinator','worker',printf('%064d',1),'claimed',
                2,printf('%064d',3),400000,'v46-claimed-worker');
        DROP TABLE sa_approved_work_item_reservations;
        DROP TABLE sa_approved_work_item_plans;
        PRAGMA user_version=46;
    ").unwrap();

    type ContinuationSnapshot = (String, String, String, i64, String, i64, Option<String>);
    let snapshot = |db: &rusqlite::Connection| -> Vec<ContinuationSnapshot> {
        let mut query=db.prepare("SELECT ticket_id,state,coordinator_assignment_id,queued_revision,advice_digest,
                  expires_at,worker_assignment_id FROM sa_coordinator_continuations ORDER BY ticket_id").unwrap();
        let rows=query.query_map([],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    };
    let before=snapshot(&store.db);
    assert_eq!(before.len(),2);
    drop(store);

    for _ in 0..2 {
        let reopened=Store::open(&path).unwrap();
        assert_eq!(reopened.db.pragma_query_value(None,"user_version",|r|r.get::<_,i64>(0)).unwrap(),SCHEMA_VERSION);
        assert_eq!(snapshot(&reopened.db),before);
        for table in ["sa_approved_work_item_plans","sa_approved_work_item_reservations"] {
            assert_eq!(reopened.db.query_row(&format!("SELECT COUNT(*) FROM {table}"),[],|r|r.get::<_,i64>(0)).unwrap(),0);
        }
        assert!(reopened.db.execute("UPDATE sa_coordinator_continuations SET worker_bot_id='changed'
            WHERE ticket_id='v46-pending'",[]).is_err());
        let fk_violations:i64=reopened.db.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check",[],|r|r.get(0)).unwrap();
        assert_eq!(fk_violations,0);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn v47_adds_empty_terminal_receipt_storage_without_reopening_history() {
    let dir=std::env::temp_dir().join(format!("pandacode-channel-terminal-{}",id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path=dir.join("store.db");
    {
        let store=Store::open(&path).unwrap();
        restore_legacy_fixture_lineage(&store.db);
        store.db.execute_batch(
            "DROP TABLE extended_channel_council_terminal_receipts; PRAGMA user_version=47;"
        ).unwrap();
    }
    for _ in 0..2 {
        let store=Store::open(&path).unwrap();
        let version:i64=store.db.pragma_query_value(None,"user_version",|r|r.get(0)).unwrap();
        assert_eq!(version,SCHEMA_VERSION);
        let total:i64=store.db.query_row(
            "SELECT COUNT(*) FROM extended_channel_council_terminal_receipts",[],|r|r.get(0)
        ).unwrap();
        assert_eq!(total,0);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Repairing additive upstream trackers on the current schema must not replay schedule provenance.
#[test]
fn current_tracker_repair_preserves_local_schedule_provenance() {
    let dir = std::env::temp_dir().join(format!("pandacode-extended-provenance-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("store.db");
    {
        let store = Store::open(&path).unwrap();
        let project = store.add_project(&dir).unwrap();
        let session = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
        store.db.execute(
            "INSERT INTO task_schedules(id,session_id,title,prompt,kind,interval_minutes,next_run_at,created_by,saved_remotely,created_at,updated_at)
             VALUES('local',?1,'Local','Keep local','interval',20,500,'user',0,1,1)",
            [&session.id],
        ).unwrap();
        store.db.execute_batch("DROP TRIGGER running_tools_insert;").unwrap();
    }
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
    assert_eq!(reopened.db.query_row("SELECT saved_remotely FROM task_schedules WHERE id='local'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert!(reopened.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND name='running_tools_insert')", [], |r| r.get::<_, bool>(0)).unwrap());
    drop(reopened);
    std::fs::remove_dir_all(dir).unwrap();
}


/// An opener that read an old version before waiting for the write lock
/// must not replay provenance after another opener has completed v45.
#[test]
fn stale_migration_attempt_does_not_reclassify_current_schedules() {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    store.db.execute_batch("INSERT INTO projects(id,name,path) VALUES('p','Project','/tmp/project');").unwrap();
    let session = store.create_session("p", "claude", "sonnet", "ask").unwrap();
    for (id, creator, remote) in [("local", "user", 0), ("remote", "user", 1), ("agent", "agent", 0)] {
        store.db.execute(
            "INSERT INTO task_schedules(id,session_id,title,prompt,kind,interval_minutes,next_run_at,created_by,saved_remotely,created_at,updated_at)
             VALUES(?1,?2,'Keep','Keep','interval',20,500,?3,?4,1,1)",
            params![id, session.id, creator, remote],
        ).unwrap();
    }
    assert_eq!(Store::migrate(&store.db).unwrap(), SCHEMA_VERSION);
    let mark = |id: &str| -> i64 {
        store.db.query_row("SELECT saved_remotely FROM task_schedules WHERE id=?1", [id], |r| r.get(0)).unwrap()
    };
    assert_eq!((mark("local"), mark("remote"), mark("agent")), (0, 1, 0));
    assert_eq!(store.db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
}

/// Both historical layouts used overlapping version numbers. An upstream v38
/// store has trusted provenance but no SuperAgent tables; the Extended v44
/// store has SuperAgent state but no provenance column. Neither may lose data.
#[test]
fn reconciliation_upgrades_both_v38_and_v44_layouts_without_replaying_provenance() {
    for (legacy_version, extended, provenance_column) in [
        (37_i64, false, true), (38, false, true), (37, true, false), (38, true, false), (44, true, false),
        // A mixed installation might retain the column from upstream but
        // Extended did not maintain it. Fail closed on both Extended layouts.
        (37, true, true), (38, true, true), (44, true, true),
    ] {
        let dir = std::env::temp_dir().join(format!("pandacode-reconciled-v{legacy_version}-{}", id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.sqlite3");
        {
            let store = Store::open(&path).unwrap();
            restore_legacy_fixture_lineage(&store.db);
            let project = store.add_project(&dir).unwrap();
            let session = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
            store.message(&session.id, "user", "Keep this conversation").unwrap();
            for (id, creator, remote) in [("local", "user", 0), ("remote", "user", 1), ("agent", "agent", 0)] {
                store.db.execute(
                    "INSERT INTO task_schedules(id,session_id,title,prompt,kind,interval_minutes,next_run_at,created_by,saved_remotely,created_at,updated_at)
                     VALUES(?1,?2,'Keep','Keep','interval',20,500,?3,?4,1,1)",
                    params![id, session.id, creator, remote],
                ).unwrap();
            }
            if !extended {
                // Reconstruct the upstream layout: no SuperAgent tables or their triggers.
                let names: Vec<String> = {
                    let mut statement = store.db.prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name GLOB 'sa_*'").unwrap();
                    let names = statement.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
                    names
                };
                assert!(!names.is_empty());
                store.db.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
                for name in names {
                    store.db.execute_batch(&format!("DROP TABLE \"{}\";", name.replace('"', "\"\""))).unwrap();
                }
                store.db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
            } else {
                if !provenance_column {
                    store.db.execute_batch("ALTER TABLE task_schedules DROP COLUMN saved_remotely;").unwrap();
                }
                store.db.execute(
                    "INSERT INTO sa_orchestrations(id,name,coordinator_bot_id,worker_bot_id,project_id,created_at,updated_at)
                     VALUES('retained','Retained','coordinator','worker',?1,1,1)",
                    [&project.id],
                ).unwrap();
            }
            store.db.pragma_update(None, "user_version", legacy_version).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
        let provenance = |db: &Connection, id: &str| -> i64 {
            db.query_row("SELECT saved_remotely FROM task_schedules WHERE id=?1", [id], |r| r.get(0)).unwrap()
        };
        assert_eq!(provenance(&store.db, "local"), if extended { 1 } else { 0 });
        assert_eq!(provenance(&store.db, "remote"), 1);
        assert_eq!(provenance(&store.db, "agent"), 0);
        let retained: i64 = store.db.query_row("SELECT count(*) FROM sa_orchestrations WHERE id='retained' AND enabled=0", [], |r| r.get(0)).unwrap();
        assert_eq!(retained, if extended { 1 } else { 0 });
        for trigger in ["sa_project_lease_insert", "sa_project_lease_update", "sa_original_admission_assignment_immutable", "running_tools_insert"] {
            assert!(store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger' AND name=?1)", [trigger], |r| r.get::<_, bool>(0)).unwrap(), "missing {trigger}");
        }
        assert_eq!(store.db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
        assert!(!store.db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)", [], |r| r.get::<_, bool>(0)).unwrap());
        assert_eq!(store.db.query_row("SELECT count(*) FROM messages WHERE content='Keep this conversation'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        // A local save after migration must stay local on subsequent opens.
        store.db.execute("UPDATE task_schedules SET saved_remotely=0 WHERE id='local'", []).unwrap();
        drop(store);
        let reopened = Store::open(&path).unwrap();
        assert_eq!(provenance(&reopened.db, "local"), 0);
        assert_eq!(provenance(&reopened.db, "remote"), 1);
        assert_eq!(provenance(&reopened.db, "agent"), 0);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn nested_failure_preserves_outer_writes() {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    store.db.execute_batch("CREATE TABLE reconciliation_tx (id INTEGER PRIMARY KEY)").unwrap();
    store.in_transaction_immediate(|| {
        store.db.execute("INSERT INTO reconciliation_tx VALUES (1)", []).map_err(|e| e.to_string())?;
        let nested: Result<()> = store.in_transaction(|| {
            store.db.execute("INSERT INTO reconciliation_tx VALUES (2)", []).map_err(|e| e.to_string())?;
            Err("nested failure".into())
        });
        assert!(nested.is_err());
        assert!(!store.db.is_autocommit());
        store.db.execute("INSERT INTO reconciliation_tx VALUES (3)", []).map_err(|e| e.to_string())?;
        Ok(())
    }).unwrap();
    let count: i64 = store.db.query_row("SELECT count(*) FROM reconciliation_tx", [], |row| row.get(0)).unwrap();
    let sum: i64 = store.db.query_row("SELECT sum(id) FROM reconciliation_tx", [], |row| row.get(0)).unwrap();
    assert_eq!((count, sum), (2, 4));
}

#[test]
fn failed_top_level_transaction_rolls_back() {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    store.db.execute_batch("CREATE TABLE reconciliation_tx (id INTEGER PRIMARY KEY)").unwrap();
    let result: Result<()> = store.in_transaction_immediate(|| {
        store.db.execute("INSERT INTO reconciliation_tx VALUES (1)", []).map_err(|e| e.to_string())?;
        Err("failure".into())
    });
    assert!(result.is_err());
    assert!(store.db.is_autocommit());
    let count: i64 = store.db.query_row("SELECT count(*) FROM reconciliation_tx", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 0);
}

#[test]
fn recognized_unified_profiles_do_not_enter_legacy_startup_or_enable_wal() {
    for version in [49, 70] {
        let dir = std::env::temp_dir().join(format!("pandacode-lineage-{}", id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profile.db");
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("PRAGMA journal_mode=DELETE;").unwrap();
            db.execute_batch(
                "CREATE TABLE sa_team_versions(id TEXT PRIMARY KEY);
                 CREATE TABLE sa_team_version_members(version_id TEXT);
                 CREATE TABLE sa_council_requests(id TEXT PRIMARY KEY);
                 INSERT INTO sa_council_requests VALUES ('keep');",
            )
            .unwrap();
            db.pragma_update(None, "user_version", version).unwrap();
        }
        let bytes = std::fs::read(&path).unwrap();
        let result = Store::open_with_before_recovery(&path, || panic!("legacy recovery must not start"));
        assert!(matches!(result, Err(ref error) if error.contains("unified SuperAgent schema")));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let db = Connection::open(&path).unwrap();
        let actual: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(actual, version);
        let journal: String = db.pragma_query_value(None, "journal_mode", |row| row.get(0)).unwrap();
        assert_eq!(journal, "delete");
        drop(db);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}

#[test]
fn incomplete_or_colliding_unified_markers_are_rejected_before_wal() {
    for ddl in [
        "CREATE TABLE sa_team_versions(id TEXT);",
        "CREATE TABLE sa_team_version_members(id TEXT);",
        "CREATE VIEW sa_council_requests AS SELECT 1 AS id;",
        "CREATE TABLE SA_TEAM_VERSIONS(id TEXT);
         CREATE TABLE SA_TEAM_VERSION_MEMBERS(id TEXT);
         CREATE TABLE SA_COUNCIL_REQUESTS(id TEXT);",
    ] {
        let dir = std::env::temp_dir().join(format!("pandacode-mixed-lineage-{}", id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profile.db");
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("PRAGMA journal_mode=DELETE;
                CREATE TABLE evidence(id TEXT PRIMARY KEY);
                INSERT INTO evidence VALUES ('keep');
                PRAGMA user_version=49;").unwrap();
            db.execute_batch(ddl).unwrap();
        }
        let bytes = std::fs::read(&path).unwrap();
        let result = Store::open_with_before_recovery(&path, || panic!("legacy recovery must not start"));
        assert!(matches!(result, Err(ref error) if error.contains("unified SuperAgent schema")));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let db = Connection::open(&path).unwrap();
        assert_eq!(db.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0)).unwrap(), "delete");
        assert_eq!(db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), 49);
        assert_eq!(db.query_row("SELECT id FROM evidence", [], |r| r.get::<_, String>(0)).unwrap(), "keep");
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sa_tickets(id TEXT); CREATE TABLE sa_team_version_notes(id TEXT);").unwrap();
    require_reconciled_superagent_lineage(&db).unwrap();
}

#[test]
fn pre_team_grant_and_receipt_markers_are_rejected_before_startup_writes() {
    // These fixtures exercise the era before effect grants existed. Do not
    // seed them with the current effects schema, which already has that table.
    const LEGACY_RECEIPTS: &str = "
        CREATE TABLE sa_effect_receipts (
          ticket_id TEXT NOT NULL REFERENCES sa_tickets(id) ON DELETE RESTRICT,
          effect_key TEXT NOT NULL,
          payload_sha256 TEXT NOT NULL,
          state TEXT NOT NULL CHECK(state IN ('pending','uncertain','applied')),
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL,
          PRIMARY KEY(ticket_id,effect_key)
        );
        CREATE INDEX sa_effect_unresolved ON sa_effect_receipts(ticket_id,state)
          WHERE state!='applied';";

    let cases = [
        (44_i64, "CREATE TABLE sa_worker_write_grants(id TEXT);"),
        (44, "CREATE TABLE sa_team_roles(id TEXT);"),
        (45, "CREATE TABLE sa_check_run_results(id TEXT);"),
        (44, "CREATE VIEW SA_TEAM_ROLES AS SELECT 1 AS id;"),
        (45, "CREATE VIEW SA_CHECK_RUN_RESULTS AS SELECT 1 AS id;"),
        (45, "CREATE VIEW SA_WORKER_WRITE_RECEIPTS AS SELECT 1 AS id;"),
        (46, "CREATE TABLE sa_effect_grants(id TEXT);"),
        (47, "ALTER TABLE sa_effect_receipts ADD COLUMN uncertainty_reason TEXT;"),
        (47, "ALTER TABLE sa_effect_receipts ADD COLUMN readback_state TEXT;"),
        (47, "ALTER TABLE sa_effect_receipts ADD COLUMN remote_comment_id TEXT;"),
        (47, "ALTER TABLE sa_effect_receipts ADD COLUMN remote_comment_url TEXT;"),
        (47, "ALTER TABLE sa_effect_receipts ADD COLUMN remote_author_login TEXT;"),
        (49, "CREATE TABLE sa_council_finalizations(id TEXT);"),
        (49, "CREATE TABLE sa_ticket_team_snapshots(id TEXT);"),
        (49, "CREATE TABLE sa_source_repository_identity(id TEXT);"),
        (49, "CREATE TABLE sa_demand_plans(id TEXT);"),
        (49, "CREATE TABLE sa_work_items(id TEXT);"),
        (49, "CREATE TABLE sa_work_dependencies(id TEXT);"),
        (49, "CREATE TABLE sa_work_item_write_scopes(id TEXT);"),
        (49, "CREATE TABLE sa_demand_write_scopes(id TEXT);"),
        (49, "CREATE TABLE sa_work_item_evidence_receipts(id TEXT);"),
        (49, "CREATE TABLE sa_work_item_evidence_receipts_v66(id TEXT);"),
        (49, "CREATE TABLE sa_legacy_work_items_151(id TEXT);"),
        (49, "CREATE TABLE sa_auto_source_grants(id TEXT);"),
        (49, "CREATE TABLE sa_auto_intake(id TEXT);"),
        (49, "CREATE TABLE sa_auto_native_scopes(id TEXT);"),
        (49, "CREATE TABLE sa_subagent_policies(id TEXT);"),
        (49, "CREATE TABLE sa_subagent_nodes(id TEXT);"),
        (49, "CREATE TABLE sa_headless_retry_requests(id TEXT);"),
        (49, "CREATE TABLE sa_demand_test_grants(id TEXT);"),
        (49, "CREATE TABLE sa_demand_test_runs(id TEXT);"),
        (49, "CREATE TABLE sa_demand_test_attempts(id TEXT);"),
        (49, "CREATE TABLE sa_native_worker_test_receipts(id TEXT);"),
        (49, "CREATE TABLE sa_demand_archives(id TEXT);"),
        (70, "CREATE VIEW SA_TICKET_TEAM_SNAPSHOTS AS SELECT 1 AS id;"),
        (70, "CREATE VIEW SA_WORK_ITEMS AS SELECT 1 AS id;"),
        (70, "CREATE VIEW SA_AUTO_NATIVE_SCOPES AS SELECT 1 AS id;"),
    ];
    for mode in ["DELETE", "WAL"] {
        for (version, ddl) in cases {
            let dir = std::env::temp_dir().join(format!("pandacode-early-lineage-{}", id()));
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join("profile.db");
            {
                let db = Connection::open(&path).unwrap();
                db.execute_batch(&format!("PRAGMA journal_mode={mode};
                    CREATE TABLE sa_tickets(id TEXT PRIMARY KEY);
                    INSERT INTO sa_tickets VALUES ('keep');")).unwrap();
                db.execute_batch(LEGACY_RECEIPTS).unwrap();
                db.execute_batch("INSERT INTO sa_effect_receipts VALUES
                    ('keep','effect','digest','pending',1,1);").unwrap();
                db.execute_batch(ddl).unwrap();
                db.pragma_update(None, "user_version", version).unwrap();
            }
            let bytes = std::fs::read(&path).unwrap();
            let mut entries: Vec<_> = std::fs::read_dir(&dir).unwrap()
                .map(|entry| entry.unwrap().file_name()).collect();
            entries.sort();
            let result = Store::open_with_before_recovery(&path, || panic!("legacy recovery must not start"));
            assert!(matches!(result, Err(ref error) if error.contains("unified SuperAgent schema")),
                "expected incompatible profile rejection for {version} {mode}: {ddl}");
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            let mut after: Vec<_> = std::fs::read_dir(&dir).unwrap()
                .map(|entry| entry.unwrap().file_name()).collect();
            after.sort();
            assert_eq!(after, entries);
            {
                let db = Connection::open(&path).unwrap();
                assert_eq!(db.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0)).unwrap(), mode.to_ascii_lowercase());
                assert_eq!(db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), version);
                assert_eq!(db.query_row("SELECT state FROM sa_effect_receipts WHERE ticket_id='keep'", [], |r| r.get::<_, String>(0)).unwrap(), "pending");
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    // The ordinary legacy receipt table is shared and must not identify a
    // divergent lineage simply because an effect receipt exists.
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sa_tickets(id TEXT PRIMARY KEY);").unwrap();
    db.execute_batch(LEGACY_RECEIPTS).unwrap();
    for version in [43_i64, 44, 46, 47, 49] {
        db.pragma_update(None, "user_version", version).unwrap();
        require_reconciled_superagent_lineage(&db).unwrap();
    }
}

#[test]
fn an_official_v70_shaped_profile_reopens_without_discarding_superagent_history() {
    let dir = std::env::temp_dir().join(format!("pandacode-v70-reconciliation-{}", id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("profile.db");
    let project_id;
    let task_id;
    {
        let store = Store::open(&path).unwrap();
        let project = store.add_project(&dir).unwrap();
        let task = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        project_id = project.id;
        task_id = task.id;
        store.db.execute(
            "INSERT INTO sa_orchestrations(id,name,coordinator_bot_id,worker_bot_id,
               project_id,enabled,policy_revision,created_at,updated_at)
             VALUES('reconciliation-team','Preserved Team','coordinator','worker',?1,0,1,1,1)",
            [&project_id],
        ).unwrap();
        store.db.execute(
            "INSERT INTO sa_tickets(id,orchestration_id,request_key,objective,actor,source,
               project_id,worker_bot_id,policy_revision,state,revision,created_at,updated_at)
             VALUES('reconciliation-ticket','reconciliation-team','reconciliation-request',
               'Preserve native history','local-user','manual',?1,'worker',1,'completed',1,1,1)",
            [&project_id],
        ).unwrap();
        store.db.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES('reconciliation-ticket','fixture','historical receipt',1)",
            [],
        ).unwrap();
        // Exercise the official schema lineage rather than the already-stamped
        // reconciled profile. This is a shaped fixture, not an old executable.
        store.db.execute_batch(
            "DROP TABLE IF EXISTS pandacode_reconciled_schema; PRAGMA user_version=70;"
        ).unwrap();
    }
    for _ in 0..2 {
        let store = Store::open(&path).expect("known v70 profile must reopen");
        assert_eq!(
            store.db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(store.session(&task_id).unwrap().project_id, project_id);
        assert_eq!(
            store.db.query_row(
                "SELECT detail FROM sa_audit WHERE ticket_id='reconciliation-ticket' AND kind='fixture'",
                [], |r| r.get::<_, String>(0)
            ).unwrap(),
            "historical receipt"
        );
        assert_eq!(
            store.db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(),
            "ok"
        );
        let violations: i64 = store.db.query_row(
            "SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0)
        ).unwrap();
        assert_eq!(violations, 0);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
