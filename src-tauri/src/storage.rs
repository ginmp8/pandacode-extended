use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub fn id() -> String {
    Uuid::new_v4().to_string()
}

pub fn valid_permission_mode(mode: &str) -> bool {
    matches!(mode, "ask" | "auto" | "review" | "plan" | "full")
}

// Only new user tasks use this default. Persisted tasks always retain their
// selected mode, including restrictive modes chosen before this default changed.
pub const DEFAULT_PERMISSION_MODE: &str = "full";


#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    /// When the project was added, as an increasing number (its rowid): the sidebar's Added sort.
    pub added_order: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextUsage {
    pub used_tokens: u64,
    pub context_window: Option<u64>,
}
impl ContextUsage {
    // Far above current model limits, while preventing malformed provider data
    // from overflowing SQLite integers or making the frontend's meter unusable.
    const MAX_TOKENS: u64 = 1_000_000_000;

    pub fn from_value(value: &serde_json::Value) -> Option<Self> {
        let usage = Self {
            used_tokens: value.get("usedTokens")?.as_u64()?,
            context_window: match value.get("contextWindow") {
                None | Some(serde_json::Value::Null) => None,
                Some(value) => Some(value.as_u64()?),
            },
        };
        usage.is_valid().then_some(usage)
    }

    fn is_valid(&self) -> bool {
        self.used_tokens <= Self::MAX_TOKENS
            && self
                .context_window
                .is_none_or(|window| window > 0 && window <= Self::MAX_TOKENS)
    }
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub provider: String,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub context_usage: Option<ContextUsage>,
    pub mode: String,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// Unix milliseconds of the latest saved nonempty assistant response.
    pub last_response_at: Option<i64>,
    /// Latest saved user prompt; independent of agent responses and metadata edits.
    pub last_prompt_at: Option<i64>,
    pub archived: bool,
    /// Sidebar preferences never change task activity or execution state.
    pub pinned: bool,
    pub sidebar_order: Option<i64>,
    /// Opened from New task but not yet sent a prompt: hidden from task lists
    /// and discarded if left empty. The first saved prompt publishes it.
    pub draft: bool,
    /// When the account hit a usage limit during this task's last run, if it did.
    pub limited_at: Option<i64>,
    /// When that limit resets, if the harness reported it.
    pub limited_until: Option<i64>,
    pub resume_at_reset: bool,
    pub resume_id: Option<String>,
    /// Checkout owned by this task; the project continues to identify its repository.
    pub worktree_path: Option<String>,
    /// Branch created for that checkout, kept so chips and recreation need no Git call.
    pub worktree_branch: Option<String>,
    pub task_stage: String,
    pub task_description: String,
    pub completed_at: Option<i64>,
    pub goal_state: Option<crate::goal_state::GoalState>,
    pub codex_settings: Option<serde_json::Value>,
    /// GitHub work linked to this task; at most one issue and one pull request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<TaskLink>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<TaskLink>,
    /// A mirror of a task that runs on another computer (docs/remote-access.md).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_device: Option<RemoteDevice>,
    /// A task whose agent runs on a cloud machine (docs/cloud-agents.md):
    /// `{provider, label, machine, stage, detail}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloud: Option<serde_json::Value>,
}
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RemoteDevice {
    pub id: String,
    pub name: String,
}
#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskLink {
    pub kind: String,
    pub number: i64,
    pub url: String,
    pub title: String,
    pub state: String,
    pub checked_at: i64,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: i64,
    pub session_id: String,
    pub role: String,
    pub content: String,
    pub created_at: i64,
    /// Measured duration of the turn initiated by this user message.
    pub turn_duration_ms: Option<i64>,
    /// The saved response author, resolved independently of the visible page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_changes: Option<crate::turn_changes::TurnChanges>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordination_kind: Option<crate::architect::internal_turns::CoordinationKind>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessagePage {
    pub messages: Vec<Message>,
    pub has_older: bool,
}

pub struct Store {
    pub db: Connection,
    pub path: PathBuf,
    /// Tasks this open marked `restart_interrupted` (running or waiting when the previous
    /// process ended, and not stopped by the user). The crash notice reads it.
    pub restart_interrupted: usize,
    model_audit_usable: bool,
}
pub(crate) mod model_audit;
mod messages;
mod sessions;
use sessions::rank_published_drafts;

pub(crate) fn resolve_workspace_root(project_path: PathBuf, worktree: Option<PathBuf>) -> Result<PathBuf> {
    let is_worktree = worktree.is_some();
    let kind = if is_worktree { "Worktree" } else { "Project" };
    let path = worktree
        .unwrap_or(project_path)
        .canonicalize()
        .map_err(|e| format!("{kind} folder is unavailable: {e}"))?;
    if !path.is_dir() {
        return Err(format!("{kind} folder is unavailable."));
    }
    if is_worktree && !path.join(".git").is_file() {
        return Err("Worktree checkout is unavailable. Its Git metadata is missing.".into());
    }
    Ok(path)
}
mod sql;
mod subagents;
#[cfg(test)]
mod tests_messages;
#[cfg(test)]
mod tests_sessions;
type Result<T> = std::result::Result<T, String>;

// Transaction helpers from upstream storage/helpers.rs. Keep the Extended schema and
// migration code intact until the complete storage split can be reconciled.
/// Detects when SQLite itself rolled back an active transaction (I/O, disk full, or
/// `RAISE(ROLLBACK)`), so best-effort batch loops stop instead of committing later rows
/// in autocommit mode.
pub(crate) struct RollbackGuard<'a> {
    db: &'a Connection,
    in_tx: bool,
}

impl<'a> RollbackGuard<'a> {
    pub(crate) fn new(db: &'a Connection) -> Self {
        Self { db, in_tx: !db.is_autocommit() }
    }
    pub(crate) fn rolled_back(&self) -> bool {
        self.in_tx && self.db.is_autocommit()
    }
}

/// Runs `work` inside a SQLite savepoint named `name`, rolling back only the savepoint on
/// error or failed `RELEASE`. If cleanup itself fails, logs it; falls back to a full
/// `ROLLBACK` only when `standalone` (the savepoint opened the transaction), never silently
/// putting a caller's outer transaction into autocommit mode.
pub(crate) fn run_savepoint<T, E: std::fmt::Display>(
    db: &Connection,
    name: &str,
    work: impl FnOnce() -> std::result::Result<T, E>,
    map_sqlite: impl Fn(rusqlite::Error) -> E,
) -> std::result::Result<T, E> {
    let standalone = db.is_autocommit();
    let identifier = format!("\"{}\"", name.replace('"', "\"\""));
    db.execute_batch(&format!("SAVEPOINT {identifier}")).map_err(&map_sqlite)?;
    // Identically named savepoints nest; ROLLBACK TO / RELEASE target the innermost one.
    let release = format!("RELEASE SAVEPOINT {identifier}");
    let result = work().and_then(|value| {
        db.execute_batch(&release).map_err(&map_sqlite)?;
        Ok(value)
    });
    if result.is_err() && !db.is_autocommit() {
        let cleanup = format!("ROLLBACK TO SAVEPOINT {identifier}; {release}");
        if let Err(error) = db.execute_batch(&cleanup) {
            eprintln!("Rolling back savepoint {name}: {error}");
            if standalone && !db.is_autocommit() {
                if let Err(error) = db.execute_batch("ROLLBACK") {
                    eprintln!("Rolling back transaction opened by savepoint {name}: {error}");
                }
            }
        }
    }
    result
}

/// Error from `Store::try_in_transaction_immediate`: distinguishes failing to acquire the
/// immediate write lock (before `work` ever ran) from any other error.
#[derive(Debug)]
pub(crate) enum ImmediateTxError {
    Busy(String),
    Other(String),
}

fn is_sqlite_lock_error(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

impl Store {
    /// Runs `work` in one (deferred) transaction, or in a savepoint inside the caller's when one
    /// is already open. Either way an error rolls back exactly what `work` wrote: standalone its
    /// own transaction, nested its savepoint, leaving the caller's earlier and later writes in
    /// the outer transaction (unless SQLite itself rolled that whole transaction back).
    pub(crate) fn in_transaction<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        self.run_in_transaction(rusqlite::TransactionBehavior::Deferred, work)
    }

    /// `in_transaction`, but a standalone transaction takes the write lock up front (`BEGIN
    /// IMMEDIATE`). Use it when `work` reads before it writes: under WAL a deferred transaction
    /// that read a snapshot and then tries to write after another connection committed fails at
    /// once with `SQLITE_BUSY_SNAPSHOT`, without waiting for the busy timeout.
    pub(crate) fn in_transaction_immediate<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<T> {
        self.run_in_transaction(rusqlite::TransactionBehavior::Immediate, work)
    }

    /// Runs an immediate transaction, but when starting a standalone transaction fails with
    /// `SQLITE_BUSY` or `SQLITE_LOCKED` (before `work` runs), returns `ImmediateTxError::Busy`.
    pub(crate) fn try_in_transaction_immediate<T>(
        &self,
        work: impl FnOnce() -> Result<T>,
    ) -> std::result::Result<T, ImmediateTxError> {
        if self.db.is_autocommit() {
            let transaction = rusqlite::Transaction::new_unchecked(
                &self.db,
                rusqlite::TransactionBehavior::Immediate,
            )
            .map_err(|e| {
                if is_sqlite_lock_error(&e) {
                    ImmediateTxError::Busy(e.to_string())
                } else {
                    ImmediateTxError::Other(e.to_string())
                }
            })?;
            let value = work().map_err(ImmediateTxError::Other)?;
            transaction
                .commit()
                .map_err(|e| ImmediateTxError::Other(e.to_string()))?;
            return Ok(value);
        }
        run_savepoint(&self.db, "pandacode_nested", work, |e| e.to_string())
            .map_err(ImmediateTxError::Other)
    }

    fn run_in_transaction<T>(&self, behavior: rusqlite::TransactionBehavior, work: impl FnOnce() -> Result<T>) -> Result<T> {
        if self.db.is_autocommit() {
            let transaction = rusqlite::Transaction::new_unchecked(&self.db, behavior).map_err(|e| e.to_string())?;
            let value = work()?;
            transaction.commit().map_err(|e| e.to_string())?;
            return Ok(value);
        }
        run_savepoint(&self.db, "pandacode_nested", work, |e| e.to_string())
    }
}
/// The newest `PRAGMA user_version`. Every migration step below must run for any
/// database older than this, so the guard reads this constant, never a literal.
pub const SCHEMA_VERSION: i64 = 38;
/// The error every lookup of a task that has no row returns.
pub(crate) const SESSION_NOT_FOUND: &str = "Conversation not found.";
/// A team snapshot's `status` parsed from its row, NULL for a corrupt snapshot.
macro_rules! team_status_sql {
    () => { "CASE WHEN json_valid(content,2) THEN json_extract(content,'$.status') END" };
}
/// Each team's `status` beside its snapshot (megabytes for a large team), so a listing reads it
/// without parsing JSON and a save makes SQLite parse nothing either: `save_team` writes it from
/// the value it already has. Created at every open, never by a migration, so `user_version` stays
/// put and 0.3.129 still opens the database. `status` is untyped so a backfilled non-text status
/// keeps its type and reads exactly as it does from the row.
///
/// The triggers keep it honest without parsing anything: any write to a snapshot (open-time
/// recovery, other modules' SQL, an older build after a rollback, since triggers live in the
/// schema) drops that team's entry, and `team_status` then parses the row. `save_team` puts the
/// entry back in the same savepoint. The index an unreleased build of this branch kept on the
/// parsed status is dropped: SQLite parsed the old and new snapshot on every save to maintain it.
const TEAM_STATUS_SCHEMA: &str = "DROP INDEX IF EXISTS architect_teams_status;
    CREATE TABLE IF NOT EXISTS architect_team_status(session_id TEXT PRIMARY KEY,status);
    CREATE TRIGGER IF NOT EXISTS architect_team_status_insert AFTER INSERT ON architect_teams
      BEGIN DELETE FROM architect_team_status WHERE session_id=NEW.session_id; END;
    CREATE TRIGGER IF NOT EXISTS architect_team_status_update AFTER UPDATE ON architect_teams
      BEGIN DELETE FROM architect_team_status WHERE session_id IN (OLD.session_id,NEW.session_id); END;
    CREATE TRIGGER IF NOT EXISTS architect_team_status_delete AFTER DELETE ON architect_teams
      BEGIN DELETE FROM architect_team_status WHERE session_id=OLD.session_id; END;";
