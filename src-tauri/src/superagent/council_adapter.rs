//! Read-only bridge from an original SuperAgent worker session to the
//! existing Architect/Council #126 state. The native Council owns reviewer
//! eligibility, snapshots, verdicts and tool restrictions; never reimplement
//! scores or treat its team result as authority for an unbound ticket artifact.
use super::Ticket;
use crate::{architect, storage::{self, Store}, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
#[cfg(unix)]
use std::os::unix::fs::{symlink, PermissionsExt};
#[cfg(windows)]
use std::os::windows::fs::{symlink_dir, symlink_file};
use tauri::Manager;

const SNAPSHOT_DIRECTORY: &str = storage::COUNCIL_REVIEW_SNAPSHOT_DIRECTORY;
const SNAPSHOT_MAX_ENTRIES: usize = 50_000;
const SNAPSHOT_MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const SNAPSHOT_MAX_TOTAL_BYTES: u64 = 1536 * 1024 * 1024;
const SNAPSHOT_MAX_DURATION: Duration = Duration::from_secs(60);

fn ticket_policy_revision(store: &Store, ticket_id: &str) -> Result<i64> {
    // Preserve the Ticket's immutable admission revision; a mutable Team or
    // another Ticket's mandate cannot substitute its Council authority.
    store.db.query_row(
        "SELECT policy_revision FROM sa_tickets WHERE id=?1",
        [ticket_id], |row| row.get(0),
    ).map_err(|error| error.to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CouncilObservation {
    /// The verified native worker session has an Architect team with Council
    /// enabled; this is **advisory**, not task approval.
    pub native_status: String,
    pub native_round: usize,
    pub native_stale: bool,
    pub native_pass_verified: bool,
    /// A frozen task artifact is only a review target, never proof that the
    /// native Council saw, approved or completed this ticket.
    pub ticket_artifact_bound: bool,
    /// Exact immutable assignment and ticket revision that were pinned.
    /// A pin does not certify that reviewers saw or accepted the artifact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frozen_assignment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frozen_ticket_revision: Option<i64>,
    /// All reviewers in the native latest round must have started after the
    /// artifact was frozen; still informational until native approval is wired.
    pub review_started_after_binding: bool,
}


/// A task's frozen native review target. Named fields keep cycle, policy and
/// artifact identity distinct instead of silently mixing tuple indices.
struct FrozenTarget {
    assignment_id: String,
    session_id: String,
    ticket_revision: i64,
    policy_revision: i64,
    artifact_sha256: String,
    council_since: i64,
    council_generation: i64,
    council_config_sha256: String,
    bound_at: i64,
}

/// A full unique round must be newer than the frozen artifact.
fn reviewers_started_after_binding<'a>(
    required: usize, seats: impl Iterator<Item = (&'a str, i64)>, bound_at: i64,
) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut total = 0_usize;
    for (id, started_at) in seats {
        if id.is_empty() || started_at < bound_at || !seen.insert(id) {
            return false;
        }
        total += 1;
    }
    required > 0 && total == required
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RequiredRequest {
    id: String,
    ticket_id: String,
    assignment_id: String,
    worker_session_id: String,
    admitted_ticket_revision: i64,
    ticket_revision: i64,
    policy_revision: i64,
    cycle_id: String,
    cycle_started_at: i64,
    generation: i64,
    reviewer_policy_json: String,
    reviewer_policy_sha256: String,
    council_config_json: String,
    council_config_sha256: String,
    artifact_sha256: Option<String>,
    workspace_sha256: Option<String>,
    workspace_snapshot_id: Option<String>,
    workspace_snapshot_sha256: Option<String>,
    bound_at: Option<i64>,
    native_session_id: Option<String>,
    state: String,
}

fn required_request_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RequiredRequest> {
    Ok(RequiredRequest {
        id: row.get(0)?, ticket_id: row.get(1)?, assignment_id: row.get(2)?,
        worker_session_id: row.get(3)?, admitted_ticket_revision: row.get(4)?,
        ticket_revision: row.get(5)?, policy_revision: row.get(6)?, cycle_id: row.get(7)?,
        cycle_started_at: row.get(8)?, generation: row.get(9)?,
        reviewer_policy_json: row.get(10)?, reviewer_policy_sha256: row.get(11)?,
        council_config_json: row.get(12)?, council_config_sha256: row.get(13)?,
        artifact_sha256: row.get(14)?, workspace_sha256: row.get(15)?,
        workspace_snapshot_id: row.get(16)?, workspace_snapshot_sha256: row.get(17)?,
        bound_at: row.get(18)?, native_session_id: row.get(19)?, state: row.get(20)?,
    })
}

const REQUEST_COLUMNS: &str = "id,ticket_id,assignment_id,worker_session_id,
 admitted_ticket_revision,ticket_revision,policy_revision,cycle_id,cycle_started_at,
 generation,reviewer_policy_json,reviewer_policy_sha256,council_config_json,
 council_config_sha256,artifact_sha256,workspace_sha256,workspace_snapshot_id,
 workspace_snapshot_sha256,bound_at,native_session_id,state";

#[derive(Default)]
struct SnapshotBudget {
    entries: usize,
    copied_bytes: u64,
    read_bytes: u64,
    started: Option<Instant>,
}

impl SnapshotBudget {
    fn check_time(&mut self) -> Result<()> {
        let started = self.started.get_or_insert_with(Instant::now);
        if started.elapsed() > SNAPSHOT_MAX_DURATION {
            return Err("Council workspace snapshot exceeded its time limit.".into());
        }
        Ok(())
    }

    fn entry(&mut self) -> Result<()> {
        self.check_time()?;
        self.entries = self.entries.saturating_add(1);
        if self.entries > SNAPSHOT_MAX_ENTRIES {
            return Err("Council workspace snapshot exceeded its entry limit.".into());
        }
        Ok(())
    }

    fn read_bytes(&mut self, count: usize) -> Result<()> {
        self.check_time()?;
        self.read_bytes = self.read_bytes.saturating_add(count as u64);
        if self.read_bytes > SNAPSHOT_MAX_TOTAL_BYTES {
            return Err("Council workspace snapshot exceeded its total size limit.".into());
        }
        Ok(())
    }

    fn copied_bytes(&mut self, count: usize) -> Result<()> {
        self.read_bytes(count)?;
        self.copied_bytes = self.copied_bytes.saturating_add(count as u64);
        if self.copied_bytes > SNAPSHOT_MAX_FILE_BYTES {
            return Err("Council workspace snapshot exceeded its copy size limit.".into());
        }
        Ok(())
    }
}

fn hash_field(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn workspace_relative_path(path: &Path, root: &Path) -> Result<String> {
    let relative = path.strip_prefix(root).map_err(|_| "Council workspace path escaped its authorized root.")?;
    let components = relative.components().map(|component| {
        component.as_os_str().to_str().ok_or_else(|| "Council workspace has a non-UTF-8 path.".to_string())
    }).collect::<Result<Vec<_>>>()?;
    Ok(components.join("/"))
}

fn hash_permissions(hasher: &mut Sha256, metadata: &fs::Metadata, snapshot: bool) {
    #[cfg(unix)]
    {
        let mode = metadata.permissions().mode() & 0o7777;
        hasher.update((if snapshot { mode & !0o222 } else { mode }).to_be_bytes());
    }
    #[cfg(not(unix))]
    hasher.update([u8::from(snapshot || metadata.permissions().readonly())]);
}

fn hash_workspace_directory(
    root: &Path, directory: &Path, hasher: &mut Sha256,
    visited_directories: &mut std::collections::HashSet<std::path::PathBuf>,
    budget: &mut SnapshotBudget, snapshot: bool, require_read_only: bool,
) -> Result<()> {
    budget.check_time()?;
    let canonical_directory = fs::canonicalize(directory)
        .map_err(|_| "Council workspace is unavailable or unreadable.")?;
    workspace_relative_path(&canonical_directory,root)
        .map_err(|_| "Council workspace contains a directory link outside its authorized root.")?;
    if !visited_directories.insert(canonical_directory) {
        return Err("Council workspace contains an aliased or cyclic directory link.".into());
    }
    let directory_before = fs::metadata(directory).map_err(|_| "Council workspace is unavailable or unreadable.")?;
    let modified_before = directory_before.modified().ok();
    let mut entries = fs::read_dir(directory)
        .map_err(|_| "Council workspace is unavailable or unreadable.")?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|_| "Council workspace is unavailable or unreadable.")?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let file_name = entry.file_name();
        let name = file_name.to_str().ok_or("Council workspace has a non-UTF-8 path.")?;
        let entry_type = entry.file_type().map_err(|_| "Council workspace changed while it was being read.")?;
        if name == ".git" && entry_type.is_dir() {
            // Repository object databases and indexes are VCS administration,
            // not files the Council is asked to review in the checkout.
            continue;
        }
        budget.entry()?;
        let relative = workspace_relative_path(&path, root)?;
        if entry_type.is_dir() {
            let metadata = fs::metadata(&path).map_err(|_| "Council workspace changed while it was being read.")?;
            if require_read_only && !metadata.permissions().readonly() {
                return Err("Council workspace snapshot permissions changed.".into());
            }
            hasher.update(b"D");
            hash_field(hasher, relative.as_bytes());
            hash_permissions(hasher, &metadata, snapshot);
            hash_workspace_directory(root,&path,hasher,visited_directories,budget,snapshot,require_read_only)?;
        } else if entry_type.is_file() {
            let before = fs::symlink_metadata(&path).map_err(|_| "Council workspace changed while it was being read.")?;
            let modified_before = before.modified().ok();
            if before.len() > SNAPSHOT_MAX_FILE_BYTES {
                return Err("Council workspace contains a file above the review snapshot limit.".into());
            }
            if require_read_only && !before.permissions().readonly() {
                return Err("Council workspace snapshot permissions changed.".into());
            }
            let mut file = fs::File::open(&path).map_err(|_| "Council workspace is unavailable or unreadable.")?;
            hasher.update(b"F");
            hash_field(hasher, relative.as_bytes());
            hasher.update(before.len().to_be_bytes());
            hash_permissions(hasher, &before, snapshot);
            let mut bytes = [0_u8; 64 * 1024];
            let mut read = 0_u64;
            loop {
                let count = file.read(&mut bytes).map_err(|_| "Council workspace is unavailable or unreadable.")?;
                if count == 0 { break; }
                budget.read_bytes(count)?;
                read = read.saturating_add(count as u64);
                hasher.update(&bytes[..count]);
            }
            let after = fs::symlink_metadata(&path).map_err(|_| "Council workspace changed while it was being read.")?;
            if read != before.len() || after.len() != before.len() || after.modified().ok() != modified_before {
                return Err("Council workspace changed while it was being read.".into());
            }
        } else if entry_type.is_symlink() {
            let target = fs::canonicalize(&path).map_err(|_| "Council workspace contains an unavailable symbolic link.")?;
            let target_relative = workspace_relative_path(&target, root)
                .map_err(|_| "Council workspace contains a symbolic link outside its authorized root.")?;
            hasher.update(b"L");
            hash_field(hasher, relative.as_bytes());
            hash_field(hasher, target_relative.as_bytes());
        } else {
            return Err("Council workspace contains an unsupported special file.".into());
        }
    }
    let directory_after = fs::metadata(directory).map_err(|_| "Council workspace changed while it was being read.")?;
    if directory_after.modified().ok() != modified_before {
        return Err("Council workspace changed while it was being read.".into());
    }
    Ok(())
}

/// Identity of the actual authorized checkout: canonical root, relative paths,
/// entry kinds, permissions and file bytes. Git administration directories are
/// excluded; symlinks may only point back inside the same checkout.
pub(crate) fn workspace_identity_sha256(root: &Path) -> Result<String> {
    let root = fs::canonicalize(root).map_err(|_| "Council workspace is unavailable.")?;
    if !root.is_dir() { return Err("Council workspace is unavailable.".into()); }
    let root_text = root.to_str().ok_or("Council workspace has a non-UTF-8 root path.")?;
    let mut hasher = Sha256::new();
    hasher.update(b"PandaCode SuperAgent Council workspace v1\0");
    hash_field(&mut hasher, root_text.as_bytes());
    hash_workspace_directory(
        &root,&root,&mut hasher,&mut std::collections::HashSet::new(),
        &mut SnapshotBudget::default(),false,false,
    )?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Digest of a frozen tree, independent of the private destination path. The
/// read-only permission normalization makes it stable across the source copy
/// and the same copy after its write bits have been removed.
pub(crate) fn workspace_snapshot_sha256(root: &Path) -> Result<String> {
    let root = fs::canonicalize(root).map_err(|_| "Council review snapshot is unavailable.")?;
    if !root.is_dir() || !fs::metadata(&root).is_ok_and(|metadata| metadata.permissions().readonly()) {
        return Err("Council review snapshot is unavailable or writable.".into());
    }
    let mut hasher = Sha256::new();
    hasher.update(b"PandaCode SuperAgent Council snapshot v1\0");
    hash_workspace_directory(
        &root,&root,&mut hasher,&mut std::collections::HashSet::new(),
        &mut SnapshotBudget::default(),true,true,
    )?;
    Ok(format!("{:x}", hasher.finalize()))
}

#[derive(Clone)]
struct WorkspaceSnapshot {
    id: String,
    root: PathBuf,
    sha256: String,
}

#[cfg(test)]
fn snapshot_base(store: &Store) -> Result<PathBuf> {
    snapshot_base_for_database(&store.path)
}

fn snapshot_base_for_database(database_path: &Path) -> Result<PathBuf> {
    let database_parent = database_path.parent()
        .ok_or("Council review snapshot storage is unavailable.")?
        .canonicalize().map_err(|_| "Council review snapshot storage is unavailable.")?;
    let base = database_parent.join(SNAPSHOT_DIRECTORY);
    let created = match fs::symlink_metadata(&base) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err("Council review snapshot storage is unsafe.".into());
        }
        Ok(_) => false,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&base).map_err(|_| "Council review snapshot storage could not be created.")?;
            true
        }
        Err(_) => return Err("Council review snapshot storage is unavailable.".into()),
    };
    #[cfg(unix)]
    {
        let mut permissions = fs::metadata(&base).map_err(|_| "Council review snapshot storage is unavailable.")?.permissions();
        if created {
            permissions.set_mode(0o700);
            fs::set_permissions(&base,permissions)
                .map_err(|_| "Council review snapshot storage permissions could not be restricted.")?;
        }
        let mode = fs::metadata(&base).map_err(|_| "Council review snapshot storage is unavailable.")?.permissions().mode() & 0o777;
        if mode != 0o700 {
            return Err("Council review snapshot storage permissions could not be restricted.".into());
        }
    }
    #[cfg(not(unix))]
    {
        if created {
            let mut permissions = fs::metadata(&base).map_err(|_| "Council review snapshot storage is unavailable.")?.permissions();
            make_writable_permissions(&mut permissions);
            fs::set_permissions(&base,permissions)
                .map_err(|_| "Council review snapshot storage permissions could not be restricted.")?;
        }
        if fs::metadata(&base).is_ok_and(|metadata| metadata.permissions().readonly()) {
            return Err("Council review snapshot storage permissions could not be restricted.".into());
        }
    }
    Ok(base.canonicalize().map_err(|_| "Council review snapshot storage is unavailable.")?)
}

fn valid_snapshot_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn snapshot_path(database_path: &Path, id: &str) -> Result<PathBuf> {
    if !valid_snapshot_id(id) {
        return Err("Council review snapshot identity is invalid.".into());
    }
    Ok(snapshot_base_for_database(database_path)?.join(id))
}

pub(crate) fn resolve_workspace_snapshot(store: &Store, id: &str) -> Result<PathBuf> {
    resolve_workspace_snapshot_for_database(&store.path,id)
}

fn resolve_workspace_snapshot_for_database(database_path: &Path, id: &str) -> Result<PathBuf> {
    let base = snapshot_base_for_database(database_path)?;
    let path = base.join(if valid_snapshot_id(id) { id } else {
        return Err("Council review snapshot identity is invalid.".into());
    });
    let metadata = fs::symlink_metadata(&path)
        .map_err(|_| "Council review snapshot is unavailable.")?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("Council review snapshot identity is invalid.".into());
    }
    let canonical = path.canonicalize().map_err(|_| "Council review snapshot is unavailable.")?;
    if canonical.parent() != Some(base.as_path()) {
        return Err("Council review snapshot identity escaped its private storage.".into());
    }
    Ok(canonical)
}

fn private_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let mut permissions = fs::metadata(path).map_err(|_| "Council review snapshot directory is unavailable.")?.permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(path,permissions)
            .map_err(|_| "Council review snapshot directory permissions could not be restricted.")?;
        if fs::metadata(path).map_err(|_| "Council review snapshot directory is unavailable.")?.permissions().mode() & 0o777 != 0o700 {
            return Err("Council review snapshot directory permissions could not be restricted.".into());
        }
    }
    #[cfg(not(unix))]
    if fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly()) {
        return Err("Council review snapshot directory is unavailable.".into());
    }
    Ok(())
}

// Snapshot cleanup and verified tampering tests must not elevate unrelated
// Unix mode bits. Windows exposes only a read-only attribute through std::fs.
fn make_writable_permissions(permissions: &mut fs::Permissions) {
    #[cfg(unix)]
    permissions.set_mode(permissions.mode() | 0o200);
    #[cfg(not(unix))]
    {
        #[allow(
            clippy::permissions_set_readonly_false,
            reason = "On Windows this clears the file read-only attribute; there are no Unix mode bits"
        )]
        permissions.set_readonly(false);
    }
}

fn make_read_only(path: &Path) -> Result<()> {
    let mut permissions = fs::metadata(path)
        .map_err(|_| "Council review snapshot permissions could not be set.")?.permissions();
    #[cfg(unix)]
    permissions.set_mode(permissions.mode() & !0o222);
    #[cfg(not(unix))]
    permissions.set_readonly(true);
    fs::set_permissions(path,permissions)
        .map_err(|_| "Council review snapshot permissions could not be set.")?;
    if !fs::metadata(path).map_err(|_| "Council review snapshot permissions could not be checked.")?.permissions().readonly() {
        return Err("Council review snapshot permissions could not be checked.".into());
    }
    Ok(())
}

fn freeze_snapshot_tree(directory: &Path, budget: &mut SnapshotBudget) -> Result<()> {
    budget.check_time()?;
    let entries = fs::read_dir(directory)
        .map_err(|_| "Council review snapshot could not be frozen.")?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|_| "Council review snapshot could not be frozen.")?;
    for entry in entries {
        budget.check_time()?;
        let path = entry.path();
        let entry_type = entry.file_type().map_err(|_| "Council review snapshot could not be frozen.")?;
        if entry_type.is_symlink() { continue; }
        if entry_type.is_dir() {
            freeze_snapshot_tree(&path,budget)?;
        }
        make_read_only(&path)?;
    }
    Ok(())
}

fn hash_snapshot_permissions(hasher: &mut Sha256, metadata: &fs::Metadata) {
    #[cfg(unix)]
    hasher.update((metadata.permissions().mode() & 0o7777 & !0o222).to_be_bytes());
    #[cfg(not(unix))]
    {
        let _=metadata;
        hasher.update([1_u8]);
    }
}

