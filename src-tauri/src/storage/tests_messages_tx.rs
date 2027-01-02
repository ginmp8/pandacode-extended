//! Error dismissal transactions and strict reads of saved message and usage data.
use super::super::tests_sessions::empty_session;
use super::super::*;

/// Two error rows in `sid`, by id.
fn two_errors(store: &Store, sid: &str) -> [i64; 2] {
    store.message(sid, "error", "first").unwrap();
    store.message(sid, "error", "second").unwrap();
    let ids: Vec<i64> = store.messages(sid, None).unwrap().iter().filter(|m| m.role == "error").map(|m| m.id).collect();
    ids.try_into().unwrap()
}

fn error_count(store: &Store, sid: &str) -> i64 {
    store.db.query_row("SELECT COUNT(*) FROM messages WHERE session_id=?1 AND role='error'", [sid], |row| row.get(0)).unwrap()
}

#[test]
fn dismissing_errors_nests_as_a_savepoint_in_an_open_transaction() {
    let (store, task) = empty_session();
    let [first, second] = two_errors(&store, &task.id);
    store.db.execute_batch("BEGIN").unwrap();
    store.db.execute("UPDATE sessions SET title='Outer write' WHERE id=?1", [&task.id]).unwrap();
    // The second delete fails after the first already ran.
    store
        .db
        .execute_batch(&format!(
            "CREATE TEMP TRIGGER fail_dismiss BEFORE DELETE ON main.messages WHEN OLD.id={second}
             BEGIN SELECT RAISE(ABORT,'injected failure'); END;"
        ))
        .unwrap();
    let error = store.dismiss_error_messages(&task.id, &[first, second]).unwrap_err();
    assert!(error.contains("injected failure"), "{error}");
    assert!(!store.db.is_autocommit(), "only the savepoint rolled back; the caller's transaction is open");
    assert_eq!(error_count(&store, &task.id), 2, "the first delete was rolled back with its savepoint");

    store.db.execute_batch("DROP TRIGGER temp.fail_dismiss").unwrap();
    assert_eq!(store.dismiss_error_messages(&task.id, &[first, second]).unwrap(), 2);
    assert!(!store.db.is_autocommit(), "a nested success leaves the caller to commit");
    store.db.execute_batch("COMMIT").unwrap();
    assert_eq!(error_count(&store, &task.id), 0);
    let title: String = store.db.query_row("SELECT title FROM sessions WHERE id=?1", [&task.id], |row| row.get(0)).unwrap();
    assert_eq!(title, "Outer write", "the caller's earlier write survived the failed savepoint");
}

