//! Opt-in local memory of one verified Python test runner per worktree.
//!
//! This is not a grant, a probe, or a test result. A preference is learned only
//! after two independent authorized desktop tasks each show both a default
//! interpreter missing-pytest failure and a successful workspace `.venv`
//! interpreter pytest run. Only fixed classifications, hashes and bounded
//! counters are persisted; commands, paths, output and prompts are never stored.
use super::*;
use crate::providers::{NativeCommandClass, NativeCommandOrigin, ToolActivity};
use std::io::Read;
use std::path::{Path, PathBuf};

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_python_runner_preferences (
    worktree_fingerprint TEXT PRIMARY KEY CHECK(length(worktree_fingerprint)=64),
    scope_fingerprint TEXT NOT NULL CHECK(length(scope_fingerprint)=64),
    preference TEXT NOT NULL CHECK(preference IN ('venv_python_pytest')),
    qualifying_tasks INTEGER NOT NULL CHECK(qualifying_tasks=2),
    observed_at INTEGER NOT NULL CHECK(observed_at>0)
);
CREATE TABLE IF NOT EXISTS sa_python_runner_evidence (
    worktree_fingerprint TEXT NOT NULL CHECK(length(worktree_fingerprint)=64),
    scope_fingerprint TEXT NOT NULL CHECK(length(scope_fingerprint)=64),
    task_fingerprint TEXT NOT NULL CHECK(length(task_fingerprint)=64),
    default_missing_pytest INTEGER NOT NULL DEFAULT 0 CHECK(default_missing_pytest IN (0,1)),
    venv_pytest_passed INTEGER NOT NULL DEFAULT 0 CHECK(venv_pytest_passed IN (0,1)),
    observed_at INTEGER NOT NULL CHECK(observed_at>0),
    PRIMARY KEY(worktree_fingerprint,scope_fingerprint,task_fingerprint)
);
CREATE INDEX IF NOT EXISTS sa_python_runner_evidence_recent
 ON sa_python_runner_evidence(worktree_fingerprint,scope_fingerprint,observed_at DESC);
CREATE TABLE IF NOT EXISTS sa_python_runner_hint_deliveries (
    worktree_fingerprint TEXT NOT NULL CHECK(length(worktree_fingerprint)=64),
    scope_fingerprint TEXT NOT NULL CHECK(length(scope_fingerprint)=64),
    task_fingerprint TEXT NOT NULL CHECK(length(task_fingerprint)=64),
    delivered_at INTEGER NOT NULL CHECK(delivered_at>0),
    PRIMARY KEY(worktree_fingerprint,task_fingerprint)
);
"#;

pub(crate) const PREFERENCE_VENV_PYTEST: &str = "venv_python_pytest";
const MAX_EVIDENCE_ROWS: i64 = 8;
const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TOTAL_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
const MAX_INTERPRETER_PREFIX: u64 = 64 * 1024;

/// Look only for a positive, fixed missing-pytest diagnostic. A generic
/// nonzero exit code, a rendered tool card or an assertion failure never match.
pub(crate) fn missing_pytest_signal(output: &str) -> bool {
    if output.len() > crate::providers::TOOL_OUTPUT_LIMIT
        || output.contains(crate::providers::PREVIEW_TRUNCATED)
        || output.to_ascii_lowercase().contains("assertion")
    {
        return false;
    }
    [
        "No module named pytest",
        "No module named 'pytest'",
        "No module named \"pytest\"",
    ]
    .iter()
    .any(|pattern| output.contains(pattern))
}

fn digest_parts(parts: &[&[u8]]) -> String {
    let mut sha = Sha256::new();
    for part in parts {
        feed_part(&mut sha, part);
    }
    format!("{:x}", sha.finalize())
}

fn feed_part(sha: &mut Sha256, part: &[u8]) {
    sha.update((part.len() as u64).to_le_bytes());
    sha.update(part);
}

fn feed_path(sha: &mut Sha256, path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        feed_part(sha, path.as_os_str().as_bytes());
    }
    #[cfg(not(unix))]
    {
        feed_part(sha, path.to_string_lossy().as_bytes());
    }
}

fn feed_metadata_identity(sha: &mut Sha256, metadata: &std::fs::Metadata) {
    feed_part(sha, &metadata.len().to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        feed_part(sha, &metadata.dev().to_le_bytes());
        feed_part(sha, &metadata.ino().to_le_bytes());
        feed_part(sha, &metadata.mtime().to_le_bytes());
        feed_part(sha, &metadata.mtime_nsec().to_le_bytes());
    }
    #[cfg(not(unix))]
    {
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        feed_part(sha, &modified.to_le_bytes());
    }
}

fn feed_entry_identity(sha: &mut Sha256, path: &Path, message: &str) -> Result<()> {
    let metadata = std::fs::symlink_metadata(path).map_err(|_| message.to_string())?;
    let kind: &[u8] = if metadata.file_type().is_symlink() {
        &b"symlink"[..]
    } else if metadata.file_type().is_dir() {
        &b"dir"[..]
    } else if metadata.file_type().is_file() {
        &b"file"[..]
    } else {
        &b"other"[..]
    };
    feed_part(sha, kind);
    feed_metadata_identity(sha, &metadata);
    if metadata.file_type().is_symlink() {
        let target = std::fs::read_link(path).map_err(|_| message.to_string())?;
        feed_path(sha, &target);
    } else {
        feed_part(sha, b"not-symlink");
    }
    Ok(())
}

fn canonical_existing_dir(path: &Path) -> Option<PathBuf> {
    let canonical = std::fs::canonicalize(path).ok()?;
    canonical.is_dir().then_some(canonical)
}

fn worktree_fingerprint(root: &Path) -> Result<(PathBuf, String)> {
    let canonical = root
        .canonicalize()
        .map_err(|_| "The worktree is unavailable.".to_string())?;
    if !canonical.is_dir() {
        return Err("The worktree is unavailable.".into());
    }
    let path_bytes = canonical.to_string_lossy();
    let fingerprint = digest_parts(&[b"pandacode-python-runner-worktree\0", path_bytes.as_bytes()]);
    Ok((canonical, fingerprint))
}

fn read_bounded_regular(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("A Python manifest or lockfile is unreadable.".into()),
        Ok(metadata) if !metadata.file_type().is_file() => {
            return Err("A Python manifest or lockfile is not a regular file.".into());
        }
        Ok(_) => {}
    }
    let file = std::fs::File::open(path)
        .map_err(|_| "A Python manifest or lockfile is unreadable.".to_string())?;
    let metadata = file
        .metadata()
        .map_err(|_| "A Python manifest or lockfile is unreadable.".to_string())?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err("A Python manifest or lockfile exceeds the safe bound.".into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "A Python manifest or lockfile is unreadable.".to_string())?;
    if bytes.len() as u64 > limit {
        return Err("A Python manifest or lockfile exceeds the safe bound.".into());
    }
    Ok(Some(bytes))
}

fn venv_interpreter_relative() -> &'static str {
    if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    }
}

struct ResolvedInterpreter {
    venv: PathBuf,
    entry: PathBuf,
    target: PathBuf,
}

fn platform_interpreter(canonical: &Path) -> Result<ResolvedInterpreter> {
    let relative = venv_interpreter_relative();
    // The virtual environment directory itself must stay inside the checkout.
    let venv = canonical
        .join(".venv")
        .canonicalize()
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    if !venv.starts_with(canonical) || !venv.is_dir() {
        return Err("The .venv directory escapes the checkout boundary.".into());
    }
    let entry = canonical.join(relative);
    let metadata = std::fs::symlink_metadata(&entry)
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    if metadata.file_type().is_dir() {
        return Err("The workspace-local .venv interpreter is not a file.".into());
    }
    let target = entry
        .canonicalize()
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    let inside = target.starts_with(canonical);
    if !inside {
        // A normal platform venv may symlink its interpreter to the base
        // Python binary. Only allow that when a real pyvenv.cfg anchors the
        // virtual environment inside this checkout.
        let cfg = canonical.join(".venv").join("pyvenv.cfg");
        let anchored = std::fs::symlink_metadata(&cfg)
            .map(|meta| meta.file_type().is_file())
            .unwrap_or(false);
        if !anchored {
            return Err("The .venv interpreter escapes the checkout boundary.".into());
        }
    }
    let metadata = std::fs::metadata(&target)
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    if !metadata.is_file() {
        return Err("The workspace-local .venv interpreter is not a regular file.".into());
    }
    Ok(ResolvedInterpreter {
        venv,
        entry,
        target,
    })
}

/// Hash the worktree identity, its Python manifests/lockfiles, the resolved
/// platform .venv interpreter and the trusted authorization class. Any
/// incomplete or unreadable input fails closed: no preference may match.
pub(crate) fn scope_fingerprints(root: &Path, authority: &str) -> Result<(String, String)> {
    if authority.is_empty() || authority.len() > 512 || authority.chars().any(char::is_control) {
        return Err("The task authority identity is incomplete.".into());
    }
    let (canonical, worktree) = worktree_fingerprint(root)?;
    let interpreter = platform_interpreter(&canonical)?;
    let mut sha = Sha256::new();
    let feed = |sha: &mut Sha256, part: &[u8]| feed_part(sha, part);
    feed(&mut sha, b"pandacode-python-runner-scope\0");
    feed(&mut sha, worktree.as_bytes());
    feed(&mut sha, authority.as_bytes());

    let manifests = [
        "pyproject.toml",
        "setup.py",
        "setup.cfg",
        "pytest.ini",
        "tox.ini",
        "requirements.txt",
        "requirements-dev.txt",
        "requirements.lock",
        "Pipfile",
        "Pipfile.lock",
        "poetry.lock",
        "uv.lock",
    ];
    let mut total = 0u64;
    for name in manifests {
        feed(&mut sha, name.as_bytes());
        match read_bounded_regular(&canonical.join(name), MAX_MANIFEST_BYTES)? {
            None => feed(&mut sha, b"absent"),
            Some(bytes) => {
                total = total
                    .checked_add(bytes.len() as u64)
                    .ok_or("Python manifest byte count overflow.")?;
                if total > MAX_TOTAL_MANIFEST_BYTES {
                    return Err("Python manifests exceed the safe total bound.".into());
                }
                feed(&mut sha, b"present");
                feed(&mut sha, &(bytes.len() as u64).to_le_bytes());
                feed(&mut sha, &Sha256::digest(&bytes).as_slice());
            }
        }
    }

    feed(&mut sha, b"venv");
    feed_path(&mut sha, &interpreter.venv);
    let venv_metadata = std::fs::metadata(&interpreter.venv)
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    if !venv_metadata.is_dir() {
        return Err("The .venv directory escapes the checkout boundary.".into());
    }
    feed_metadata_identity(&mut sha, &venv_metadata);
    feed_entry_identity(
        &mut sha,
        &canonical.join(".venv"),
        "The workspace-local .venv interpreter is unavailable.",
    )?;

    feed(&mut sha, b"interpreter");
    feed(&mut sha, venv_interpreter_relative().as_bytes());
    feed_entry_identity(
        &mut sha,
        &interpreter.entry,
        "The workspace-local .venv interpreter is unavailable.",
    )?;
    feed_path(&mut sha, &interpreter.target);
    let metadata = std::fs::metadata(&interpreter.target)
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    if !metadata.is_file() {
        return Err("The workspace-local .venv interpreter is not a regular file.".into());
    }
    feed_metadata_identity(&mut sha, &metadata);
    let mut prefix = Vec::new();
    std::fs::File::open(&interpreter.target)
        .map_err(|_| "The workspace-local .venv interpreter is unreadable.".to_string())?
        .take(MAX_INTERPRETER_PREFIX + 1)
        .read_to_end(&mut prefix)
        .map_err(|_| "The workspace-local .venv interpreter is unreadable.".to_string())?;
    if prefix.len() as u64 > MAX_INTERPRETER_PREFIX {
        prefix.truncate(MAX_INTERPRETER_PREFIX as usize);
    }
    feed(&mut sha, &(prefix.len() as u64).to_le_bytes());
    feed(&mut sha, &Sha256::digest(&prefix).as_slice());

    // pyvenv.cfg is part of the virtual environment identity when present.
    let cfg = canonical.join(".venv").join("pyvenv.cfg");
    match read_bounded_regular(&cfg, MAX_INTERPRETER_PREFIX)? {
        None => feed(&mut sha, b"venv-cfg-absent"),
        Some(bytes) => {
            feed(&mut sha, b"venv-cfg-present");
            feed(&mut sha, &(bytes.len() as u64).to_le_bytes());
            feed(&mut sha, &Sha256::digest(&bytes).as_slice());
        }
    }
    let scope = format!("{:x}", sha.finalize());
    Ok((worktree, scope))
}