fn create_snapshot_symlink(
    source: &Path, destination: &Path, source_root: &Path, destination_root: &Path,
    target_relative: &str,
) -> Result<()> {
    let target = fs::read_link(source)
        .map_err(|_| "Council workspace contains an unavailable symbolic link.")?;
    let target = if target.is_absolute() {
        destination_root.join(target_relative)
    } else {
        target
    };
    let _ = source_root;
    #[cfg(unix)]
    {
        symlink(target,destination)
            .map_err(|_| "Council workspace symbolic link could not be copied into its review snapshot.".into())
    }
    #[cfg(windows)]
    {
        if fs::metadata(source).is_ok_and(|metadata| metadata.is_dir()) {
            symlink_dir(target,destination)
        } else {
            symlink_file(target,destination)
        }.map_err(|_| "Council workspace symbolic link could not be copied into its review snapshot.".into())
    }
    #[cfg(not(any(unix,windows)))]
    {
        let _ = (source,destination,target);
        Err("Symbolic links are unsupported on this platform.".into())
    }
}

#[expect(clippy::too_many_arguments, reason = "Keep the recursive snapshot-copy context stable across source and destination trees.")]
fn copy_workspace_directory(
    source_root: &Path, source_directory: &Path, destination_root: &Path,
    destination_directory: &Path, source_hasher: &mut Sha256,
    snapshot_hasher: &mut Sha256, visited_directories: &mut std::collections::HashSet<PathBuf>,
    budget: &mut SnapshotBudget,
) -> Result<()> {
    budget.check_time()?;
    let canonical_directory = fs::canonicalize(source_directory)
        .map_err(|_| "Council workspace is unavailable or unreadable.")?;
    workspace_relative_path(&canonical_directory,source_root)?;
    if !visited_directories.insert(canonical_directory) {
        return Err("Council workspace contains an aliased or cyclic directory link.".into());
    }
    let directory_before = fs::metadata(source_directory)
        .map_err(|_| "Council workspace is unavailable or unreadable.")?;
    let modified_before = directory_before.modified().ok();
    let mut entries = fs::read_dir(source_directory)
        .map_err(|_| "Council workspace is unavailable or unreadable.")?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|_| "Council workspace is unavailable or unreadable.")?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let source = entry.path();
        let name = entry.file_name();
        let name_text = name.to_str().ok_or("Council workspace has a non-UTF-8 path.")?;
        let entry_type = entry.file_type()
            .map_err(|_| "Council workspace changed while it was being copied.")?;
        if name_text == ".git" && entry_type.is_dir() { continue; }
        budget.entry()?;
        let relative = workspace_relative_path(&source,source_root)?;
        let destination = destination_directory.join(&name);
        if entry_type.is_dir() {
            let metadata = fs::metadata(&source)
                .map_err(|_| "Council workspace changed while it was being copied.")?;
            source_hasher.update(b"D");
            hash_field(source_hasher,relative.as_bytes());
            hash_permissions(source_hasher,&metadata,false);
            snapshot_hasher.update(b"D");
            hash_field(snapshot_hasher,relative.as_bytes());
            hash_snapshot_permissions(snapshot_hasher,&metadata);
            fs::create_dir(&destination)
                .map_err(|_| "Council workspace directory could not be copied into its review snapshot.")?;
            copy_workspace_directory(
                source_root,&source,destination_root,&destination,source_hasher,
                snapshot_hasher,visited_directories,budget,
            )?;
            fs::set_permissions(&destination,metadata.permissions())
                .map_err(|_| "Council workspace permissions could not be copied into its review snapshot.")?;
        } else if entry_type.is_file() {
            let before = fs::symlink_metadata(&source)
                .map_err(|_| "Council workspace changed while it was being copied.")?;
            if before.len() > SNAPSHOT_MAX_FILE_BYTES {
                return Err("Council workspace contains a file above the review snapshot limit.".into());
            }
            let modified_before = before.modified().ok();
            source_hasher.update(b"F");
            hash_field(source_hasher,relative.as_bytes());
            source_hasher.update(before.len().to_be_bytes());
            hash_permissions(source_hasher,&before,false);
            snapshot_hasher.update(b"F");
            hash_field(snapshot_hasher,relative.as_bytes());
            snapshot_hasher.update(before.len().to_be_bytes());
            hash_snapshot_permissions(snapshot_hasher,&before);
            let mut input = fs::File::open(&source)
                .map_err(|_| "Council workspace is unavailable or unreadable.")?;
            let mut output = fs::OpenOptions::new().write(true).create_new(true).open(&destination)
                .map_err(|_| "Council workspace file could not be copied into its review snapshot.")?;
            let mut bytes = [0_u8; 64 * 1024];
            let mut copied = 0_u64;
            loop {
                let count = input.read(&mut bytes)
                    .map_err(|_| "Council workspace is unavailable or unreadable.")?;
                if count == 0 { break; }
                budget.copied_bytes(count)?;
                copied = copied.saturating_add(count as u64);
                source_hasher.update(&bytes[..count]);
                snapshot_hasher.update(&bytes[..count]);
                output.write_all(&bytes[..count])
                    .map_err(|_| "Council workspace file could not be copied into its review snapshot.")?;
            }
            output.flush().map_err(|_| "Council workspace file could not be copied into its review snapshot.")?;
            if copied != before.len() {
                return Err("Council workspace changed while it was being copied.".into());
            }
            let after = fs::symlink_metadata(&source)
                .map_err(|_| "Council workspace changed while it was being copied.")?;
            if after.len() != before.len() || after.modified().ok() != modified_before {
                return Err("Council workspace changed while it was being copied.".into());
            }
            fs::set_permissions(&destination,before.permissions())
                .map_err(|_| "Council workspace permissions could not be copied into its review snapshot.")?;
        } else if entry_type.is_symlink() {
            let target = fs::canonicalize(&source)
                .map_err(|_| "Council workspace contains an unavailable symbolic link.")?;
            let target_relative = workspace_relative_path(&target,source_root)
                .map_err(|_| "Council workspace contains a symbolic link outside its authorized root.")?;
            source_hasher.update(b"L");
            hash_field(source_hasher,relative.as_bytes());
            hash_field(source_hasher,target_relative.as_bytes());
            snapshot_hasher.update(b"L");
            hash_field(snapshot_hasher,relative.as_bytes());
            hash_field(snapshot_hasher,target_relative.as_bytes());
            create_snapshot_symlink(&source,&destination,source_root,destination_root,&target_relative)?;
        } else {
            return Err("Council workspace contains an unsupported special file.".into());
        }
    }
    let directory_after = fs::metadata(source_directory)
        .map_err(|_| "Council workspace changed while it was being copied.")?;
    if directory_after.modified().ok() != modified_before {
        return Err("Council workspace changed while it was being copied.".into());
    }
    Ok(())
}

fn make_snapshot_writable_for_cleanup(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|_| "Council review snapshot cleanup failed.")?;
    if metadata.file_type().is_symlink() { return Ok(()); }
    if metadata.is_dir() {
        for entry in fs::read_dir(path).map_err(|_| "Council review snapshot cleanup failed.")? {
            let entry = entry.map_err(|_| "Council review snapshot cleanup failed.")?;
            make_snapshot_writable_for_cleanup(&entry.path())?;
        }
    }
    let mut permissions = metadata.permissions();
    make_writable_permissions(&mut permissions);
    fs::set_permissions(path,permissions).map_err(|_| "Council review snapshot cleanup failed.".into())
}

fn remove_snapshot_path(path: &Path) -> Result<()> {
    if !path.exists() { return Ok(()); }
    make_snapshot_writable_for_cleanup(path)?;
    fs::remove_dir_all(path).map_err(|_| "Council review snapshot cleanup failed.".into())
}

fn remove_workspace_snapshot(store: &Store, id: &str) -> Result<()> {
    remove_workspace_snapshot_for_database(&store.path,id)
}

fn remove_workspace_snapshot_for_database(database_path: &Path, id: &str) -> Result<()> {
    let path = snapshot_path(database_path,id)?;
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("Council review snapshot cleanup failed.".into()),
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err("Council review snapshot identity is invalid.".into());
        }
        Ok(_) => {}
    }
    remove_snapshot_path(&path)
}

// A staged tree is not a reviewer grant. Discard it on every early return
// until the exact request CAS transfers ownership to the durable request.
// The guard is declared before the dispatch fence so cleanup never traverses
// this tree while holding the shared Store or the fence.
struct StagedWorkspaceSnapshot {
    database_path: PathBuf,
    snapshot: Option<WorkspaceSnapshot>,
    committed: bool,
}

impl Drop for StagedWorkspaceSnapshot {
    fn drop(&mut self) {
        if self.committed { return; }
        let Some(snapshot) = &self.snapshot else { return };
        if let Err(error) = remove_workspace_snapshot_for_database(&self.database_path,&snapshot.id) {
            eprintln!("Unbound Council snapshot cleanup failed: {error}");
        }
    }
}

// Prevent concurrent duplicate callbacks from building multiple large private
// copies for the same bound request. This bookkeeping mutex is never held
// during I/O, Store acquisition, or dispatch-fence waits.
type StagingKey = (PathBuf, String);
fn staging_reservations() -> &'static std::sync::Mutex<std::collections::HashSet<StagingKey>> {
    static ACTIVE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<StagingKey>>> =
        std::sync::OnceLock::new();
    ACTIVE.get_or_init(Default::default)
}

struct SnapshotStagingReservation(StagingKey);
impl SnapshotStagingReservation {
    fn acquire(database_path: &Path, request_id: &str) -> Result<Option<Self>> {
        let key = (database_path.to_path_buf(), request_id.to_owned());
        let mut active = staging_reservations().lock().map_err(|error| error.to_string())?;
        if active.insert(key.clone()) { Ok(Some(Self(key))) } else { Ok(None) }
    }
}

impl Drop for SnapshotStagingReservation {
    fn drop(&mut self) {
        if let Ok(mut active) = staging_reservations().lock() {
            active.remove(&self.0);
        }
    }
}

#[cfg(test)]
fn freeze_workspace_snapshot(store: &Store, source_root: &Path, expected_identity: &str) -> Result<WorkspaceSnapshot> {
    freeze_workspace_snapshot_for_database(&store.path,source_root,expected_identity)
}

fn freeze_workspace_snapshot_for_database(database_path: &Path, source_root: &Path, expected_identity: &str) -> Result<WorkspaceSnapshot> {
    let source_root = fs::canonicalize(source_root)
        .map_err(|_| "Council workspace is unavailable before review snapshot creation.")?;
    let source_text = source_root.to_str().ok_or("Council workspace has a non-UTF-8 root path.")?;
    let base = snapshot_base_for_database(database_path)?;
    let id = storage::id();
    if !valid_snapshot_id(&id) { return Err("Council review snapshot identity could not be generated.".into()); }
    let staging = base.join(format!(".tmp-{id}"));
    let destination = base.join(&id);
    if destination.exists() { return Err("Council review snapshot identity already exists.".into()); }
    fs::create_dir(&staging).map_err(|_| "Council review snapshot could not be created.")?;
    let build = (|| {
        private_directory(&staging)?;
        let started = Instant::now();
        let mut source_hasher = Sha256::new();
        source_hasher.update(b"PandaCode SuperAgent Council workspace v1\0");
        hash_field(&mut source_hasher,source_text.as_bytes());
        let mut snapshot_hasher = Sha256::new();
        snapshot_hasher.update(b"PandaCode SuperAgent Council snapshot v1\0");
        let mut budget = SnapshotBudget::default();
        copy_workspace_directory(
            &source_root,&source_root,&destination,&staging,&mut source_hasher,
            &mut snapshot_hasher,&mut std::collections::HashSet::new(),&mut budget,
        )?;
        let copied_source_identity = format!("{:x}",source_hasher.finalize());
        let snapshot_digest = format!("{:x}",snapshot_hasher.finalize());
        if copied_source_identity != expected_identity
            || workspace_identity_sha256(&source_root)? != expected_identity
            || started.elapsed() > SNAPSHOT_MAX_DURATION
        {
            return Err("Council workspace changed while its review snapshot was being created.".into());
        }
        freeze_snapshot_tree(&staging,&mut budget)?;
        make_read_only(&staging)?;
        fs::rename(&staging,&destination)
            .map_err(|_| "Council review snapshot could not be finalized.")?;
        let root = resolve_workspace_snapshot_for_database(database_path,&id)?;
        if workspace_snapshot_sha256(&root)? != snapshot_digest
            || started.elapsed() > SNAPSHOT_MAX_DURATION
        {
            return Err("Council review snapshot identity or permissions could not be revalidated.".into());
        }
        Ok(WorkspaceSnapshot { id:id.clone(),root,sha256:snapshot_digest })
    })();
    match build {
        Ok(snapshot) => Ok(snapshot),
        Err(error) => {
            let _ = remove_snapshot_path(&staging);
            let _ = remove_snapshot_path(&destination);
            Err(error)
        }
    }
}

fn assignment_workspace_root(store: &Store, worker_session_id: &str) -> Result<std::path::PathBuf> {
    let worker = store.session(worker_session_id)?;
    store.workspace_root(&worker.project_id, Some(worker_session_id))
}

fn council_config(snapshot: &super::TeamSnapshot) -> Result<architect::CouncilConfig> {
    if !snapshot.policy.council_required
        || !(2..=super::MAX_REVIEWERS_PER_TEAM).contains(&snapshot.reviewer_bot_ids.len())
    {
        return Err("Ticket is not pinned to a valid required native Council roster.".into());
    }
    Ok(architect::CouncilConfig {
        reviewer_bot_ids: snapshot.reviewer_bot_ids.clone(),
        ..Default::default()
    })
}

fn frozen_reviewer_policy(snapshot: &super::TeamSnapshot) -> Result<(String, String)> {
    let reviewers = snapshot.roles.iter().filter(|role| role.role == "reviewer").collect::<Vec<_>>();
    if reviewers.len() != snapshot.reviewer_bot_ids.len()
        || reviewers.iter().enumerate().any(|(ordinal, role)| {
            role.ordinal != ordinal || role.bot_id != snapshot.reviewer_bot_ids[ordinal]
                || role.effective_config.is_none() || role.effective_config_sha256.is_none()
        })
    {
        return Err("Council reviewer profiles are not fully frozen in the Ticket Team snapshot.".into());
    }
    let policy = serde_json::json!({
        "policyRevision": snapshot.policy.policy_revision,
        "reviewerBotIds": snapshot.reviewer_bot_ids,
        "reviewers": reviewers,
        "required": true,
    });
    let encoded = serde_json::to_vec(&policy).map_err(|error| error.to_string())?;
    let digest = sha256(&encoded);
    let json = String::from_utf8(encoded).map_err(|error| error.to_string())?;
    Ok((json, digest))
}

/// Freeze reviewer identities, Council policy and cycle at worker assignment
/// admission. Selected bots are preflighted by the same native #126 adapter
/// that will create their real seats after a successful result.
pub(super) fn admit_required(
    store: &Store,
    db: &Connection,
    ticket_id: &str,
    assignment_id: &str,
    worker_session_id: &str,
    admitted_ticket_revision: i64,
    snapshot: &super::TeamSnapshot,
) -> Result<()> {
    if !snapshot.policy.council_required { return Ok(()); }
    let config = council_config(snapshot)?;
    architect::validate_superagent_council(store, worker_session_id, &config)?;
    for (ordinal, reviewer_id) in snapshot.reviewer_bot_ids.iter().enumerate() {
        if !super::snapshot_role_profile_matches(&store.db, snapshot, "reviewer", ordinal, reviewer_id)? {
            return Err(format!("Council reviewer {reviewer_id} differs from the admitted Team profile."));
        }
    }
    let (reviewer_policy_json, reviewer_policy_sha256) = frozen_reviewer_policy(snapshot)?;
    let config_bytes = serde_json::to_vec(&config).map_err(|error| error.to_string())?;
    let council_config_json = String::from_utf8(config_bytes.clone()).map_err(|error| error.to_string())?;
    let council_config_sha256 = sha256(&config_bytes);
    let id = storage::id();
    let cycle_id = storage::id();
    let cycle_started_at = storage::now();
    db.execute(
        "INSERT INTO sa_council_requests(
           id,ticket_id,assignment_id,worker_session_id,admitted_ticket_revision,
           ticket_revision,policy_revision,cycle_id,cycle_started_at,generation,
           reviewer_policy_json,reviewer_policy_sha256,council_config_json,
           council_config_sha256,state,created_at,updated_at
         ) VALUES(?1,?2,?3,?4,?5,?5,?6,?7,?8,1,?9,?10,?11,?12,'admitted',?8,?8)",
        params![id,ticket_id,assignment_id,worker_session_id,admitted_ticket_revision,
            snapshot.policy.policy_revision,cycle_id,cycle_started_at,reviewer_policy_json,
            reviewer_policy_sha256,council_config_json,council_config_sha256],
    ).map_err(|error| error.to_string())?;
    Ok(())
}

fn request_for_assignment(store: &Store, ticket_id: &str, assignment_id: &str) -> Result<Option<RequiredRequest>> {
    let sql = format!("SELECT {REQUEST_COLUMNS} FROM sa_council_requests WHERE ticket_id=?1 AND assignment_id=?2");
    store.db.query_row(&sql,params![ticket_id,assignment_id],required_request_from_row)
        .optional().map_err(|error| error.to_string())
}

fn request_for_worker(store: &Store, worker_session_id: &str) -> Result<Option<RequiredRequest>> {
    let sql = format!("SELECT {REQUEST_COLUMNS} FROM sa_council_requests WHERE worker_session_id=?1 ORDER BY created_at DESC,id DESC LIMIT 1");
    store.db.query_row(&sql,[worker_session_id],required_request_from_row)
        .optional().map_err(|error| error.to_string())
}

fn request_for_native(store: &Store, native_session_id: &str) -> Result<Option<RequiredRequest>> {
    let sql = format!("SELECT {REQUEST_COLUMNS} FROM sa_council_requests WHERE native_session_id=?1");
    store.db.query_row(&sql,[native_session_id],required_request_from_row)
        .optional().map_err(|error| error.to_string())
}

