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
        sha.update((part.len() as u64).to_le_bytes());
        sha.update(part);
    }
    format!("{:x}", sha.finalize())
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

fn platform_interpreter(canonical: &Path) -> Result<PathBuf> {
    let relative = venv_interpreter_relative();
    // The virtual environment directory itself must stay inside the checkout.
    let venv = canonical
        .join(".venv")
        .canonicalize()
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    if !venv.starts_with(canonical) || !venv.is_dir() {
        return Err("The .venv directory escapes the checkout boundary.".into());
    }
    let candidate = canonical.join(relative);
    let metadata = std::fs::symlink_metadata(&candidate)
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    if metadata.file_type().is_dir() {
        return Err("The workspace-local .venv interpreter is not a file.".into());
    }
    let target = candidate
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
    Ok(target)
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
    let feed = |sha: &mut Sha256, part: &[u8]| {
        sha.update((part.len() as u64).to_le_bytes());
        sha.update(part);
    };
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

    feed(&mut sha, b"interpreter");
    feed(&mut sha, venv_interpreter_relative().as_bytes());
    let metadata = std::fs::metadata(&interpreter)
        .map_err(|_| "The workspace-local .venv interpreter is unavailable.".to_string())?;
    feed(&mut sha, &metadata.len().to_le_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        feed(&mut sha, &metadata.dev().to_le_bytes());
        feed(&mut sha, &metadata.ino().to_le_bytes());
        feed(&mut sha, &metadata.mtime().to_le_bytes());
        feed(&mut sha, &metadata.mtime_nsec().to_le_bytes());
    }
    let mut prefix = Vec::new();
    std::fs::File::open(&interpreter)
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
    pub class: NativeCommandClass,
    pub exit_code: Option<i32>,
    pub missing_pytest: bool,
    pub truncated: bool,
    pub cancelled: bool,
    pub authorized: bool,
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
    let Some(kind) = classify_observation(obs) else {
        return Ok(ObserveOutcome::Ignored);
    };
    let Ok((worktree, scope)) = scope_fingerprints(obs.worktree_root, obs.authority) else {
        return Ok(ObserveOutcome::Ignored);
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

/// Read at most one typed hint for a fresh eligible task. This function never
/// probes the interpreter or replays a command. A changed or unreadable
/// fingerprint suppresses and drops stale state before any hint is returned.
pub(crate) fn current_hint(
    db: &rusqlite::Connection,
    ctx: &HintContext<'_>,
) -> Result<Option<PythonRunnerHint>> {
    if !ctx.enabled || !ctx.authorized || !ctx.desktop {
        return Ok(None);
    }
    let Ok((worktree, scope)) = scope_fingerprints(ctx.worktree_root, ctx.authority) else {
        return Ok(None);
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
    Ok(Some(PythonRunnerHint {
        preference: PREFERENCE_VENV_PYTEST,
        text: hint_text(),
    }))
}

/// Clear the remembered preference and all partial evidence for a worktree.
pub(crate) fn clear_all(db: &rusqlite::Connection) -> Result<usize> {
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    let changed = tx
        .execute("DELETE FROM sa_python_runner_preferences", [])
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM sa_python_runner_evidence", [])
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(changed)
}

pub(crate) fn clear(db: &rusqlite::Connection, root: &Path) -> Result<bool> {
    let (_, worktree) = worktree_fingerprint(root)?;
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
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
        class: origin.class,
        exit_code,
        missing_pytest: origin.missing_pytest,
        truncated: origin.truncated,
        cancelled: origin.cancelled,
        authorized,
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
    if !learning_enabled() || !desktop_path_allowed() {
        return Ok(None);
    }
    let Some(task) = active_authorized_task(&store.db, session_id, storage::now())? else {
        return Ok(None);
    };
    let worktree = store.workspace_root(&task.project_id, Some(session_id))?;
    let authority = authority_for(&task);
    current_hint(
        &store.db,
        &HintContext {
            enabled: true,
            authorized: true,
            desktop: true,
            authority: &authority,
            worktree_root: &worktree,
        },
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

    fn db() -> rusqlite::Connection {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA).unwrap();
        db
    }

    fn hint(
        db: &rusqlite::Connection,
        root: &Path,
        authority: &str,
        enabled: bool,
    ) -> Option<PythonRunnerHint> {
        current_hint(
            db,
            &HintContext {
                enabled,
                authorized: true,
                desktop: true,
                authority,
                worktree_root: root,
            },
        )
        .unwrap()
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
                class,
                exit_code: exit,
                missing_pytest: missing,
                truncated: false,
                cancelled: false,
                authorized: true,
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
        assert!(warm[0].text.contains("Optional hint"));
        assert!(
            !warm[0].text.contains("permission.") && warm[0].text.contains("not an instruction")
        );
        assert_eq!(rows(&db), (1, 0));

        // Persisted rows contain only the typed enum, hashes, counters and time.
        let dump = {
            let mut values = Vec::new();
            for table in ["sa_python_runner_preferences", "sa_python_runner_evidence"] {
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
            class: NativeCommandClass::DefaultPythonPytest,
            exit_code: Some(1),
            missing_pytest: true,
            truncated: false,
            cancelled: false,
            authorized: true,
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
        let venv_assert = db();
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
}