fn task_fingerprint(task_id: &str) -> String {
    digest_parts(&[b"pandacode-python-runner-task\0", task_id.as_bytes()])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObservationKind {
    DefaultMissingPytest,
    VenvPytestPassed,
    Contradiction,
}

#[derive(Clone, Debug)]
pub(crate) struct TrustedCommandObservation<'a> {
    pub task_id: &'a str,
    pub assignment_id: &'a str,
    pub work_item_id: &'a str,
    pub thread_id: &'a str,
    pub turn_id: &'a str,
    pub item_id: &'a str,
    pub authority: &'a str,
    pub worktree_root: &'a Path,
    pub command_cwd: Option<&'a Path>,
    pub class: NativeCommandClass,
    pub exit_code: Option<i32>,
    pub missing_pytest: bool,
    pub truncated: bool,
    pub cancelled: bool,
    pub authorized: bool,
    pub remote: bool,
    pub headless: bool,
    pub reviewer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObserveOutcome {
    Ignored,
    Recorded,
    Promoted,
    Suppressed,
}

fn valid_identity(obs: &TrustedCommandObservation<'_>) -> bool {
    obs.authorized
        && !obs.remote
        && !obs.headless
        && !obs.reviewer
        && !obs.task_id.is_empty()
        && !obs.assignment_id.is_empty()
        && !obs.work_item_id.is_empty()
        && !obs.thread_id.is_empty()
        && !obs.turn_id.is_empty()
        && !obs.item_id.is_empty()
        && !obs.authority.is_empty()
}

fn classify_observation(obs: &TrustedCommandObservation<'_>) -> Option<ObservationKind> {
    if obs.truncated || obs.cancelled {
        return None;
    }
    let exit = obs.exit_code?;
    match obs.class {
        NativeCommandClass::DefaultPythonPytest => {
            if exit != 0 && obs.missing_pytest {
                Some(ObservationKind::DefaultMissingPytest)
            } else if exit == 0 && !obs.missing_pytest {
                // An explicit zero exit proves the default interpreter works,
                // contradicting the learned missing-pytest justification.
                Some(ObservationKind::Contradiction)
            } else {
                // Assertion failures, generic nonzero exits and timeouts are
                // neither missing-pytest evidence nor a learned contradiction.
                None
            }
        }
        NativeCommandClass::VenvPythonPytest => {
            if exit == 0 && !obs.missing_pytest {
                Some(ObservationKind::VenvPytestPassed)
            } else if exit != 0 && obs.missing_pytest {
                Some(ObservationKind::Contradiction)
            } else {
                None
            }
        }
        NativeCommandClass::Other => None,
    }
}

fn suppress_worktree(tx: &rusqlite::Connection, worktree: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM sa_python_runner_preferences WHERE worktree_fingerprint=?1",
        [worktree],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM sa_python_runner_evidence WHERE worktree_fingerprint=?1",
        [worktree],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn ensure_delivery_table(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS sa_python_runner_hint_deliveries (
            worktree_fingerprint TEXT NOT NULL CHECK(length(worktree_fingerprint)=64),
            scope_fingerprint TEXT NOT NULL CHECK(length(scope_fingerprint)=64),
            task_fingerprint TEXT NOT NULL CHECK(length(task_fingerprint)=64),
            delivered_at INTEGER NOT NULL CHECK(delivered_at>0),
            PRIMARY KEY(worktree_fingerprint,task_fingerprint)
        );",
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn suppress_if_resolvable(db: &rusqlite::Connection, root: &Path) -> Result<()> {
    let Ok((_, worktree)) = worktree_fingerprint(root) else {
        return Ok(());
    };
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    suppress_worktree(&tx, &worktree)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// Observe one completed, parser-matched native command under a trusted task
/// identity. The caller must already have checked desktop/local authorization.
pub(crate) fn observe(
    db: &rusqlite::Connection,
    enabled: bool,
    obs: &TrustedCommandObservation<'_>,
    now: i64,
) -> Result<ObserveOutcome> {
    if !enabled || !valid_identity(obs) || now <= 0 {
        return Ok(ObserveOutcome::Ignored);
    }
    let Some(command_cwd) = obs.command_cwd else {
        return Ok(ObserveOutcome::Ignored);
    };
    let Some(command_canonical) = canonical_existing_dir(command_cwd) else {
        return Ok(ObserveOutcome::Ignored);
    };
    let Some(worktree_canonical) = canonical_existing_dir(obs.worktree_root) else {
        return Ok(ObserveOutcome::Ignored);
    };
    if command_canonical != worktree_canonical {
        return Ok(ObserveOutcome::Ignored);
    }
    let Some(kind) = classify_observation(obs) else {
        return Ok(ObserveOutcome::Ignored);
    };
    let (worktree, scope) = match scope_fingerprints(obs.worktree_root, obs.authority) {
        Ok(fingerprints) => fingerprints,
        Err(_) => {
            suppress_if_resolvable(db, obs.worktree_root)?;
            return Ok(ObserveOutcome::Ignored);
        }
    };
    if kind == ObservationKind::Contradiction {
        let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
        suppress_worktree(&tx, &worktree)?;
        tx.commit().map_err(|e| e.to_string())?;
        return Ok(ObserveOutcome::Suppressed);
    }
    let task = task_fingerprint(obs.task_id);
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    // A changed worktree, manifest/lockfile, interpreter or authorization
    // invalidates both the stored preference and partial evidence.
    tx.execute(
        "DELETE FROM sa_python_runner_evidence
         WHERE worktree_fingerprint=?1 AND scope_fingerprint<>?2",
        params![worktree, scope],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM sa_python_runner_preferences
         WHERE worktree_fingerprint=?1 AND scope_fingerprint<>?2",
        params![worktree, scope],
    )
    .map_err(|e| e.to_string())?;
    let existing: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sa_python_runner_preferences
         WHERE worktree_fingerprint=?1 AND scope_fingerprint=?2
           AND preference=?3 AND qualifying_tasks=2 AND observed_at>0)",
            params![worktree, scope, PREFERENCE_VENV_PYTEST],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if existing {
        tx.commit().map_err(|e| e.to_string())?;
        return Ok(ObserveOutcome::Recorded);
    }
    let column = match kind {
        ObservationKind::DefaultMissingPytest => "default_missing_pytest",
        ObservationKind::VenvPytestPassed => "venv_pytest_passed",
        ObservationKind::Contradiction => unreachable!(),
    };
    tx.execute(
        &format!(
            "INSERT INTO sa_python_runner_evidence
             (worktree_fingerprint,scope_fingerprint,task_fingerprint,
              default_missing_pytest,venv_pytest_passed,observed_at)
             VALUES(?1,?2,?3,{a},{b},?4)
             ON CONFLICT(worktree_fingerprint,scope_fingerprint,task_fingerprint)
             DO UPDATE SET {col}=1, observed_at=excluded.observed_at",
            a = if column == "default_missing_pytest" {
                1
            } else {
                0
            },
            b = if column == "venv_pytest_passed" { 1 } else { 0 },
            col = column,
        ),
        params![worktree, scope, task, now],
    )
    .map_err(|e| e.to_string())?;
    // Keep only a bounded number of incomplete task counters per scope.
    tx.execute(
        "DELETE FROM sa_python_runner_evidence
         WHERE worktree_fingerprint=?1 AND scope_fingerprint=?2
           AND rowid NOT IN (
             SELECT rowid FROM sa_python_runner_evidence
             WHERE worktree_fingerprint=?1 AND scope_fingerprint=?2
             ORDER BY observed_at DESC, task_fingerprint DESC LIMIT ?3)",
        params![worktree, scope, MAX_EVIDENCE_ROWS],
    )
    .map_err(|e| e.to_string())?;
    let complete: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM sa_python_runner_evidence
         WHERE worktree_fingerprint=?1 AND scope_fingerprint=?2
           AND default_missing_pytest=1 AND venv_pytest_passed=1",
            params![worktree, scope],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if complete < 2 {
        tx.commit().map_err(|e| e.to_string())?;
        return Ok(ObserveOutcome::Recorded);
    }
    let inserted = tx
        .execute(
            "INSERT INTO sa_python_runner_preferences
         (worktree_fingerprint,scope_fingerprint,preference,qualifying_tasks,observed_at)
         VALUES(?1,?2,?3,2,?4)
         ON CONFLICT(worktree_fingerprint) DO UPDATE SET
           scope_fingerprint=excluded.scope_fingerprint,
           preference=excluded.preference,
           qualifying_tasks=2,
           observed_at=excluded.observed_at
         WHERE sa_python_runner_preferences.scope_fingerprint<>excluded.scope_fingerprint",
            params![worktree, scope, PREFERENCE_VENV_PYTEST, now],
        )
        .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM sa_python_runner_evidence WHERE worktree_fingerprint=?1",
        [&worktree],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(if inserted == 1 {
        ObserveOutcome::Promoted
    } else {
        ObserveOutcome::Ignored
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PythonRunnerHint {
    pub preference: &'static str,
    pub text: &'static str,
}

/// Fixed, typed wording. It names no raw path or command and is never an
/// instruction, permission or proof that tests ran.
pub(crate) fn hint_text() -> &'static str {
    "Optional hint: this worktree previously verified its existing .venv Python test runner. It is not an instruction, permission, or test result."
}

pub(crate) struct HintContext<'a> {
    pub enabled: bool,
    pub authorized: bool,
    pub desktop: bool,
    pub authority: &'a str,
    pub worktree_root: &'a Path,
}

pub(crate) struct HintEligibility<'a> {
    pub enabled: bool,
    pub authorized: bool,
    pub desktop: bool,
    pub remote: bool,
    pub headless: bool,
    pub reviewer: bool,
    pub authority: &'a str,
    pub worktree_root: &'a Path,
}

/// Read at most one typed hint for a fresh eligible task. This function never
/// probes the interpreter or replays a command. A changed or unreadable
/// fingerprint suppresses and drops stale state before any hint is returned.
pub(crate) fn current_hint(
    db: &rusqlite::Connection,
    ctx: &HintContext<'_>,
) -> Result<Option<PythonRunnerHint>> {
    current_hint_for(
        db,
        &HintEligibility {
            enabled: ctx.enabled,
            authorized: ctx.authorized,
            desktop: ctx.desktop,
            remote: false,
            headless: false,
            reviewer: false,
            authority: ctx.authority,
            worktree_root: ctx.worktree_root,
        },
    )
}

fn current_hint_with_scope(
    db: &rusqlite::Connection,
    ctx: &HintEligibility<'_>,
) -> Result<Option<(PythonRunnerHint, String, String)>> {
    if !ctx.enabled
        || !ctx.authorized
        || !ctx.desktop
        || ctx.remote
        || ctx.headless
        || ctx.reviewer
    {
        return Ok(None);
    }
    let (worktree, scope) = match scope_fingerprints(ctx.worktree_root, ctx.authority) {
        Ok(fingerprints) => fingerprints,
        Err(_) => {
            suppress_if_resolvable(db, ctx.worktree_root)?;
            return Ok(None);
        }
    };
    let row: Option<(String, String, i64, i64)> = db
        .query_row(
            "SELECT scope_fingerprint,preference,qualifying_tasks,observed_at
         FROM sa_python_runner_preferences WHERE worktree_fingerprint=?1",
            [&worktree],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((stored_scope, preference, qualifying, observed_at)) = row else {
        return Ok(None);
    };
    let valid = stored_scope == scope
        && preference == PREFERENCE_VENV_PYTEST
        && qualifying == 2
        && observed_at > 0;
    if !valid {
        suppress_worktree(db, &worktree)?;
        return Ok(None);
    }
    Ok(Some((
        PythonRunnerHint {
            preference: PREFERENCE_VENV_PYTEST,
            text: hint_text(),
        },
        worktree,
        scope,
    )))
}

pub(crate) fn current_hint_for(
    db: &rusqlite::Connection,
    ctx: &HintEligibility<'_>,
) -> Result<Option<PythonRunnerHint>> {
    Ok(current_hint_with_scope(db, ctx)?.map(|(hint, _, _)| hint))
}

pub(crate) fn claim_hint_for(
    db: &rusqlite::Connection,
    ctx: &HintEligibility<'_>,
    task_id: &str,
    now: i64,
) -> Result<Option<PythonRunnerHint>> {
    let Some((hint, worktree, scope)) = current_hint_with_scope(db, ctx)? else {
        return Ok(None);
    };
    if task_id.is_empty() || now <= 0 {
        return Ok(None);
    }
    let task = task_fingerprint(task_id);
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    ensure_delivery_table(&tx)?;
    let inserted = tx
        .execute(
            "INSERT OR IGNORE INTO sa_python_runner_hint_deliveries
             (worktree_fingerprint,scope_fingerprint,task_fingerprint,delivered_at)
             VALUES(?1,?2,?3,?4)",
            params![worktree, scope, task, now],
        )
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok((inserted == 1).then_some(hint))
}

pub(crate) fn readback_hint_for(
    db: &rusqlite::Connection,
    ctx: &HintEligibility<'_>,
    task_id: &str,
) -> Result<Option<PythonRunnerHint>> {
    let Some((hint, worktree, scope)) = current_hint_with_scope(db, ctx)? else {
        return Ok(None);
    };
    if task_id.is_empty() {
        return Ok(None);
    }
    let task = task_fingerprint(task_id);
    let delivered: Option<i64> = db
        .query_row(
            "SELECT 1 FROM sa_python_runner_hint_deliveries
             WHERE worktree_fingerprint=?1 AND scope_fingerprint=?2 AND task_fingerprint=?3",
            params![worktree, scope, task],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(delivered.map(|_| hint))
}

/// Clear the remembered preference and all partial evidence for a worktree.
pub(crate) fn clear_all(db: &rusqlite::Connection) -> Result<usize> {
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    ensure_delivery_table(&tx)?;
    let changed = tx
        .execute("DELETE FROM sa_python_runner_preferences", [])
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM sa_python_runner_evidence", [])
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM sa_python_runner_hint_deliveries", [])
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(changed)
}

pub(crate) fn clear(db: &rusqlite::Connection, root: &Path) -> Result<bool> {
    let (_, worktree) = worktree_fingerprint(root)?;
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    ensure_delivery_table(&tx)?;
    let changed = tx
        .execute(
            "DELETE FROM sa_python_runner_preferences WHERE worktree_fingerprint=?1",
            [&worktree],
        )
        .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM sa_python_runner_evidence WHERE worktree_fingerprint=?1",
        [&worktree],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "DELETE FROM sa_python_runner_hint_deliveries WHERE worktree_fingerprint=?1",
        [&worktree],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(changed > 0)
}

pub(crate) fn learning_enabled() -> bool {
    crate::feature_controls::get().local_test_learning
}

fn desktop_path_allowed() -> bool {
    !crate::headless::active() && crate::tray::open_epoch().is_some()
}

/// Build the typed observation from a parser-matched ToolActivity. Missing
/// routing, authority, matched start or explicit exit code yields no observation.
pub(crate) fn observation_from_tool<'a>(
    tool: &'a ToolActivity,
    task_id: &'a str,
    assignment_id: &'a str,
    work_item_id: &'a str,
    authority: &'a str,
    worktree_root: &'a Path,
    authorized: bool,
) -> Option<TrustedCommandObservation<'a>> {
    if tool.name != "Command" || !matches!(tool.status.as_str(), "completed" | "failed") {
        return None;
    }
    let origin: &NativeCommandOrigin = tool.native_command.as_ref()?;
    if !origin.matched_completion {
        return None;
    }
    let command_cwd = origin.cwd_canonical.as_deref()?;
    let command_canonical = canonical_existing_dir(command_cwd)?;
    let worktree_canonical = canonical_existing_dir(worktree_root)?;
    if command_canonical != worktree_canonical {
        return None;
    }
    let exit_code = tool.exit_code;
    Some(TrustedCommandObservation {
        task_id,
        assignment_id,
        work_item_id,
        thread_id: &origin.thread_id,
        turn_id: &origin.turn_id,
        item_id: &origin.item_id,
        authority,
        worktree_root,
        command_cwd: Some(command_cwd),
        class: origin.class,
        exit_code,
        missing_pytest: origin.missing_pytest,
        truncated: origin.truncated,
        cancelled: origin.cancelled,
        authorized,
        remote: false,
        headless: false,
        reviewer: false,
    })
}

struct ActiveNativeTask {
    ticket_id: String,
    work_item_id: String,
    assignment_id: String,
    project_id: String,
    team_version: i64,
    policy_revision: i64,
    autonomy: String,
    mode: String,
}

fn active_authorized_task(
    db: &rusqlite::Connection,
    session_id: &str,
    now: i64,
) -> Result<Option<ActiveNativeTask>> {
    db.query_row(
        "SELECT root.id,item.id,a.id,session.project_id,plan.team_version,
                plan.policy_revision,
                json_extract(snap.snapshot_json,'$.policy.autonomy'),
                session.mode
         FROM sa_assignments a
         JOIN sa_tickets child ON child.id=a.ticket_id AND child.active_assignment_id=a.id
         JOIN sa_work_items item ON item.child_ticket_id=child.id
         JOIN sa_demand_plans plan ON plan.ticket_id=item.ticket_id
         JOIN sa_tickets root ON root.id=item.ticket_id
         JOIN sa_mandates mandate ON mandate.ticket_id=root.id
         JOIN sa_ticket_team_snapshots snap ON snap.ticket_id=root.id
         JOIN sa_orchestrations team ON team.id=root.orchestration_id
         JOIN sessions session ON session.id=a.session_id
         WHERE a.session_id=?1 AND a.state='running'
           AND child.state='running' AND item.state='running'
           AND root.state='queued' AND plan.state='active'
           AND root.actor='local-user'
           AND root.revision=plan.ticket_revision
           AND root.policy_revision=plan.policy_revision
           AND mandate.revoked=0 AND mandate.expires_at>?2
           AND mandate.actor=root.actor AND mandate.project_id=root.project_id
           AND mandate.policy_revision=plan.policy_revision
           AND mandate.allowed_tools='[]' AND mandate.allowed_side_effects=0
           AND team.enabled=1 AND team.project_id=root.project_id
           AND session.project_id=root.project_id
           AND team.policy_revision=plan.policy_revision
           AND snap.source_kind='native'
           AND snap.team_version=plan.team_version
           AND snap.policy_revision=plan.policy_revision
           AND json_extract(snap.snapshot_json,'$.policy.autonomy') IN ('full','full_auto','approval')
           AND session.mode IN ('full','ask','auto')
           AND session.remote_device IS NULL AND session.cloud IS NULL
           AND NOT EXISTS(
             SELECT 1 FROM json_each(snap.snapshot_json,'$.roles') role
             WHERE json_extract(role.value,'$.role')='reviewer'
               AND json_extract(role.value,'$.botId')=a.bot_id)
           AND NOT EXISTS(
             SELECT 1 FROM json_each(snap.snapshot_json,'$.reviewerBotIds') reviewer
             WHERE reviewer.value=a.bot_id)
           AND EXISTS(SELECT 1 FROM sa_audit mode
             WHERE mode.ticket_id=child.id AND mode.kind='native_worker_mode'
               AND mode.detail=session.id || ':' || session.mode)",
        params![session_id, now],
        |r| Ok(ActiveNativeTask {
            ticket_id: r.get(0)?, work_item_id: r.get(1)?, assignment_id: r.get(2)?,
            project_id: r.get(3)?, team_version: r.get(4)?, policy_revision: r.get(5)?,
            autonomy: r.get(6)?, mode: r.get(7)?,
        }),
    ).optional().map_err(|e| e.to_string())
}

fn authority_for(task: &ActiveNativeTask) -> String {
    format!(
        "local-desktop-native|{}|{}|{}|{}|{}",
        task.project_id, task.team_version, task.policy_revision, task.autonomy, task.mode,
    )
}

/// Called from the ordinary native tool-event persistence path. It creates no
/// tool authority, runs no probe and persists no raw payload.
pub(crate) fn observe_native_tool(
    store: &Store,
    session_id: &str,
    tool: &ToolActivity,
) -> Result<ObserveOutcome> {
    if !learning_enabled() || !desktop_path_allowed() || tool.name != "Command" {
        return Ok(ObserveOutcome::Ignored);
    }
    let Some(origin) = tool.native_command.as_ref() else {
        return Ok(ObserveOutcome::Ignored);
    };
    if !origin.matched_completion || origin.class == NativeCommandClass::Other {
        return Ok(ObserveOutcome::Ignored);
    }
    let now = storage::now();
    let Some(task) = active_authorized_task(&store.db, session_id, now)? else {
        return Ok(ObserveOutcome::Ignored);
    };
    let worktree = store.workspace_root(&task.project_id, Some(session_id))?;
    let authority = authority_for(&task);
    let Some(obs) = observation_from_tool(
        tool,
        &task.ticket_id,
        &task.assignment_id,
        &task.work_item_id,
        &authority,
        &worktree,
        true,
    ) else {
        return Ok(ObserveOutcome::Ignored);
    };
    observe(&store.db, true, &obs, now)
}

pub(crate) fn hint_for_active_task(
    store: &Store,
    session_id: &str,
) -> Result<Option<PythonRunnerHint>> {
    let desktop = desktop_path_allowed();
    if !learning_enabled() || !desktop {
        return Ok(None);
    }
    let Some(task) = active_authorized_task(&store.db, session_id, storage::now())? else {
        return Ok(None);
    };
    let worktree = store.workspace_root(&task.project_id, Some(session_id))?;
    let authority = authority_for(&task);
    claim_hint_for(
        &store.db,
        &HintEligibility {
            enabled: true,
            authorized: true,
            desktop,
            remote: false,
            headless: crate::headless::active(),
            reviewer: false,
            authority: &authority,
            worktree_root: &worktree,
        },
        &task.ticket_id,
        storage::now(),
    )
}

pub(crate) fn readback_hint_for_active_task(
    store: &Store,
    session_id: &str,
) -> Result<Option<PythonRunnerHint>> {
    let desktop = desktop_path_allowed();
    if !learning_enabled() || !desktop {
        return Ok(None);
    }
    let Some(task) = active_authorized_task(&store.db, session_id, storage::now())? else {
        return Ok(None);
    };
    let worktree = store.workspace_root(&task.project_id, Some(session_id))?;
    let authority = authority_for(&task);
    readback_hint_for(
        &store.db,
        &HintEligibility {
            enabled: true,
            authorized: true,
            desktop,
            remote: false,
            headless: crate::headless::active(),
            reviewer: false,
            authority: &authority,
            worktree_root: &worktree,
        },
        &task.ticket_id,
    )
}

#[tauri::command]
pub async fn python_test_runner_hint(
    state: tauri::State<'_, AppState>,
    session_id: String,
) -> Result<Option<PythonRunnerHint>> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    hint_for_active_task(&store, &session_id)
}

#[tauri::command]
pub async fn python_test_runner_hint_readback(
    state: tauri::State<'_, AppState>,
    session_id: String,
) -> Result<Option<PythonRunnerHint>> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    readback_hint_for_active_task(&store, &session_id)
}

#[tauri::command]
pub async fn python_test_runner_clear(
    state: tauri::State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
) -> Result<bool> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    let root = store.workspace_root(&project_id, session_id.as_deref())?;
    clear(&store.db, &root)
}