fn request_for_ticket(store: &Store, ticket_id: &str) -> Result<Option<RequiredRequest>> {
    let sql = format!("SELECT {REQUEST_COLUMNS} FROM sa_council_requests
        WHERE ticket_id=?1 ORDER BY
          (SELECT attempt FROM sa_assignments WHERE id=sa_council_requests.assignment_id) DESC,
          created_at DESC,id DESC LIMIT 1");
    store.db.query_row(&sql,[ticket_id],required_request_from_row)
        .optional().map_err(|error| error.to_string())
}

/// Pin only the result just committed by the current worker callback. This is
/// called inside that same ticket transaction before any reviewer may start.
pub(super) fn bind_required_finished(
    store: &Store, ticket_id: &str, assignment_id: &str, worker_session_id: &str,
) -> Result<()> {
    let ticket = super::get_ticket(store,ticket_id)?;
    let request = request_for_assignment(store,ticket_id,assignment_id)?
        .ok_or("Council-required worker assignment has no frozen review request.")?;
    if !matches!(request.state.as_str(),"admitted")
        || request.worker_session_id != worker_session_id
        || request.policy_revision != ticket_policy_revision(store, &ticket.id)?
        || ticket.state != "waiting_review"
        || ticket.revision != request.admitted_ticket_revision.saturating_add(1)
        || ticket.evidence.as_deref().is_none_or(str::is_empty)
    {
        return Err("Required Council request no longer matches the successful Ticket result.".into());
    }
    let snapshot = super::ticket_team_snapshot(store,ticket_id)?;
    if !snapshot.policy.council_required || snapshot.policy.policy_revision != request.policy_revision {
        return Err("Ticket Council policy changed after worker admission.".into());
    }
    let grant = super::mandate(store,ticket_id)?;
    if grant.revoked || grant.policy_revision != request.policy_revision {
        return Err("Ticket mandate no longer permits required Council review.".into());
    }
    let matched: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id
         WHERE a.id=?1 AND a.ticket_id=?2 AND a.session_id=?3
           AND a.bot_id=t.worker_bot_id AND a.state='finished'
           AND a.result=t.evidence
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=?2))",
        params![assignment_id,ticket_id,worker_session_id],|row| row.get(0),
    ).map_err(|error| error.to_string())?;
    if !matched || !super::assignment_thread_current(store,worker_session_id,ticket_id)? {
        return Err("Finished worker assignment or native thread is stale.".into());
    }
    let artifact = sha256(ticket.evidence.as_deref().unwrap_or_default().as_bytes());
    let workspace = workspace_identity_sha256(&assignment_workspace_root(store,worker_session_id)?)?;
    let changed = store.db.execute(
        "UPDATE sa_council_requests SET ticket_revision=?2,artifact_sha256=?3,
           workspace_sha256=?4,bound_at=?5,state='bound',updated_at=?5
         WHERE id=?1 AND state='admitted' AND assignment_id=?6
           AND worker_session_id=?7 AND admitted_ticket_revision=?8",
        params![request.id,ticket.revision,artifact,workspace,storage::now(),assignment_id,
            worker_session_id,request.admitted_ticket_revision],
    ).map_err(|error| error.to_string())?;
    if changed != 1 {
        return Err("Required Council artifact binding was replayed or superseded.".into());
    }
    Ok(())
}

pub(crate) fn required_worker_session(store: &Store, worker_session_id: &str) -> Result<bool> {
    Ok(request_for_worker(store,worker_session_id)?.is_some_and(|request| {
        request.state == "admitted"
    }))
}

/// Fail closed on a start that was interrupted before its native session ID
/// was durably linked. Startup never replays reviewer dispatch.
pub(crate) fn recover_starting(app: &tauri::AppHandle) {
    let state = app.state::<crate::AppState>();
    let database_path = match state.store.lock() {
        Ok(store) => store.path.clone(),
        Err(error) => {
            eprintln!("SuperAgent Council startup recovery could not access Store: {error}");
            return;
        }
    };
    let _dispatch_fence = match super::effects::lock_dispatch(&database_path) {
        Ok(fence) => fence,
        Err(error) => {
            eprintln!("SuperAgent Council startup recovery could not acquire dispatch fence: {error}");
            return;
        }
    };
    let store = match state.store.lock() {
        Ok(store) => store,
        Err(error) => {
            eprintln!("SuperAgent Council startup recovery could not access Store: {error}");
            return;
        }
    };
    let request_ids: rusqlite::Result<Vec<String>> = (|| {
        let mut statement = store.db.prepare("SELECT id FROM sa_council_requests WHERE state='starting'")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect()
    })();
    let request_ids = match request_ids {
        Ok(ids) => ids,
        Err(error) => {
            eprintln!("SuperAgent Council startup recovery could not list pending starts: {error}");
            return;
        }
    };
    for request_id in request_ids {
        if let Err(error) = block_request(&store, &request_id,
            "Native Council start was interrupted before its exact session could be recovered.")
        {
            eprintln!("SuperAgent Council startup recovery failed closed: {error}");
        }
    }
}


#[derive(Clone, Copy)]
enum CouncilCommit {
    Desktop(crate::tray::OpenEpoch),
    Recovery,
    #[cfg(test)]
    Fixture,
    // Fail only at the final transaction boundary, after staging real SQL.
    #[cfg(test)]
    StaleAtCommit,
}

impl CouncilCommit {
    fn current(self) -> bool {
        match self {
            Self::Desktop(epoch) => crate::tray::open_epoch() == Some(epoch),
            Self::Recovery => true,
            #[cfg(test)]
            Self::Fixture | Self::StaleAtCommit => true,
        }
    }

    fn finish(self, tx: rusqlite::Transaction<'_>) -> Result<bool> {
        match self {
            Self::Desktop(epoch) => crate::tray::commit_desktop_if_current(
                || crate::tray::open_epoch() == Some(epoch), tx,
            ),
            Self::Recovery => {
                tx.commit().map_err(|error| error.to_string())?;
                Ok(true)
            }
            #[cfg(test)]
            Self::Fixture => crate::tray::commit_desktop_if_current(|| true, tx),
            #[cfg(test)]
            Self::StaleAtCommit => crate::tray::commit_desktop_if_current(|| false, tx),
        }
    }
}

fn block_request(store: &Store, request_id: &str, detail: &str) -> Result<()> {
    block_request_guarded(store, request_id, detail, CouncilCommit::Recovery).map(|_| ())
}

fn block_request_guarded(
    store: &Store, request_id: &str, detail: &str, commit: CouncilCommit,
) -> Result<bool> {
    if !commit.current() { return Ok(false); }
    let tx = store.db.unchecked_transaction().map_err(|error| error.to_string())?;
    let now = storage::now();
    let request: Option<(String,String,i64)> = tx.query_row(
        "SELECT ticket_id,state,ticket_revision FROM sa_council_requests WHERE id=?1",
        [request_id],|row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
    ).optional().map_err(|error| error.to_string())?;
    let Some((ticket_id,state,ticket_revision)) = request else { return Ok(true) };
    if matches!(state.as_str(),"passed" | "human_accepted" | "blocked") { return Ok(true) }
    tx.execute("UPDATE sa_council_requests SET state='blocked',updated_at=?2 WHERE id=?1",params![request_id,now])
        .map_err(|error| error.to_string())?;
    let moved = tx.execute(
        "UPDATE sa_tickets SET state='blocked',active_assignment_id=NULL,
           revision=revision+1,updated_at=?3
         WHERE id=?1 AND state='waiting_review' AND revision=?2",
        params![ticket_id,ticket_revision,now],
    ).map_err(|error| error.to_string())?;
    if moved == 1 {
        tx.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1",[&ticket_id])
            .map_err(|error| error.to_string())?;
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,'council_blocked',?2,?3)",
            params![ticket_id,detail.chars().take(500).collect::<String>(),now],
        ).map_err(|error| error.to_string())?;
    }
    commit.finish(tx)
}

/// Launch only once, only after the successful worker callback atomically bound
/// this request to the current artifact and Ticket revision.
pub(crate) fn start_after_worker_completion(app: &tauri::AppHandle, worker_session_id: &str, epoch: crate::tray::OpenEpoch) -> Result<bool> {
    let state = app.state::<crate::AppState>();
    start_after_worker_completion_guarded(&state, worker_session_id, CouncilCommit::Desktop(epoch), || {}, |launch| {
        architect::start_superagent_review(app, launch)
    })
}

// All existing native authority checks except the filesystem identity are
// evaluated before copying, then repeated under the final dispatch fence.
fn bound_review_configuration(
    store: &Store, request: &RequiredRequest, ticket: &Ticket,
    worker_session_id: &str, evidence: &str,
) -> Result<Option<architect::CouncilConfig>> {
    let snapshot = super::ticket_team_snapshot(store,&ticket.id)?;
    let mandate = super::mandate(store,&ticket.id)?;
    let mut reviewer_profiles_current = true;
    for (ordinal,reviewer_id) in snapshot.reviewer_bot_ids.iter().enumerate() {
        reviewer_profiles_current &= super::snapshot_role_profile_matches(
            &store.db,&snapshot,"reviewer",ordinal,reviewer_id,
        )?;
    }
    let config_bytes = request.council_config_json.as_bytes();
    let config: architect::CouncilConfig = serde_json::from_str(&request.council_config_json)
        .map_err(|_| "Frozen Council configuration is malformed.")?;
    let policy_ok = request.reviewer_policy_sha256 == sha256(request.reviewer_policy_json.as_bytes())
        && request.council_config_sha256 == sha256(config_bytes)
        && request.policy_revision == ticket_policy_revision(store, &ticket.id)?
        && snapshot.policy.council_required
        && snapshot.policy.policy_revision == request.policy_revision
        && snapshot.reviewer_bot_ids == config.reviewer_bot_ids
        && reviewer_profiles_current
        && frozen_reviewer_policy(&snapshot).is_ok_and(|(json,hash)| {
            json == request.reviewer_policy_json && hash == request.reviewer_policy_sha256
        });
    let artifact = sha256(evidence.as_bytes());
    let assignment_current: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_assignments a WHERE a.id=?1 AND a.ticket_id=?2
           AND a.session_id=?3 AND a.state='finished' AND a.result=?4
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=?2))",
        params![request.assignment_id,ticket.id,request.worker_session_id,evidence],|row| row.get(0),
    ).map_err(|error| error.to_string())?;
    let valid = request.state == "bound"
        && ticket.state == "waiting_review"
        && ticket.revision == request.ticket_revision
        && request.worker_session_id == worker_session_id
        && request.artifact_sha256.as_deref() == Some(artifact.as_str())
        && request.bound_at.is_some()
        && request.workspace_snapshot_id.is_none()
        && request.workspace_snapshot_sha256.is_none()
        && mandate.policy_revision == request.policy_revision && !mandate.revoked
        && mandate.expires_at > storage::now()
        && assignment_current
        && super::assignment_thread_current(store,worker_session_id,&ticket.id)?
        && policy_ok;
    Ok(valid.then_some(config))
}

#[cfg(test)]
fn start_after_worker_completion_inner(
    state: &crate::AppState,
    worker_session_id: &str,
    after_snapshot_staged: impl FnOnce(),
    start_review: impl FnOnce(architect::SuperAgentCouncilLaunch) -> Result<String>,
) -> Result<bool> {
    start_after_worker_completion_guarded(state, worker_session_id, CouncilCommit::Fixture,
        after_snapshot_staged, start_review)
}