const TEAM_STATUS_TRIGGERS: [&str; 3] = ["architect_team_status_insert", "architect_team_status_update", "architect_team_status_delete"];
/// Parses only the snapshots without an entry: none on a typical launch, the few teams the
/// restart just interrupted, or every team the first time (or after the triggers went missing).
pub(crate) const TEAM_STATUS_BACKFILL: &str = concat!("INSERT INTO architect_team_status(session_id,status) SELECT session_id,", team_status_sql!(),
    " FROM architect_teams t WHERE NOT EXISTS(SELECT 1 FROM architect_team_status s WHERE s.session_id=t.session_id AND s.status IS NOT NULL) ON CONFLICT(session_id) DO UPDATE SET status=excluded.status");
/// Interrupts the teams a quit left running or waiting. The side table picks them (entries are
/// complete once `TEAM_STATUS_BACKFILL` has run in the same transaction), and the parsed status
/// confirms each, so the rows changed are exactly those the snapshots alone would select.
macro_rules! interrupt_team_set {
    () => {
        "json_set(content,'$.status','interrupted','$.pendingTurn',NULL,'$.error','PandaCode restarted. Resume explicitly to continue.','$.generation',COALESCE(json_extract(content,'$.generation'),0)+1,'$.revision',COALESCE(json_extract(content,'$.revision'),0)+1"
    };
}
macro_rules! interrupt_teams {
    ($candidates:literal) => {
        // Pull unchanged elements as JSON so their types and number tokens survive recovery.
        concat!("UPDATE architect_teams SET content=CASE WHEN json_type(content,'$.workers')='array' THEN ",
            interrupt_team_set!(),
            ",'$.workers',json((SELECT json_group_array(CASE
                 WHEN type='object' AND json_extract(value,'$.status') IN ('running','waiting') THEN json(json_set(value,'$.status','stopped'))
                 ELSE json(content -> fullkey) END) FROM json_each(content,'$.workers')))) ELSE ",
            interrupt_team_set!(),
            ") END WHERE ", $candidates, "CASE WHEN json_valid(content,2) THEN json_extract(content,'$.status') END IN ('running','waiting');")
    };
}
const TEAM_RECOVERY: &str = interrupt_teams!("session_id IN (SELECT session_id FROM architect_team_status WHERE status IN ('running','waiting')) AND ");
const TEAM_STATUS_SAVED: &str = "SELECT status FROM architect_team_status WHERE session_id=?1";
const TEAM_STATUS_BY_ROW: &str = concat!("SELECT ", team_status_sql!(), " FROM architect_teams WHERE session_id=?1");
const TEAM_SAVE: &str = "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2) ON CONFLICT(session_id) DO UPDATE SET content=excluded.content";
const TEAM_STATUS_SAVE: &str = "INSERT INTO architect_team_status(session_id,status) VALUES(?1,?2) ON CONFLICT(session_id) DO UPDATE SET status=excluded.status";
/// Most error rows one dismiss call may remove; the same limit as `DISMISS_BATCH` in src/thread-errors.ts (keep the two equal).
pub const MAX_DISMISS_ERROR_IDS: usize = 500;

use sql::SIDEBAR_ORDER;


/// The ordinary page cache (8 MiB), restored after migration and repair.
const STEADY_CACHE: i64 = -8192;

pub(super) fn set_steady_storage_pragmas(db: &Connection) -> Result<()> {
    let cache = db.pragma_update(None, "cache_size", STEADY_CACHE);
    let temp_store = db.execute_batch("PRAGMA temp_store=MEMORY;");
    cache.and(temp_store).map_err(|error| error.to_string())
}

struct MigrationPragmasGuard<'db> {
    db: &'db Connection,
    restore_sidebar_trigger: bool,
}

impl Drop for MigrationPragmasGuard<'_> {
    fn drop(&mut self) {
        use std::io::Write as _;
        let pragmas = set_steady_storage_pragmas(self.db);
        let sidebar_trigger = if self.restore_sidebar_trigger {
            rank_published_drafts(self.db)
        } else {
            Ok(())
        };
        if let Err(error) = pragmas.and(sidebar_trigger) {
            let _ = writeln!(std::io::stderr(), "Restoring database storage settings: {error}");
        }
    }
}

/// Lets migration sorts spill to disk. The callback must finish any transaction it
/// starts before the guard restores the steady-state pragmas.
pub(crate) fn with_migration_pragmas<T>(
    db: &Connection,
    large_cache: bool,
    work: impl FnOnce() -> Result<T>,
) -> Result<T> {
    // Changing temp_store clears SQLite's TEMP schema. Bot startup may run after
    // the Store has installed the connection-local sidebar ranking trigger.
    let restore_sidebar_trigger = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema WHERE type='trigger' AND name='rank_published_draft')",
        [],
        |row| row.get(0),
    ).map_err(|error| error.to_string())?;
    let _guard = MigrationPragmasGuard { db, restore_sidebar_trigger };
    db.execute_batch("PRAGMA temp_store=FILE;").map_err(|error| error.to_string())?;
    if large_cache {
        db.execute_batch("PRAGMA cache_size=-65536;").map_err(|error| error.to_string())?;
    }
    work()
}


#[cfg(test)]
mod migration_pragma_tests {
    use super::*;

    fn scalar<T: rusqlite::types::FromSql>(db: &Connection, sql: &str) -> T {
        db.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn migration_pragmas_can_leave_the_work_cache_unchanged() {
        let db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "cache_size", -4096).unwrap();
        let temp_store = with_migration_pragmas(&db, false, || {
            assert_eq!(scalar::<i64>(&db, "PRAGMA cache_size"), -4096);
            Ok(scalar::<i64>(&db, "PRAGMA temp_store"))
        }).unwrap();
        assert_eq!(temp_store, 1);
        assert_eq!(scalar::<i64>(&db, "PRAGMA temp_store"), 2);
        assert_eq!(scalar::<i64>(&db, "PRAGMA cache_size"), -8192);
    }

    #[test]
    fn migration_pragmas_restore_the_sidebar_ranking_trigger() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let db = &store.db;
        rank_published_drafts(db).unwrap();
        for outcome in [Ok(()), Err("migration failed".to_owned())] {
            assert_eq!(with_migration_pragmas(db, true, || outcome.clone()), outcome);
            assert!(scalar::<bool>(db, "SELECT EXISTS(SELECT 1 FROM sqlite_temp_schema
                WHERE type='trigger' AND name='rank_published_draft')"));
        }
    }
}

fn settle_unfinished_tools(db: &Connection, sid: Option<&str>, notice: &str) -> Result<()> {
    db.execute("UPDATE messages SET content=json_set(content,'$.status','failed','$.output',
        COALESCE(json_extract(content,'$.output'),'') || ?2)
      WHERE role='tool' AND tool_id IS NOT NULL
        AND session_id IN (SELECT id FROM sessions WHERE id=?1 OR (?1 IS NULL AND status IN ('running','waiting')))
        AND CASE WHEN json_valid(content) THEN
          json_extract(content,'$.type')='tool_activity' AND json_extract(content,'$.version')=1
          AND json_extract(content,'$.status')='running' ELSE 0 END",
      params![sid, notice]).map_err(|e| e.to_string())?;
    Ok(())
}

macro_rules! settle_subagent_set {
    () => {
        // json_each.value coerces scalar numbers into SQLite integers or floats.
        // Fetch unchanged elements as JSON to keep wide integers and precise decimals.
        "UPDATE subagents SET content=CASE WHEN json_type(content,'$.tools')='array' THEN json_set(content,'$.status',?2,'$.updatedAt',?3,
        '$.tools',json((SELECT json_group_array(CASE
            WHEN type='object' AND json_extract(value,'$.status') IN ('running','waiting') THEN json(json_set(value,'$.status','failed'))
            ELSE json(content -> fullkey) END) FROM json_each(content,'$.tools'))))
        ELSE json_set(content,'$.status',?2,'$.updatedAt',?3) END,updated_at=?3 WHERE "
    };
}
fn settle_unfinished_subagents(db: &Connection, sid: Option<&str>, status: &str) -> Result<()> {
    const SQL: &str = concat!(settle_subagent_set!(), "(?1 IS NULL OR session_id=?1) AND CASE WHEN json_valid(content,2) THEN json_extract(content,'$.status') END IN ('running','waiting')");
    db.prepare_cached(SQL)
        .and_then(|mut statement| statement.execute(params![sid, status, now()]))
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// A subagent snapshot as saved in `subagents.content`, after checking its id.
pub(crate) fn serialize_subagent(activity: &crate::providers::SubagentActivity) -> Result<String> {
    if activity.id.is_empty() || activity.id.len() > 1024 {
        return Err("Subagent activity has an invalid ID.".into());
    }
    serde_json::to_string(activity).map_err(|error| error.to_string())
}

/// Stored paths canonicalized per launch lookup at most (`launch_project_at`).
/// Restore additive upstream query indexes without changing the Extended schema version.
/// A blocked optional index must not prevent the remaining indexes from being restored.
fn repair_hot_query_indexes(db: &Connection, version: i64) -> Result<()> {
    if version > SCHEMA_VERSION {
        return Ok(());
    }
    let guard = RollbackGuard::new(db);
    for statement in sql::HOT_QUERY_INDEXES.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        if let Err(error) = run_savepoint(db, "hot_query_index", || db.execute_batch(statement), std::convert::identity) {
            if guard.rolled_back() {
                return Err(error.to_string());
            }
            eprintln!("PandaCode: could not repair an optional query index: {error}");
        }
    }
    Ok(())
}