/// A temporary directory, removed when dropped.
struct TempDir(std::path::PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn dismissing_errors_under_another_writer_fails_busy_without_writing() {
    let directory = TempDir(std::env::temp_dir().join(format!("pandacode-dismiss-busy-{}", id())));
    std::fs::create_dir_all(&directory.0).unwrap();
    let path = directory.0.join("store.db");
    let store = Store::open(&path).unwrap();
    let project = store.add_project(&std::env::temp_dir()).unwrap();
    let task = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
    let errors = two_errors(&store, &task.id);
    store.db.busy_timeout(std::time::Duration::from_millis(50)).unwrap();

    let writer = rusqlite::Connection::open(&path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    let error = store.dismiss_error_messages(&task.id, &errors).unwrap_err();
    assert!(error.contains("locked") || error.contains("busy"), "{error}");
    assert!(started.elapsed() >= std::time::Duration::from_millis(40), "it waited for the busy timeout");
    assert!(store.db.is_autocommit(), "the failed BEGIN IMMEDIATE left no transaction open");
    writer.execute_batch("ROLLBACK").unwrap();
    assert_eq!(error_count(&store, &task.id), 2, "nothing was written");

    assert_eq!(store.dismiss_error_messages(&task.id, &errors).unwrap(), 2, "it succeeds once the lock is free");
}

#[test]
fn dismissing_errors_waits_for_another_writer_then_acts_on_its_commit() {
    let directory = TempDir(std::env::temp_dir().join(format!("pandacode-dismiss-wait-{}", id())));
    std::fs::create_dir_all(&directory.0).unwrap();
    let path = directory.0.join("store.db");
    let mut store = Store::open(&path).unwrap();
    let project = store.add_project(&std::env::temp_dir()).unwrap();
    let task = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap();
    let [first, second] = two_errors(&store, &task.id);
    // The competing transaction commits only when this connection requests its write lock.
    let writer = rusqlite::Connection::open(&path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    writer.execute("DELETE FROM messages WHERE id=?1", [first]).unwrap();
    let third: i64 = writer
        .query_row("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'error','third',0) RETURNING id", [&task.id], |row| row.get(0))
        .unwrap();
    store.commit_writer_on_busy(writer);

    let result = store.dismiss_error_messages(&task.id, &[first, second, third]);
    assert_eq!(result, Ok(2), "it deleted the committed rows: the writer's insert, not its delete");
    assert!(store.db.is_autocommit());
    assert_eq!(error_count(&store, &task.id), 0);
}

/// Inserts a message row from raw SQL values, CHECK constraints off, and returns its id.
fn raw_message(store: &Store, sid: &str, role: &str, content: &str) -> i64 {
    store.db.execute_batch("PRAGMA ignore_check_constraints=ON").unwrap();
    let id: i64 = store
        .db
        .query_row(&format!("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,{role},{content},1) RETURNING id"), [sid], |row| row.get(0))
        .unwrap();
    store.db.execute_batch("PRAGMA ignore_check_constraints=OFF").unwrap();
    id
}

#[test]
fn full_message_reads_refuse_unreadable_bytes() {
    let (store, task) = empty_session();
    let blob = raw_message(&store, &task.id, "'user'", "CAST('Hello' AS BLOB)");
    assert_eq!(store.message_content(&task.id, blob).unwrap(), "Hello");
    let broken = raw_message(&store, &task.id, "'assistant'", "CAST(X'6869FF' AS TEXT)");
    let error = store.message_content(&task.id, broken).unwrap_err();
    assert!(error.contains("unreadable"), "{error}");
    let hidden = raw_message(&store, &task.id, "CAST(X'FF' AS TEXT)", "'private prompt'");
    let error = store.message_content(&task.id, hidden).unwrap_err();
    assert!(error.contains("unreadable"), "{error}");
    let tool = raw_message(&store, &task.id, "'tool'", "CAST(X'FF' AS TEXT)");
    assert!(store.message_content(&task.id, tool).unwrap_err().contains("Choose a saved"));
}

#[test]
fn prompt_activity_counts_every_prompt_under_a_label_when_unreadable() {
    let (store, task) = empty_session();
    for (id, provider) in [("bad-a", "X'FE'"), ("bad-b", "X'FF'")] {
        store.db.execute(&format!("INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at)
            VALUES('{id}',?1,'t',{provider},'m','ask','idle',1,1)"), [&task.project_id]).unwrap();
    }
    let hour = 3_600_000_i64;
    for (sid, at) in [(task.id.as_str(), 5 * hour), ("bad-a", 5 * hour), ("bad-b", 5 * hour + 1), (task.id.as_str(), 6 * hour)] {
        store.db.execute("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'user','p',?2)", params![sid, at]).unwrap();
    }
    // A REAL creation time still names its hour.
    store.db.execute("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'user','p',?2)", params![task.id, 6.0 * hour as f64 + 0.5]).unwrap();
    let mut activity = store.prompt_activity(0).unwrap();
    activity.sort();
    assert_eq!(activity, [(5, "claude".to_string(), 1), (5, "unavailable".to_string(), 2), (6, "claude".to_string(), 2)]);
}

#[test]
fn usage_links_fail_rather_than_undercount() {
    let (store, task) = empty_session();
    store.resume(&task.id, "healthy").unwrap();
    assert_eq!(store.usage_links(&task.id).unwrap(), ["healthy"]);
    store.db.execute("INSERT INTO task_usage_links(session_id,harness_id,created_at) VALUES(?1,CAST(X'FF' AS TEXT),1)", [&task.id]).unwrap();
    let error = store.usage_links(&task.id).unwrap_err();
    assert!(error.contains("unreadable"), "{error}");
}

#[test]
fn unreadable_tool_record_keeps_its_pagination_position() {
    let (store, task) = empty_session();
    let healthy = raw_message(&store, &task.id, "'tool'", "'shot healthy'");
    let damaged = raw_message(&store, &task.id, "'tool'", "CAST(X'73686F74FF' AS TEXT)");
    let rows = store.tool_records_containing(&task.id, "shot", None, 1).unwrap();
    assert_eq!(rows, [(damaged, String::new())]);
    let next = store.tool_records_containing(&task.id, "shot", Some(damaged), 1).unwrap();
    assert_eq!(next, [(healthy, "shot healthy".to_owned())]);
}