fn start_after_worker_completion_guarded(
    state: &crate::AppState,
    worker_session_id: &str,
    commit: CouncilCommit,
    after_snapshot_staged: impl FnOnce(),
    start_review: impl FnOnce(architect::SuperAgentCouncilLaunch) -> Result<String>,
) -> Result<bool> {
    if !commit.current() { return Ok(false); }
    // Capture identity only. Create/validate the private base once under the
    // Store to serialize its first creation, not the bounded tree traversal.
    let (database_path, staged_request, staged_root, base_ready, _reservation) = {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        let Some(request) = request_for_worker(&store,worker_session_id)? else { return Ok(false) };
        if request.state != "bound" { return Ok(false) }
        let Some(reservation) = SnapshotStagingReservation::acquire(&store.path,&request.id)? else {
            return Ok(false);
        };
        let ticket = super::get_ticket(&store,&request.ticket_id)?;
        let authorized = match ticket.evidence.as_deref().filter(|text| !text.trim().is_empty()) {
            Some(evidence) => bound_review_configuration(&store,&request,&ticket,worker_session_id,evidence)?.is_some(),
            None => false,
        };
        let root = assignment_workspace_root(&store,worker_session_id);
        let base_ready = authorized && snapshot_base_for_database(&store.path).is_ok();
        (store.path.clone(),request,root,base_ready,reservation)
    };
    // Stop and unrelated Store users must not wait for hashing, copying,
    // freezing or verifying the private tree (potentially 1.5 GiB).
    let mut staged = StagedWorkspaceSnapshot {
        database_path: database_path.clone(),
        snapshot: if base_ready {
            staged_root.as_ref().ok().and_then(|root| {
                staged_request.workspace_sha256.as_deref().and_then(|expected| {
                    freeze_workspace_snapshot_for_database(&database_path,root,expected).ok()
                })
            })
        } else { None },
        committed: false,
    };
    after_snapshot_staged();
    // Serialize the final authority check and launch with Stop/recovery.
    let _dispatch_fence = super::effects::lock_dispatch(&database_path)?;
    if !commit.current() { return Ok(false); }
    {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        if request_for_worker(&store,worker_session_id)?.as_ref() != Some(&staged_request) {
            return Ok(false);
        }
    }
    // A cooperating writer could have changed the live workspace before the
    // fence was acquired, even without observed contention. Keep the final
    // source digest check under the fence, but outside the shared Store.
    let workspace = staged.snapshot.as_ref().and_then(|_| {
        staged_root.as_ref().ok().and_then(|root| workspace_identity_sha256(root).ok())
    });
    let launch = {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        let Some(request) = request_for_worker(&store,worker_session_id)? else { return Ok(false) };
        if request != staged_request || request.state != "bound" { return Ok(false) }
        let ticket = super::get_ticket(&store,&request.ticket_id)?;
        let evidence = ticket.evidence.clone().filter(|text| !text.trim().is_empty());
        let Some(evidence) = evidence else {
            block_request_guarded(&store,&request.id,"Required Council has no successful worker artifact.",commit)?;
            return Ok(false);
        };
        let workspace_root = match assignment_workspace_root(&store,worker_session_id) {
            Ok(root) => root,
            Err(_) => {
                block_request_guarded(&store,&request.id,"Required Council workspace became unavailable before dispatch.",commit)?;
                return Ok(false);
            }
        };
        if staged_root.as_ref().ok() != Some(&workspace_root) {
            block_request_guarded(&store,&request.id,"Required Council workspace changed before dispatch.",commit)?;
            return Ok(false);
        }
        let Some(workspace) = workspace else {
            block_request_guarded(&store,&request.id,"Required Council workspace could not be frozen or read before dispatch.",commit)?;
            return Ok(false);
        };
        let artifact = sha256(evidence.as_bytes());
        let Some(config) = bound_review_configuration(&store,&request,&ticket,worker_session_id,&evidence)? else {
            block_request_guarded(&store,&request.id,"Required Council binding became stale or mismatched before dispatch.",commit)?;
            return Ok(false);
        };
        if request.workspace_sha256.as_deref() != Some(workspace.as_str()) {
            block_request_guarded(&store,&request.id,"Required Council workspace changed before dispatch.",commit)?;
            return Ok(false);
        }
        let config_sha = sha256(serde_json::to_vec(&config).map_err(|error| error.to_string())?.as_slice());
        let worker = store.session(worker_session_id)?;
        let Some(frozen) = staged.snapshot.as_ref() else {
            block_request_guarded(&store,&request.id,"Required Council workspace could not be frozen for review.",commit)?;
            return Ok(false);
        };
        let binding = architect::SuperAgentCouncilBinding {
            ticket_id: ticket.id.clone(),
            assignment_id: request.assignment_id.clone(),
            worker_session_id: request.worker_session_id.clone(),
            ticket_revision: request.ticket_revision,
            policy_revision: request.policy_revision,
            cycle_id: request.cycle_id.clone(),
            cycle_started_at: request.cycle_started_at,
            generation: u64::try_from(request.generation).map_err(|_| "Invalid Council generation.")?,
            artifact_sha256: artifact,
            workspace_sha256: workspace,
            workspace_snapshot_id: frozen.id.clone(),
            workspace_snapshot_sha256: frozen.sha256.clone(),
            reviewer_policy_sha256: request.reviewer_policy_sha256.clone(),
            council_config_sha256: config_sha,
        };
        let bind_snapshot = (|| -> Result<bool> {
            let tx = store.db.unchecked_transaction().map_err(|error| error.to_string())?;
            let changed = tx.execute(
                "UPDATE sa_council_requests SET state='starting',workspace_snapshot_id=?2,
                   workspace_snapshot_sha256=?3,updated_at=?4
                 WHERE id=?1 AND state='bound' AND ticket_revision=?5 AND artifact_sha256=?6
                   AND workspace_sha256=?7 AND workspace_snapshot_id IS NULL
                   AND workspace_snapshot_sha256 IS NULL",
                params![request.id,binding.workspace_snapshot_id,binding.workspace_snapshot_sha256,
                    storage::now(),request.ticket_revision,binding.artifact_sha256,binding.workspace_sha256],
            ).map_err(|error| error.to_string())?;
            if changed != 1 { return Ok(false); }
            commit.finish(tx)
        })();
        match bind_snapshot {
            Ok(true) => staged.committed = true,
            Ok(false) => return Ok(false),
            Err(error) => return Err(error),
        }
        architect::SuperAgentCouncilLaunch {
            binding, config, project_id: worker.project_id, provider: worker.provider,
            model: worker.model, mode: worker.mode, title: format!("SuperAgent Council · {}",ticket.id),
            objective: ticket.objective, evidence,
            workspace_root: frozen.root.to_string_lossy().into_owned(),
        }
    };
    let binding = launch.binding.clone();
    let request_id = {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        store.db.query_row(
            "SELECT id FROM sa_council_requests WHERE ticket_id=?1 AND assignment_id=?2 AND state='starting'",
            params![binding.ticket_id,binding.assignment_id],|row| row.get::<_,String>(0),
        ).optional().map_err(|error| error.to_string())?
    };
    let Some(request_id) = request_id else { return Ok(false) };
    if !commit.current() { return Ok(false); }
    let native_session_id = match start_review(launch) {
        Ok(session) => session,
        Err(error) => {
            if let Ok(store) = state.store.lock() { let _ = block_request_guarded(&store,&request_id,"Native reviewer dispatch failed; explicit recovery is required.",commit); }
            return Err(error);
        }
    };
    let store = state.store.lock().map_err(|error| error.to_string())?;
    // Preserve the exact root association even if Close won while Architect
    // was materializing it: the existing dispatch fence delays drain until
    // this binding is visible. Never treat that association as permission
    // to launch or settle a new reviewer in a replacement epoch.
    let changed = store.db.execute(
        "UPDATE sa_council_requests SET native_session_id=?2,state='dispatched',updated_at=?3
         WHERE id=?1 AND state='starting' AND ticket_revision=?4
           AND artifact_sha256=?5 AND cycle_id=?6 AND workspace_sha256=?7
           AND workspace_snapshot_id=?8 AND workspace_snapshot_sha256=?9",
        params![request_id,native_session_id,storage::now(),binding.ticket_revision,
            binding.artifact_sha256,binding.cycle_id,binding.workspace_sha256,
            binding.workspace_snapshot_id,binding.workspace_snapshot_sha256],
    ).map_err(|error| error.to_string())?;
    if changed != 1 {
        drop(store);
        if let Ok(store) = state.store.lock() { let _ = block_request_guarded(&store,&request_id,"Council cycle changed during native reviewer dispatch.",commit); }
        return Ok(false);
    }
    if !commit.current() { return Ok(false); }
    drop(store);
    let store = state.store.lock().map_err(|error| error.to_string())?;
    if let Some(team) = architect::load(&store,&native_session_id)? {
        let settled_sessions = team.workers.iter()
            .filter(|worker| matches!(worker.status.as_str(),"completed" | "failed" | "stopped"))
            .map(|worker| worker.session_id.clone()).collect::<Vec<_>>();
        for reviewer_session in settled_sessions {
            if let Err(error) = finalize_after_native_run_guarded(&store,&reviewer_session,&_dispatch_fence,commit) {
                eprintln!("SuperAgent Council finalization callback failed: {error}");
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
pub(crate) fn start_after_worker_completion_for_test(
    state: &crate::AppState, worker_session_id: &str,
) -> Result<bool> {
    start_after_worker_completion_inner(state,worker_session_id,|| {},|launch| {
        architect::start_superagent_review_for_test(state,launch)
    })
}

fn native_binding_matches(request: &RequiredRequest, team: &architect::TeamSnapshot) -> bool {
    let Some(binding) = team.superagent_review.as_ref() else { return false };
    let Some(artifact) = request.artifact_sha256.as_deref() else { return false };
    binding.ticket_id == request.ticket_id
        && binding.assignment_id == request.assignment_id
        && binding.worker_session_id == request.worker_session_id
        && binding.ticket_revision == request.ticket_revision
        && binding.policy_revision == request.policy_revision
        && binding.cycle_id == request.cycle_id
        && binding.cycle_started_at == request.cycle_started_at
        && i64::try_from(binding.generation).ok() == Some(request.generation)
        && binding.artifact_sha256 == artifact
        && request.workspace_sha256.as_deref() == Some(binding.workspace_sha256.as_str())
        && request.workspace_snapshot_id.as_deref() == Some(binding.workspace_snapshot_id.as_str())
        && request.workspace_snapshot_sha256.as_deref() == Some(binding.workspace_snapshot_sha256.as_str())
        && binding.reviewer_policy_sha256 == request.reviewer_policy_sha256
        && binding.council_config_sha256 == request.council_config_sha256
        && team.session_id == request.native_session_id.as_deref().unwrap_or_default()
        && team.council_since == request.cycle_started_at
        && i64::try_from(team.generation).ok() == Some(request.generation)
}

/// The dispatch fence and caller's Store transaction must already be held.
/// Run before blocking requests. A dispatched row pins the private root; the
/// launch path holds the same fence until its transient starting row is bound.
pub(super) fn interrupt_desktop_reviews_locked(
    store: &Store, tx: &rusqlite::Transaction<'_>, now: i64,
) -> Result<Vec<String>> {
    let sql = format!("SELECT {REQUEST_COLUMNS} FROM sa_council_requests
        WHERE state='dispatched' AND native_session_id IS NOT NULL ORDER BY id");
    let requests = {
        let mut stmt = tx.prepare(&sql).map_err(|error| error.to_string())?;
        let rows = stmt.query_map([], required_request_from_row).map_err(|error| error.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|error| error.to_string())?
    };
    let mut sessions = std::collections::BTreeSet::new();
    for request in requests {
        let Some(native_session) = request.native_session_id.as_deref() else { continue };
        let Some(team) = architect::load(store, native_session)? else { continue };
        if !native_binding_matches(&request, &team)
            || sha256(request.council_config_json.as_bytes()) != request.council_config_sha256
        {
            continue;
        }
        let Ok(config) = serde_json::from_str::<architect::CouncilConfig>(&request.council_config_json) else { continue };
        sessions.extend(architect::interrupt_superagent_review(store, team, &config.reviewer_bot_ids, now)?);
    }
    Ok(sessions.into_iter().collect())
}

/// Revoke the exact finished Worker review before releasing the close drain.
/// Neither an unbound starting request nor a stale native session ID is authority
/// to signal a provider. The separate dispatched-review helper handles exact
/// native generations; this helper owns only the request, Ticket and mandate.
/// The caller owns the dispatch fence and Store transaction.
pub(super) fn interrupt_pending_desktop_reviews_locked(
    tx: &rusqlite::Transaction<'_>, now: i64,
) -> Result<()> {
    let sql = format!("SELECT {REQUEST_COLUMNS} FROM sa_council_requests r
        WHERE r.state IN ('bound','starting','dispatched')
          AND r.bound_at IS NOT NULL AND r.workspace_sha256 IS NOT NULL
          AND EXISTS (SELECT 1 FROM sa_tickets t
            JOIN sa_assignments a ON a.ticket_id=t.id
            JOIN sa_mandates m ON m.ticket_id=t.id
            WHERE t.id=r.ticket_id AND t.state='waiting_review'
              AND t.active_assignment_id IS NULL AND t.revision=r.ticket_revision
              AND t.policy_revision=r.policy_revision AND m.policy_revision=r.policy_revision
              AND a.id=r.assignment_id AND a.session_id=r.worker_session_id
              AND a.bot_id=t.worker_bot_id AND a.state='finished' AND a.result=t.evidence
              AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=t.id))
        ORDER BY r.id");
    let requests = {
        let mut stmt = tx.prepare(&sql).map_err(|error| error.to_string())?;
        let rows = stmt.query_map([], required_request_from_row).map_err(|error| error.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|error| error.to_string())?
    };
    for request in requests {
        let evidence: String = tx.query_row(
            "SELECT evidence FROM sa_tickets WHERE id=?1",
            [&request.ticket_id], |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        if evidence.is_empty()
            || request.artifact_sha256.as_deref() != Some(sha256(evidence.as_bytes()).as_str())
            || request.reviewer_policy_sha256 != sha256(request.reviewer_policy_json.as_bytes())
            || request.council_config_sha256 != sha256(request.council_config_json.as_bytes())
        {
            continue;
        }
        let moved = tx.execute(
            "UPDATE sa_tickets SET state='blocked',revision=revision+1,updated_at=?4
             WHERE id=?1 AND state='waiting_review' AND active_assignment_id IS NULL
               AND revision=?2 AND policy_revision=?3",
            params![request.ticket_id,request.ticket_revision,request.policy_revision,now],
        ).map_err(|error| error.to_string())?;
        if moved != 1 { return Err("SuperAgent Council Ticket changed during desktop drain.".into()); }
        let blocked = tx.execute(
            "UPDATE sa_council_requests SET state='blocked',updated_at=?8
             WHERE id=?1 AND ticket_id=?2 AND assignment_id=?3 AND worker_session_id=?4
               AND ticket_revision=?5 AND policy_revision=?6 AND state=?7",
            params![request.id,request.ticket_id,request.assignment_id,request.worker_session_id,
                request.ticket_revision,request.policy_revision,request.state,now],
        ).map_err(|error| error.to_string())?;
        if blocked != 1 { return Err("SuperAgent Council request changed during desktop drain.".into()); }
        let revoked = tx.execute(
            "UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1 AND policy_revision=?2",
            params![request.ticket_id,request.policy_revision],
        ).map_err(|error| error.to_string())?;
        if revoked != 1 { return Err("SuperAgent Council mandate changed during desktop drain.".into()); }
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'council_blocked','PandaCode workspace closed during required Council review; explicit recovery is required.',?2)",
            params![request.ticket_id,now],
        ).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn workspace_binding_current(store: &Store, request: &RequiredRequest) -> bool {
    let Some(snapshot_id) = request.workspace_snapshot_id.as_deref() else { return false };
    let Some(expected) = request.workspace_snapshot_sha256.as_deref() else { return false };
    let Some(native_session_id) = request.native_session_id.as_deref() else { return false };
    let Ok(native) = store.session(native_session_id) else { return false };
    let Ok(native_root) = store.workspace_root(&native.project_id,Some(&native.id)) else { return false };
    let Ok(snapshot_root) = resolve_workspace_snapshot(store,snapshot_id) else { return false };
    native_root == snapshot_root
        && workspace_snapshot_sha256(&snapshot_root).is_ok_and(|identity| identity == expected)
}

fn native_roster_matches(
    request: &RequiredRequest,
    team: &architect::TeamSnapshot,
    ticket_snapshot: &super::TeamSnapshot,
) -> bool {
    let Ok(config) = serde_json::from_str::<architect::CouncilConfig>(&request.council_config_json) else { return false };
    let round = team.council_status.as_ref().map_or(0,|status| status.round);
    if round == 0 { return false; }
    let mut seen = std::collections::HashSet::new();
    let seats = team.workers.iter()
        .filter(|worker| worker.created_at >= request.cycle_started_at
            && worker.council.as_ref().is_some_and(|seat| seat.round == round))
        .collect::<Vec<_>>();
    if seats.len() != config.reviewer_bot_ids.len() { return false; }
    for worker in seats {
        let Some(binding) = worker.reviewer_binding.as_ref() else { return false };
        let Some(reviewer_id) = binding.reviewer_bot_id.as_deref() else { return false };
        let Some(ordinal) = config.reviewer_bot_ids.iter().position(|id| id == reviewer_id) else { return false };
        if !seen.insert(reviewer_id.to_owned()) { return false; }
        let Some(profile) = ticket_snapshot.roles.iter().find(|role| {
            role.role == "reviewer" && role.ordinal == ordinal && role.bot_id == reviewer_id
        }).and_then(|role| role.effective_config.as_ref()) else { return false };
        let Some(context) = binding.snapshot.bot_context.as_ref() else { return false };
        let skills = profile["skills"].as_array().map(|values| values.iter()
            .filter_map(serde_json::Value::as_str).map(str::to_owned).collect::<Vec<_>>());
        if profile["provider"].as_str() != Some(binding.snapshot.provider.as_str())
            || profile["model"].as_str() != Some(binding.snapshot.model.as_str())
            || profile["name"].as_str() != Some(context.name.as_str())
            || profile["role"].as_str() != Some(context.role.as_str())
            || profile["instructions"].as_str() != Some(context.instructions.as_str())
            || profile["goals"].as_str() != Some(context.goals.as_str())
            || profile["soul"].as_str() != Some(context.soul.as_str())
            || profile["reasoningEffort"].as_str().unwrap_or_default() != context.reasoning_effort.as_str()
            || skills.as_deref() != Some(context.skill_ids.as_slice())
        {
            return false;
        }
    }
    config.reviewer_bot_ids.iter().all(|id| seen.contains(id))
}

fn current_binding_valid(
    store: &Store, request: &RequiredRequest, ticket: &super::Ticket,
    team: &architect::TeamSnapshot,
) -> Result<bool> {
    let Some(evidence) = ticket.evidence.as_deref() else { return Ok(false) };
    let Some(artifact) = request.artifact_sha256.as_deref() else { return Ok(false) };
    let snapshot = super::ticket_team_snapshot(store,&ticket.id)?;
    let grant = super::mandate(store,&ticket.id)?;
    let config: architect::CouncilConfig = match serde_json::from_str(&request.council_config_json) {
        Ok(config) => config,
        Err(_) => return Ok(false),
    };
    let config_bytes = serde_json::to_vec(&config).map_err(|error| error.to_string())?;
    let (policy_json,policy_hash) = match frozen_reviewer_policy(&snapshot) {
        Ok(frozen) => frozen,
        Err(_) => return Ok(false),
    };
    let matched_assignment: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_assignments a WHERE a.id=?1 AND a.ticket_id=?2
          AND a.session_id=?3 AND a.state='finished' AND a.result=?4
          AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=?2))",
        params![request.assignment_id,request.ticket_id,request.worker_session_id,evidence],|row| row.get(0),
    ).map_err(|error| error.to_string())?;
    let worker = crate::bots::get(store,&super::ticket_worker(store,&ticket.id)?)?;
    let coordinator = crate::bots::get(store,&snapshot.coordinator_bot_id)?;
    Ok(request.state == "dispatched"
        && ticket.id == request.ticket_id && ticket.state == "waiting_review"
        && ticket.revision == request.ticket_revision
        && ticket_policy_revision(store, &ticket.id)? == request.policy_revision
        && request.cycle_started_at > 0 && request.generation > 0
        && sha256(evidence.as_bytes()) == artifact
        && sha256(request.reviewer_policy_json.as_bytes()) == request.reviewer_policy_sha256
        && policy_json == request.reviewer_policy_json && policy_hash == request.reviewer_policy_sha256
        && sha256(&config_bytes) == request.council_config_sha256
        && config.reviewer_bot_ids == snapshot.reviewer_bot_ids
        && team.config.council.as_ref() == Some(&config)
        && grant.policy_revision == request.policy_revision && !grant.revoked
        && grant.expires_at > storage::now()
        && matched_assignment
        && super::assignment_thread_current(store,&request.worker_session_id,&request.ticket_id)?
        && super::coordinator_plan_current(store,&ticket.id,&coordinator.id,&coordinator.project_id)?
        && worker.project_id == store.session(&request.worker_session_id)?.project_id
        && native_binding_matches(request,team)
        && request.bound_at.is_some()
        && native_roster_matches(request,team,&snapshot))
}

/// An approval-mode Demand may be accepted by a human only after a real,
/// independently verified native Council finalization for its exact Worker
/// artifact. Historical or stale rounds must never satisfy this gate.
pub(super) fn passed_for_human_accept(store:&Store,ticket_id:&str)->Result<bool> {
    let ticket=super::get_ticket(store,ticket_id)?;
    if ticket.state!="waiting_approval" || ticket.evidence.is_none() {
        return Ok(false);
    }
    let snapshot=super::ticket_team_snapshot(store,ticket_id)?;
    if !snapshot.policy.council_required || snapshot.policy.autonomy!="approval" {
        return Ok(false);
    }
    let digest=sha256(ticket.evidence.as_deref().unwrap_or_default().as_bytes());
    let found:bool=store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_council_finalizations f
         JOIN sa_council_requests r ON r.id=f.request_id
         JOIN sa_tickets t ON t.id=f.ticket_id
         JOIN sa_assignments a ON a.id=f.assignment_id AND a.ticket_id=t.id
         WHERE t.id=?1 AND t.state='waiting_approval'
           AND f.ticket_revision=t.revision-1
           AND f.policy_revision=t.policy_revision
           AND r.policy_revision=t.policy_revision AND r.ticket_id=t.id
           AND r.assignment_id=f.assignment_id
           AND r.worker_session_id=f.worker_session_id
           AND r.state=f.verdict AND f.verdict IN ('passed','human_accepted')
           AND f.artifact_sha256=?2 AND r.artifact_sha256=?2
           AND a.session_id=f.worker_session_id AND a.state='finished'
           AND a.result=t.evidence
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments
                          WHERE ticket_id=t.id))",
        params![ticket_id,digest],|row|row.get(0),
    ).map_err(|error|error.to_string())?;
    Ok(found)
}

fn finalization_exists(store: &Store, request: &RequiredRequest, verdict: &str) -> Result<bool> {
    store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_council_finalizations WHERE request_id=?1
          AND ticket_id=?2 AND assignment_id=?3 AND worker_session_id=?4
          AND ticket_revision=?5 AND policy_revision=?6 AND cycle_id=?7
          AND cycle_started_at=?8 AND generation=?9 AND native_session_id=?10
          AND artifact_sha256=?11 AND workspace_sha256=?12
          AND workspace_snapshot_id=?13 AND workspace_snapshot_sha256=?14 AND verdict=?15)",
        params![request.id,request.ticket_id,request.assignment_id,request.worker_session_id,
            request.ticket_revision,request.policy_revision,request.cycle_id,request.cycle_started_at,
            request.generation,request.native_session_id,request.artifact_sha256,
            request.workspace_sha256,request.workspace_snapshot_id,
            request.workspace_snapshot_sha256,verdict],|row| row.get(0),
    ).map_err(|error| error.to_string())
}

#[derive(PartialEq, Eq)]
enum Finalization { Persisted, InvalidEvidence, StaleEpoch }

fn persist_finalization(
    store: &Store, request: &RequiredRequest, team: &architect::TeamSnapshot,
    verdict: &str, reason: Option<&str>,
    fence: &super::effects::DispatchFence,
    commit: CouncilCommit,
) -> Result<Finalization> {
    if !commit.current() { return Ok(Finalization::StaleEpoch); }
    // The non-reentrant dispatch fence must remain held from native
    // review validation through exact finalization, not be acquired twice.
    let _held_fence = fence;
    // Concurrent duplicate callbacks observe the committed receipt.
    if finalization_exists(store,request,verdict)? { return Ok(Finalization::Persisted); }
    if super::subagents::has_unsettled(store,&request.ticket_id)? {
        // A reviewer cannot pass a WorkItem while required native children
        // are still executing or waiting on their own Council/evidence gate.
        return Ok(Finalization::InvalidEvidence);
    }
    let ticket = super::get_ticket(store,&request.ticket_id)?;
    let binding_valid = current_binding_valid(store,request,&ticket,team)?;
    let verdict_valid = match verdict {
        "passed" if architect::verified_council_pass(store,team) => true,
        "human_accepted" if reason.is_some_and(|text| !text.trim().is_empty())
            && architect::verified_council_accept(store,team) => true,
        _ => false,
    };
    // Validate the immutable review artifact under the same dispatch fence as
    // finalization. The source checkout may change after the frozen copy.
    if !workspace_binding_current(store,request) {
        if !block_request_guarded(store,&request.id,"Required Council review snapshot changed or became unavailable before finalization.",commit)? {
            return Ok(Finalization::StaleEpoch);
        }
        return Ok(Finalization::InvalidEvidence);
    }
    if !binding_valid || !verdict_valid { return Ok(Finalization::InvalidEvidence); }
    let database_path = store.path.clone();
    let tx = store.db.unchecked_transaction().map_err(|error| error.to_string())?;
    let now = storage::now();
    let finalization_id = storage::id();
    tx.execute(
        "INSERT INTO sa_council_finalizations(
           id,request_id,ticket_id,assignment_id,worker_session_id,ticket_revision,
           policy_revision,cycle_id,cycle_started_at,generation,native_session_id,
           artifact_sha256,workspace_sha256,workspace_snapshot_id,
           workspace_snapshot_sha256,verdict,actor,reason,created_at
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
        params![finalization_id,request.id,request.ticket_id,request.assignment_id,
            request.worker_session_id,request.ticket_revision,request.policy_revision,
            request.cycle_id,request.cycle_started_at,request.generation,
            request.native_session_id,request.artifact_sha256,request.workspace_sha256,
            request.workspace_snapshot_id,request.workspace_snapshot_sha256,verdict,
            if verdict == "passed" { "native-council" } else { "local-user" },
            reason.map(|text| text.trim().chars().take(500).collect::<String>()),now],
    ).map_err(|error| error.to_string())?;
    let approval_mode = super::ticket_team_snapshot(store,&request.ticket_id)?
        .policy.autonomy == "approval";
    let next_state = if approval_mode { "waiting_approval" } else { "completed" };
    let changed = tx.execute(
        "UPDATE sa_tickets SET state=?4,active_assignment_id=NULL,
           revision=revision+1,updated_at=?3
         WHERE id=?1 AND state='waiting_review' AND revision=?2 AND evidence IS NOT NULL",
        params![request.ticket_id,request.ticket_revision,now,next_state],
    ).map_err(|error| error.to_string())?;
    if changed != 1 { return Ok(Finalization::InvalidEvidence); }
    let request_changed = tx.execute(
        "UPDATE sa_council_requests SET state=?2,updated_at=?3
         WHERE id=?1 AND state='dispatched' AND ticket_revision=?4
           AND assignment_id=?5 AND cycle_id=?6 AND artifact_sha256=?7 AND workspace_sha256=?8
           AND workspace_snapshot_id=?9 AND workspace_snapshot_sha256=?10",
        params![request.id,verdict,now,request.ticket_revision,request.assignment_id,
            request.cycle_id,request.artifact_sha256,request.workspace_sha256,
            request.workspace_snapshot_id,request.workspace_snapshot_sha256],
    ).map_err(|error| error.to_string())?;
    if request_changed != 1 { return Ok(Finalization::InvalidEvidence); }
    if !approval_mode {
        tx.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1",[&request.ticket_id])
            .map_err(|error| error.to_string())?;
    }
    tx.execute(
        "INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,?2,?3,?4)",
        params![request.ticket_id,if verdict == "passed" { "council_passed" } else { "council_human_accepted" },
            reason.map_or_else(|| "Verified native Council pass".to_string(),|text| text.trim().chars().take(500).collect()),now],
    ).map_err(|error| error.to_string())?;
    let snapshot_still_current = request.workspace_snapshot_id.as_deref().is_some_and(|id| {
        resolve_workspace_snapshot_for_database(&database_path,id).is_ok_and(|root| {
            request.workspace_snapshot_sha256.as_deref().is_some_and(|expected| {
                workspace_snapshot_sha256(&root).is_ok_and(|actual| actual == expected)
            })
        })
    });
    if !snapshot_still_current {
        drop(tx);
        if !block_request_guarded(store,&request.id,"Required Council review snapshot changed before the final database commit.",commit)? {
            return Ok(Finalization::StaleEpoch);
        }
        return Ok(Finalization::InvalidEvidence);
    }
    if !commit.finish(tx)? { return Ok(Finalization::StaleEpoch); }
    if let Some(snapshot_id) = request.workspace_snapshot_id.as_deref() {
        let _ = remove_workspace_snapshot(store,snapshot_id);
    }
    Ok(Finalization::Persisted)
}