const LAUNCH_CANDIDATES: usize = 64;

/// Whether `column` holds the launch folder (?1, ?2) or a path ending in one of its names (?3..?6).
fn launch_path_match(column: &str) -> String {
    format!("({column} IN (?1,?2) OR substr({column},-length(?3))=?3 OR substr({column},-length(?4))=?4 OR substr({column},-length(?5))=?5 OR substr({column},-length(?6))=?6)")
}

/// `launch_project_at`'s task-worktree candidates: walks only the `sessions_worktree` partial
/// index (tasks with a worktree), never every task.
fn launch_worktrees_sql() -> String {
    format!("SELECT DISTINCT p.id,p.path,s.worktree_path FROM sessions s JOIN projects p ON p.id=s.project_id WHERE s.worktree_path IS NOT NULL AND {} ORDER BY s.worktree_path IN (?1,?2) DESC,p.id LIMIT {LAUNCH_CANDIDATES}", launch_path_match("s.worktree_path"))
}

/// `[as given, resolved, then each one's last component after a / and after a \]`: a stored
/// path that names this folder another way (`..`, a trailing `.`) still ends in one of those.
fn launch_path_patterns(cwd: &Path, resolved: &Path) -> [String; 6] {
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let suffix = |p: &Path, separator: char| {
        p.file_name().map_or_else(
            || text(p),
            |name| format!("{separator}{}", name.to_string_lossy()),
        )
    };
    [
        text(cwd),
        text(resolved),
        suffix(cwd, '/'),
        suffix(cwd, '\\'),
        suffix(resolved, '/'),
        suffix(resolved, '\\'),
    ]
}