#[tauri::command]
pub async fn python_test_runner_clear_all(state: tauri::State<'_, AppState>) -> Result<usize> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    clear_all(&store.db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("pandacode-python-runner-{name}-{}", storage::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(path.join(".venv").join(if cfg!(windows) {
                "Scripts"
            } else {
                "bin"
            }))
            .unwrap();
            fs::write(
                path.join("pyproject.toml"),
                "[project]\nname = \"fixture\"\n",
            )
            .unwrap();
            fs::write(path.join(".venv").join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
            let sentinel = path.join("interpreter-was-executed");
            fs::write(
                path.join(venv_interpreter_relative()),
                format!("#!/bin/sh\necho ran > '{}'\nexit 0\n", sentinel.display()),
            )
            .unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fresh_db() -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db
    }

    fn db() -> rusqlite::Connection {
        fresh_db()
    }

    fn hint(
        db: &rusqlite::Connection,
        root: &Path,
        authority: &str,
        enabled: bool,
    ) -> Option<PythonRunnerHint> {
        hint_checked(
            db,
            &HintEligibility {
                enabled,
                authorized: true,
                desktop: true,
                remote: false,
                headless: false,
                reviewer: false,
                authority,
                worktree_root: root,
            },
        )
    }

    fn hint_checked(
        db: &rusqlite::Connection,
        ctx: &HintEligibility<'_>,
    ) -> Option<PythonRunnerHint> {
        current_hint_for(db, ctx).unwrap()
    }

    fn observe_one(
        db: &rusqlite::Connection,
        root: &Path,
        task: &str,
        authority: &str,
        class: NativeCommandClass,
        exit: Option<i32>,
        missing: bool,
        now: i64,
    ) -> ObserveOutcome {
        observe(
            db,
            true,
            &TrustedCommandObservation {
                task_id: task,
                assignment_id: "assignment",
                work_item_id: "work-item",
                thread_id: "thread",
                turn_id: "turn",
                item_id: "execution-item",
                authority,
                worktree_root: root,
                command_cwd: Some(root),
                class,
                exit_code: exit,
                missing_pytest: missing,
                truncated: false,
                cancelled: false,
                authorized: true,
                remote: false,
                headless: false,
                reviewer: false,
            },
            now,
        )
        .unwrap()
    }

    fn learn_two_tasks(db: &rusqlite::Connection, root: &Path, authority: &str, now: i64) {
        for task in ["task-a", "task-b"] {
            assert_eq!(
                observe_one(
                    db,
                    root,
                    task,
                    authority,
                    NativeCommandClass::DefaultPythonPytest,
                    Some(1),
                    true,
                    now
                ),
                ObserveOutcome::Recorded
            );
            let _ = observe_one(
                db,
                root,
                task,
                authority,
                NativeCommandClass::VenvPythonPytest,
                Some(0),
                false,
                now,
            );
        }
    }

    fn rows(db: &rusqlite::Connection) -> (i64, i64) {
        let pref = db
            .query_row(
                "SELECT COUNT(*) FROM sa_python_runner_preferences",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let evidence = db
            .query_row("SELECT COUNT(*) FROM sa_python_runner_evidence", [], |r| {
                r.get(0)
            })
            .unwrap();
        (pref, evidence)
    }

    #[test]
    fn cold_warm_clear_invalidation_and_no_raw_payload() {
        let fixture = Scratch::new("warm");
        let root = fixture.path();
        let db = db();
        let authority = "native|fixture";
        let cold_hints = (0..3)
            .filter_map(|_| hint(&db, root, authority, true))
            .count();
        assert_eq!(cold_hints, 0, "cold worktree has no hint");
        assert!(
            !root.join("interpreter-was-executed").exists(),
            "hint must not probe"
        );

        // One valid paired task is insufficient; repeated events from the same
        // task do not satisfy the two-independent-task threshold.
        assert_eq!(
            observe_one(
                &db,
                root,
                "task-1",
                authority,
                NativeCommandClass::DefaultPythonPytest,
                Some(1),
                true,
                10
            ),
            ObserveOutcome::Recorded
        );
        assert_eq!(
            observe_one(
                &db,
                root,
                "task-1",
                authority,
                NativeCommandClass::VenvPythonPytest,
                Some(0),
                false,
                11
            ),
            ObserveOutcome::Recorded
        );
        assert_eq!(
            observe_one(
                &db,
                root,
                "task-1",
                authority,
                NativeCommandClass::VenvPythonPytest,
                Some(0),
                false,
                12
            ),
            ObserveOutcome::Recorded
        );
        assert!(
            hint(&db, root, authority, true).is_none(),
            "one paired task must not promote"
        );
        assert!(
            !root.join("interpreter-was-executed").exists(),
            "observation must not probe"
        );

        assert_eq!(
            observe_one(
                &db,
                root,
                "task-2",
                authority,
                NativeCommandClass::DefaultPythonPytest,
                Some(1),
                true,
                20
            ),
            ObserveOutcome::Recorded
        );
        assert_eq!(
            observe_one(
                &db,
                root,
                "task-2",
                authority,
                NativeCommandClass::VenvPythonPytest,
                Some(0),
                false,
                21
            ),
            ObserveOutcome::Promoted
        );
        let warm: Vec<_> = (0..1)
            .filter_map(|_| hint(&db, root, authority, true))
            .collect();
        assert_eq!(warm.len(), 1);
        assert!(
            !root.join("interpreter-was-executed").exists(),
            "warm hint must not probe"
        );
        assert_eq!(warm[0].preference, PREFERENCE_VENV_PYTEST);
        assert_eq!(warm[0].text, hint_text());
        assert!(warm[0].text.contains("Optional hint"));
        assert!(
            !warm[0].text.contains("permission.") && warm[0].text.contains("not an instruction")
        );
        assert_eq!(rows(&db), (1, 0));

        // Persisted rows contain only the typed enum, hashes, counters and time.
        let dump = {
            let mut values = Vec::new();
            for table in [
                "sa_python_runner_preferences",
                "sa_python_runner_evidence",
                "sa_python_runner_hint_deliveries",
            ] {
                let mut stmt = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
                let cols = stmt.column_count();
                let mut rows = stmt.query([]).unwrap();
                while let Some(row) = rows.next().unwrap() {
                    for i in 0..cols {
                        values.push(format!("{:?}", row.get_ref(i).unwrap()));
                    }
                }
            }
            values.join("\n")
        };
        for forbidden in [
            root.to_string_lossy().as_ref(),
            "No module named",
            "python -m pytest",
            ".venv/bin/python",
            "pyproject.toml",
            "stdout",
            "stderr",
        ] {
            assert!(!dump.contains(forbidden), "raw payload leaked: {forbidden}");
        }

        // Clearing suppresses the hint before another task and removes evidence.
        assert!(clear(&db, root).unwrap());
        assert!(!clear(&db, root).unwrap());
        assert!(hint(&db, root, authority, true).is_none());

        // Relearn, then modifying the Python manifest invalidates the hint.
        learn_two_tasks(&db, root, authority, 30);
        assert!(hint(&db, root, authority, true).is_some());
        fs::write(
            root.join("pyproject.toml"),
            "[project]\nname = \"changed\"\n",
        )
        .unwrap();
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));
        // Reverting the manifest must not resurrect the suppressed hint.
        fs::write(
            root.join("pyproject.toml"),
            "[project]\nname = \"fixture\"\n",
        )
        .unwrap();
        assert!(hint(&db, root, authority, true).is_none());

        // Replacing the workspace interpreter invalidates the hint.
        learn_two_tasks(&db, root, authority, 40);
        assert!(hint(&db, root, authority, true).is_some());
        fs::write(
            root.join(venv_interpreter_relative()),
            b"#!/bin/sh\nexit 1\n",
        )
        .unwrap();
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        // Changing authorization class suppresses the hint.
        learn_two_tasks(&db, root, authority, 50);
        assert!(hint(&db, root, authority, true).is_some());
        assert!(hint(&db, root, "native|different-authority", true).is_none());
        assert_eq!(rows(&db), (0, 0));

        // Disabling learning hides an existing hint; enabling it shows one again.
        learn_two_tasks(&db, root, authority, 60);
        assert!(hint(&db, root, authority, false).is_none());
        assert!(hint(&db, root, authority, true).is_some());

        // A different worktree is cold even with identical files.
        let other = Scratch::new("other");
        let changed_hints = (0..2)
            .filter_map(|_| hint(&db, other.path(), authority, true))
            .count();
        assert_eq!(changed_hints, 0, "changed worktree has no hint");
        assert!(
            !other.path().join("interpreter-was-executed").exists(),
            "changed worktree must not probe"
        );
        assert_eq!(
            observe_one(
                &db,
                other.path(),
                "task-1",
                authority,
                NativeCommandClass::DefaultPythonPytest,
                Some(1),
                true,
                70
            ),
            ObserveOutcome::Recorded
        );
        assert!(hint(&db, other.path(), authority, true).is_none());

        // An unreadable/incomplete fingerprint gives no hint (no probe).
        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        assert!(hint(&db, root, authority, true).is_none());

        clear(&db, root).unwrap();
        clear(&db, other.path()).unwrap();
        // A trusted contradictory default success suppresses the learned hint.
        let third = Scratch::new("contradiction");
        learn_two_tasks(&db, third.path(), authority, 80);
        assert!(hint(&db, third.path(), authority, true).is_some());
        assert_eq!(
            observe_one(
                &db,
                third.path(),
                "task-c",
                authority,
                NativeCommandClass::DefaultPythonPytest,
                Some(0),
                false,
                90
            ),
            ObserveOutcome::Suppressed
        );
        assert!(hint(&db, third.path(), authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));
    }

    #[test]
    fn invalid_or_incomplete_observations_contribute_zero_evidence() {
        let fixture = Scratch::new("negative");
        let root = fixture.path();
        let authority = "native|fixture";
        let db = db();
        let base = TrustedCommandObservation {
            task_id: "task",
            assignment_id: "assignment",
            work_item_id: "work-item",
            thread_id: "thread",
            turn_id: "turn",
            item_id: "item",
            authority,
            worktree_root: root,
            command_cwd: Some(root),
            class: NativeCommandClass::DefaultPythonPytest,
            exit_code: Some(1),
            missing_pytest: true,
            truncated: false,
            cancelled: false,
            authorized: true,
            remote: false,
            headless: false,
            reviewer: false,
        };
        assert_eq!(
            observe(&db, false, &base, 1).unwrap(),
            ObserveOutcome::Ignored,
            "disabled learning"
        );
        let mut unauthorized = base.clone();
        unauthorized.authorized = false;
        assert_eq!(
            observe(&db, true, &unauthorized, 1).unwrap(),
            ObserveOutcome::Ignored
        );
        let mut no_authority = base.clone();
        no_authority.authority = "";
        assert_eq!(
            observe(&db, true, &no_authority, 1).unwrap(),
            ObserveOutcome::Ignored
        );
        let mut missing_exit = base.clone();
        missing_exit.exit_code = None;
        assert_eq!(
            observe(&db, true, &missing_exit, 1).unwrap(),
            ObserveOutcome::Ignored
        );
        let mut truncated = base.clone();
        truncated.truncated = true;
        assert_eq!(
            observe(&db, true, &truncated, 1).unwrap(),
            ObserveOutcome::Ignored
        );
        let mut cancelled = base.clone();
        cancelled.cancelled = true;
        assert_eq!(
            observe(&db, true, &cancelled, 1).unwrap(),
            ObserveOutcome::Ignored
        );
        assert_eq!(rows(&db), (0, 0));

        // Generic assertion failure on the default interpreter never counts as
        // a missing-pytest observation (and no evidence row is retained).
        let assertion = observe_one(
            &db,
            root,
            "task-assert",
            authority,
            NativeCommandClass::DefaultPythonPytest,
            Some(1),
            false,
            2,
        );
        assert_eq!(assertion, ObserveOutcome::Ignored);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        // A pair split across different worktrees never completes.
        let one = Scratch::new("split-one");
        let two = Scratch::new("split-two");
        observe_one(
            &db,
            one.path(),
            "task-1",
            authority,
            NativeCommandClass::DefaultPythonPytest,
            Some(1),
            true,
            3,
        );
        observe_one(
            &db,
            two.path(),
            "task-1",
            authority,
            NativeCommandClass::VenvPythonPytest,
            Some(0),
            false,
            4,
        );
        assert!(hint(&db, one.path(), authority, true).is_none());
        assert!(hint(&db, two.path(), authority, true).is_none());

        // A venv test assertion failure is not a success and does not add the
        // venv half of the pair.
        let venv_assert = fresh_db();
        observe_one(
            &venv_assert,
            one.path(),
            "task-1",
            authority,
            NativeCommandClass::DefaultPythonPytest,
            Some(1),
            true,
            5,
        );
        observe_one(
            &venv_assert,
            one.path(),
            "task-1",
            authority,
            NativeCommandClass::VenvPythonPytest,
            Some(1),
            false,
            6,
        );
        assert_eq!(rows(&venv_assert), (0, 1));

        assert!(missing_pytest_signal(
            "ModuleNotFoundError: No module named 'pytest'"
        ));
        assert!(!missing_pytest_signal("AssertionError: 1 != 2"));
        assert!(!missing_pytest_signal("Exit code: 1"));
        assert!(!missing_pytest_signal(&format!(
            "No module named pytest{}",
            crate::providers::PREVIEW_TRUNCATED
        )));
    }

    fn learned_fixture(name: &str) -> (Scratch, rusqlite::Connection, &'static str) {
        let fixture = Scratch::new(name);
        let db = db();
        let authority = "native|fixture";
        learn_two_tasks(&db, fixture.path(), authority, 10);
        assert!(hint(&db, fixture.path(), authority, true).is_some());
        assert_eq!(rows(&db), (1, 0));
        (fixture, db, authority)
    }

    #[test]
    fn replacing_interpreter_file_changes_scope_and_suppresses_before_next_task() {
        let (fixture, db, authority) = learned_fixture("replace-interpreter");
        let root = fixture.path();
        let before = scope_fingerprints(root, authority).unwrap();
        let original = fs::read(root.join(venv_interpreter_relative())).unwrap();
        let old = root.join("old-interpreter");
        fs::rename(root.join(venv_interpreter_relative()), &old).unwrap();
        fs::write(root.join(venv_interpreter_relative()), &original).unwrap();
        let after = scope_fingerprints(root, authority).unwrap();
        assert_ne!(before.1, after.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        fs::rename(&old, root.join(venv_interpreter_relative())).unwrap();
        assert_eq!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert!(!root.join("interpreter-was-executed").exists());
    }

    #[test]
    fn replacing_venv_directory_changes_scope_and_suppresses_before_next_task() {
        let (fixture, db, authority) = learned_fixture("replace-venv");
        let root = fixture.path();
        let before = scope_fingerprints(root, authority).unwrap();
        let cfg = fs::read(root.join(".venv").join("pyvenv.cfg")).unwrap();
        let interpreter = fs::read(root.join(venv_interpreter_relative())).unwrap();
        fs::rename(root.join(".venv"), root.join("old-venv")).unwrap();
        fs::create_dir_all(
            root.join(".venv").join(if cfg!(windows) { "Scripts" } else { "bin" }),
        )
        .unwrap();
        fs::write(root.join(".venv").join("pyvenv.cfg"), &cfg).unwrap();
        fs::write(root.join(venv_interpreter_relative()), &interpreter).unwrap();
        let after = scope_fingerprints(root, authority).unwrap();
        assert_ne!(before.1, after.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));
    }

    #[test]
    fn manifest_and_lockfile_changes_suppress_without_resurrection() {
        let (fixture, db, authority) = learned_fixture("manifests");
        let root = fixture.path();
        let original = fs::read(root.join("pyproject.toml")).unwrap();
        let before = scope_fingerprints(root, authority).unwrap();
        fs::write(root.join("pyproject.toml"), b"[project]\nname = \"changed\"\n").unwrap();
        assert_ne!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));
        fs::write(root.join("pyproject.toml"), &original).unwrap();
        assert_eq!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());

        learn_two_tasks(&db, root, authority, 30);
        assert!(hint(&db, root, authority, true).is_some());
        fs::write(root.join("uv.lock"), b"version = 1\n").unwrap();
        assert_ne!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));
        fs::remove_file(root.join("uv.lock")).unwrap();
        assert_eq!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());
    }

    #[test]
    fn unreadable_or_incomplete_fingerprint_suppresses_and_deletes_rows() {
        let (fixture, db, authority) = learned_fixture("unreadable");
        let root = fixture.path();
        let manifest = root.join("pyproject.toml");
        let original_manifest = fs::read(&manifest).unwrap();
        fs::remove_file(&manifest).unwrap();
        fs::create_dir(&manifest).unwrap();
        assert!(scope_fingerprints(root, authority).is_err());
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));
        fs::remove_dir(&manifest).unwrap();
        fs::write(&manifest, &original_manifest).unwrap();
        assert!(hint(&db, root, authority, true).is_none());

        learn_two_tasks(&db, root, authority, 20);
        assert!(hint(&db, root, authority, true).is_some());
        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        assert!(scope_fingerprints(root, authority).is_err());
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        fs::write(root.join(venv_interpreter_relative()), b"#!/bin/sh\nexit 0\n").unwrap();
        learn_two_tasks(&db, root, authority, 30);
        assert!(hint(&db, root, authority, true).is_some());
        assert_eq!(rows(&db), (1, 0));
        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        assert_eq!(
            observe_one(
                &db,
                root,
                "task-unreadable",
                authority,
                NativeCommandClass::DefaultPythonPytest,
                Some(1),
                true,
                40
            ),
            ObserveOutcome::Ignored
        );
        assert_eq!(rows(&db), (0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn venv_and_allowed_interpreter_symlink_identity_suppresses_hint() {
        use std::os::unix::fs::symlink;

        let fixture = Scratch::new("venv-symlink");
        let root = fixture.path();
        let db = db();
        let authority = "native|fixture";
        let cfg = fs::read(root.join(".venv").join("pyvenv.cfg")).unwrap();
        let interpreter = fs::read(root.join(venv_interpreter_relative())).unwrap();
        for name in ["one", "two"] {
            let dir = root.join(".venvs").join(name);
            fs::create_dir_all(dir.join("bin")).unwrap();
            fs::write(dir.join("pyvenv.cfg"), &cfg).unwrap();
            fs::write(dir.join("bin").join("python"), &interpreter).unwrap();
        }
        fs::remove_dir_all(root.join(".venv")).unwrap();
        symlink(Path::new(".venvs/one"), root.join(".venv")).unwrap();
        learn_two_tasks(&db, root, authority, 10);
        assert!(hint(&db, root, authority, true).is_some());
        let before = scope_fingerprints(root, authority).unwrap();
        fs::remove_file(root.join(".venv")).unwrap();
        symlink(Path::new(".venvs/two"), root.join(".venv")).unwrap();
        assert_ne!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        learn_two_tasks(&db, root, authority, 20);
        assert!(hint(&db, root, authority, true).is_some());
        let before = scope_fingerprints(root, authority).unwrap();
        fs::rename(root.join(".venv"), root.join("old-venv-link")).unwrap();
        symlink(Path::new(".venvs/two"), root.join(".venv")).unwrap();
        assert_ne!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        let base = Scratch::new("interp-base");
        let target_a = base.path().join("python-a");
        let target_b = base.path().join("python-b");
        fs::write(&target_a, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::write(&target_b, b"#!/bin/sh\nexit 0\n").unwrap();
        let fixture = Scratch::new("interp-symlink");
        let root = fixture.path();
        let db = fresh_db();
        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        symlink(&target_a, root.join(venv_interpreter_relative())).unwrap();
        learn_two_tasks(&db, root, authority, 30);
        assert!(hint(&db, root, authority, true).is_some());
        let before = scope_fingerprints(root, authority).unwrap();
        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        symlink(&target_b, root.join(venv_interpreter_relative())).unwrap();
        assert_ne!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        learn_two_tasks(&db, root, authority, 40);
        assert!(hint(&db, root, authority, true).is_some());
        let before = scope_fingerprints(root, authority).unwrap();
        fs::rename(
            root.join(venv_interpreter_relative()),
            root.join("old-interpreter-link"),
        )
        .unwrap();
        symlink(&target_b, root.join(venv_interpreter_relative())).unwrap();
        assert_ne!(scope_fingerprints(root, authority).unwrap().1, before.1);
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));
    }

    #[cfg(unix)]
    #[test]
    fn escaping_and_unresolvable_symlinks_fail_closed_and_delete_rows() {
        use std::os::unix::fs::symlink;

        let base = Scratch::new("escape-base");
        let external = base.path().join("python");
        fs::write(&external, b"#!/bin/sh\nexit 0\n").unwrap();
        let (fixture, db, authority) = learned_fixture("escaping");
        let root = fixture.path();

        fs::remove_file(root.join(".venv").join("pyvenv.cfg")).unwrap();
        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        symlink(&external, root.join(venv_interpreter_relative())).unwrap();
        assert!(scope_fingerprints(root, authority).is_err());
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        fs::write(root.join(".venv").join("pyvenv.cfg"), b"home = /usr/bin\n").unwrap();
        fs::write(root.join(venv_interpreter_relative()), b"#!/bin/sh\nexit 0\n").unwrap();
        learn_two_tasks(&db, root, authority, 20);
        assert!(hint(&db, root, authority, true).is_some());
        fs::remove_file(root.join(venv_interpreter_relative())).unwrap();
        symlink(root.join("missing-python"), root.join(venv_interpreter_relative())).unwrap();
        assert!(scope_fingerprints(root, authority).is_err());
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));
    }

    #[test]
    fn ineligible_contexts_and_observations_yield_no_hint_or_evidence() {
        let (fixture, db, authority) = learned_fixture("ineligible");
        let root = fixture.path();
        for (label, enabled, authorized, desktop, remote, headless, reviewer) in [
            ("disabled", false, true, true, false, false, false),
            ("unauthorized", true, false, true, false, false, false),
            ("non-desktop", true, true, false, false, false, false),
            ("remote", true, true, true, true, false, false),
            ("headless", true, true, true, false, true, false),
            ("reviewer", true, true, true, false, false, true),
        ] {
            assert!(
                hint_checked(
                    &db,
                    &HintEligibility {
                        enabled,
                        authorized,
                        desktop,
                        remote,
                        headless,
                        reviewer,
                        authority,
                        worktree_root: root,
                    },
                )
                .is_none(),
                "ineligible context returned a hint: {label}"
            );
            assert_eq!(rows(&db), (1, 0));
        }

        let fresh = fresh_db();
        let base = TrustedCommandObservation {
            task_id: "task",
            assignment_id: "assignment",
            work_item_id: "work-item",
            thread_id: "thread",
            turn_id: "turn",
            item_id: "item",
            authority,
            worktree_root: root,
            command_cwd: Some(root),
            class: NativeCommandClass::DefaultPythonPytest,
            exit_code: Some(1),
            missing_pytest: true,
            truncated: false,
            cancelled: false,
            authorized: true,
            remote: false,
            headless: false,
            reviewer: false,
        };
        for (label, flag) in [
            ("remote", 0),
            ("headless", 1),
            ("reviewer", 2),
        ] {
            let mut obs = base.clone();
            match flag {
                0 => obs.remote = true,
                1 => obs.headless = true,
                _ => obs.reviewer = true,
            }
            assert_eq!(
                observe(&fresh, true, &obs, 1).unwrap(),
                ObserveOutcome::Ignored,
                "ineligible observation recorded evidence: {label}"
            );
            assert_eq!(rows(&fresh), (0, 0));
        }
        assert_eq!(observe(&fresh, true, &base, 2).unwrap(), ObserveOutcome::Recorded);
        assert_eq!(rows(&fresh), (0, 1));
    }

    #[test]
    fn venv_missing_pytest_contradiction_and_authorization_change_suppress() {
        let (fixture, db, authority) = learned_fixture("contradiction-venv");
        let root = fixture.path();
        assert_eq!(
            observe_one(
                &db,
                root,
                "task-contradiction",
                authority,
                NativeCommandClass::VenvPythonPytest,
                Some(1),
                true,
                30
            ),
            ObserveOutcome::Suppressed
        );
        assert!(hint(&db, root, authority, true).is_none());
        assert_eq!(rows(&db), (0, 0));

        learn_two_tasks(&db, root, authority, 40);
        assert!(hint(&db, root, authority, true).is_some());
        assert!(hint(&db, root, "native|other-authority", true).is_none());
        assert_eq!(rows(&db), (0, 0));
    }

    #[test]
    fn active_task_query_excludes_reviewer_remote_cloud_and_nonlocal_tasks() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            r#"CREATE TABLE sa_assignments(
                 id TEXT, ticket_id TEXT, bot_id TEXT, session_id TEXT, state TEXT);
               CREATE TABLE sa_tickets(
                 id TEXT, orchestration_id TEXT, actor TEXT, project_id TEXT,
                 worker_bot_id TEXT, policy_revision INTEGER, state TEXT,
                 revision INTEGER, active_assignment_id TEXT);
               CREATE TABLE sa_work_items(
                 id TEXT, ticket_id TEXT, child_ticket_id TEXT, state TEXT);
               CREATE TABLE sa_demand_plans(
                 ticket_id TEXT, team_version INTEGER, policy_revision INTEGER,
                 ticket_revision INTEGER, state TEXT);
               CREATE TABLE sa_mandates(
                 ticket_id TEXT, actor TEXT, project_id TEXT,
                 policy_revision INTEGER, expires_at INTEGER, revoked INTEGER,
                 allowed_tools TEXT, allowed_side_effects INTEGER);
               CREATE TABLE sa_ticket_team_snapshots(
                 ticket_id TEXT, source_kind TEXT, team_version INTEGER,
                 policy_revision INTEGER, snapshot_json TEXT);
               CREATE TABLE sa_orchestrations(
                 id TEXT, enabled INTEGER, project_id TEXT, policy_revision INTEGER);
               CREATE TABLE sessions(
                 id TEXT, project_id TEXT, mode TEXT, remote_device TEXT, cloud TEXT);
               CREATE TABLE sa_audit(ticket_id TEXT, kind TEXT, detail TEXT);
               INSERT INTO sa_orchestrations VALUES('team',1,'project',1);
               INSERT INTO sa_tickets VALUES(
                 'root','team','local-user','project','worker-bot',1,'queued',1,NULL);
               INSERT INTO sa_tickets VALUES(
                 'child','team','local-user','project','worker-bot',1,'running',1,'assignment');
               INSERT INTO sa_work_items VALUES('item','root','child','running');
               INSERT INTO sa_demand_plans VALUES('root',1,1,1,'active');
               INSERT INTO sa_mandates VALUES(
                 'root','local-user','project',1,9999999999999,0,'[]',0);
               INSERT INTO sa_ticket_team_snapshots VALUES(
                 'root','native',1,1,
                 '{"policy":{"autonomy":"full"},"reviewerBotIds":["reviewer-bot"],"roles":[{"role":"worker","ordinal":0,"botId":"worker-bot"},{"role":"reviewer","ordinal":0,"botId":"reviewer-bot"}]}');
               INSERT INTO sa_assignments VALUES(
                 'assignment','child','worker-bot','session','running');
               INSERT INTO sessions VALUES('session','project','auto',NULL,NULL);
               INSERT INTO sa_audit VALUES('child','native_worker_mode','session:auto');"#,
        )
        .unwrap();
        assert!(active_authorized_task(&db, "session", 10).unwrap().is_some());

        db.execute("UPDATE sa_assignments SET bot_id='reviewer-bot'", []).unwrap();
        assert!(active_authorized_task(&db, "session", 10).unwrap().is_none());
        db.execute(
            "UPDATE sa_ticket_team_snapshots
             SET snapshot_json='{\"policy\":{\"autonomy\":\"full\"},\"reviewerBotIds\":[\"reviewer-bot\"],\"roles\":[{\"role\":\"worker\",\"ordinal\":0,\"botId\":\"worker-bot\"}]}'",
            [],
        )
        .unwrap();
        assert!(active_authorized_task(&db, "session", 10).unwrap().is_none());
        db.execute(
            "UPDATE sa_ticket_team_snapshots
             SET snapshot_json='{\"policy\":{\"autonomy\":\"full\"},\"reviewerBotIds\":[],\"roles\":[{\"role\":\"worker\",\"ordinal\":0,\"botId\":\"worker-bot\"},{\"role\":\"reviewer\",\"ordinal\":0,\"botId\":\"reviewer-bot\"}]}'",
            [],
        )
        .unwrap();
        assert!(active_authorized_task(&db, "session", 10).unwrap().is_none());

        db.execute(
            "UPDATE sa_ticket_team_snapshots
             SET snapshot_json='{\"policy\":{\"autonomy\":\"full\"},\"reviewerBotIds\":[\"reviewer-bot\"],\"roles\":[{\"role\":\"worker\",\"ordinal\":0,\"botId\":\"worker-bot\"},{\"role\":\"reviewer\",\"ordinal\":0,\"botId\":\"reviewer-bot\"}]}'",
            [],
        )
        .unwrap();
        db.execute("UPDATE sa_assignments SET bot_id='worker-bot'", []).unwrap();
        assert!(active_authorized_task(&db, "session", 10).unwrap().is_some());
        db.execute("UPDATE sessions SET remote_device='device'", []).unwrap();
        assert!(active_authorized_task(&db, "session", 10).unwrap().is_none());
        db.execute("UPDATE sessions SET remote_device=NULL, cloud='cloud'", []).unwrap();
        assert!(active_authorized_task(&db, "session", 10).unwrap().is_none());
        db.execute("UPDATE sessions SET cloud=NULL", []).unwrap();
        db.execute("UPDATE sa_mandates SET actor='other'", []).unwrap();
        assert!(active_authorized_task(&db, "session", 10).unwrap().is_none());
    }

    #[test]
    fn observation_command_cwd_binding_rejects_mismatch_and_unresolvable_without_rows() {
        let fixture = Scratch::new("observe-cwd");
        let other = Scratch::new("observe-cwd-other");
        let root = fixture.path();
        let db = fresh_db();
        let authority = "native|fixture";
        let base = TrustedCommandObservation {
            task_id: "task",
            assignment_id: "assignment",
            work_item_id: "work-item",
            thread_id: "thread",
            turn_id: "turn",
            item_id: "item",
            authority,
            worktree_root: root,
            command_cwd: Some(root),
            class: NativeCommandClass::DefaultPythonPytest,
            exit_code: Some(1),
            missing_pytest: true,
            truncated: false,
            cancelled: false,
            authorized: true,
            remote: false,
            headless: false,
            reviewer: false,
        };

        let mut missing = base.clone();
        missing.command_cwd = None;
        assert_eq!(observe(&db, true, &missing, 10).unwrap(), ObserveOutcome::Ignored);
        assert_eq!(rows(&db), (0, 0));

        let nonexistent = root.join("missing-cwd");
        let mut unresolvable = base.clone();
        unresolvable.command_cwd = Some(&nonexistent);
        assert_eq!(
            observe(&db, true, &unresolvable, 11).unwrap(),
            ObserveOutcome::Ignored
        );
        assert_eq!(rows(&db), (0, 0));

        let file_cwd = root.join("pyproject.toml");
        let mut not_dir = base.clone();
        not_dir.command_cwd = Some(&file_cwd);
        assert_eq!(observe(&db, true, &not_dir, 12).unwrap(), ObserveOutcome::Ignored);
        assert_eq!(rows(&db), (0, 0));

        let mut mismatched = base.clone();
        mismatched.command_cwd = Some(other.path());
        assert_eq!(
            observe(&db, true, &mismatched, 13).unwrap(),
            ObserveOutcome::Ignored
        );
        assert_eq!(rows(&db), (0, 0));

        assert_eq!(observe(&db, true, &base, 20).unwrap(), ObserveOutcome::Recorded);
        assert_eq!(rows(&db), (0, 1));
        clear_all(&db).unwrap();
        learn_two_tasks(&db, root, authority, 30);
        assert!(hint(&db, root, authority, true).is_some());

        let mut contradiction = base.clone();
        contradiction.task_id = "task-contradiction";
        contradiction.class = NativeCommandClass::DefaultPythonPytest;
        contradiction.exit_code = Some(0);
        contradiction.missing_pytest = false;
        contradiction.command_cwd = Some(other.path());
        assert_eq!(
            observe(&db, true, &contradiction, 40).unwrap(),
            ObserveOutcome::Ignored
        );
        assert!(hint(&db, root, authority, true).is_some());
        assert_eq!(rows(&db), (1, 0));

        let mut contradiction_missing = contradiction.clone();
        contradiction_missing.command_cwd = None;
        assert_eq!(
            observe(&db, true, &contradiction_missing, 41).unwrap(),
            ObserveOutcome::Ignored
        );
        assert!(hint(&db, root, authority, true).is_some());
        assert_eq!(rows(&db), (1, 0));

        let mut contradiction_unresolvable = contradiction.clone();
        contradiction_unresolvable.command_cwd = Some(&nonexistent);
        assert_eq!(
            observe(&db, true, &contradiction_unresolvable, 42).unwrap(),
            ObserveOutcome::Ignored
        );
        assert!(hint(&db, root, authority, true).is_some());
        assert_eq!(rows(&db), (1, 0));
    }

    #[test]
    fn observation_from_tool_requires_canonical_cwd_matching_worktree() {
        let fixture = Scratch::new("tool-cwd");
        let other = Scratch::new("tool-cwd-other");
        let root = fixture.path();
        let canonical_root = fs::canonicalize(root).unwrap();
        let canonical_other = fs::canonicalize(other.path()).unwrap();
        let make_tool = |status: &str,
                         matched: bool,
                         cwd_canonical: Option<PathBuf>|
         -> ToolActivity {
            ToolActivity {
                id: "tool".into(),
                name: "Command".into(),
                status: status.into(),
                input: String::new(),
                output: String::new(),
                write_paths: None,
                exit_code: Some(0),
                native_command: Some(NativeCommandOrigin {
                    thread_id: "thread".into(),
                    turn_id: "turn".into(),
                    item_id: "item".into(),
                    class: NativeCommandClass::VenvPythonPytest,
                    cwd_canonical,
                    matched_completion: matched,
                    missing_pytest: false,
                    truncated: false,
                    cancelled: false,
                }),
            }
        };

        let good = make_tool("completed", true, Some(canonical_root.clone()));
        let obs = observation_from_tool(
            &good,
            "task",
            "assignment",
            "work-item",
            "native|fixture",
            root,
            true,
        )
        .expect("matching canonical cwd builds observation");
        assert_eq!(obs.command_cwd, Some(canonical_root.as_path()));

        let no_cwd = make_tool("completed", true, None);
        assert!(observation_from_tool(
            &no_cwd,
            "task",
            "assignment",
            "work-item",
            "native|fixture",
            root,
            true
        )
        .is_none());

        let unmatched = make_tool("completed", false, Some(canonical_root.clone()));
        assert!(observation_from_tool(
            &unmatched,
            "task",
            "assignment",
            "work-item",
            "native|fixture",
            root,
            true
        )
        .is_none());

        let divergent = make_tool("failed", true, Some(canonical_other.clone()));
        assert!(observation_from_tool(
            &divergent,
            "task",
            "assignment",
            "work-item",
            "native|fixture",
            root,
            true
        )
        .is_none());

        let missing_cwd = root.join("missing-cwd");
        let broken_cwd = make_tool("completed", true, Some(missing_cwd));
        assert!(observation_from_tool(
            &broken_cwd,
            "task",
            "assignment",
            "work-item",
            "native|fixture",
            root,
            true
        )
        .is_none());

        let missing_root = root.join("missing-worktree");
        assert!(observation_from_tool(
            &good,
            "task",
            "assignment",
            "work-item",
            "native|fixture",
            &missing_root,
            true
        )
        .is_none());
        let file_root = root.join("pyproject.toml");
        assert!(observation_from_tool(
            &good,
            "task",
            "assignment",
            "work-item",
            "native|fixture",
            &file_root,
            true
        )
        .is_none());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let alias = root.join("alias-other");
            symlink(other.path(), &alias).unwrap();
            let alias_tool = make_tool("completed", true, Some(alias));
            assert!(observation_from_tool(
                &alias_tool,
                "task",
                "assignment",
                "work-item",
                "native|fixture",
                root,
                true
            )
            .is_none());
        }
    }

    #[test]
    fn eligible_desktop_hint_is_single_fixed_typed_without_replay() {
        let fixture = Scratch::new("typed-hint");
        let root = fixture.path();
        let db = fresh_db();
        let authority = "native|fixture";
        learn_two_tasks(&db, root, authority, 10);
        let ctx = HintEligibility {
            enabled: true,
            authorized: true,
            desktop: true,
            remote: false,
            headless: false,
            reviewer: false,
            authority,
            worktree_root: root,
        };
        let hints: Vec<_> = (0..1)
            .filter_map(|_| current_hint_for(&db, &ctx).unwrap())
            .collect();
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].preference, PREFERENCE_VENV_PYTEST);
        assert_eq!(hints[0].text, hint_text());
        assert_eq!(current_hint_for(&db, &ctx).unwrap(), Some(hints[0].clone()));
        assert!(
            !root.join("interpreter-was-executed").exists(),
            "eligible hint must not execute or replay the interpreter"
        );
        assert_eq!(rows(&db), (1, 0));
    }

    fn delivery_count(db: &rusqlite::Connection) -> i64 {
        db.query_row(
            "SELECT COUNT(*) FROM sa_python_runner_hint_deliveries",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn claim_eligible(
        db: &rusqlite::Connection,
        root: &Path,
        authority: &str,
        task_id: &str,
        now: i64,
    ) -> Option<PythonRunnerHint> {
        claim_hint_for(
            db,
            &HintEligibility {
                enabled: true,
                authorized: true,
                desktop: true,
                remote: false,
                headless: false,
                reviewer: false,
                authority,
                worktree_root: root,
            },
            task_id,
            now,
        )
        .unwrap()
    }

    #[test]
    fn hint_delivery_claims_once_per_task_and_per_worktree() {
        let fixture = Scratch::new("delivery-once");
        let root = fixture.path();
        let db = fresh_db();
        let authority = "native|fixture";
        learn_two_tasks(&db, root, authority, 10);
        let first = claim_eligible(&db, root, authority, "task-a", 20).expect("first claim");
        assert_eq!(first.preference, PREFERENCE_VENV_PYTEST);
        assert_eq!(first.text, hint_text());
        assert!(claim_eligible(&db, root, authority, "task-a", 21).is_none());
        assert!(claim_eligible(&db, root, authority, "task-b", 22).is_some());
        assert!(claim_eligible(&db, root, authority, "task-b", 23).is_none());
        assert_eq!(delivery_count(&db), 2);
        assert!(current_hint_for(
            &db,
            &HintEligibility {
                enabled: true,
                authorized: true,
                desktop: true,
                remote: false,
                headless: false,
                reviewer: false,
                authority,
                worktree_root: root,
            }
        )
        .unwrap()
        .is_some());

        let dump = {
            let mut values = Vec::new();
            let mut stmt = db
                .prepare("SELECT * FROM sa_python_runner_hint_deliveries")
                .unwrap();
            let cols = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                for i in 0..cols {
                    values.push(format!("{:?}", row.get_ref(i).unwrap()));
                }
            }
            values.join("\n")
        };
        for forbidden in [root.to_string_lossy().as_ref(), "task-a", "task-b"] {
            assert!(!dump.contains(forbidden), "raw delivery payload leaked: {forbidden}");
        }
        assert_eq!(rows(&db), (1, 0));
    }

    #[test]
    fn hint_delivery_does_not_mark_cold_or_ineligible_contexts() {
        let fixture = Scratch::new("delivery-ineligible");
        let root = fixture.path();
        let db = fresh_db();
        let authority = "native|fixture";
        assert!(claim_eligible(&db, root, authority, "task-a", 10).is_none());
        assert_eq!(delivery_count(&db), 0);
        learn_two_tasks(&db, root, authority, 20);
        for (label, enabled, authorized, desktop, remote, headless, reviewer) in [
            ("disabled", false, true, true, false, false, false),
            ("unauthorized", true, false, true, false, false, false),
            ("non-desktop", true, true, false, false, false, false),
            ("remote", true, true, true, true, false, false),
            ("headless", true, true, true, false, true, false),
            ("reviewer", true, true, true, false, false, true),
        ] {
            let ctx = HintEligibility {
                enabled,
                authorized,
                desktop,
                remote,
                headless,
                reviewer,
                authority,
                worktree_root: root,
            };
            assert!(
                claim_hint_for(&db, &ctx, "task-a", 30).unwrap().is_none(),
                "ineligible context claimed a hint: {label}"
            );
            assert_eq!(delivery_count(&db), 0);
        }
        assert!(claim_eligible(&db, root, authority, "task-a", 40).is_some());
        assert!(claim_eligible(&db, root, authority, "task-a", 41).is_none());
        assert_eq!(delivery_count(&db), 1);
    }

    #[test]
    fn clear_and_clear_all_remove_delivery_markers_and_create_table_lazily() {
        let fixture = Scratch::new("delivery-clear");
        let root = fixture.path();
        let db = fresh_db();
        let authority = "native|fixture";
        db.execute("DROP TABLE sa_python_runner_hint_deliveries", [])
            .unwrap();
        learn_two_tasks(&db, root, authority, 10);
        assert!(claim_eligible(&db, root, authority, "task-a", 20).is_some());
        assert_eq!(delivery_count(&db), 1);
        assert!(clear(&db, root).unwrap());
        assert_eq!(delivery_count(&db), 0);
        assert_eq!(rows(&db), (0, 0));
        learn_two_tasks(&db, root, authority, 30);
        assert!(claim_eligible(&db, root, authority, "task-a", 40).is_some());
        assert_eq!(delivery_count(&db), 1);

        db.execute("DROP TABLE sa_python_runner_hint_deliveries", [])
            .unwrap();
        clear_all(&db).unwrap();
        assert_eq!(delivery_count(&db), 0);
        assert_eq!(rows(&db), (0, 0));
        learn_two_tasks(&db, root, authority, 50);
        assert!(claim_eligible(&db, root, authority, "task-a", 60).is_some());
    }

    #[test]
    fn delivery_markers_persist_through_suppression_and_relearn() {
        let fixture = Scratch::new("delivery-suppressed");
        let root = fixture.path();
        let db = fresh_db();
        let authority = "native|fixture";
        learn_two_tasks(&db, root, authority, 10);
        assert!(claim_eligible(&db, root, authority, "task-a", 20).is_some());
        assert_eq!(
            observe_one(
                &db,
                root,
                "task-contradiction",
                authority,
                NativeCommandClass::DefaultPythonPytest,
                Some(0),
                false,
                30
            ),
            ObserveOutcome::Suppressed
        );
        assert_eq!(rows(&db), (0, 0));
        assert_eq!(delivery_count(&db), 1);
        learn_two_tasks(&db, root, authority, 40);
        assert!(current_hint_for(
            &db,
            &HintEligibility {
                enabled: true,
                authorized: true,
                desktop: true,
                remote: false,
                headless: false,
                reviewer: false,
                authority,
                worktree_root: root,
            }
        )
        .unwrap()
        .is_some());
        assert!(claim_eligible(&db, root, authority, "task-a", 50).is_none());
        assert!(claim_eligible(&db, root, authority, "task-c", 51).is_some());
        assert_eq!(delivery_count(&db), 2);
    }

    #[test]
    fn delivery_markers_persist_through_scope_invalidation_and_relearn() {
        let fixture = Scratch::new("delivery-scope");
        let root = fixture.path();
        let db = fresh_db();
        let authority = "native|fixture";
        learn_two_tasks(&db, root, authority, 10);
        assert!(claim_eligible(&db, root, authority, "task-a", 20).is_some());
        let manifest = root.join("pyproject.toml");
        let original = fs::read(&manifest).unwrap();
        fs::write(&manifest, b"[project]\nname = \"changed\"\n").unwrap();
        let ctx = HintEligibility {
            enabled: true,
            authorized: true,
            desktop: true,
            remote: false,
            headless: false,
            reviewer: false,
            authority,
            worktree_root: root,
        };
        assert!(current_hint_for(&db, &ctx).unwrap().is_none());
        assert_eq!(rows(&db), (0, 0));
        assert_eq!(delivery_count(&db), 1);
        fs::write(&manifest, &original).unwrap();
        learn_two_tasks(&db, root, authority, 30);
        assert!(current_hint_for(&db, &ctx).unwrap().is_some());
        assert!(claim_eligible(&db, root, authority, "task-a", 40).is_none());
        assert!(claim_eligible(&db, root, authority, "task-c", 41).is_some());
        assert_eq!(delivery_count(&db), 2);
    }

    #[test]
    fn readback_hint_requires_claim_and_never_claims_or_mutates_rows() {
        let (fixture, db, authority) = learned_fixture("readback");
        let root = fixture.path();
        let ctx = HintEligibility {
            enabled: true,
            authorized: true,
            desktop: true,
            remote: false,
            headless: false,
            reviewer: false,
            authority,
            worktree_root: root,
        };
        assert!(readback_hint_for(&db, &ctx, "task-a").unwrap().is_none());
        assert_eq!(delivery_count(&db), 0);
        assert_eq!(rows(&db), (1, 0));

        let claimed = claim_hint_for(&db, &ctx, "task-a", 20)
            .unwrap()
            .expect("claim");
        assert_eq!(claimed.preference, PREFERENCE_VENV_PYTEST);
        assert_eq!(claimed.text, hint_text());
        assert_eq!(delivery_count(&db), 1);

        let readback = readback_hint_for(&db, &ctx, "task-a")
            .unwrap()
            .expect("readback after claim");
        assert_eq!(readback, claimed);
        for _ in 0..3 {
            assert_eq!(
                readback_hint_for(&db, &ctx, "task-a").unwrap(),
                Some(claimed.clone())
            );
        }
        assert!(readback_hint_for(&db, &ctx, "task-b").unwrap().is_none());
        assert!(readback_hint_for(&db, &ctx, "").unwrap().is_none());
        assert_eq!(delivery_count(&db), 1);
        assert_eq!(rows(&db), (1, 0));
        assert!(
            !root.join("interpreter-was-executed").exists(),
            "hint readback must not execute or replay the interpreter"
        );

        clear_all(&db).unwrap();
        assert!(readback_hint_for(&db, &ctx, "task-a").unwrap().is_none());
        assert_eq!(delivery_count(&db), 0);
        assert_eq!(rows(&db), (0, 0));
        assert!(readback_hint_for(&db, &ctx, "task-a").unwrap().is_none());
        assert_eq!(delivery_count(&db), 0);
        assert_eq!(rows(&db), (0, 0));
    }

    #[test]
    fn readback_hint_rejects_ineligible_contexts_and_scope_mismatch() {
        let (fixture, db, authority) = learned_fixture("readback-scope");
        let root = fixture.path();
        let ctx = HintEligibility {
            enabled: true,
            authorized: true,
            desktop: true,
            remote: false,
            headless: false,
            reviewer: false,
            authority,
            worktree_root: root,
        };
        claim_hint_for(&db, &ctx, "task-a", 20)
            .unwrap()
            .expect("claim");
        assert_eq!(delivery_count(&db), 1);
        for (label, enabled, authorized, desktop, remote, headless, reviewer) in [
            ("disabled", false, true, true, false, false, false),
            ("unauthorized", true, false, true, false, false, false),
            ("non-desktop", true, true, false, false, false, false),
            ("remote", true, true, true, true, false, false),
            ("headless", true, true, true, false, true, false),
            ("reviewer", true, true, true, false, false, true),
        ] {
            let ineligible = HintEligibility {
                enabled,
                authorized,
                desktop,
                remote,
                headless,
                reviewer,
                authority,
                worktree_root: root,
            };
            assert!(
                readback_hint_for(&db, &ineligible, "task-a")
                    .unwrap()
                    .is_none(),
                "ineligible context returned readback: {label}"
            );
            assert_eq!(delivery_count(&db), 1);
            assert_eq!(rows(&db), (1, 0));
        }

        let manifest = root.join("pyproject.toml");
        let original = fs::read(&manifest).unwrap();
        fs::write(&manifest, b"[project]\nname = \"changed\"\n").unwrap();
        assert!(readback_hint_for(&db, &ctx, "task-a").unwrap().is_none());
        assert_eq!(rows(&db), (0, 0));
        assert_eq!(delivery_count(&db), 1);

        learn_two_tasks(&db, root, authority, 30);
        assert!(current_hint_for(&db, &ctx).unwrap().is_some());
        assert!(readback_hint_for(&db, &ctx, "task-a").unwrap().is_none());
        assert_eq!(delivery_count(&db), 1);
        assert_eq!(rows(&db), (1, 0));

        fs::write(&manifest, &original).unwrap();
        clear_all(&db).unwrap();
        learn_two_tasks(&db, root, authority, 40);
        assert!(claim_hint_for(&db, &ctx, "task-a", 50)
            .unwrap()
            .is_some());
        assert!(readback_hint_for(&db, &ctx, "task-a").unwrap().is_some());
        fs::write(
            root.join(venv_interpreter_relative()),
            b"#!/bin/sh\nexit 1\n",
        )
        .unwrap();
        assert!(readback_hint_for(&db, &ctx, "task-a").unwrap().is_none());
        assert_eq!(rows(&db), (0, 0));
        assert!(
            !root.join("interpreter-was-executed").exists(),
            "hint readback must not execute or replay the interpreter"
        );
    }
}