/// Persist a terminal pass after Architect has saved the exact reviewer seat.
/// Incomplete work is left waiting; failed, stale, limited or stopped rounds
/// revoke the Ticket and require an explicit retry.
pub(crate) fn finalize_after_native_run_from_app(
    app: &tauri::AppHandle, reviewer_session_id: &str, epoch: crate::tray::OpenEpoch,
) -> Result<bool> {
    let state = app.state::<crate::AppState>();
    let path = state.store.lock().map_err(|error| error.to_string())?.path.clone();
    // Match Stop and effect dispatch lock ordering: fence before the Store mutex.
    let fence = super::effects::lock_dispatch(&path)?;
    let store = state.store.lock().map_err(|error| error.to_string())?;
    finalize_after_native_run_guarded(&store, reviewer_session_id, &fence, CouncilCommit::Desktop(epoch))
}

/// Store-only finalization remains available to native tests.
#[cfg(test)]
pub(crate) fn finalize_after_native_run(store: &Store, reviewer_session_id: &str) -> Result<bool> {
    let fence=super::effects::lock_dispatch(&store.path)?;
    finalize_after_native_run_locked(store, reviewer_session_id, &fence)
}

#[cfg(test)]
fn finalize_after_native_run_locked(
    store: &Store, reviewer_session_id: &str, fence: &super::effects::DispatchFence,
) -> Result<bool> {
    finalize_after_native_run_guarded(store, reviewer_session_id, fence, CouncilCommit::Fixture)
}

fn finalize_after_native_run_guarded(
    store: &Store, reviewer_session_id: &str, fence: &super::effects::DispatchFence,
    commit: CouncilCommit,
) -> Result<bool> {
    if !commit.current() { return Ok(false); }
    let Some(native_session_id) = architect::parent_of(store,reviewer_session_id)? else { return Ok(false) };
    let Some(team) = architect::load(store,&native_session_id)? else { return Ok(false) };
    let Some(binding) = team.superagent_review.as_ref() else { return Ok(false) };
    let Some(request) = request_for_native(store,&native_session_id)? else { return Ok(false) };
    if request.state == "starting" { return Ok(false); }
    if !native_binding_matches(&request,&team) {
        block_request_guarded(store,&request.id,"Native Council callback did not match the frozen Ticket cycle.",commit)?;
        return Ok(false);
    }
    if !team.workers.iter().any(|worker| worker.session_id == reviewer_session_id && worker.council.is_some()) {
        return Ok(false);
    }
    if matches!(request.state.as_str(),"passed" | "human_accepted") {
        return finalization_exists(store,&request,&request.state);
    }
    if request.state != "dispatched" {
        block_request_guarded(store,&request.id,"Native Council callback did not match an active Ticket review.",commit)?;
        return Ok(false);
    }
    let ticket = super::get_ticket(store,&binding.ticket_id)?;
    let Some(status) = team.council_status.as_ref() else {
        block_request_guarded(store,&request.id,"Native Council has no terminal status for this Ticket.",commit)?;
        return Ok(false);
    };
    if status.stale {
        block_request_guarded(store,&request.id,"Native Council evidence became stale before finalization.",commit)?;
        return Ok(false);
    }
    if status.state == "reviewing" { return Ok(false); }
    if status.state == "passed" {
        match persist_finalization(store,&request,&team,"passed",None,fence,commit)? {
            Finalization::Persisted => return Ok(true),
            Finalization::StaleEpoch => return Ok(false),
            Finalization::InvalidEvidence => {}
        }
        block_request_guarded(store,&request.id,"Native Council pass failed exact Ticket finalization checks.",commit)?;
        return Ok(false);
    }
    if status.state == "fixing" && architect::superagent_council_human_acceptance_ready(store,&team) {
        return Ok(false);
    }
    // A raw Architect acceptance has no reason. Only the explicit SuperAgent
    // acceptance command below may persist the distinct human verdict.
    if status.state == "accepted" {
        if architect::verified_council_accept(store,&team) { return Ok(false); }
        block_request_guarded(store,&request.id,"Native Council acceptance followed an incomplete or invalid reviewer round.",commit)?;
        return Ok(false);
    }
    if matches!(ticket.state.as_str(),"waiting_review") {
        block_request_guarded(store,&request.id,"Native Council failed, stopped, reached a limit, or did not produce a verified terminal verdict.",commit)?;
    }
    Ok(false)
}

#[cfg(test)]
pub(super) fn prepare_human_accept(store: &Store, ticket_id: &str, expected_revision: i64) -> Result<String> {
    prepare_human_accept_guarded(store,ticket_id,expected_revision,CouncilCommit::Fixture)
}

fn prepare_human_accept_guarded(
    store: &Store, ticket_id: &str, expected_revision: i64, commit: CouncilCommit,
) -> Result<String> {
    if !commit.current() { return Err("SuperAgent Council desktop epoch changed.".into()); }
    if super::subagents::has_unsettled(store,ticket_id)? {
        return Err("A required native child is not yet completed; Council acceptance cannot bypass descendants.".into());
    }
    let ticket = super::get_ticket(store,ticket_id)?;
    if ticket.state != "waiting_review" || ticket.revision != expected_revision {
        return Err("Ticket is no longer waiting on this Council review.".into());
    }
    let request = request_for_ticket(store,ticket_id)?.ok_or("Required Council request is missing.")?;
    if request.state != "dispatched" {
        return Err("Native Council request is not active.".into());
    }
    let native_session_id = request.native_session_id.as_deref().ok_or("Native Council session is missing.")?;
    let team = architect::load(store,native_session_id)?.ok_or("Native Council team is missing.")?;
    if !workspace_binding_current(store,&request) {
        if !block_request_guarded(store,&request.id,"Required Council workspace changed or became unavailable before human acceptance.",commit)? {
            return Err("SuperAgent Council desktop epoch changed.".into());
        }
        return Err("The reviewed Council workspace changed; this request is blocked.".into());
    }
    if !current_binding_valid(store,&request,&ticket,&team)?
        || (!architect::superagent_council_human_acceptance_ready(store,&team)
            && !architect::verified_council_accept(store,&team))
    {
        return Err("Only a complete, current, below-target Council round can be accepted with a reason.".into());
    }
    Ok(native_session_id.to_owned())
}

/// Hold the dispatch fence across native human acceptance and the exact
/// Ticket finalization. Never hold the Store mutex during Architect's callback.
pub(super) fn accept_and_finalize_human_in_epoch(
    state: &crate::AppState,
    ticket_id: &str,
    expected_revision: i64,
    reason: &str,
    epoch: crate::tray::OpenEpoch,
    accept_native: impl FnOnce(&str) -> Result<()>,
) -> Result<Ticket> {
    accept_and_finalize_human_guarded(state,ticket_id,expected_revision,reason,
        CouncilCommit::Desktop(epoch),accept_native)
}

#[cfg(test)]
fn accept_and_finalize_human(
    state: &crate::AppState,
    ticket_id: &str,
    expected_revision: i64,
    reason: &str,
    accept_native: impl FnOnce(&str) -> Result<()>,
) -> Result<Ticket> {
    accept_and_finalize_human_guarded(state,ticket_id,expected_revision,reason,
        CouncilCommit::Fixture,accept_native)
}

fn accept_and_finalize_human_guarded(
    state: &crate::AppState,
    ticket_id: &str,
    expected_revision: i64,
    reason: &str,
    commit: CouncilCommit,
    accept_native: impl FnOnce(&str) -> Result<()>,
) -> Result<Ticket> {
    let path = state.store.lock().map_err(|error| error.to_string())?.path.clone();
    let fence = super::effects::lock_dispatch(&path)?;
    let native_session_id = {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        prepare_human_accept_guarded(&store, ticket_id, expected_revision, commit)?
    };
    if !commit.current() { return Err("SuperAgent Council desktop epoch changed.".into()); }
    accept_native(&native_session_id)?;
    let store = state.store.lock().map_err(|error| error.to_string())?;
    finalize_human_accept_locked(&store, ticket_id, expected_revision, reason, &fence, commit)
}

/// Store-only finalization remains available to native tests.
#[cfg(test)]
pub(super) fn finalize_human_accept(
    store: &Store, ticket_id: &str, expected_revision: i64, reason: &str,
) -> Result<Ticket> {
    let fence=super::effects::lock_dispatch(&store.path)?;
    finalize_human_accept_locked(store, ticket_id, expected_revision, reason, &fence, CouncilCommit::Fixture)
}

fn finalize_human_accept_locked(
    store: &Store, ticket_id: &str, expected_revision: i64, reason: &str,
    fence: &super::effects::DispatchFence,
    commit: CouncilCommit,
) -> Result<Ticket> {
    if !commit.current() { return Err("SuperAgent Council desktop epoch changed.".into()); }
    let reason = reason.trim();
    if reason.is_empty() || reason.len() > 500 || reason.chars().any(char::is_control) {
        return Err("Provide a plain-text human acceptance reason of 1 to 500 characters.".into());
    }
    let ticket = super::get_ticket(store,ticket_id)?;
    if ticket.state != "waiting_review" || ticket.revision != expected_revision {
        return Err("Ticket changed before Council acceptance.".into());
    }
    let request = request_for_ticket(store,ticket_id)?.ok_or("Required Council request is missing.")?;
    let native_session_id = request.native_session_id.as_deref().ok_or("Native Council session is missing.")?;
    let team = architect::load(store,native_session_id)?.ok_or("Native Council team is missing.")?;
    if !architect::verified_council_accept(store,&team) {
        return Err("Attributed Council acceptance did not match the current native Ticket review.".into());
    }
    match persist_finalization(store,&request,&team,"human_accepted",Some(reason),fence,commit)? {
        Finalization::Persisted => super::get_ticket(store,ticket_id),
        Finalization::StaleEpoch => Err("SuperAgent Council desktop epoch changed.".into()),
        Finalization::InvalidEvidence => Err("Attributed Council acceptance did not match the current native Ticket review.".into()),
    }
}