impl Store {
    /// Launch lookups must never migrate or repair the database behind the live Store.
    pub(crate) fn open_read_only(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| e.to_string())?;
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        db.execute_batch("PRAGMA cache_size=-4096; PRAGMA temp_store=MEMORY;")
            .map_err(|e| e.to_string())?;
        let version: i64 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if version < SCHEMA_VERSION {
            return Err(format!("Database schema {version} is older than {SCHEMA_VERSION}; open PandaCode to migrate it."));
        }
        Ok(Self {
            db,
            path: path.into(),
            restart_interrupted: 0,
            model_audit_usable: false,
        })
    }

    /// A team's stored `status`; None without a team row, for a corrupt snapshot, or for a
    /// status that is not a string. Reads `architect_team_status`; a team without an entry there
    /// (written since by other SQL, or a database only ever opened read-only by this build, which
    /// may lack the table) parses its row as before.
    pub(crate) fn team_status(&self, sid: &str) -> Option<String> {
        let text = |value: rusqlite::types::ValueRef<'_>| value.as_str().ok().map(str::to_owned);
        let saved = self.db.prepare_cached(TEAM_STATUS_SAVED)
            .and_then(|mut query| query.query_row([sid], |row| row.get_ref(0).map(|value| (matches!(value, rusqlite::types::ValueRef::Null), text(value)))).optional());
        if let Ok(Some((false, status))) = saved {
            return status;
        }
        let parsed = self.db.prepare_cached(TEAM_STATUS_BY_ROW)
            .and_then(|mut query| query.query_row([sid], |row| row.get_ref(0).map(text)));
        parsed.ok().flatten()
    }

    /// Writes a team's snapshot and its `status` in one savepoint (a caller may already hold a
    /// transaction), so a listing never reads a status the snapshot does not have. SQLite parses
    /// no JSON here: the status comes from the value being saved.
    pub(crate) fn save_team(&self, sid: &str, content: &str, status: &str) -> Result<()> {
        self.db.execute_batch("SAVEPOINT team_save").map_err(|e| e.to_string())?;
        let written = self.db.prepare_cached(TEAM_SAVE).and_then(|mut query| query.execute(params![sid, content]))
            .and_then(|_| self.db.prepare_cached(TEAM_STATUS_SAVE)?.execute(params![sid, status]));
        let end = if written.is_ok() { "RELEASE team_save" } else { "ROLLBACK TO team_save; RELEASE team_save" };
        let ended = self.db.execute_batch(end);
        written.map_err(|e| e.to_string())?;
        ended.map_err(|e| e.to_string())
    }

    /// Creates the status table and its triggers and drops the old status index. Without all
    /// three triggers (first open by this build, or a migration that rebuilt `architect_teams`)
    /// the entries may be stale, so they are cleared for `TEAM_STATUS_BACKFILL` to rebuild.
    fn prepare_team_status(db: &mut Connection) -> Result<()> {
        let tx = db.transaction().map_err(|e| e.to_string())?;
        let triggers: i64 = tx.query_row("SELECT COUNT(*) FROM sqlite_schema WHERE type='trigger' AND tbl_name='architect_teams' AND name IN (?1,?2,?3)",
            TEAM_STATUS_TRIGGERS, |row| row.get(0)).map_err(|e| e.to_string())?;
        tx.execute_batch(TEAM_STATUS_SCHEMA).map_err(|e| e.to_string())?;
        if triggers != TEAM_STATUS_TRIGGERS.len() as i64 {
            tx.execute_batch("DELETE FROM architect_team_status").map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub(crate) fn launch_session_project(&self, sid: &str) -> Result<Option<(String, String)>> {
        self.db.query_row(
            "SELECT p.id,p.path FROM sessions s JOIN projects p ON p.id=s.project_id WHERE s.id=?1",
            [sid], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().map_err(|e| e.to_string())
    }

    /// The project a launch folder belongs to: a task worktree first, then a main checkout.
    /// SQL keeps only rows whose stored path is the folder or ends in its name (as given or
    /// with links resolved), so only those few candidates are canonicalized.
    pub(crate) fn launch_project_at(&self, cwd: &Path) -> Result<Option<(String, String)>> {
        let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
        let wanted = canonical(cwd);
        let [exact, resolved, a, b, c, d] = launch_path_patterns(cwd, &wanted);
        let matches = launch_path_match;
        let params = rusqlite::params![exact, resolved, a, b, c, d];
        let mut stmt = self.db.prepare(&launch_worktrees_sql()).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params, |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (id, path, worktree) = row.map_err(|e| e.to_string())?;
            if canonical(Path::new(&worktree)) == wanted {
                return Ok(Some((id, path)));
            }
        }
        let mut stmt = self.db.prepare(&format!("SELECT id,path FROM projects WHERE {} ORDER BY path IN (?1,?2) DESC,id LIMIT {LAUNCH_CANDIDATES}", matches("path"))).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params, |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (id, path) = row.map_err(|e| e.to_string())?;
            if canonical(Path::new(&path)) == wanted {
                return Ok(Some((id, path)));
            }
        }
        Ok(None)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let mut db = Connection::open(path).map_err(|e| e.to_string())?;
        db.set_prepared_statement_cache_capacity(256);
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL; PRAGMA mmap_size=0;
            CREATE TABLE IF NOT EXISTS projects(id TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL UNIQUE);
            CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
              title TEXT NOT NULL, provider TEXT NOT NULL, model TEXT NOT NULL, mode TEXT NOT NULL, status TEXT NOT NULL,
              created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived INTEGER NOT NULL DEFAULT 0, resume_id TEXT);
            CREATE TABLE IF NOT EXISTS messages(id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
              role TEXT NOT NULL, content TEXT NOT NULL, created_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS messages_session ON messages(session_id, id);
            CREATE INDEX IF NOT EXISTS messages_handoffs ON messages(session_id, id) WHERE role='handoff';").map_err(|e| e.to_string())?;
        set_steady_storage_pragmas(&db)?;
        let version: i64 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|e| e.to_string())?;
        if version < SCHEMA_VERSION {
            // One transactional backfill, using the existing session/message
            // index. Listing tasks subsequently reads only session metadata.
            let migration = db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            // Another app instance may have migrated while this one waited.
            let version: i64 = migration
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .map_err(|e| e.to_string())?;
            if version < 2 {
                migration.execute_batch("ALTER TABLE sessions ADD COLUMN last_response_at INTEGER;
                UPDATE sessions SET last_response_at=(
                  SELECT MAX(created_at) FROM messages
                  WHERE session_id=sessions.id AND role='assistant' AND content<>'');
                CREATE TRIGGER messages_record_response AFTER INSERT ON messages
                  WHEN NEW.role='assistant' AND NEW.content<>''
                  BEGIN
                    UPDATE sessions SET last_response_at=MAX(COALESCE(last_response_at,NEW.created_at),NEW.created_at)
                    WHERE id=NEW.session_id;
                  END;
                PRAGMA user_version=2;").map_err(|e| e.to_string())?;
            }
            if version < 3 {
                migration
                    .execute_batch(
                        "ALTER TABLE messages ADD COLUMN tool_id TEXT;
                  CREATE UNIQUE INDEX messages_tool ON messages(session_id,tool_id);
                  PRAGMA user_version=3;",
                    )
                    .map_err(|e| e.to_string())?;
            }
            if version < 4 {
                migration
                    .execute_batch("ALTER TABLE sessions ADD COLUMN worktree_path TEXT;")
                    .map_err(|e| e.to_string())?;
            }
            if version < 5 {
                Self::migrate_legacy_worktrees(&migration)?;
                migration
                    .pragma_update(None, "user_version", 5)
                    .map_err(|e| e.to_string())?;
            }
            if version < 6 {
                migration.execute_batch("ALTER TABLE messages ADD COLUMN turn_duration_ms INTEGER CHECK(turn_duration_ms >= 0);
                    PRAGMA user_version=6;").map_err(|e| e.to_string())?;
            }
            if version < 7 {
                migration.execute_batch("ALTER TABLE sessions ADD COLUMN reasoning_effort TEXT;
                    ALTER TABLE sessions ADD COLUMN context_used_tokens INTEGER CHECK(context_used_tokens >= 0 AND context_used_tokens <= 1000000000);
                    ALTER TABLE sessions ADD COLUMN context_window INTEGER CHECK(context_window > 0 AND context_window <= 1000000000);
                    PRAGMA user_version=7;").map_err(|e| e.to_string())?;
            }
            if version < 8 {
                migration.execute_batch("ALTER TABLE sessions ADD COLUMN task_stage TEXT NOT NULL DEFAULT 'pending' CHECK(task_stage IN ('pending','in_progress','review','completed'));
                    ALTER TABLE sessions ADD COLUMN task_description TEXT NOT NULL DEFAULT '';
                    ALTER TABLE sessions ADD COLUMN completed_at INTEGER;
                    UPDATE sessions SET task_stage=CASE
                      WHEN status IN ('running','waiting','interrupted','error') THEN 'in_progress'
                      WHEN EXISTS(SELECT 1 FROM messages WHERE session_id=sessions.id) THEN 'review'
                      ELSE 'pending' END,
                      task_description=COALESCE((SELECT substr(content,1,131072) FROM messages WHERE session_id=sessions.id AND role='user' ORDER BY id LIMIT 1),'');
                    CREATE INDEX sessions_completed_archive ON sessions(completed_at) WHERE archived=0 AND task_stage='completed';
                    PRAGMA user_version=8;").map_err(|e| e.to_string())?;
            }
            if version < 9 {
                migration
                    .execute_batch(
                        "CREATE TABLE subagents(
                    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                    id TEXT NOT NULL,content TEXT NOT NULL,updated_at INTEGER NOT NULL,
                    PRIMARY KEY(session_id,id));
                    CREATE INDEX subagents_session_updated ON subagents(session_id,updated_at DESC);
                    PRAGMA user_version=9;",
                    )
                    .map_err(|e| e.to_string())?;
            }
            if version < 10 {
                migration
                    .execute_batch(
                        "ALTER TABLE sessions ADD COLUMN goal_state TEXT;
                    ALTER TABLE sessions ADD COLUMN codex_settings TEXT;
                    PRAGMA user_version=10;",
                    )
                    .map_err(|e| e.to_string())?;
            }
            if version < 11 {
                migration.execute_batch("CREATE TABLE IF NOT EXISTS architect_teams(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,content TEXT NOT NULL);
                    CREATE TABLE IF NOT EXISTS architect_workers(parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,worker_id TEXT NOT NULL,session_id TEXT NOT NULL UNIQUE REFERENCES sessions(id) ON DELETE CASCADE,PRIMARY KEY(parent_session_id,worker_id));
                    CREATE INDEX IF NOT EXISTS architect_workers_parent ON architect_workers(parent_session_id);
                    CREATE TABLE IF NOT EXISTS architect_requests(parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,key TEXT NOT NULL,kind TEXT NOT NULL,content TEXT NOT NULL,worker_id TEXT NOT NULL,PRIMARY KEY(parent_session_id,key));
                    PRAGMA user_version=11;").map_err(|e|e.to_string())?;
            }
            if version < 12 {
                migration.execute_batch("CREATE TABLE IF NOT EXISTS architect_library(id INTEGER PRIMARY KEY CHECK(id=1),content TEXT NOT NULL CHECK(json_valid(content))); PRAGMA user_version=12;").map_err(|e|e.to_string())?;
            }
            if version < 13 {
                migration.execute_batch("CREATE TABLE IF NOT EXISTS turn_changes(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,message_id INTEGER NOT NULL UNIQUE REFERENCES messages(id) ON DELETE CASCADE,summary TEXT NOT NULL CHECK(json_valid(summary)),created_at INTEGER NOT NULL,diff_bytes INTEGER NOT NULL DEFAULT 0); CREATE INDEX IF NOT EXISTS turn_changes_session ON turn_changes(session_id,message_id); CREATE INDEX IF NOT EXISTS turn_changes_retained ON turn_changes(created_at,id) WHERE diff_bytes>0; CREATE TABLE IF NOT EXISTS turn_change_files(change_id TEXT NOT NULL REFERENCES turn_changes(id) ON DELETE CASCADE,path TEXT NOT NULL,detail TEXT NOT NULL CHECK(json_valid(detail)),PRIMARY KEY(change_id,path)); PRAGMA user_version=13;").map_err(|e|e.to_string())?;
            }
            if version < 14 {
                migration.execute_batch("CREATE TABLE IF NOT EXISTS context_recovery(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,through_message_id INTEGER NOT NULL); PRAGMA user_version=14;").map_err(|e|e.to_string())?;
                migration.execute("INSERT INTO context_recovery(session_id,through_message_id) SELECT s.id,MAX(m.id) FROM sessions s JOIN messages m ON m.session_id=s.id WHERE m.role IN ('user','assistant') AND m.content<>'' AND EXISTS(SELECT 1 FROM messages notice WHERE notice.session_id=s.id AND notice.role='system' AND notice.content=?1) GROUP BY s.id ON CONFLICT(session_id) DO UPDATE SET through_message_id=MAX(through_message_id,excluded.through_message_id)", [crate::context_recovery::LEGACY_NOTICE]).map_err(|e|e.to_string())?;
            }
            if version < 15 {
                migration.execute_batch("CREATE TABLE IF NOT EXISTS moodboards(id TEXT PRIMARY KEY,project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,name TEXT NOT NULL,created_at INTEGER NOT NULL,updated_at INTEGER NOT NULL); CREATE INDEX IF NOT EXISTS moodboards_project ON moodboards(project_id,updated_at); CREATE TABLE IF NOT EXISTS moodboard_images(id TEXT PRIMARY KEY,board_id TEXT NOT NULL REFERENCES moodboards(id) ON DELETE CASCADE,name TEXT NOT NULL,caption TEXT NOT NULL DEFAULT '',mime_type TEXT NOT NULL,width INTEGER NOT NULL,height INTEGER NOT NULL,original BLOB NOT NULL,thumbnail BLOB NOT NULL,agent_image BLOB NOT NULL,created_at INTEGER NOT NULL); CREATE INDEX IF NOT EXISTS moodboard_images_board ON moodboard_images(board_id,created_at); PRAGMA user_version=15;").map_err(|e|e.to_string())?;
            }
            if version < 16 {
                migration.execute_batch("CREATE TABLE IF NOT EXISTS architect_messages(id INTEGER PRIMARY KEY AUTOINCREMENT,parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,sender TEXT NOT NULL,recipient TEXT NOT NULL,request_key TEXT NOT NULL,content TEXT NOT NULL,created_at INTEGER NOT NULL,UNIQUE(parent_session_id,sender,request_key)); CREATE INDEX IF NOT EXISTS architect_messages_mailbox ON architect_messages(parent_session_id,recipient,id); CREATE INDEX IF NOT EXISTS architect_messages_team ON architect_messages(parent_session_id,id); PRAGMA user_version=16;").map_err(|e|e.to_string())?;
                // Codex saves its dynamic-tool catalog in its native context. Start a
                // fresh context once for team tasks so existing teams receive the new
                // role-specific coordination tools, retaining only their own history.
                migration.execute_batch("INSERT INTO context_recovery(session_id,through_message_id) SELECT s.id,MAX(m.id) FROM sessions s JOIN messages m ON m.session_id=s.id WHERE s.provider='codex' AND s.resume_id IS NOT NULL AND (s.id IN (SELECT session_id FROM architect_teams) OR s.id IN (SELECT session_id FROM architect_workers)) GROUP BY s.id ON CONFLICT(session_id) DO UPDATE SET through_message_id=MAX(through_message_id,excluded.through_message_id); UPDATE sessions SET resume_id=NULL,context_used_tokens=NULL,context_window=NULL WHERE provider='codex' AND (id IN (SELECT session_id FROM architect_teams) OR id IN (SELECT session_id FROM architect_workers));").map_err(|e|e.to_string())?;
            }
            if version < 17 {
                migration.execute_batch("CREATE TABLE IF NOT EXISTS jev_assessments(id TEXT PRIMARY KEY,session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,created_at INTEGER NOT NULL,report TEXT NOT NULL CHECK(json_valid(report))); CREATE INDEX IF NOT EXISTS jev_assessments_task ON jev_assessments(session_id,created_at DESC,id); CREATE INDEX IF NOT EXISTS jev_assessments_retention ON jev_assessments(created_at DESC,id); CREATE TABLE IF NOT EXISTS jev_project_rules(project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,rules TEXT NOT NULL CHECK(json_valid(rules))); PRAGMA user_version=17;").map_err(|e|e.to_string())?;
            }
            if version < 18 {
                // Linked GitHub work and the branch behind each worktree checkout. Test
                // fixtures rebuild old schemas selectively, so the column add is guarded.
                let has_branch: i64 = migration.query_row("SELECT COUNT(*) FROM pragma_table_info('sessions') WHERE name='worktree_branch'", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if has_branch == 0 {
                    migration.execute_batch("ALTER TABLE sessions ADD COLUMN worktree_branch TEXT;").map_err(|e| e.to_string())?;
                }
                migration.execute_batch("CREATE TABLE IF NOT EXISTS task_links(session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,kind TEXT NOT NULL CHECK(kind IN ('issue','pull')),number INTEGER NOT NULL,url TEXT NOT NULL,title TEXT NOT NULL DEFAULT '',state TEXT NOT NULL DEFAULT '',checked_at INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(session_id,kind)); CREATE INDEX IF NOT EXISTS task_links_number ON task_links(kind,number); PRAGMA user_version=18;").map_err(|e|e.to_string())?;
            }
            if version < 19 {
                // Guard the column because migration fixtures selectively rebuild older schemas.
                let has_prompt: i64 = migration.query_row("SELECT COUNT(*) FROM pragma_table_info('sessions') WHERE name='last_prompt_at'", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if has_prompt == 0 {
                    migration.execute_batch("ALTER TABLE sessions ADD COLUMN last_prompt_at INTEGER;").map_err(|e| e.to_string())?;
                }
                migration.execute_batch("UPDATE sessions SET last_prompt_at=(SELECT MAX(created_at) FROM messages WHERE session_id=sessions.id AND role='user' AND trim(content)<>'');
                  CREATE TRIGGER IF NOT EXISTS messages_record_prompt AFTER INSERT ON messages
                    WHEN NEW.role='user' AND trim(NEW.content)<>''
                    BEGIN
                      UPDATE sessions SET last_prompt_at=MAX(COALESCE(last_prompt_at,NEW.created_at),NEW.created_at) WHERE id=NEW.session_id;
                    END;
                  PRAGMA user_version=19;").map_err(|e| e.to_string())?;
                Self::backfill_legacy_prompt_activity(&migration)?;
            }
            if version < 20 {
                let has_origin: i64 = migration.query_row("SELECT COUNT(*) FROM pragma_table_info('sessions') WHERE name='title_origin'", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if has_origin == 0 {
                    migration.execute_batch("ALTER TABLE sessions ADD COLUMN title_origin TEXT NOT NULL DEFAULT 'legacy' CHECK(title_origin IN ('legacy','auto','manual'));").map_err(|e| e.to_string())?;
                }
                migration.execute_batch("PRAGMA user_version=20;").map_err(|e| e.to_string())?;
            }
            if version < 21 {
                // Older migration fixtures may already retain these columns.
                for (name, definition) in [
                    ("pinned", "INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0,1))"),
                    ("sidebar_order", "INTEGER CHECK(sidebar_order >= 0)"),
                ] {
                    let exists: bool = migration.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?1)", [name], |r| r.get(0)).map_err(|e| e.to_string())?;
                    if !exists {
                        migration.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {name} {definition};")).map_err(|e| e.to_string())?;
                    }
                }
                migration.execute_batch(&format!("CREATE INDEX IF NOT EXISTS sessions_sidebar ON sessions({SIDEBAR_ORDER}); PRAGMA user_version=21;")).map_err(|e| e.to_string())?;
            }
            if version < 22 {
                let has_draft: bool = migration.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name='draft')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if !has_draft {
                    migration.execute_batch("ALTER TABLE sessions ADD COLUMN draft INTEGER NOT NULL DEFAULT 0 CHECK(draft IN (0,1));").map_err(|e| e.to_string())?;
                }
                // A draft becomes a task when its first prompt is saved, dated from that prompt.
                migration.execute_batch("CREATE TRIGGER IF NOT EXISTS messages_publish_draft AFTER INSERT ON messages
                    WHEN NEW.role='user' AND trim(NEW.content)<>''
                    BEGIN
                      UPDATE sessions SET draft=0,created_at=NEW.created_at,updated_at=MAX(updated_at,NEW.created_at) WHERE id=NEW.session_id AND draft=1;
                    END;
                  PRAGMA user_version=22;").map_err(|e| e.to_string())?;
            }
            if version < 23 {
                // Messages typed while an agent works, delivered in order after the run.
                migration.execute_batch("CREATE TABLE IF NOT EXISTS queued_messages(
                    id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                    position INTEGER NOT NULL,
                    text TEXT NOT NULL,
                    attachments TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(attachments)),
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL);
                  CREATE INDEX IF NOT EXISTS queued_messages_session ON queued_messages(session_id,position);
                  PRAGMA user_version=23;").map_err(|e| e.to_string())?;
            }
            if version < 24 {
                // Usage limits: when one was hit, when it resets (null when unknown), and
                // whether to continue automatically then. New user work clears all three.
                for (name, definition) in [
                    ("limited_at", "INTEGER"),
                    ("limited_until", "INTEGER"),
                    ("resume_at_reset", "INTEGER NOT NULL DEFAULT 0 CHECK(resume_at_reset IN (0,1))"),
                ] {
                    let exists: bool = migration.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?1)", [name], |r| r.get(0)).map_err(|e| e.to_string())?;
                    if !exists {
                        migration.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {name} {definition};")).map_err(|e| e.to_string())?;
                    }
                }
                migration.execute_batch("CREATE TRIGGER IF NOT EXISTS messages_clear_limit AFTER INSERT ON messages
                    WHEN NEW.role='user' AND trim(NEW.content)<>''
                    BEGIN
                      UPDATE sessions SET limited_at=NULL,limited_until=NULL,resume_at_reset=0 WHERE id=NEW.session_id AND limited_at IS NOT NULL;
                    END;
                  PRAGMA user_version=24;").map_err(|e| e.to_string())?;
            }
            if version < 25 {
                // Bots: always-on agents reachable from channels (docs/bots.md).
                migration.execute_batch(crate::bots::SCHEMA).map_err(|e| e.to_string())?;
                migration.execute_batch("PRAGMA user_version=25;").map_err(|e| e.to_string())?;
            }
            if version < 26 {
                // Mirrors: a task that runs on another computer, and the last of its
                // messages copied here (docs/remote-access.md).
                for (name, definition) in [("remote_device", "TEXT"), ("remote_session", "TEXT"), ("remote_synced_id", "INTEGER NOT NULL DEFAULT 0")] {
                    let exists: bool = migration.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?1)", [name], |r| r.get(0)).map_err(|e| e.to_string())?;
                    if !exists {
                        migration.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {name} {definition};")).map_err(|e| e.to_string())?;
                    }
                }
                migration.execute_batch("CREATE UNIQUE INDEX IF NOT EXISTS sessions_remote ON sessions(remote_device,remote_session) WHERE remote_session IS NOT NULL; PRAGMA user_version=26;").map_err(|e| e.to_string())?;
            }
            if version < 27 {
                // Cloud agents: the machine and run behind a task (docs/cloud-agents.md).
                let exists: bool = migration.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name='cloud')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if !exists {
                    migration.execute_batch("ALTER TABLE sessions ADD COLUMN cloud TEXT CHECK(cloud IS NULL OR json_valid(cloud));").map_err(|e| e.to_string())?;
                }
                migration.execute_batch("PRAGMA user_version=27;").map_err(|e| e.to_string())?;
            }
            if version < 28 {
                // Bots: an optional personality (soul.md) kept apart from instructions (docs/bots.md).
                crate::bots::migrate_soul(&migration)?;
                migration.execute_batch("PRAGMA user_version=28;").map_err(|e| e.to_string())?;
            }
            if version < 29 {
                // Bots: skill and MCP references, and the bot a project task was started with (docs/bots.md).
                crate::bots::migrate_capabilities(&migration)?;
                migration.execute_batch("PRAGMA user_version=29;").map_err(|e| e.to_string())?;
            }
            if version < 30 {
                // Durable links let Connect load only attachments belonging to a saved message.
                migration.execute_batch("CREATE TABLE IF NOT EXISTS message_attachments(
                    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                    id TEXT NOT NULL,
                    kind TEXT NOT NULL CHECK(kind='image'),
                    name TEXT NOT NULL,
                    mime TEXT NOT NULL,
                    width INTEGER,
                    height INTEGER,
                    bytes INTEGER NOT NULL CHECK(bytes>=0),
                    file TEXT,
                    source TEXT NOT NULL CHECK(source IN ('file','moodboard')),
                    moodboard_id TEXT REFERENCES moodboards(id) ON DELETE CASCADE,
                    moodboard_image_id TEXT REFERENCES moodboard_images(id) ON DELETE CASCADE,
                    PRIMARY KEY(session_id,id),
                    CHECK((source='file' AND file IS NOT NULL AND moodboard_id IS NULL AND moodboard_image_id IS NULL) OR (source='moodboard' AND file IS NULL AND moodboard_id IS NOT NULL AND moodboard_image_id IS NOT NULL))
                  );
                  CREATE INDEX IF NOT EXISTS message_attachments_session_id ON message_attachments(session_id,id,message_id);
                  CREATE INDEX IF NOT EXISTS message_attachments_message ON message_attachments(message_id,session_id);
                  PRAGMA user_version=30;").map_err(|e|e.to_string())?;
            }
            if version < 31 {
                // Connect viewer cursors: where this computer left off in each host's event
                // journal, so a restart replays what it missed (docs/remote-access.md).
                migration.execute_batch("CREATE TABLE IF NOT EXISTS remote_cursors(device TEXT NOT NULL,session TEXT NOT NULL,epoch TEXT NOT NULL,seq INTEGER NOT NULL CHECK(seq>=0),PRIMARY KEY(device,session)); PRAGMA user_version=31;").map_err(|e| e.to_string())?;
            }
            if version < 32 {
                // Mirrors copy the host's newest page first, then older pages behind it: copied
                // messages take local id `remote_backfill_base + host id`, a range kept free when
                // the newest page was stored. NULL once nothing older is left to copy.
                let exists: bool = migration.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name='remote_backfill_base')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if !exists {
                    migration.execute_batch("ALTER TABLE sessions ADD COLUMN remote_backfill_base INTEGER;").map_err(|e| e.to_string())?;
                }
                migration.execute_batch("PRAGMA user_version=32;").map_err(|e| e.to_string())?;
            }
            if version < 33 {
                // A mirror's copy of a message the host cut to fit a small first page holds the
                // host id here until it is fetched whole, across restarts. NULL for every other row.
                let exists: bool = migration.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='remote_cut')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if !exists {
                    migration.execute_batch("ALTER TABLE messages ADD COLUMN remote_cut INTEGER;").map_err(|e| e.to_string())?;
                }
                migration.execute_batch("PRAGMA user_version=33;").map_err(|e| e.to_string())?;
            }
            if version < 34 {
                // Per-task usage attribution: every harness session id each task has run
                // under, so its token totals can be summed from the agents' own logs.
                migration.execute_batch("CREATE TABLE IF NOT EXISTS task_usage_links(session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,harness_id TEXT NOT NULL,created_at INTEGER NOT NULL,PRIMARY KEY(session_id,harness_id)); PRAGMA user_version=34;").map_err(|e| e.to_string())?;
            }
            if version < 35 {
                // Task schedules: wake-ups and timed messages for any thread (docs/schedules.md).
                migration.execute_batch(crate::schedules::SCHEMA).map_err(|e| e.to_string())?;
                migration.execute_batch("PRAGMA user_version=35;").map_err(|e| e.to_string())?;
            }
            if version < 36 {
                // Machine orchestration (docs/machine-orchestration.md): threads a task launched on
                // another computer, the wake message that reported each, whether the restart (not
                // the user) interrupted a task, and the user's Stop saved before the run is
                // signalled, so a quit right after it never counts as a restart interruption.
                migration.execute_batch("CREATE TABLE IF NOT EXISTS machine_threads(parent_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                    session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE, created_at INTEGER NOT NULL, reported INTEGER NOT NULL DEFAULT 0);
                  CREATE INDEX IF NOT EXISTS machine_threads_parent ON machine_threads(parent_session_id,reported);").map_err(|e| e.to_string())?;
                for (table, name, definition) in [("sessions", "restart_interrupted", "INTEGER NOT NULL DEFAULT 0"), ("sessions", "stop_requested", "INTEGER NOT NULL DEFAULT 0"), ("machine_threads", "reported_by", "INTEGER")] {
                    let exists: bool = migration.query_row(&format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name=?1)"), [name], |r| r.get(0)).map_err(|e| e.to_string())?;
                    if !exists {
                        migration.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {name} {definition};")).map_err(|e| e.to_string())?;
                    }
                }
                migration.execute_batch("CREATE INDEX IF NOT EXISTS machine_threads_reported_by ON machine_threads(reported_by) WHERE reported_by IS NOT NULL;
                  PRAGMA user_version=36;").map_err(|e| e.to_string())?;
            }
            if version < 38 {
                // Two independent v37 layouts exist: Extended's bot/cloud compatibility repair
                // and upstream's remotely-saved schedule provenance. Recheck the idempotent
                // compatibility repairs for both v37 variants before recording v38.
                // Extended main and upstream 0.3.85 used versions 27-32 for
                // different schema changes. An existing Extended DB skips
                // upstream cloud, mirror and bot migrations on that basis.
                // Reconcile only missing objects inside the transaction.
                for (name, definition) in [
                    ("cloud", "TEXT CHECK(cloud IS NULL OR json_valid(cloud))"),
                    ("remote_backfill_base", "INTEGER"),
                ] {
                    let exists: bool = migration.query_row(
                        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sessions') WHERE name=?1)",
                        [name],
                        |row| row.get(0),
                    ).map_err(|e| e.to_string())?;
                    if !exists {
                        migration.execute_batch(&format!("ALTER TABLE sessions ADD COLUMN {name} {definition};"))
                            .map_err(|e| e.to_string())?;
                    }
                }
                // Idempotent helpers preserve existing soul/MCP settings and
                // add the upstream bot capabilities, tables and profile fields.
                crate::bots::migrate_soul(&migration)?;
                crate::bots::migrate_capabilities(&migration)?;
                crate::bots::upgrade(&migration)?;
                migration.execute_batch("PRAGMA user_version=37;").map_err(|e| e.to_string())?;
            }
            if version < 38 {
                // Whether a remote device last saved each schedule, so the team gate is checked
                // again when it fires (`schedules::remote_team_gate`). Version 35's schema already
                // carries the column on databases created since; ids an unreleased build kept in
                // the settings row's `remoteSaved` list move into it (malformed settings JSON is skipped,
                // never failing startup). Released version 36 recorded nothing, so a schedule saved from a
                // phone there is indistinguishable: fail closed and mark every user-made schedule (agents'
                // own wakeups stay unmarked); a skipped run tells the user to save it on the desktop.
                let exists: bool = migration.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('task_schedules') WHERE name='saved_remotely')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
                if !exists {
                    migration.execute_batch("ALTER TABLE task_schedules ADD COLUMN saved_remotely INTEGER NOT NULL DEFAULT 0;").map_err(|e| e.to_string())?;
                }
                migration.execute_batch("UPDATE task_schedules SET saved_remotely=1 WHERE created_by='user';
                  UPDATE task_schedules SET saved_remotely=1 WHERE id IN (SELECT j.value FROM scheduler_settings s, json_each(CASE WHEN json_valid(s.content) THEN s.content ELSE '{}' END,'$.remoteSaved') j WHERE s.id=1);
                  UPDATE scheduler_settings SET content=json_remove(content,'$.remoteSaved') WHERE id=1 AND json_valid(content);
                  PRAGMA user_version=38;").map_err(|e| e.to_string())?;
            }
            migration.commit().map_err(|e| e.to_string())?;
        }
        Self::prepare_team_status(&mut db)?;
        let recovery = db.transaction().map_err(|e| e.to_string())?;
        let recovery_version: i64 = recovery
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|e| e.to_string())?;
        // Additive source objects: do not replay the Extended provenance migration or
        // change user_version. A newer schema is not ours to repair.
        let model_audit_usable = if recovery_version <= SCHEMA_VERSION {
            repair_hot_query_indexes(&recovery, recovery_version)?;
            let usable = model_audit::initialize(&recovery);
            if recovery.is_autocommit() {
                return Err("Model audit initialization rolled back database recovery.".into());
            }
            usable
        } else {
            false
        };
        // Existing Extended v38 databases predate the upstream schedule creator index.
        // Install the additive index without replaying provenance migrations or changing user_version.
        recovery.execute_batch("CREATE INDEX IF NOT EXISTS task_schedules_creator ON task_schedules(created_by_session) WHERE created_by_session IS NOT NULL;").map_err(|e| e.to_string())?;
        // Only rows from before typed coordination existed are eligible for the
        // narrowly scoped legacy display projection. New user copies stay user text.
        Self::record_legacy_prompt_cutoff(&recovery)?;
        settle_unfinished_tools(
            &recovery,
            None,
            "\n\n[PandaCode was interrupted before this tool reported a result.]",
        )?;
        settle_unfinished_subagents(&recovery, None, "stopped")?;
        // Archived tasks are left out: the page shows no Interrupted badge for them.
        let restart_interrupted: i64 = recovery
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE status IN ('running','waiting') AND stop_requested=0 AND archived=0 AND (remote_device IS NULL OR id NOT IN (SELECT session_id FROM machine_threads))",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        recovery
            .execute(
                // Marked `restart_interrupted`: the restart, not the user, stopped them, so a
                // machine-thread wake may still start their next turn. A task the user stopped
                // (`stop_requested`) was not interrupted by the restart. A machine thread keeps
                // its status: its host runs it, and the subscription catches up, so its parent
                // is never told it settled.
                "UPDATE sessions SET status='interrupted',task_stage='in_progress',completed_at=NULL,restart_interrupted=1-stop_requested WHERE status IN ('running','waiting') AND (remote_device IS NULL OR id NOT IN (SELECT session_id FROM machine_threads))",
                [],
            )
            .map_err(|e| e.to_string())?;
        // A remote start PandaCode quit during never got its host task: the row is a local
        // draft again (an empty one is discarded with the other drafts). A machine thread
        // stays: its start is asked about again by its id (`mirror::load_starts`).
        recovery
            .execute(
                "UPDATE sessions SET remote_device=NULL,status='idle',draft=NOT EXISTS(SELECT 1 FROM messages WHERE session_id=sessions.id) WHERE remote_device IS NOT NULL AND remote_session IS NULL AND id NOT IN (SELECT session_id FROM machine_threads)",
                [],
            )
            .map_err(|e| e.to_string())?;
        recovery
            .execute(
                "UPDATE sessions SET goal_state=json_set(goal_state,'$.status','paused')
            WHERE json_valid(goal_state) AND json_extract(goal_state,'$.status')='active'",
                [],
            )
            .map_err(|e| e.to_string())?;
        // Every snapshot written since the last open (or all of them after `prepare_team_status`
        // cleared the entries) gets its entry first, so the side table names every running or
        // waiting team and the recovery parses only those snapshots. Its writes drop the entries
        // of the teams it interrupted (the update trigger), so a second backfill in the same
        // transaction records them as interrupted.
        recovery.execute_batch(TEAM_STATUS_BACKFILL).map_err(|e| e.to_string())?;
        recovery.execute_batch(TEAM_RECOVERY).map_err(|e| e.to_string())?;
        recovery.execute_batch(TEAM_STATUS_BACKFILL).map_err(|e| e.to_string())?;
        recovery.commit().map_err(|e| e.to_string())?;
        crate::bots::ensure_model_switch_index(&db)?;
        let ranked: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE sidebar_order IS NOT NULL)", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if ranked { rank_published_drafts(&db)?; }
        let store = Self {
            db,
            path: path.to_path_buf(),
            restart_interrupted: usize::try_from(restart_interrupted).unwrap_or(0),
            model_audit_usable,
        };
        crate::architect::profiles::initialize(&store)?;
        store.settle_archived()?;
        Ok(store)
    }
    /// Older team releases stored scheduler prompts as user rows. Reuse their exact
    /// provenance check once during migration, rather than reading transcripts on every list.
    fn record_legacy_prompt_cutoff(db: &Connection) -> Result<()> {
        db.execute_batch("UPDATE architect_teams SET content=json_set(content,'$.legacyPromptThroughId',COALESCE((SELECT MAX(id) FROM messages WHERE session_id=architect_teams.session_id),0)) WHERE CASE WHEN json_valid(content,2) THEN COALESCE(json_type(content,'$.legacyPromptThroughId'),'null') END='null';").map_err(|e| e.to_string())?;
        Ok(())
    }

    fn backfill_legacy_prompt_activity(db: &Connection) -> Result<()> {
        Self::record_legacy_prompt_cutoff(db)?;
        let mut teams = db.prepare("SELECT session_id FROM architect_teams WHERE COALESCE(CASE WHEN json_valid(content) THEN json_extract(content,'$.legacyPromptThroughId') END,0)>0").map_err(|e| e.to_string())?;
        let ids = teams.query_map([], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
        let mut messages = db.prepare("SELECT id,content,created_at FROM messages WHERE session_id=?1 AND role='user' AND trim(content)<>'' ORDER BY created_at DESC,id DESC").map_err(|e| e.to_string())?;
        for sid in ids {
            let sid = sid.map_err(|e| e.to_string())?;
            let rows = messages.query_map([&sid], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?))).map_err(|e| e.to_string())?;
            let mut prompt_at = None;
            for row in rows {
                let (id, content, created_at) = row.map_err(|e| e.to_string())?;
                if crate::architect::internal_turns::legacy_kind_in_db(db, &sid, id, &content)?.is_none() {
                    prompt_at = Some(created_at); break;
                }
            }
            db.execute("UPDATE sessions SET last_prompt_at=?2 WHERE id=?1", params![sid,prompt_at]).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

}

/// `missing_sessions` input limits (the `sessions_missing` IPC).
pub const MAX_MISSING_IDS: usize = 2000;
pub const MAX_MISSING_ID_CHARS: usize = 128;

#[cfg(test)]
#[path = "storage_sidebar_tests.rs"]
mod sidebar_tests;

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn empty_session() -> (Store, Session) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store
            .create_session(&project.id, "claude", "sonnet", "auto")
            .unwrap();
        (store, session)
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

    fn saved_status(store: &Store, sid: &str) -> Option<Option<String>> {
        store.db.query_row("SELECT status FROM architect_team_status WHERE session_id=?1", [sid], |row| row.get(0)).optional().unwrap()
    }

    #[test]
    fn team_status_reads_the_side_table_without_parsing_the_snapshot() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let plan: Vec<String> = store.db.prepare(&format!("EXPLAIN QUERY PLAN {TEAM_STATUS_SAVED}")).unwrap()
            .query_map(["t"], |row| row.get::<_, String>(3)).unwrap().map(|row| row.unwrap()).collect();
        assert_eq!(plan, ["SEARCH architect_team_status USING INDEX sqlite_autoindex_architect_team_status_1 (session_id=?)"]);
        store.db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        store.save_team("t", r#"{"status":"running"}"#, "running").unwrap();
        assert_eq!(saved_status(&store, "t"), Some(Some("running".into())));
        assert_eq!(store.team_status("t").as_deref(), Some("running"));
        // The entry, not the row, answers: a status the row does not hold proves it.
        store.db.execute("UPDATE architect_team_status SET status='waiting' WHERE session_id='t'", []).unwrap();
        assert_eq!(store.team_status("t").as_deref(), Some("waiting"));
        // Any other write to the snapshot drops the entry, and the row is parsed.
        store.db.execute("UPDATE architect_teams SET content='{\"status\":\"completed\"}' WHERE session_id='t'", []).unwrap();
        assert_eq!(saved_status(&store, "t"), None);
        assert_eq!(store.team_status("t").as_deref(), Some("completed"));
        store.db.execute("INSERT INTO architect_teams(session_id,content) VALUES('bad','{broken')", []).unwrap();
        assert_eq!(store.team_status("bad"), None);
        assert_eq!(store.team_status("none"), None);
        store.save_team("t", r#"{"status":"paused"}"#, "paused").unwrap();
        store.db.execute("DELETE FROM architect_teams WHERE session_id='t'", []).unwrap();
        assert_eq!(saved_status(&store, "t"), None, "a deleted team leaves no entry");
        assert_eq!(store.team_status("t"), None);
        assert!(store.db.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0)).unwrap() == "ok");
    }

    #[test]
    fn a_team_save_makes_sqlite_parse_no_json() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        // Indexes, triggers and the tables themselves are the only work SQLite adds to a save.
        let parsing: Vec<String> = store.db.prepare("SELECT name FROM sqlite_schema WHERE tbl_name IN ('architect_teams','architect_team_status') AND sql LIKE '%json%'").unwrap()
            .query_map([], |row| row.get(0)).unwrap().map(|row| row.unwrap()).collect();
        assert!(parsing.is_empty(), "{parsing:?}");
        assert!(!TEAM_SAVE.contains("json") && !TEAM_STATUS_SAVE.contains("json"));
        let indexed: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='architect_teams_status')", [], |row| row.get(0)).unwrap();
        assert!(!indexed, "the old status index is gone");
    }

    #[test]
    fn a_team_save_writes_the_snapshot_and_status_together() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        store.db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        store.save_team("t", r#"{"status":"running"}"#, "running").unwrap();
        store.db.execute_batch("CREATE TEMP TRIGGER reject_status BEFORE INSERT ON main.architect_team_status BEGIN SELECT RAISE(ABORT,'status write failed'); END;").unwrap();
        assert!(store.save_team("t", r#"{"status":"completed"}"#, "completed").unwrap_err().contains("status write failed"));
        let content: String = store.db.query_row("SELECT content FROM architect_teams WHERE session_id='t'", [], |row| row.get(0)).unwrap();
        assert_eq!(content, r#"{"status":"running"}"#, "the snapshot rolled back with its status");
        assert_eq!(saved_status(&store, "t"), Some(Some("running".into())));
        store.db.execute_batch("DROP TRIGGER temp.reject_status;
            CREATE TEMP TRIGGER reject_team BEFORE UPDATE ON main.architect_teams BEGIN SELECT RAISE(ABORT,'team write failed'); END;").unwrap();
        assert!(store.save_team("t", r#"{"status":"completed"}"#, "completed").is_err());
        assert_eq!(store.team_status("t").as_deref(), Some("running"));
        // Inside a caller's transaction the savepoint nests and commits with it.
        store.db.execute_batch("DROP TRIGGER temp.reject_team; BEGIN").unwrap();
        store.save_team("t", r#"{"status":"waiting"}"#, "waiting").unwrap();
        store.db.execute_batch("ROLLBACK").unwrap();
        assert_eq!(store.team_status("t").as_deref(), Some("running"));
        assert_eq!(saved_status(&store, "t"), Some(Some("running".into())));
    }

    #[test]
    fn team_status_survives_older_builds_and_never_bumps_the_schema() {
        let directory = std::env::temp_dir().join(format!("pandacode-team-status-{}", id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("store.sqlite");
        {
            let store = Store::open(&path).unwrap();
            store.db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
            store.save_team("t", r#"{"status":"running"}"#, "running").unwrap();
            store.save_team("u", r#"{"status":"completed"}"#, "completed").unwrap();
        }
        {
            // 0.3.129 after a rollback: it knows nothing of the table, but the triggers are in the
            // schema, so its write drops the entry.
            let db = Connection::open(&path).unwrap();
            db.execute("UPDATE architect_teams SET content='{\"status\":\"paused\"}' WHERE session_id='t'", []).unwrap();
            assert_eq!(db.query_row("SELECT COUNT(*) FROM architect_team_status WHERE session_id='t'", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
        }
        let read_only = Store::open_read_only(&path).unwrap();
        assert_eq!(read_only.team_status("t").as_deref(), Some("paused"), "parses the row without an entry");
        drop(read_only);
        {
            // A database whose triggers went missing (an unreleased build of this branch, or a
            // migration that rebuilt the table) holds stale entries; the old index is still there.
            let db = Connection::open(&path).unwrap();
            db.execute_batch("PRAGMA foreign_keys=OFF; DROP TRIGGER architect_team_status_update;
                UPDATE architect_teams SET content='{\"status\":\"ready\"}' WHERE session_id='u';
                INSERT INTO architect_team_status(session_id,status) VALUES('t','running');
                CREATE INDEX architect_teams_status ON architect_teams(session_id,(CASE WHEN json_valid(content) THEN json_extract(content,'$.status') END));").unwrap();
        }
        let store = Store::open(&path).unwrap();
        let version: i64 = store.db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(saved_status(&store, "t"), Some(Some("paused".into())), "rebuilt from the snapshot");
        assert_eq!(saved_status(&store, "u"), Some(Some("ready".into())));
        assert_eq!(store.team_status("u").as_deref(), Some("ready"));
        let schema: (i64, i64) = store.db.query_row("SELECT (SELECT COUNT(*) FROM sqlite_schema WHERE type='trigger' AND name LIKE 'architect_team_status_%'),
            (SELECT COUNT(*) FROM sqlite_schema WHERE name='architect_teams_status')", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        assert_eq!(schema, (3, 0));
        drop(store);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn a_restart_refreshes_the_status_of_interrupted_teams() {
        let directory = std::env::temp_dir().join(format!("pandacode-team-restart-{}", id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("store.sqlite");
        {
            let store = Store::open(&path).unwrap();
            store.db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
            store.save_team("t", r#"{"status":"running","workers":[]}"#, "running").unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(saved_status(&store, "t"), Some(Some("interrupted".into())));
        assert_eq!(store.team_status("t").as_deref(), Some("interrupted"));
        drop(store);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn recovery_preserves_json_types_and_number_tokens() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE architect_teams(session_id TEXT PRIMARY KEY,content TEXT);
            CREATE TABLE architect_team_status(session_id TEXT PRIMARY KEY,status);
            CREATE TABLE subagents(session_id TEXT,id TEXT,content TEXT,updated_at INTEGER);").unwrap();
        let values = r#"[true,false,null,"text",9223372036854775808123,0.123456789012345678901,{"status":"running","n":9223372036854775808123},{"status":"done"}]"#;
        for tail in [Some(values), Some("null"), Some(r#"{"x":1}"#), Some(r#""text""#), Some("123"), None] {
            for status in ["running", "waiting", "done"] {
                db.execute_batch("DELETE FROM architect_teams; DELETE FROM architect_team_status; DELETE FROM subagents;").unwrap();
                let make = |key: &str| {
                    let suffix = tail.map_or_else(String::new, |v| format!(",{key}:{v}"));
                    format!("{{status:'{status}'{suffix}}}")
                };
                let team = make("workers");
                let subagent = make("tools");
                db.execute("INSERT INTO architect_teams VALUES('t',?1)", [&team]).unwrap();
                db.execute_batch(TEAM_STATUS_BACKFILL).unwrap();
                db.execute_batch(TEAM_RECOVERY).unwrap();
                db.execute("INSERT INTO subagents VALUES('t','a',?1,0)", [&subagent]).unwrap();
                settle_unfinished_subagents(&db, None, "stopped").unwrap();
                for (table, key, original, settled) in [
                    ("architect_teams", "workers", &team, "stopped"),
                    ("subagents", "tools", &subagent, "failed"),
                ] {
                    let current: String = db.query_row(&format!("SELECT content FROM {table}"), [], |row| row.get(0)).unwrap();
                    if status == "done" {
                        assert_eq!(&current, original);
                        continue;
                    }
                    let actual: Option<String> = db.query_row("SELECT ?1 -> ?2", params![current, format!("$.{key}")], |row| row.get(0)).unwrap();
                    let expected = tail.map(|v| if v == values { v.replace(r#""status":"running""#, &format!(r#""status":"{settled}""#)) } else { v.to_owned() });
                    assert_eq!(actual, expected, "{table} {status}");
                }
            }
        }
        db.execute("INSERT INTO subagents VALUES('t','bad','not json',0)", []).unwrap();
        settle_unfinished_subagents(&db, None, "stopped").unwrap();
        let bad: String = db.query_row("SELECT content FROM subagents WHERE id='bad'", [], |row| row.get(0)).unwrap();
        assert_eq!(bad, "not json");
    }

    #[test]
    fn launch_recovery_picks_teams_from_the_side_table() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let plan: Vec<String> = store.db.prepare(&format!("EXPLAIN QUERY PLAN {TEAM_RECOVERY}")).unwrap()
            .query_map([], |row| row.get::<_, String>(3)).unwrap().map(|row| row.unwrap()).collect();
        assert!(plan.iter().any(|step| step.starts_with("SEARCH architect_teams USING INDEX sqlite_autoindex_architect_teams_1")), "{plan:?}");
        assert!(!plan.iter().any(|step| step.starts_with("SCAN architect_teams")), "{plan:?}");
        drop(store);

        const RUNNING: &str = r#"{"status":"running","legacyPromptThroughId":0,"generation":1,"workers":[{"status":"waiting"},{"status":"done"}]}"#;
        const WAITING: &str = r#"{"status":"waiting","legacyPromptThroughId":0,"workers":[]}"#;
        const IDLE: &str = r#"{"status":"idle","legacyPromptThroughId":0,"workers":[{"status":"running"}]}"#;
        const PAUSED: &str = r#"{"status":"paused","legacyPromptThroughId":0}"#;
        let team = |db: &Connection, sid: &str| -> String {
            db.query_row("SELECT content FROM architect_teams WHERE session_id=?1", [sid], |row| row.get(0)).unwrap()
        };
        let assert_recovered = |store: &Store| {
            for (sid, workers) in [("run", r#"["stopped","done"]"#), ("wait", "[]")] {
                let (status, error, workers_now): (String, String, String) = store.db.query_row(
                    "SELECT json_extract(content,'$.status'),json_extract(content,'$.error'),
                        (SELECT json_group_array(json_extract(value,'$.status')) FROM json_each(content,'$.workers'))
                     FROM architect_teams WHERE session_id=?1", [sid], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
                assert_eq!((status.as_str(), workers_now.as_str()), ("interrupted", workers), "{sid}");
                assert!(error.contains("PandaCode restarted"));
                assert_eq!(saved_status(store, sid), Some(Some("interrupted".into())));
            }
            assert_eq!(team(&store.db, "idle"), IDLE, "an idle team is left byte for byte");
            assert_eq!(saved_status(store, "idle"), Some(Some("idle".into())));
            assert_eq!(team(&store.db, "stale"), PAUSED);
        };
        // Each case starts from a database whose snapshots say run, wait and idle, then reopens.
        let cases: [(&str, &str); 4] = [
            ("entries", ""),
            ("table missing", "DROP TABLE architect_team_status;"),
            ("written without entries", "DELETE FROM architect_team_status;"),
            // Triggers missing: entries may be stale both ways, so they are rebuilt first.
            ("stale", "DROP TRIGGER architect_team_status_update;
                UPDATE architect_team_status SET status='idle' WHERE session_id='run';
                UPDATE architect_team_status SET status='running' WHERE session_id IN ('idle','stale');"),
        ];
        for (case, damage) in cases {
            let directory = std::env::temp_dir().join(format!("pandacode-team-recovery-{}", id()));
            std::fs::create_dir_all(&directory).unwrap();
            let path = directory.join("store.sqlite");
            {
                let store = Store::open(&path).unwrap();
                store.db.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
                for (sid, content, status) in [("run", RUNNING, "running"), ("wait", WAITING, "waiting"), ("idle", IDLE, "idle"), ("stale", PAUSED, "paused")] {
                    store.save_team(sid, content, status).unwrap();
                }
                store.db.execute_batch(damage).unwrap();
            }
            let store = Store::open(&path).unwrap();
            assert_recovered(&store);
            let triggers: i64 = store.db.query_row("SELECT COUNT(*) FROM sqlite_schema WHERE type='trigger' AND name LIKE 'architect_team_status_%'", [], |row| row.get(0)).unwrap();
            assert_eq!(triggers, 3, "{case}");
            drop(store);
            // A second open finds nothing left to recover and changes nothing.
            let before: Vec<String> = ["run", "wait", "idle"].iter().map(|sid| team(&Connection::open(&path).unwrap(), sid)).collect();
            let store = Store::open(&path).unwrap();
            let after: Vec<String> = ["run", "wait", "idle"].iter().map(|sid| team(&store.db, sid)).collect();
            assert_eq!(before, after, "{case}");
            drop(store);
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    #[test]
    fn legacy_prompt_cutoff_preserves_json5_and_existing_watermarks() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE architect_teams(session_id TEXT PRIMARY KEY, content TEXT);
            CREATE TABLE messages(id INTEGER, session_id TEXT);
            INSERT INTO architect_teams VALUES('json5','{status:''running'',workers:[]}'),
                ('existing','{status:''idle'',legacyPromptThroughId:4}'),
                ('invalid','{broken'),('empty','{}'),('null','{legacyPromptThroughId:null}');
            INSERT INTO messages VALUES(12,'json5'),(13,'existing'),(14,'null');").unwrap();
        Store::record_legacy_prompt_cutoff(&db).unwrap();
        let cutoff = |sid: &str| -> i64 {
            db.query_row("SELECT json_extract(content,'$.legacyPromptThroughId') FROM architect_teams WHERE session_id=?1", [sid], |row| row.get(0)).unwrap()
        };
        assert_eq!(cutoff("json5"), 12);
        assert_eq!(cutoff("existing"), 4);
        assert_eq!(cutoff("empty"), 0);
        assert_eq!(cutoff("null"), 14);
        let invalid: String = db.query_row("SELECT content FROM architect_teams WHERE session_id='invalid'", [], |row| row.get(0)).unwrap();
        assert_eq!(invalid, "{broken");
        db.execute("INSERT INTO messages VALUES(99,'json5')", []).unwrap();
        Store::record_legacy_prompt_cutoff(&db).unwrap();
        assert_eq!(cutoff("json5"), 12);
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
        let entries: Vec<(String, Option<String>)> = db.prepare("SELECT session_id,status FROM architect_team_status WHERE session_id IN ('not-json','bad-worker') ORDER BY session_id").unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().map(|row| row.unwrap()).collect();
        assert_eq!(entries, [("bad-worker".into(), Some("interrupted".into())), ("not-json".into(), None)]);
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
                    "ALTER TABLE sessions DROP COLUMN goal_state; ALTER TABLE sessions DROP COLUMN codex_settings; DROP TABLE subagents; DROP INDEX sessions_completed_archive;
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
                    "ALTER TABLE sessions DROP COLUMN goal_state; ALTER TABLE sessions DROP COLUMN codex_settings; DROP TABLE subagents; DROP INDEX sessions_completed_archive;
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
                    "ALTER TABLE sessions DROP COLUMN goal_state; ALTER TABLE sessions DROP COLUMN codex_settings; DROP TABLE subagents; DROP INDEX sessions_completed_archive; ALTER TABLE sessions DROP COLUMN task_stage; ALTER TABLE sessions DROP COLUMN task_description; ALTER TABLE sessions DROP COLUMN completed_at; ALTER TABLE sessions DROP COLUMN reasoning_effort; ALTER TABLE sessions DROP COLUMN context_used_tokens; ALTER TABLE sessions DROP COLUMN context_window; ALTER TABLE messages DROP COLUMN turn_duration_ms; PRAGMA user_version=5;",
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
            store.db.execute_batch("
                DROP TABLE bot_shared_channel_deliveries;
                DROP TABLE bot_shared_channel_messages;
                DROP TABLE bot_shared_channel_members;
                DROP TABLE bot_shared_channels;
                DROP TABLE bot_messages;
                ALTER TABLE bots DROP COLUMN skills;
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
            assert_eq!(version, 38);
        }
        // The schema reconciliation must not need to run again on next start.
        let reopened = Store::open(&path).unwrap();
        assert_eq!(reopened.session(&session_id).unwrap().id, session_id);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn schema_version_constant_matches_the_newest_migration_step() {
        let source = include_str!("storage.rs");
        let newest = source
            .match_indices("PRAGMA user_version=")
            .filter_map(|(index, marker)| source[index + marker.len()..].split(|c: char| !c.is_ascii_digit()).next()?.parse::<i64>().ok())
            .max()
            .unwrap();
        assert_eq!(newest, SCHEMA_VERSION, "bump SCHEMA_VERSION with every new migration step");
    }

    #[test]
    fn hot_query_indexes_repair_current_schema_without_replacing_conflicting_objects() {
        let directory = std::env::temp_dir().join(format!("pandacode-hot-query-indexes-{}", id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("hot-query.sqlite3");
        {
            let store = Store::open(&path).unwrap();
            store.db.execute_batch("DROP INDEX sessions_project; CREATE TABLE sessions_project(id INTEGER); DROP INDEX sessions_worktree; DROP INDEX messages_session_conversation;").unwrap();
        }
        {
            let store = Store::open(&path).unwrap();
            let version: i64 = store.db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            let object_type: String = store.db.query_row("SELECT type FROM sqlite_schema WHERE name='sessions_project'", [], |row| row.get(0)).unwrap();
            assert_eq!(object_type, "table");
            for name in ["sessions_worktree", "messages_session_conversation"] {
                let exists: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name=?1)", [name], |row| row.get(0)).unwrap();
                assert!(exists, "missing repaired index {name}");
            }
            store.db.execute_batch("DROP TABLE sessions_project;").unwrap();
        }
        {
            let store = Store::open(&path).unwrap();
            let exists: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name='sessions_project')", [], |row| row.get(0)).unwrap();
            assert!(exists);
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn hot_query_index_repair_skips_newer_schema() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        store.db.execute_batch("DROP INDEX sessions_worktree;").unwrap();
        store.db.pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
        repair_hot_query_indexes(&store.db, SCHEMA_VERSION + 1).unwrap();
        let exists: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name='sessions_worktree')", [], |row| row.get(0)).unwrap();
        assert!(!exists);
    }

    #[test]
    fn model_switch_index_repairs_current_database_without_schema_bump() {
        let directory = std::env::temp_dir().join(format!("pandacode-model-switch-index-{}", id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("model-switch.sqlite3");
        {
            let store = Store::open(&path).unwrap();
            store.db.execute_batch("DROP INDEX bot_activity_model_switch;").unwrap();
        }
        {
            let store = Store::open(&path).unwrap();
            let version: i64 = store.db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
            assert_eq!(version, SCHEMA_VERSION);
            let index: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name='bot_activity_model_switch')", [], |row| row.get(0)).unwrap();
            assert!(index);
            store.db.execute_batch("DROP INDEX bot_activity_model_switch; CREATE TABLE bot_activity_model_switch(id INTEGER);").unwrap();
        }
        {
            let store = Store::open(&path).unwrap();
            let table: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='bot_activity_model_switch')", [], |row| row.get(0)).unwrap();
            assert!(table, "optional index failure must not prevent opening or replace an existing table");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn model_switch_index_repair_does_not_modify_newer_schema() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        store.db.execute_batch("DROP INDEX bot_activity_model_switch;").unwrap();
        store.db.pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
        crate::bots::ensure_model_switch_index(&store.db).unwrap();
        let index: bool = store.db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name='bot_activity_model_switch')", [], |row| row.get(0)).unwrap();
        assert!(!index);
        let version: i64 = store.db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, SCHEMA_VERSION + 1);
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

}