/// Atomically freeze a finished worker's exact ticket artifact against the
/// existing #126 native team/cycle. This is called *inside* the worker-result
/// transaction, and has no effect when Council is off or not configured.
/// It never creates a team, reviewer, synthetic verdict or external action.
pub(super) fn bind_finished(
    store: &Store, ticket_id: &str, assignment_id: &str, session_id: &str,
) -> Result<()> {
    let Some(team) = architect::load(store, session_id)? else { return Ok(()) };
    let Some(council) = team.config.council.as_ref() else { return Ok(()) };
    if team.session_id != session_id || team.council_since <= 0 {
        return Ok(());
    }
    let ticket = super::get_ticket(store, ticket_id)?;
    if ticket.state != "waiting_approval" || ticket.evidence.as_deref().is_none_or(str::is_empty) {
        return Ok(());
    }
    // A caller cannot bind a coordinator plan, another ticket's assignment,
    // an uncommitted/failed callback, or a substituted evidence string.
    let matched: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id
         WHERE a.id=?1 AND a.ticket_id=?2 AND a.session_id=?3
           AND a.bot_id=t.worker_bot_id AND a.state='finished'
           AND a.result=t.evidence
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=?2))",
        params![assignment_id, ticket_id, session_id], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if !matched || !super::assignment_thread_current(store, session_id, ticket_id)? {
        return Ok(());
    }
    let generation = i64::try_from(team.generation)
        .map_err(|_| "Council generation exceeds supported range.")?;
    let config_bytes = serde_json::to_vec(council).map_err(|e| e.to_string())?;
    let policy_revision = super::mandate(store, ticket_id)?.policy_revision;
    store.db.execute(
        "INSERT INTO sa_council_targets(
           ticket_id,assignment_id,session_id,ticket_revision,policy_revision,
           artifact_sha256,council_since,council_generation,council_config_sha256,bound_at
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
         ON CONFLICT(ticket_id) DO UPDATE SET
           assignment_id=excluded.assignment_id,session_id=excluded.session_id,
           ticket_revision=excluded.ticket_revision,policy_revision=excluded.policy_revision,
           artifact_sha256=excluded.artifact_sha256,council_since=excluded.council_since,
           council_generation=excluded.council_generation,
           council_config_sha256=excluded.council_config_sha256,bound_at=excluded.bound_at",
        params![ticket_id,assignment_id,session_id,ticket.revision,policy_revision,
            sha256(ticket.evidence.as_deref().unwrap_or_default().as_bytes()),
            team.council_since,generation,sha256(&config_bytes),storage::now()],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// Existing Council-enabled worker sessions are not eligible for legacy
/// Council-Off manual acceptance. The persisted review target remains binding
/// even if the underlying Architect team is later removed or its Council
/// toggle changed. This is a denial guard, not reviewer invocation, verification
/// or an exception-grant mechanism.
pub(super) fn requires_task_review(
    store: &Store, ticket_id: &str, worker_session_id: &str,
) -> Result<bool> {
    let frozen: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_council_targets WHERE ticket_id=?1)",
        [ticket_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if frozen { return Ok(true); }
    Ok(architect::load(store, worker_session_id)?
        .is_some_and(|team| team.config.council.is_some()))
}

/// Only the latest, finished, exactly correlated worker evidence is eligible
/// for a Council lookup. A different session, coordinator plan, stale attempt
/// or remapped bot thread cannot borrow Council status from another task.
pub(super) fn inspect(store: &Store, ticket: &Ticket) -> Result<Option<CouncilObservation>> {
    if !matches!(ticket.state.as_str(), "waiting_approval" | "waiting_review")
        || ticket.evidence.as_deref().is_none_or(str::is_empty)
        || super::mandate(store, &ticket.id)?.revoked
    {
        return Ok(None);
    }
    let grant = super::mandate(store, &ticket.id)?;
    let assignment: Option<(String, String)> = store.db.query_row(
        "SELECT a.id,a.session_id FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id
         WHERE t.id=?1 AND a.bot_id=t.worker_bot_id
           AND a.state='finished' AND a.result=t.evidence
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments
                          WHERE ticket_id=?1)",
        [&ticket.id], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((assignment_id, session)) = assignment else { return Ok(None) };
    if !super::assignment_thread_current(store, &session, &ticket.id)? {
        return Ok(None);
    }
    let Some(team) = architect::load(store, &session)? else { return Ok(None) };
    if team.session_id != session || team.config.council.is_none() {
        return Ok(None);
    }
    let Some(status) = team.council_status.as_ref() else { return Ok(None) };
    // Recompute through the *existing* native Council gate. Its cached
    // "passed" or "accepted" labels never authorize a SuperAgent Ticket.
    let verified = architect::verified_council_pass(store, &team);
    let native_status = if matches!(status.state.as_str(),"passed" | "accepted") && !verified {
        "unverified".into()
    } else {
        status.state.clone()
    };

    let target: Option<FrozenTarget> = store.db.query_row(
        "SELECT assignment_id,session_id,ticket_revision,policy_revision,
                artifact_sha256,council_since,council_generation,council_config_sha256,bound_at
         FROM sa_council_targets WHERE ticket_id=?1",
        [&ticket.id], |r| Ok(FrozenTarget {
            assignment_id: r.get(0)?, session_id: r.get(1)?,
            ticket_revision: r.get(2)?, policy_revision: r.get(3)?,
            artifact_sha256: r.get(4)?, council_since: r.get(5)?,
            council_generation: r.get(6)?, council_config_sha256: r.get(7)?,
            bound_at: r.get(8)?,
        }),
    ).optional().map_err(|e| e.to_string())?;
    let bound_at = target.as_ref().and_then(|target| {
        let council = team.config.council.as_ref()?;
        let config = serde_json::to_vec(council).ok()?;
        (target.assignment_id == assignment_id
            && target.session_id == session
            && target.ticket_revision == ticket.revision
            && target.policy_revision == grant.policy_revision
            && target.artifact_sha256 == sha256(ticket.evidence.as_deref()?.as_bytes())
            && target.council_since == team.council_since
            && i64::try_from(team.generation).ok() == Some(target.council_generation)
            && target.council_config_sha256 == sha256(&config)).then_some(target.bound_at)
    });
    let review_started_after_binding = bound_at.is_some_and(|frozen_at| {
        let Some(config) = team.config.council.as_ref() else { return false };
        let required = if config.reviewer_bot_ids.is_empty() {
            config.reviewers.max(2)
        } else {
            config.reviewer_bot_ids.len()
        };
        status.round > 0 && reviewers_started_after_binding(
            required,
            team.workers.iter()
                .filter(|worker| worker.created_at >= team.council_since)
                .filter_map(|worker| worker.council.as_ref()
                    .filter(|seat| seat.round == status.round)
                    .map(|seat| (worker.session_id.as_str(), seat.started_at))),
            frozen_at,
        )
    });
    Ok(Some(CouncilObservation {
        native_status,
        native_round: status.round,
        native_stale: status.stale,
        native_pass_verified: verified,
        ticket_artifact_bound: bound_at.is_some(),
        frozen_assignment_id: bound_at.map(|_| assignment_id),
        frozen_ticket_revision: bound_at.map(|_| ticket.revision),
        review_started_after_binding,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bots, storage::{self, Store}, superagent::{self, NewOrchestration}};
    use rusqlite::params;
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn partial_duplicate_and_stale_rounds_cannot_claim_fresh_review() {
        assert!(!reviewers_started_after_binding(2, [("a",10)].into_iter(), 10));
        assert!(!reviewers_started_after_binding(2, [("a",10),("a",11)].into_iter(), 10));
        assert!(!reviewers_started_after_binding(2, [("a",9),("b",11)].into_iter(), 10));
        assert!(!reviewers_started_after_binding(2, [("a",10),("b",11),("c",12)].into_iter(), 10));
        assert!(reviewers_started_after_binding(2, [("a",10),("b",11)].into_iter(), 10));
    }

    fn fixture() -> Store {
        // Isolate both the SQLite file and the private snapshot base per test.
        // Parallel Council tests must not share a snapshot directory.
        let root = std::env::temp_dir().join(format!("sa-council-{}",storage::id()));
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::open(&root.join("store.sqlite3")).unwrap();
        let workspace = root.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path)
             VALUES('project','Disposable',?1)", [&workspace.to_string_lossy().to_string()],
        ).unwrap();
        for (id,name) in [("router","Router"),("worker","Builder")] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?2,'project','codex','default','plan',?3,?3)",
                params![id,name,storage::now()],
            ).unwrap();
        }
        assert!(bots::get(&store,"worker").is_ok());
        store
    }
    fn settled(store: &mut Store, key: &str) -> (superagent::Ticket,String) {
        let cfg = superagent::create_configuration(store,NewOrchestration {
            name: format!("Council {key}"),
            coordinator_bot_id:"router".into(),worker_bot_id:"worker".into(),
        }).unwrap();
        superagent::change_enabled(store, &cfg.id, cfg.policy_revision, true).unwrap();
        let (ticket, launched)=superagent::admit(store,&cfg.id,"Inspect safely",key,false).unwrap();
        assert!(launched);
        let session=superagent::assignment_session(store,&ticket.id).unwrap().unwrap();
        assert!(superagent::on_run_finished(store,&session,true,"Worker evidence").unwrap());
        (superagent::get_ticket(store,&ticket.id).unwrap(),session)
    }

    fn attach_native_council(store: &Store, session: &str) {
        let workspace = store.project("project").unwrap().path;
        let team=json!({
            "sessionId":session,
            "config":{
                "workers":[],"maxParallel":1,"maxRounds":2,"maxAssignments":2,
                "workspace":workspace,"summaryLimit":3000,
                "council":{"target":9.0,"maxRounds":2,"reviewers":2}
            },
            "status":"ready","round":1,"revision":1,"workers":[],
            "error":null,"summary":null,"updatedAt":storage::now(),
            "councilSince":storage::now(),"generation":1,
            "councilStatus":{"state":"waiting","round":0,"lowest":null,
                             "target":9.0,"stale":false}
        });
        store.db.execute(
            "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
            params![session,team.to_string()],
        ).unwrap();
    }

    /// Build native Ticket/request rows up to worker dispatch without
    /// requiring locally installed reviewer executables in a unit fixture.
    /// The production admission path runs validate_superagent_council before
    /// writing the same immutable request identity.
    fn required_worker(store: &mut Store, key: &str) -> (superagent::Ticket,String,String) {
        required_worker_with_rounds(store,key,10)
    }

    fn required_worker_with_rounds(
        store: &mut Store, key: &str, max_rounds: usize,
    ) -> (superagent::Ticket,String,String) {
        for id in ["reviewer-a", "reviewer-b"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration_roles_with_policy(
            store,
            NewOrchestration {
                name: format!("Required Council {key}"),
                coordinator_bot_id: "router".into(),
                worker_bot_id: "worker".into(),
            },
            vec!["worker".into()],
            vec!["reviewer-a".into(),"reviewer-b".into()],
            true,
        ).unwrap();
        superagent::change_enabled(store, &config.id, config.policy_revision, true).unwrap();
        let config = superagent::configuration(store,&config.id).unwrap();
        let snapshot = superagent::make_team_snapshot(
            &store.db,&config.id,config.team_version,&config.name,&config.project_id,
            config.policy_revision,&config.coordinator_bot_id,&config.worker_bot_ids,
            &config.reviewer_bot_ids,config.council_required,
            superagent::TeamSnapshotProvenance::Native,
        ).unwrap();
        let ticket_id = storage::id();
        let assignment_id = storage::id();
        let worker = bots::get(store,"worker").unwrap();
        let session = bots::thread_session(
            store,&worker,superagent::CHANNEL,&ticket_id,"SuperAgent · Manual task",
        ).unwrap().0;
        let now = storage::now();
        let tx = store.db.unchecked_transaction().unwrap();
        tx.execute(
            "INSERT INTO sa_tickets(id,orchestration_id,request_key,objective,actor,source,
              project_id,worker_bot_id,policy_revision,state,revision,active_assignment_id,
              created_at,updated_at)
             VALUES(?1,?2,?3,'Inspect safely','local-user','manual',?4,'worker',?5,
              'running',0,?6,?7,?7)",
            params![ticket_id,config.id,key,config.project_id,config.policy_revision,assignment_id,now],
        ).unwrap();
        superagent::insert_ticket_team_snapshot(&tx,&ticket_id,&snapshot,"native").unwrap();
        tx.execute(
            "INSERT INTO sa_mandates(ticket_id,actor,authorization_id,policy_revision,
              project_id,expires_at,created_at)
             VALUES(?1,'local-user',?2,?3,?4,?5,?6)",
            params![ticket_id,storage::id(),config.policy_revision,config.project_id,
                now+4*60*60*1000,now],
        ).unwrap();
        tx.execute(
            "INSERT INTO sa_assignments(id,ticket_id,bot_id,session_id,state,attempt,created_at,updated_at)
             VALUES(?1,?2,'worker',?3,'running',1,?4,?4)",
            params![assignment_id,ticket_id,session,now],
        ).unwrap();
        let project_root=store.project("project").unwrap().path;
        superagent::write_grants::insert_for_assignment(
            &tx,&ticket_id,&assignment_id,&session,&config.project_id,&project_root,0,
            config.policy_revision,&["authorized-worker-write.md".into()],now,
        ).unwrap();
        tx.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'admitted','manual readonly worker reserved',?2)",
            params![ticket_id,now],
        ).unwrap();
        let (reviewer_policy_json,reviewer_policy_sha256)=frozen_reviewer_policy(&snapshot).unwrap();
        let mut council = council_config(&snapshot).unwrap();
        council.max_rounds = max_rounds;
        let council_config_bytes = serde_json::to_vec(&council).unwrap();
        let council_config_json = String::from_utf8(council_config_bytes.clone()).unwrap();
        tx.execute(
            "INSERT INTO sa_council_requests(
              id,ticket_id,assignment_id,worker_session_id,admitted_ticket_revision,
              ticket_revision,policy_revision,cycle_id,cycle_started_at,generation,
              reviewer_policy_json,reviewer_policy_sha256,council_config_json,
              council_config_sha256,state,created_at,updated_at
             ) VALUES(?1,?2,?3,?4,0,0,?5,?6,?7,1,?8,?9,?10,?11,'admitted',?7,?7)",
            params![storage::id(),ticket_id,assignment_id,session,config.policy_revision,
                storage::id(),now,reviewer_policy_json,reviewer_policy_sha256,
                council_config_json,sha256(&council_config_bytes)],
        ).unwrap();
        tx.commit().unwrap();
        (superagent::get_ticket(store,&ticket_id).unwrap(),session,assignment_id)
    }

    fn workspace(store: &Store) -> PathBuf {
        PathBuf::from(store.project("project").unwrap().path)
    }

    fn start_required_review(store: Store, worker_session_id: &str) -> (crate::AppState,String) {
        let state = architect::test_app_state(store);
        assert!(start_after_worker_completion_for_test(&state,worker_session_id).unwrap());
        let native_session_id = {
            let store = state.store.lock().unwrap();
            request_for_worker(&store,worker_session_id).unwrap().unwrap().native_session_id.unwrap()
        };
        (state,native_session_id)
    }

    fn complete_native_reviewers(state: &crate::AppState, native_session_id: &str, score: &str) {
        let (generation,reviewers) = {
            let store = state.store.lock().unwrap();
            let team = architect::load(&store,native_session_id).unwrap().unwrap();
            (team.generation,team.workers.into_iter().map(|worker| worker.session_id).collect::<Vec<_>>())
        };
        // Native dispatch records the Council seat's start time and reserves its
        // authority. Completing a queued seat directly would bypass that boundary.
        let mut started = Vec::new();
        for _ in 0..reviewers.len() {
            started.push(architect::launch_next_native_reviewer_for_test(state).unwrap()
                .expect("each selected Council reviewer must be launched by the scheduler"));
        }
        let mut expected = reviewers.clone();
        expected.sort();
        started.sort();
        assert_eq!(started,expected,"native scheduler must launch the exact selected reviewers");
        {
            let store = state.store.lock().unwrap();
            let team = architect::load(&store,native_session_id).unwrap().unwrap();
            assert!(team.workers.iter().all(|worker|
                worker.council.as_ref().is_some_and(|seat| seat.started_at >= team.council_since)
            ),"the native reviewer's frozen start must precede score settlement");
        }
        for reviewer_session_id in reviewers {
            state.store.lock().unwrap().message(
                &reviewer_session_id,"assistant",&format!("Review complete.\nCouncil score: {score}/10"),
            ).unwrap();
            architect::completed_state(
                state,&reviewer_session_id,
                Some(&architect::Admission { parent: native_session_id.to_owned(), generation }),
                true,false,&mut |_| {},
            );
        }
    }

    #[test]
    fn finished_worker_pins_native_council_cycle_and_exact_artifact_without_approval() {
        let mut store=fixture();
        let cfg=superagent::create_configuration(&store,NewOrchestration {
            name:"Pinned native review".into(),coordinator_bot_id:"router".into(),
            worker_bot_id:"worker".into(),
        }).unwrap();
        superagent::change_enabled(&store, &cfg.id, cfg.policy_revision, true).unwrap();
        let (ticket, launched)=superagent::admit(&mut store,&cfg.id,"Review exact evidence","pin",false).unwrap();
        assert!(launched);
        let session=superagent::assignment_session(&store,&ticket.id).unwrap().unwrap();
        attach_native_council(&store,&session);
        assert!(superagent::on_run_finished(&store,&session,true,"Artifact revision A").unwrap());
        let saved=superagent::get_ticket(&store,&ticket.id).unwrap();
        let observed=inspect(&store,&saved).unwrap().unwrap();
        assert!(observed.ticket_artifact_bound);
        assert_eq!(observed.frozen_ticket_revision,Some(saved.revision));
        assert!(observed.frozen_assignment_id.is_some());
        assert!(!observed.native_pass_verified);
        assert!(!observed.review_started_after_binding);
        assert_eq!(saved.state,"waiting_approval");

        // Even if a stale Council team reports a passing label, it cannot
        // complete a Ticket or bypass its native evidence/authority checks.
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilStatus.state','passed','$.councilStatus.round',1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        assert!(!inspect(&store,&saved).unwrap().unwrap().native_pass_verified);
        assert_eq!(superagent::get_ticket(&store,&saved.id).unwrap().state,"waiting_approval");

        // Changing the native Council cycle, frozen policy or ticket revision
        // invalidates the bind without recycling the old passing observation.
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilSince',json_extract(content,'$.councilSince')+1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        assert!(!inspect(&store,&saved).unwrap().unwrap().ticket_artifact_bound);
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilSince',json_extract(content,'$.councilSince')-1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        store.db.execute("UPDATE sa_tickets SET revision=revision+1 WHERE id=?1",
            [&saved.id]).unwrap();
        let revised=superagent::get_ticket(&store,&saved.id).unwrap();
        assert!(!inspect(&store,&revised).unwrap().unwrap().ticket_artifact_bound);
    }

    #[test]
    fn council_target_never_leaks_across_distinct_tickets_or_remapped_threads() {
        let mut store=fixture();
        let (first,session)=settled(&mut store,"other");
        // No native Council during the first task: there is nothing to bind.
        assert!(inspect(&store,&first).unwrap().is_none());
        attach_native_council(&store,&session);
        // A post-settlement team cannot retroactively approve old evidence.
        assert!(inspect(&store,&first).unwrap().is_some());
        assert!(!inspect(&store,&first).unwrap().unwrap().ticket_artifact_bound);
        let (second,other_session)=settled(&mut store,"second");
        attach_native_council(&store,&other_session);
        assert!(!inspect(&store,&second).unwrap().unwrap().ticket_artifact_bound);
        store.db.execute(
            "UPDATE bot_threads SET external_id='foreign-ticket' WHERE session_id=?1",
            [&session],
        ).unwrap();
        assert!(inspect(&store,&first).unwrap().is_none());
    }

    #[test]
    fn council_required_manual_accept_denies_unbound_and_forged_pass_without_changing_ticket() {
        let mut store = fixture();
        let (ticket, session) = settled(&mut store, "required-no-gate");
        attach_native_council(&store, &session);
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        let denied = superagent::accept(&store, &ticket.id, ticket.revision).unwrap_err();
        assert!(denied.contains("Native Council review is required"));
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state, "waiting_approval");

        // A status that merely claims pass must never authorize terminal
        // acceptance, even when there is no frozen Ticket artifact.
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilStatus.state','passed','$.councilStatus.round',1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        assert!(superagent::accept(&store, &ticket.id, ticket.revision).is_err());
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1
             AND kind='human_accepted'", [&ticket.id], |r| r.get::<_, i64>(0),
        ).unwrap(), 0);
    }

    #[test]
    fn frozen_council_target_never_becomes_council_off_when_team_disappears() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Frozen review must remain required".into(),
            coordinator_bot_id: "router".into(), worker_bot_id: "worker".into(),
        }).unwrap();
        superagent::change_enabled(&store, &cfg.id, cfg.policy_revision, true).unwrap();
        let (ticket, launched) = superagent::admit(
            &mut store, &cfg.id, "Review actual artifact", "frozen-review", false,
        ).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        assert!(superagent::on_run_finished(
            &store, &session, true, "Worker artifact",
        ).unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        // Removing the native team must not downgrade the task to legacy
        // Council-Off approval while the original frozen target remains.
        store.db.execute(
            "DELETE FROM architect_teams WHERE session_id=?1", [&session],
        ).unwrap();
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state,
            "waiting_approval");
    }

    #[test]
    fn council_off_manual_ticket_has_no_implicit_reviewer_or_gate() {
        let mut store=fixture();
        let (ticket,_) = settled(&mut store,"off");
        assert_eq!(ticket.state,"waiting_approval");
        assert!(inspect(&store,&ticket).unwrap().is_none());
        let snapshot=superagent::ticket_snapshot(&store,&ticket.id,10).unwrap();
        assert!(snapshot.council.is_none());
        // Existing manual Council-Off acceptance is unaffected.
        let accepted=superagent::accept(&store,&ticket.id,ticket.revision).unwrap();
        assert_eq!(accepted.state,"completed");
    }

    #[test]
    fn required_worker_success_binds_exact_artifact_and_replays_are_ignored() {
        let mut store=fixture();
        let (ticket,session,assignment_id)=required_worker(&mut store,"required-success");
        let workspace=workspace(&store);
        std::fs::write(workspace.join("authorized-worker-write.md"),"written before the worker result commits").unwrap();
        let expected_workspace=workspace_identity_sha256(&workspace).unwrap();
        assert!(superagent::on_run_finished(&store,&session,true,"Worker artifact").unwrap());
        let waiting=superagent::get_ticket(&store,&ticket.id).unwrap();
        assert_eq!(waiting.state,"waiting_review");
        let request=request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap();
        assert_eq!(request.state,"bound");
        assert_eq!(request.ticket_revision,waiting.revision);
        assert_eq!(request.artifact_sha256.as_deref(),Some(sha256(b"Worker artifact").as_str()));
        assert_eq!(request.workspace_sha256.as_deref(),Some(expected_workspace.as_str()));
        assert!(store.db.execute(
            "UPDATE sa_council_requests SET workspace_sha256=?2 WHERE assignment_id=?1",
            params![assignment_id,"0".repeat(64)],
        ).is_err());
        assert!(request.native_session_id.is_none());
        assert!(!superagent::on_run_finished(&store,&session,true,"Replayed artifact").unwrap());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"waiting_review");
        let state: String=store.db.query_row(
            "SELECT state FROM sa_council_requests WHERE assignment_id=?1",[&assignment_id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(state,"bound");
        assert_eq!(superagent::history(&store,&ticket.id,20).unwrap()
            .iter().filter(|event| event.kind=="council_passed").count(),0);
    }

    #[test]
    fn failed_worker_invalidates_admitted_review_without_starting_reviewers() {
        let mut store=fixture();
        let (ticket,session,assignment_id)=required_worker(&mut store,"required-failure");
        assert!(superagent::on_run_finished(&store,&session,false,"Partial failure").unwrap());
        let failed=superagent::get_ticket(&store,&ticket.id).unwrap();
        assert_eq!(failed.state,"failed");
        assert!(superagent::mandate(&store,&ticket.id).unwrap().revoked);
        let request=request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap();
        assert_eq!(request.state,"blocked");
        assert!(request.native_session_id.is_none());
        assert!(!required_worker_session(&store,&session).unwrap());
        assert!(!superagent::on_run_finished(&store,&session,true,"Late success").unwrap());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"failed");
    }

    #[test]
    fn stopping_a_native_review_revokes_request_and_returns_its_session() {
        let mut store=fixture();
        let (ticket,session,assignment_id)=required_worker(&mut store,"required-stop");
        assert!(superagent::on_run_finished(&store,&session,true,"Worker artifact").unwrap());
        let native_session="native-review-stop";
        store.db.execute(
            "UPDATE sa_council_requests SET native_session_id=?2,state='dispatched'
             WHERE assignment_id=?1",params![assignment_id,native_session],
        ).unwrap();
        let (stopped,session_to_stop)=superagent::stop(&store,&ticket.id).unwrap();
        assert_eq!(stopped.state,"stopped");
        assert_eq!(session_to_stop.as_deref(),Some(native_session));
        assert_eq!(request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap().state,"blocked");
        assert!(superagent::mandate(&store,&ticket.id).unwrap().revoked);
        assert!(!superagent::on_run_finished(&store,&session,true,"Late worker result").unwrap());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"stopped");
    }

    #[test]
    fn desktop_council_interrupt_is_exact_rollback_safe_and_generation_fences_callbacks() {
        let mut store = fixture();
        let (ticket, worker, assignment) = required_worker(&mut store, "desktop-council-interrupt");
        let ordinary = store.create_session("project", "codex", "default", "plan").unwrap().id;
        attach_native_council(&store, &ordinary);
        assert!(superagent::on_run_finished(&store, &worker, true, "Review this artifact").unwrap());
        let (state, native) = start_required_review(store, &worker);
        let started = architect::launch_next_native_reviewer_for_test(&state).unwrap().unwrap();
        let (old_generation, exact_sessions) = {
            let store = state.store.lock().unwrap();
            let path = store.path.clone();
            // This single-threaded synthetic fixture uses the real dispatch fence.
            let fence = superagent::effects::lock_dispatch(&path).unwrap();
            let original = architect::load(&store, &native).unwrap().unwrap();
            let exact_sessions = original.workers.iter().map(|w| w.session_id.clone())
                .collect::<std::collections::BTreeSet<_>>();
            assert!(exact_sessions.contains(&started));
            let started_admission = architect::Admission {
                parent: native.clone(), generation: original.generation,
            };
            architect::validate_admission(&store, &started, Some(&started_admission)).unwrap();

            // Normal writes cannot substitute an already-bound root. Simulate
            // corrupted storage only inside a rollback-only fixture transaction,
            // so the independent runtime binding check is exercised as well.
            let tx = store.db.unchecked_transaction().unwrap();
            let substitution = "UPDATE sa_council_requests SET native_session_id=?2 WHERE assignment_id=?1";
            let rejected = tx.execute(substitution, params![&assignment, &ordinary]).unwrap_err();
            assert!(rejected.to_string().contains("SuperAgent Council request identity is immutable"), "{rejected}");
            tx.execute("DROP TRIGGER sa_council_request_identity_immutable", []).unwrap();
            tx.execute(substitution, params![&assignment, &ordinary]).unwrap();
            assert!(interrupt_desktop_reviews_locked(&store, &tx, storage::now()).unwrap().is_empty());
            assert_eq!(architect::load(&store, &ordinary).unwrap().unwrap().generation, 1);
            tx.rollback().unwrap();
            assert_eq!(request_for_assignment(&store, &ticket.id, &assignment).unwrap().unwrap()
                .native_session_id.as_deref(), Some(native.as_str()));
            let rejected = store.db.execute(substitution, params![&assignment, &ordinary]).unwrap_err();
            assert!(rejected.to_string().contains("SuperAgent Council request identity is immutable"), "{rejected}");

            // A native seat without the exact persisted worker/session owner
            // must never authorize signaling that session.
            let tx = store.db.unchecked_transaction().unwrap();
            tx.execute("UPDATE architect_workers SET worker_id='foreign-seat' WHERE session_id=?1",
                [&started]).unwrap();
            let verified = interrupt_desktop_reviews_locked(&store, &tx, storage::now()).unwrap();
            assert_eq!(verified.len(), 1);
            assert!(!verified.contains(&started));
            tx.rollback().unwrap();

            // Close cancellation or a failed outer write leaves the generation intact.
            let tx = store.db.unchecked_transaction().unwrap();
            assert_eq!(interrupt_desktop_reviews_locked(&store, &tx, storage::now()).unwrap()
                .into_iter().collect::<std::collections::BTreeSet<_>>(), exact_sessions);
            tx.rollback().unwrap();
            assert_eq!(architect::load(&store, &native).unwrap().unwrap().generation, original.generation);

            let tx = store.db.unchecked_transaction().unwrap();
            assert_eq!(interrupt_desktop_reviews_locked(&store, &tx, storage::now()).unwrap()
                .into_iter().collect::<std::collections::BTreeSet<_>>(), exact_sessions);
            tx.execute("UPDATE sa_council_requests SET state='blocked' WHERE assignment_id=?1", [&assignment]).unwrap();
            tx.commit().unwrap();
            assert!(architect::validate_admission(&store, &started, Some(&started_admission)).is_err());
            assert!(!finalize_after_native_run_locked(&store, &started, &fence).unwrap());
            (original.generation, exact_sessions)
        };
        let late = architect::Admission { parent: native.clone(), generation: old_generation };
        architect::completed_state(&state, &started, Some(&late), true, false, &mut |_| {
            panic!("a retired reviewer generation must never settle");
        });
        assert!(architect::launch_next_native_reviewer_for_test(&state).unwrap().is_none());
        let store = state.store.lock().unwrap();
        let retired = architect::load(&store, &native).unwrap().unwrap();
        assert_eq!(retired.generation, old_generation + 1);
        assert_eq!(retired.status, "paused");
        assert!(retired.workers.iter().filter(|w| exact_sessions.contains(&w.session_id))
            .all(|w| w.status == "stopped"));
        assert!(!exact_sessions.contains(&ordinary));
        assert!(!exact_sessions.contains(&worker));
        assert_eq!(request_for_ticket(&store, &ticket.id).unwrap().unwrap().state, "blocked");
    }

    #[test]
    fn desktop_drain_blocks_exact_finished_worker_review_without_reselection() {
        for request_state in ["bound", "starting", "dispatched"] {
            let mut store = fixture();
            let (ticket, worker, assignment) = required_worker(
                &mut store, &format!("desktop-pending-review-{request_state}"),
            );
            assert!(superagent::on_run_finished(&store, &worker, true, "Frozen artifact").unwrap());
            if request_state != "bound" {
                let native = (request_state == "dispatched").then_some("fixture-native-review");
                store.db.execute(
                    "UPDATE sa_council_requests SET state=?2,workspace_snapshot_id=?3,
                       workspace_snapshot_sha256=?4,native_session_id=?5 WHERE assignment_id=?1",
                    params![assignment,request_state,storage::id(),sha256(b"fixture snapshot"),native],
                ).unwrap();
            }
            let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
            let original = request_for_assignment(&store, &ticket.id, &assignment).unwrap().unwrap();
            assert_eq!(waiting.state, "waiting_review");
            assert_eq!(original.state, request_state);

            // The request, Ticket and grant all roll back with the close transaction.
            let tx = store.db.unchecked_transaction().unwrap();
            interrupt_pending_desktop_reviews_locked(&tx, storage::now()).unwrap();
            assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state, "blocked");
            tx.rollback().unwrap();
            assert_eq!(request_for_assignment(&store, &ticket.id, &assignment).unwrap().unwrap(), original);
            assert!(!superagent::mandate(&store, &ticket.id).unwrap().revoked);

            // Use the real drain entry point, not a second synthetic dispatcher.
            let shared = std::sync::Mutex::new(store);
            let agents: crate::Agents = Default::default();
            superagent::interrupt_desktop_attempts(&shared, &agents, || true).unwrap();
            superagent::interrupt_desktop_attempts(&shared, &agents, || true).unwrap();
            let store = shared.lock().unwrap();
            let after = superagent::get_ticket(&store, &ticket.id).unwrap();
            assert_eq!(after.state, "blocked");
            assert_eq!(after.revision, waiting.revision + 1);
            assert_eq!(after.evidence, waiting.evidence);
            assert!(after.active_assignment_id.is_none());
            assert!(superagent::mandate(&store, &ticket.id).unwrap().revoked);
            let mut expected = original;
            expected.state = "blocked".into();
            assert_eq!(request_for_assignment(&store, &ticket.id, &assignment).unwrap().unwrap(), expected);
            let result: (String, String) = store.db.query_row(
                "SELECT state,result FROM sa_assignments WHERE id=?1", [&assignment],
                |row| Ok((row.get(0)?,row.get(1)?)),
            ).unwrap();
            assert_eq!(result, ("finished".to_owned(), "Frozen artifact".to_owned()));
            assert_eq!(superagent::history(&store, &ticket.id, 20).unwrap().iter()
                .filter(|event| event.kind == "council_blocked").count(), 1);
            assert!(!superagent::on_run_finished(&store, &worker, true, "Late result").unwrap());
        }
    }

    #[test]
    fn desktop_review_drain_does_not_mutate_mismatched_frozen_owner_revision_or_digest() {
        let mut store = fixture();
        let (ticket, worker, assignment) = required_worker(&mut store, "desktop-pending-review-mismatch");
        assert!(superagent::on_run_finished(&store, &worker, true, "Frozen artifact").unwrap());
        let original = request_for_assignment(&store, &ticket.id, &assignment).unwrap().unwrap();
        for fault in ["owner", "revision", "digest"] {
            let tx = store.db.unchecked_transaction().unwrap();
            match fault {
                "owner" => {
                    tx.execute("UPDATE sa_assignments SET bot_id='foreign-worker' WHERE id=?1", [&assignment]).unwrap();
                }
                "revision" => {
                    tx.execute("UPDATE sa_tickets SET revision=revision+1 WHERE id=?1", [&ticket.id]).unwrap();
                }
                _ => {
                    tx.execute("UPDATE sa_tickets SET evidence='changed artifact' WHERE id=?1", [&ticket.id]).unwrap();
                    tx.execute("UPDATE sa_assignments SET result='changed artifact' WHERE id=?1", [&assignment]).unwrap();
                }
            }
            let before = superagent::get_ticket(&store, &ticket.id).unwrap();
            interrupt_pending_desktop_reviews_locked(&tx, storage::now()).unwrap();
            let after = superagent::get_ticket(&store, &ticket.id).unwrap();
            assert_eq!(after.state, before.state, "{fault}");
            assert_eq!(after.revision, before.revision, "{fault}");
            assert_eq!(after.evidence, before.evidence, "{fault}");
            assert_eq!(request_for_assignment(&store, &ticket.id, &assignment).unwrap().unwrap(), original);
            assert!(!superagent::mandate(&store, &ticket.id).unwrap().revoked, "{fault}");
            assert_eq!(superagent::history(&store, &ticket.id, 20).unwrap().iter()
                .filter(|event| event.kind == "council_blocked").count(), 0);
            tx.rollback().unwrap();
        }
    }

    #[test]
    fn restart_blocks_required_review_and_prevents_delayed_worker_replay() {
        let mut store=fixture();
        let (ticket,session,assignment_id)=required_worker(&mut store,"required-restart");
        assert!(superagent::on_run_finished(&store,&session,true,"Worker artifact").unwrap());
        store.db.execute(
            "UPDATE sa_council_requests SET native_session_id='native-review',state='dispatched'
             WHERE assignment_id=?1",[&assignment_id],
        ).unwrap();
        let path=store.path.clone();
        drop(store);
        let reopened=Store::open(&path).unwrap();
        let recovered=superagent::get_ticket(&reopened,&ticket.id).unwrap();
        assert_eq!(recovered.state,"blocked");
        assert!(superagent::mandate(&reopened,&ticket.id).unwrap().revoked);
        assert!(!superagent::on_run_finished(&reopened,&session,true,"Late worker success").unwrap());
        assert_eq!(request_for_assignment(&reopened,&ticket.id,&assignment_id).unwrap().unwrap().state,"blocked");
        let finalizations:i64=reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",[&ticket.id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(finalizations,0);
        drop(reopened);
        let again=Store::open(&path).unwrap();
        assert_eq!(superagent::get_ticket(&again,&ticket.id).unwrap().state,"blocked");
        assert_eq!(request_for_assignment(&again,&ticket.id,&assignment_id).unwrap().unwrap().state,"blocked");
    }

    #[test]
    fn finalization_replay_is_bound_to_full_council_identity() {
        let mut store=fixture();
        let (ticket,session,assignment_id)=required_worker(&mut store,"required-replay");
        assert!(superagent::on_run_finished(&store,&session,true,"Worker artifact").unwrap());
        let native_session="native-review";
        let snapshot_id=storage::id();
        let snapshot_sha=sha256(b"frozen review snapshot");
        store.db.execute(
            "UPDATE sa_council_requests SET native_session_id=?2,state='dispatched',
               workspace_snapshot_id=?3,workspace_snapshot_sha256=?4 WHERE assignment_id=?1",
            params![assignment_id,native_session,snapshot_id,snapshot_sha],
        ).unwrap();
        let request=request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap();
        let artifact=request.artifact_sha256.as_deref().unwrap();
        store.db.execute(
            "INSERT INTO sa_council_finalizations(
              id,request_id,ticket_id,assignment_id,worker_session_id,ticket_revision,
              policy_revision,cycle_id,cycle_started_at,generation,native_session_id,
              artifact_sha256,workspace_sha256,workspace_snapshot_id,
              workspace_snapshot_sha256,verdict,actor,created_at
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,'passed','native-council',?16)",
            params![storage::id(),request.id,request.ticket_id,request.assignment_id,
                request.worker_session_id,request.ticket_revision,request.policy_revision,
                request.cycle_id,request.cycle_started_at,request.generation,native_session,
                artifact,request.workspace_sha256,request.workspace_snapshot_id,
                request.workspace_snapshot_sha256,storage::now()],
        ).unwrap();
        assert!(finalization_exists(&store,&request,"passed").unwrap());
        assert!(!finalization_exists(&store,&request,"human_accepted").unwrap());
        let mut stale=request.clone();
        stale.cycle_id.push_str("-stale");
        assert!(!finalization_exists(&store,&stale,"passed").unwrap());
    }

    #[test]
    fn council_review_uses_frozen_snapshot_across_workspace_edit_restore() {
        let mut store=fixture();
        let workspace=workspace(&store);
        std::fs::write(workspace.join("authorized-worker-write.md"),"reviewed bytes").unwrap();
        let (ticket,worker_session_id,assignment_id)=required_worker(&mut store,"required-native-pass");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let expected_workspace=workspace_identity_sha256(&workspace).unwrap();
        let (state,native_session_id)=start_required_review(store,&worker_session_id);
        let (request,team)= {
            let store=state.store.lock().unwrap();
            (request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap(),
             architect::load(&store,&native_session_id).unwrap().unwrap())
        };
        assert_eq!(request.state,"dispatched");
        assert_eq!(request.workspace_sha256.as_deref(),Some(expected_workspace.as_str()));
        let binding=team.superagent_review.as_ref().unwrap();
        assert_eq!(binding.workspace_sha256,expected_workspace);
        let snapshot_id=request.workspace_snapshot_id.as_deref().unwrap();
        let snapshot_sha=request.workspace_snapshot_sha256.as_deref().unwrap();
        assert_eq!(binding.workspace_snapshot_id,snapshot_id);
        assert_eq!(binding.workspace_snapshot_sha256,snapshot_sha);
        let snapshot_root=resolve_workspace_snapshot(&state.store.lock().unwrap(),snapshot_id).unwrap();
        assert_eq!(workspace_snapshot_sha256(&snapshot_root).unwrap(),snapshot_sha);
        assert!(std::fs::metadata(snapshot_root.join("authorized-worker-write.md")).unwrap().permissions().readonly());
        assert_eq!(team.workers.len(),2);
        assert!(team.workers.iter().all(|worker| worker.council.is_some() && worker.read_only));
        {
            let store=state.store.lock().unwrap();
            let project_id=crate::superagent::ticket_team_snapshot(&store,&ticket.id).unwrap().project_id;
            assert!(team.workers.iter().all(|worker| {
                store.workspace_root(&project_id,Some(&worker.session_id)).is_ok_and(|root| root == snapshot_root)
            }));
        }

        let source_file=workspace.join("authorized-worker-write.md");
        let original=std::fs::read(&source_file).unwrap();
        std::fs::write(&source_file,"temporary edit during Council review").unwrap();
        assert_eq!(std::fs::read(snapshot_root.join("authorized-worker-write.md")).unwrap(),original);
        std::fs::write(&source_file,&original).unwrap();
        assert_eq!(std::fs::read(snapshot_root.join("authorized-worker-write.md")).unwrap(),original);
        assert_eq!(workspace_snapshot_sha256(&snapshot_root).unwrap(),snapshot_sha);

        complete_native_reviewers(&state,&native_session_id,"9.5");
        let store=state.store.lock().unwrap();
        let team=architect::load(&store,&native_session_id).unwrap().unwrap();
        assert_eq!(team.council_status.as_ref().unwrap().state,"passed");
        let reviewer=team.workers.iter().find(|worker| worker.council.is_some()).unwrap();
        assert!(finalize_after_native_run(&store,&reviewer.session_id).unwrap());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"completed");
        let (actor,workspace_hash,stored_snapshot_id,stored_snapshot_sha):(String,String,String,String)=store.db.query_row(
            "SELECT actor,workspace_sha256,workspace_snapshot_id,workspace_snapshot_sha256 FROM sa_council_finalizations WHERE ticket_id=?1",
            [&ticket.id],|row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)),
        ).unwrap();
        assert_eq!(actor,"native-council");
        assert_eq!(workspace_hash,expected_workspace);
        assert_eq!(stored_snapshot_id,snapshot_id);
        assert_eq!(stored_snapshot_sha,snapshot_sha);
        assert!(!snapshot_root.exists());
    }

    #[test]
    fn native_council_pass_uses_existing_dispatch_fence_without_nested_lock() {
        let mut store=fixture();
        let workspace=workspace(&store);
        std::fs::write(workspace.join("authorized-worker-write.md"),"reviewed bytes").unwrap();
        let (ticket,worker_session_id,_)=required_worker(&mut store,"required-fenced-pass");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let (state,native_session_id)=start_required_review(store,&worker_session_id);
        complete_native_reviewers(&state,&native_session_id,"9.5");
        let store=state.store.lock().unwrap();
        let team=architect::load(&store,&native_session_id).unwrap().unwrap();
        assert_eq!(team.council_status.as_ref().unwrap().state,"passed");
        let reviewer=team.workers.iter().find(|w|w.council.is_some()).unwrap();
        let fence=crate::superagent::effects::lock_dispatch(&store.path).unwrap();
        assert!(finalize_after_native_run_locked(&store,&reviewer.session_id,&fence).unwrap());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"completed");
        let recorded:i64=store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='council_passed'",
            [&ticket.id],|r|r.get(0),
        ).unwrap();
        assert_eq!(recorded,1);
    }


    #[test]
    fn native_council_stale_commit_leaves_receipt_block_audit_and_snapshot_unchanged() {
        let mut store=fixture();
        let root=workspace(&store);
        std::fs::write(root.join("reviewed.md"),"authorized bytes").unwrap();
        let (ticket,worker_session_id,_)=required_worker(&mut store,"required-stale-commit");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let (state,native_session_id)=start_required_review(store,&worker_session_id);
        complete_native_reviewers(&state,&native_session_id,"9.5");
        let store=state.store.lock().unwrap();
        let team=architect::load(&store,&native_session_id).unwrap().unwrap();
        let reviewer=team.workers.iter().find(|w|w.council.is_some()).unwrap();
        let request=request_for_ticket(&store,&ticket.id).unwrap().unwrap();
        let before=superagent::get_ticket(&store,&ticket.id).unwrap();
        let snapshot=resolve_workspace_snapshot(&store,request.workspace_snapshot_id.as_deref().unwrap()).unwrap();
        let audit_count=|| store.db.query_row("SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1",
            [&ticket.id],|r|r.get::<_,i64>(0)).unwrap();
        let receipt_count=|| store.db.query_row("SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",
            [&ticket.id],|r|r.get::<_,i64>(0)).unwrap();
        let count=audit_count();
        let fence=superagent::effects::lock_dispatch(&store.path).unwrap();
        assert!(!finalize_after_native_run_guarded(&store,&reviewer.session_id,&fence,
            CouncilCommit::StaleAtCommit).unwrap());
        assert_eq!(request_for_ticket(&store,&ticket.id).unwrap().unwrap(),request);
        let after=superagent::get_ticket(&store,&ticket.id).unwrap();
        assert_eq!((after.state,after.revision),(before.state,before.revision));
        assert_eq!(receipt_count(),0);
        assert_eq!(audit_count(),count);
        assert!(snapshot.exists());
        assert!(!block_request_guarded(&store,&request.id,"stale invalid evidence",
            CouncilCommit::StaleAtCommit).unwrap());
        assert_eq!(request_for_ticket(&store,&ticket.id).unwrap().unwrap(),request);
        assert_eq!(audit_count(),count);
        assert!(snapshot.exists());
        assert!(finalize_after_native_run_guarded(&store,&reviewer.session_id,&fence,
            CouncilCommit::Fixture).unwrap());
        assert!(finalize_after_native_run_guarded(&store,&reviewer.session_id,&fence,
            CouncilCommit::Fixture).unwrap());
        assert_eq!(receipt_count(),1);
        assert_eq!(audit_count(),count+1);
        assert!(!snapshot.exists());
    }

    #[test]
    fn workspace_drift_before_dispatch_blocks_ticket() {
        let mut store=fixture();
        let (ticket,worker_session_id,assignment_id)=required_worker(&mut store,"required-pre-dispatch-drift");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let root=workspace(&store);
        std::fs::write(root.join("changed-after-binding.md"),"drift").unwrap();
        let state=architect::test_app_state(store);
        assert!(!start_after_worker_completion_for_test(&state,&worker_session_id).unwrap());
        {
            let store=state.store.lock().unwrap();
            assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"blocked");
            let request=request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap();
            assert_eq!(request.state,"blocked");
            assert!(request.native_session_id.is_none());
        }
    }

    #[test]
    fn staged_council_snapshot_does_not_hold_locks_and_stop_wins_before_dispatch() {
        let mut store=fixture();
        let (ticket,worker_session_id,assignment_id)=required_worker(&mut store,"stop-staged-review");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let revision=superagent::get_ticket(&store,&ticket.id).unwrap().revision;
        let base=snapshot_base(&store).unwrap();
        let path=store.path.clone();
        let state=architect::test_app_state(store);
        let launched=start_after_worker_completion_inner(&state,&worker_session_id,|| {
            assert!(base.read_dir().unwrap().next().is_some(),"the private tree must actually be staged");
            assert!(state.store.try_lock().is_ok(),"snapshot staging must release the shared Store");
            assert!(!start_after_worker_completion_inner(&state,&worker_session_id,|| {
                panic!("duplicate callback must not create a second snapshot");
            },|_| panic!("duplicate callback must not launch reviewers")).unwrap());
            assert_eq!(base.read_dir().unwrap().count(),1);
            // Probe the same real file lock before invoking Stop. A failed
            // lock assertion terminates rather than hanging the test.
            let fence_file=std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
                .open(path.with_extension("superagent-effect-dispatch.lock")).unwrap();
            fence_file.try_lock().expect("snapshot staging must not hold the dispatch fence");
            drop(fence_file);
            let (stopped,_)=superagent::stop_desktop_with_lock_observer(&state.store,&ticket.id,Some(revision),|| {}).unwrap();
            assert_eq!(stopped.state,"stopped");
        },|_| panic!("a revoked request must never launch reviewers")).unwrap();
        assert!(!launched);
        let store=state.store.lock().unwrap();
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"stopped");
        assert!(superagent::mandate(&store,&ticket.id).unwrap().revoked);
        let request=request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap();
        assert_eq!(request.state,"blocked");
        assert!(request.native_session_id.is_none());
        assert!(request.workspace_snapshot_id.is_none());
        assert!(base.read_dir().unwrap().next().is_none(),"unbound snapshot must be discarded");
    }

    #[test]
    fn revoked_bound_council_request_never_copies_workspace() {
        let mut store=fixture();
        let (ticket,worker_session_id,assignment_id)=required_worker(&mut store,"revoked-staged-review");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let base=snapshot_base(&store).unwrap();
        store.db.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1",[&ticket.id]).unwrap();
        let state=architect::test_app_state(store);
        let launched=start_after_worker_completion_inner(&state,&worker_session_id,|| {
            assert!(base.read_dir().unwrap().next().is_none(),"revoked authority must not stage a private copy");
        },|_| panic!("revoked authority must not launch reviewers")).unwrap();
        assert!(!launched);
        let store=state.store.lock().unwrap();
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"blocked");
        let request=request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap();
        assert_eq!(request.state,"blocked");
        assert!(request.workspace_snapshot_id.is_none());
        assert!(request.native_session_id.is_none());
    }

    #[test]
    fn workspace_edit_after_staging_blocks_and_discards_snapshot() {
        let mut store=fixture();
        let root=workspace(&store);
        let (ticket,worker_session_id,assignment_id)=required_worker(&mut store,"edit-staged-review");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let base=snapshot_base(&store).unwrap();
        let state=architect::test_app_state(store);
        let launched=start_after_worker_completion_inner(&state,&worker_session_id,|| {
            assert!(base.read_dir().unwrap().next().is_some());
            std::fs::write(root.join("changed-after-staging.md"),"drift").unwrap();
        },|_| panic!("a mismatched workspace must never launch reviewers")).unwrap();
        assert!(!launched);
        let store=state.store.lock().unwrap();
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"blocked");
        let request=request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap();
        assert_eq!(request.state,"blocked");
        assert!(request.native_session_id.is_none());
        assert!(request.workspace_snapshot_id.is_none());
        assert!(base.read_dir().unwrap().next().is_none());
    }

    #[test]
    fn failed_snapshot_creation_cleans_partial_private_tree() {
        let store=fixture();
        let workspace=workspace(&store);
        let source=workspace.join("reviewed.md");
        std::fs::write(&source,"authorized bytes").unwrap();
        let expected=workspace_identity_sha256(&workspace).unwrap();
        let mut permissions=std::fs::metadata(&source).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&source,permissions).unwrap();

        assert!(freeze_workspace_snapshot(&store,&workspace,&expected).is_err());
        let base=snapshot_base(&store).unwrap();
        assert!(std::fs::read_dir(base).unwrap().next().is_none());
    }

    #[test]
    fn snapshot_drift_before_native_finalization_blocks_ticket() {
        let mut store=fixture();
        let workspace=workspace(&store);
        std::fs::write(workspace.join("reviewed.md"),"authorized bytes").unwrap();
        let (ticket,worker_session_id,_)=required_worker(&mut store,"required-native-drift");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let (state,native_session_id)=start_required_review(store,&worker_session_id);
        let (snapshot_id,snapshot_root)={
            let store=state.store.lock().unwrap();
            let request=request_for_ticket(&store,&ticket.id).unwrap().unwrap();
            let snapshot_id=request.workspace_snapshot_id.unwrap();
            let root=resolve_workspace_snapshot(&store,&snapshot_id).unwrap();
            (snapshot_id,root)
        };
        complete_native_reviewers(&state,&native_session_id,"9.5");
        let tampered=snapshot_root.join("reviewed.md");
        let mut writable=std::fs::metadata(&tampered).unwrap().permissions();
        make_writable_permissions(&mut writable);
        std::fs::set_permissions(&tampered,writable).unwrap();
        std::fs::write(&tampered,"tampered reviewer bytes").unwrap();
        make_read_only(&tampered).unwrap();
        let store=state.store.lock().unwrap();
        let team=architect::load(&store,&native_session_id).unwrap().unwrap();
        let reviewer=team.workers.iter().find(|worker| worker.council.is_some()).unwrap();
        assert!(!finalize_after_native_run(&store,&reviewer.session_id).unwrap());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"blocked");
        let finalizations:i64=store.db.query_row(
            "SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",[&ticket.id],|row| row.get(0),
        ).unwrap();
        assert_eq!(finalizations,0);
        drop(store);
        let store=state.store.lock().unwrap();
        remove_workspace_snapshot(&store,&snapshot_id).unwrap();
    }

    #[test]
    fn human_council_acceptance_is_fenced_across_native_callback_and_settlement() {
        let mut store = fixture();
        let root = workspace(&store);
        std::fs::write(root.join("reviewed.md"), "authorized bytes").unwrap();
        let (ticket, worker_session_id, _) =
            required_worker(&mut store, "required-fenced-human-acceptance");
        assert!(superagent::on_run_finished(
            &store, &worker_session_id, true, "Worker artifact"
        ).unwrap());
        let (state, native_session_id) = start_required_review(store, &worker_session_id);
        complete_native_reviewers(&state, &native_session_id, "8.5");
        let revision = {
            let store = state.store.lock().unwrap();
            superagent::get_ticket(&store, &ticket.id).unwrap().revision
        };
        let interrupted = accept_and_finalize_human(
            &state, &ticket.id, revision, "Attributed acceptance",
            |_| Err("Native acceptance did not commit".into()),
        );
        assert!(interrupted.is_err());
        {
            let store = state.store.lock().unwrap();
            assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state, "waiting_review");
            let count: i64 = store.db.query_row(
                "SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",
                [&ticket.id], |row| row.get(0),
            ).unwrap();
            assert_eq!(count, 0, "failed native acceptance must not finalize");
        }
        let accepted = accept_and_finalize_human(
            &state, &ticket.id, revision, "Attributed acceptance",
            |native| {
                assert_eq!(native, native_session_id.as_str());
                architect::accept_superagent_review_for_test(&state, native).map(|_| ())
            },
        ).unwrap();
        assert_eq!(accepted.state, "completed");
        let store = state.store.lock().unwrap();
        let (actor, reason): (String, String) = store.db.query_row(
            "SELECT actor,reason FROM sa_council_finalizations WHERE ticket_id=?1",
            [&ticket.id], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(actor, "local-user");
        assert_eq!(reason, "Attributed acceptance");
        drop(store);
        let called = std::cell::Cell::new(false);
        assert!(accept_and_finalize_human(
            &state, &ticket.id, revision, "Duplicate acceptance",
            |_| { called.set(true); Ok(()) },
        ).is_err());
        assert!(!called.get(), "stale revision must not invoke native acceptance");
    }


    #[test]
    fn native_human_council_stale_receipt_commit_does_not_accept_ticket() {
        let mut store=fixture();
        let root=workspace(&store);
        std::fs::write(root.join("reviewed.md"),"authorized bytes").unwrap();
        let (ticket,worker_session_id,_)=required_worker(&mut store,"required-stale-human-commit");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let (state,native_session_id)=start_required_review(store,&worker_session_id);
        complete_native_reviewers(&state,&native_session_id,"8.5");
        let (revision,request,audit,snapshot)={
            let store=state.store.lock().unwrap();
            let ticket=superagent::get_ticket(&store,&ticket.id).unwrap();
            let request=request_for_ticket(&store,&ticket.id).unwrap().unwrap();
            let snapshot=resolve_workspace_snapshot(&store,request.workspace_snapshot_id.as_deref().unwrap()).unwrap();
            let audit=store.db.query_row("SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1",
                [&ticket.id],|r|r.get::<_,i64>(0)).unwrap();
            (ticket.revision,request,audit,snapshot)
        };
        let result=accept_and_finalize_human_guarded(&state,&ticket.id,revision,"Attributed acceptance",
            CouncilCommit::StaleAtCommit,|native| {
                assert_eq!(native,native_session_id.as_str());
                architect::accept_superagent_review_for_test(&state,native).map(|_| ())
            });
        assert!(result.unwrap_err().contains("desktop epoch changed"));
        let store=state.store.lock().unwrap();
        let after=superagent::get_ticket(&store,&ticket.id).unwrap();
        assert_eq!((after.state.as_str(),after.revision),("waiting_review",revision));
        assert_eq!(request_for_ticket(&store,&ticket.id).unwrap().unwrap(),request);
        assert_eq!(store.db.query_row("SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1",
            [&ticket.id],|r|r.get::<_,i64>(0)).unwrap(),audit);
        assert_eq!(store.db.query_row("SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",
            [&ticket.id],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert!(snapshot.exists());
    }

    #[test]
    fn attributed_human_acceptance_is_persisted_only_for_the_same_workspace() {
        let mut store=fixture();
        let workspace=workspace(&store);
        std::fs::write(workspace.join("authorized-worker-write.md"),"reviewed bytes").unwrap();
        let (ticket,worker_session_id,_)=required_worker(&mut store,"required-human-acceptance");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let (state,native_session_id)=start_required_review(store,&worker_session_id);
        let (snapshot_id,snapshot_sha,snapshot_root)={
            let store=state.store.lock().unwrap();
            let request=request_for_ticket(&store,&ticket.id).unwrap().unwrap();
            let snapshot_id=request.workspace_snapshot_id.unwrap();
            let snapshot_sha=request.workspace_snapshot_sha256.unwrap();
            let root=resolve_workspace_snapshot(&store,&snapshot_id).unwrap();
            (snapshot_id,snapshot_sha,root)
        };
        complete_native_reviewers(&state,&native_session_id,"8.5");
        let ticket_revision= {
            let store=state.store.lock().unwrap();
            let ticket=superagent::get_ticket(&store,&ticket.id).unwrap();
            assert_eq!(ticket.state,"waiting_review");
            assert_eq!(prepare_human_accept(&store,&ticket.id,ticket.revision).unwrap(),native_session_id);
            ticket.revision
        };
        architect::accept_superagent_review_for_test(&state,&native_session_id).unwrap();
        let store=state.store.lock().unwrap();
        let accepted=finalize_human_accept(
            &store,&ticket.id,ticket_revision,"Reviewed the remaining findings and accept the documented residual risk.",
        ).unwrap();
        assert_eq!(accepted.state,"completed");
        let (actor,reason,workspace_hash,stored_snapshot_id,stored_snapshot_sha):(String,String,String,String,String)=store.db.query_row(
            "SELECT actor,reason,workspace_sha256,workspace_snapshot_id,workspace_snapshot_sha256 FROM sa_council_finalizations WHERE ticket_id=?1",
            [&ticket.id],|row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
        ).unwrap();
        assert_eq!(actor,"local-user");
        assert_eq!(reason,"Reviewed the remaining findings and accept the documented residual risk.");
        assert_eq!(workspace_hash,workspace_identity_sha256(&workspace).unwrap());
        assert_eq!(stored_snapshot_id,snapshot_id);
        assert_eq!(stored_snapshot_sha,snapshot_sha);
        assert!(!snapshot_root.exists());
    }

    #[test]
    fn human_acceptance_after_snapshot_drift_is_blocked_and_limit_is_terminal_denial() {
        let mut store=fixture();
        let root=workspace(&store);
        std::fs::write(root.join("reviewed.md"),"authorized bytes").unwrap();
        let (ticket,worker_session_id,_)=required_worker(&mut store,"required-human-drift");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let (state,native_session_id)=start_required_review(store,&worker_session_id);
        let (snapshot_id,snapshot_root)={
            let store=state.store.lock().unwrap();
            let request=request_for_ticket(&store,&ticket.id).unwrap().unwrap();
            let snapshot_id=request.workspace_snapshot_id.unwrap();
            (snapshot_id.clone(),resolve_workspace_snapshot(&store,&snapshot_id).unwrap())
        };
        complete_native_reviewers(&state,&native_session_id,"8.5");
        let ticket_revision= {
            let store=state.store.lock().unwrap();
            let ticket=superagent::get_ticket(&store,&ticket.id).unwrap();
            prepare_human_accept(&store,&ticket.id,ticket.revision).unwrap();
            ticket.revision
        };
        architect::accept_superagent_review_for_test(&state,&native_session_id).unwrap();
        let tampered=snapshot_root.join("reviewed.md");
        let mut writable=std::fs::metadata(&tampered).unwrap().permissions();
        make_writable_permissions(&mut writable);
        std::fs::set_permissions(&tampered,writable).unwrap();
        std::fs::write(&tampered,"tampered reviewer bytes").unwrap();
        make_read_only(&tampered).unwrap();
        let store=state.store.lock().unwrap();
        assert!(finalize_human_accept(&store,&ticket.id,ticket_revision,"Reasoned acceptance").is_err());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"blocked");
        let finalizations:i64=store.db.query_row(
            "SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",[&ticket.id],|row| row.get(0),
        ).unwrap();
        assert_eq!(finalizations,0);
        drop(store);
        remove_workspace_snapshot(&state.store.lock().unwrap(),&snapshot_id).unwrap();

        let mut store=fixture();
        let (ticket,worker_session_id,_)=required_worker_with_rounds(&mut store,"required-review-limit",1);
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let (state,native_session_id)=start_required_review(store,&worker_session_id);
        complete_native_reviewers(&state,&native_session_id,"8.5");
        let store=state.store.lock().unwrap();
        let team=architect::load(&store,&native_session_id).unwrap().unwrap();
        assert_eq!(team.council_status.as_ref().unwrap().state,"limit");
        let reviewer=team.workers.iter().find(|worker| worker.council.is_some()).unwrap();
        assert!(!finalize_after_native_run(&store,&reviewer.session_id).unwrap());
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"blocked");
        let finalizations:i64=store.db.query_row(
            "SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",[&ticket.id],|row| row.get(0),
        ).unwrap();
        assert_eq!(finalizations,0);
    }

    #[test]
    fn unavailable_workspace_blocks_required_council_before_native_dispatch() {
        let mut store=fixture();
        let (ticket,worker_session_id,assignment_id)=required_worker(&mut store,"required-workspace-unavailable");
        assert!(superagent::on_run_finished(&store,&worker_session_id,true,"Worker artifact").unwrap());
        let root=workspace(&store);
        std::fs::remove_dir_all(&root).unwrap();
        let state=architect::test_app_state(store);
        assert!(!start_after_worker_completion_for_test(&state,&worker_session_id).unwrap());
        let store=state.store.lock().unwrap();
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"blocked");
        let request=request_for_assignment(&store,&ticket.id,&assignment_id).unwrap().unwrap();
        assert_eq!(request.state,"blocked");
        assert!(request.native_session_id.is_none());
    }

    #[test]
    fn forged_or_unbound_council_status_cannot_become_ticket_approval() {
        let mut store=fixture();
        let (ticket,session)=settled(&mut store,"advisory");
        // A persisted Architect team is native input, but a cached "passed"
        // label without seats, frozen evidence or a ticket-artifact binding
        // must not acquire SuperAgent completion authority.
        let snapshot=json!({
            "sessionId":session,
            "config":{
                "workers":[],"maxParallel":1,"maxRounds":2,"maxAssignments":2,
                "workspace":"/tmp/disposable-council-bridge","summaryLimit":3000,
                "council":{"target":9.0,"maxRounds":2,"reviewers":1}
            },
            "status":"ready","round":1,"revision":1,"workers":[],
            "error":null,"summary":null,"updatedAt":storage::now(),
            "councilStatus":{
                "state":"passed","round":1,"lowest":9.5,
                "target":9.0,"stale":false
            }
        });
        store.db.execute(
            "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
            params![&session,snapshot.to_string()],
        ).unwrap();
        let observation=inspect(&store,&ticket).unwrap().unwrap();
        assert_eq!(observation.native_status,"unverified");
        assert!(!observation.native_pass_verified);
        assert!(!observation.ticket_artifact_bound);
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"waiting_approval");
        // Detaching the original worker thread removes even advisory status.
        store.db.execute(
            "UPDATE bot_threads SET external_id='another-ticket' WHERE session_id=?1",
            [&session],
        ).unwrap();
        assert!(inspect(&store,&ticket).unwrap().is_none());
    }
}
