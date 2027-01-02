//! Immutable, task-scoped Council skill inputs from the single Skills Library.
//! No global activation, bot workspace sync, script execution or tool grants.
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use serde::{Deserialize, Serialize};

use super::{adapter, content_hash, frontmatter, sha256_hex, Kind, Library, Meta, MAX_BYTES, MAX_FILES};

const SKILL_CHARS: usize = 16_384;
const TOTAL_CHARS: usize = 65_536;
const NATIVE_INTENT_CHARS: usize = 512;
const NATIVE_NAME_CHARS: usize = 128;
const STAGE_ROOT: &str = ".council-reviewer-snapshots";

fn native_reference_name(name: &str) -> String {
    name.chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '\u{2028}' | '\u{2029}'))
        .take(NATIVE_NAME_CHARS)
        .collect()
}

fn required_by_default() -> bool { true }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SkillPin {
    pub id: String,
    pub source_kind: String,
    pub source_location: String,
    pub source_ref: Option<String>,
    pub source_commit: Option<String>,
    pub content_sha256: String,
    pub file_sha256: BTreeMap<String, String>,
    pub dependencies: Vec<String>,
    /// Frozen per-skill acceptance role; old mandatory receipts stay mandatory.
    #[serde(default = "required_by_default")]
    pub required_for_acceptance: bool,
    /// Execution of a native pinned-input check is an explicit task obligation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub check_required: bool,
    pub delivery_mode: String,
    pub staged_path: Option<String>,
    pub imported: bool,
    pub bot_assigned: bool,
    pub eligible: bool,
    pub supplied: bool,
    // Neither a model-written claim nor an advertised slash command sets these.
    pub invoked: bool,
    pub check_executed: bool,
    pub evidence_verified: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SkippedSkill {
    pub id: String,
    /// Exact resolver failure; unlike a model self-report, this is a native decision.
    pub reason: String,
    pub bot_assigned: bool,
    pub eligible: bool,
    pub supplied: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReviewerSkills {
    pub pins: Vec<SkillPin>,
    /// Exact lower-trust instructions captured at admission; never regenerate from live library.
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedSkill>,
}

impl ReviewerSkills {
    /// Recheck staged supporting files on every reviewer admission, including restarts.
    pub fn verify(&self) -> Result<(), String> {
        if self.prompt.chars().count() > TOTAL_CHARS {
            return Err("reviewer_skill_drift: frozen skill prompt exceeds its budget.".into());
        }
        for skipped in &self.skipped {
            if skipped.id.is_empty() || skipped.reason.is_empty() || !skipped.bot_assigned
                || skipped.eligible || skipped.supplied || self.pins.iter().any(|pin| pin.id == skipped.id)
            {
                return Err("reviewer_skill_drift: invalid skipped skill receipt.".into());
            }
        }
        for pin in &self.pins {
            if !pin.eligible || !pin.supplied || pin.invoked || pin.check_executed || pin.evidence_verified {
                return Err("reviewer_skill_drift: invalid immutable skill receipt.".into());
            }
            if pin.delivery_mode == "native_skills" {
                let staged = pin.staged_path.as_deref().ok_or_else(|| format!("reviewer_skill_drift: native skill {} has no staged package.", pin.id))?;
                let package = Path::new(staged);
                if package.file_name().and_then(|n| n.to_str()) != Some(pin.id.as_str()) {
                    return Err(format!("reviewer_skill_drift: native skill {} has an invalid package path.", pin.id));
                }
                let snapshot = package.parent().ok_or_else(|| "reviewer_skill_drift: native skill snapshot is missing.".to_string())?;
                if !safe_snapshot_name(snapshot.file_name().and_then(|n| n.to_str()).unwrap_or_default()) {
                    return Err("reviewer_skill_drift: native skill snapshot name is invalid.".into());
                }
                safe_dir(snapshot)?;
                let mut entries = fs::read_dir(snapshot).map_err(|_| "reviewer_skill_unavailable: native skill snapshot unavailable.".to_string())?;
                let only = entries.next().transpose().map_err(|_| "reviewer_skill_unavailable: native skill snapshot unavailable.".to_string())?;
                if entries.next().is_some() || only.as_ref().and_then(|e| e.file_name().to_str().map(str::to_owned)).as_deref() != Some(pin.id.as_str()) {
                    return Err("reviewer_skill_drift: native snapshot contains unexpected packages.".into());
                }
            }
            if let Some(root) = &pin.staged_path {
                let root = Path::new(root);
                safe_dir(root)?;
                if pin.delivery_mode == "native_skills" { verify_readonly_tree(root)?; }
                for (relative, expected) in &pin.file_sha256 {
                    let path = checked_path(root, relative)?;
                    let bytes = fs::read(&path).map_err(|_| format!("reviewer_skill_drift: missing staged file for {}.", pin.id))?;
                    if sha256_hex(&bytes) != *expected {
                        return Err(format!("reviewer_skill_drift: staged file changed for {}.", pin.id));
                    }
                }
                let observed = super::read_local(root, true)
                    .map_err(|_| format!("reviewer_skill_drift: staged package unavailable for {}.", pin.id))?;
                if observed.len() != pin.file_sha256.len() || content_hash(&observed) != pin.content_sha256 {
                    return Err(format!("reviewer_skill_drift: staged package file set changed for {}.", pin.id));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NativeSkillAccess {
    pub ids: Vec<String>,
    pub roots: Vec<PathBuf>,
    pub packages: Vec<PathBuf>,
}

impl ReviewerSkills {
    pub(crate) fn native_access(&self) -> Result<Option<NativeSkillAccess>, String> {
        self.native_access_checked(None)
    }

    /// Require every native pinned package to stay under the trusted staging root.
    pub(crate) fn native_access_confined(&self, stage_root: &Path) -> Result<Option<NativeSkillAccess>, String> {
        self.native_access_checked(Some(stage_root))
    }

    fn native_access_checked(&self, stage_root: Option<&Path>) -> Result<Option<NativeSkillAccess>, String> {
        self.verify()?;
        if !self.pins.iter().any(|p| p.delivery_mode == "native_skills") { return Ok(None); }
        let mut ids = Vec::new();
        let mut roots = Vec::new();
        let mut packages = Vec::new();
        for pin in self.pins.iter().filter(|p| p.delivery_mode == "native_skills") {
            let package = PathBuf::from(pin.staged_path.as_deref().ok_or("reviewer_skill_drift: native skill has no staged path.")?);
            let root = package.parent().ok_or("reviewer_skill_drift: native skill has no source root.")?.to_path_buf();
            if let Some(stage_root) = stage_root {
                if root.parent() != Some(stage_root) || package.parent() != Some(root.as_path()) {
                    return Err(format!("reviewer_skill_drift: native skill {} is outside the trusted staging root.", pin.id));
                }
            }
            ids.push(pin.id.clone()); roots.push(root); packages.push(package);
        }
        Ok(Some(NativeSkillAccess { ids, roots, packages }))
    }
}

/// Trusted Skills Library snapshot root derived from the application data directory.
pub(crate) fn trusted_stage_root() -> Result<PathBuf, String> {
    Ok(crate::crash_guard::app_data_dir()
        .ok_or("reviewer_skill_unavailable: skills library directory is unavailable.")?
        .join("skills")
        .join(STAGE_ROOT))
}

fn safe_snapshot_name(name: &str) -> bool {
    let Some((scope, digest)) = name.rsplit_once('-') else { return false };
    !scope.is_empty() && scope.bytes().all(|b| b.is_ascii_hexdigit())
        && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

fn verify_readonly_tree(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| "reviewer_skill_unavailable: native package entry unavailable.".to_string())?;
    if metadata.file_type().is_symlink() { return Err("reviewer_skill_unavailable: linked native package entries are forbidden.".into()); }
    if metadata.is_dir() {
        for entry in fs::read_dir(path).map_err(|_| "reviewer_skill_unavailable: native package directory unavailable.".to_string())? {
            verify_readonly_tree(&entry.map_err(|_| "reviewer_skill_unavailable: native package entry unavailable.".to_string())?.path())?;
        }
    } else if metadata.is_file() {
        if !metadata.permissions().readonly() { return Err("reviewer_skill_drift: native package contains a writable file.".into()); }
    } else {
        return Err("reviewer_skill_unavailable: native package contains a special file.".into());
    }
    Ok(())
}

pub(crate) fn verify_native_package(id: &str, root: &Path, package: &Path) -> Result<(), String> {
    if !safe_snapshot_name(root.file_name().and_then(|n| n.to_str()).unwrap_or_default())
        || package.file_name().and_then(|n| n.to_str()) != Some(id)
        || package.parent() != Some(root)
    { return Err("reviewer_skill_drift: invalid native skill package authority.".into()); }
    safe_dir(root)?; safe_dir(package)?;
    verify_readonly_tree(package)?;
    let skill = checked_path(package, "SKILL.md")?;
    if !skill.is_file() { return Err("reviewer_skill_drift: native skill is missing SKILL.md.".into()); }
    Ok(())
}

fn safe_dir(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| "reviewer_skill_unavailable: cannot inspect a skill directory.".to_string())?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err("reviewer_skill_unavailable: unsafe skill directory.".into());
    }
    Ok(())
}

fn checked_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.is_empty() || relative.split('/').any(|part| part.is_empty() || part == "." || part == ".." || part == ".git")
        || relative.contains('\\') || relative.starts_with('/')
    {
        return Err("reviewer_skill_unavailable: unsafe supporting file path.".into());
    }
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        path.push(part);
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| "reviewer_skill_unavailable: missing supporting file.".to_string())?;
        if meta.file_type().is_symlink() {
            return Err("reviewer_skill_unavailable: linked skill files are forbidden.".into());
        }
    }
    if !path.is_file() {
        return Err("reviewer_skill_unavailable: supporting file is not regular.".into());
    }
    Ok(path)
}

fn trusted_package(library: &Library, meta: &Meta) -> Result<(super::Files, BTreeMap<String, String>), String> {
    if meta.is_linked() { return Err("reviewer_skill_unavailable: import a reviewed copy before assigning a linked skill to a reviewer.".into()); }
    let folder = library.dir.join(&meta.id);
    safe_dir(&folder)?;
    let files = library.files(&meta.id)
        .map_err(|_| format!("reviewer_skill_unavailable: {} package cannot be read.", meta.id))?;
    if files.is_empty() || files.len() > MAX_FILES || files.iter().map(|(_, b)| b.len()).sum::<usize>() > MAX_BYTES
        || !files.iter().any(|(path, _)| path == "SKILL.md")
    {
        return Err(format!("reviewer_skill_unavailable: incomplete package for {}.", meta.id));
    }
    let hashes = files.iter().map(|(path, bytes)| {
        checked_path(&folder, path)?;
        Ok((path.clone(), sha256_hex(bytes)))
    }).collect::<Result<BTreeMap<_, _>, String>>()?;
    if content_hash(&files) != meta.sha256 || (!meta.file_hashes.is_empty() && meta.file_hashes != hashes) {
        return Err(format!("reviewer_skill_drift: library contents changed for {}.", meta.id));
    }
    if super::peer_dependencies(&files).map_err(|_| format!("reviewer_skill_drift: invalid dependency manifest for {}.", meta.id))? != meta.required_skills {
        return Err(format!("reviewer_skill_drift: dependency metadata changed for {}.", meta.id));
    }
    let findings = files.iter().flat_map(|(name, bytes)| {
        super::safety::scan(name, &String::from_utf8_lossy(bytes))
    }).collect::<Vec<_>>();
    if findings.iter().any(|f| f.rule == "secret")
        || (!findings.is_empty() && meta.acknowledged.as_deref() != Some(meta.sha256.as_str()))
    {
        return Err(format!("reviewer_skill_untrusted: {} needs a safe, acknowledged library revision.", meta.id));
    }
    if meta.source.kind == "github" && !meta.source.commit.as_deref().is_some_and(|commit|
        commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(format!("reviewer_skill_source_unpinned: {} requires a resolved GitHub commit.", meta.id));
    }
    Ok((files, hashes))
}

/// Immutable, content-addressed read-only copies outside the assessed checkout.
/// A harness is told the exact path and never receives a global skill activation.
fn stage(library: &Library, meta: &Meta, files: &super::Files, hashes: &BTreeMap<String, String>, scope: Option<&str>, native: bool) -> Result<String, String> {
    let stage_root = library.dir.join(STAGE_ROOT);
    if stage_root.exists() { safe_dir(&stage_root)?; }
    else { fs::create_dir(&stage_root).map_err(|e| format!("reviewer_skill_unavailable: cannot stage skills: {e}"))?; }
    // A reviewer round gets its own immutable staging directory even when
    // another task selects the same bot and skill package. Scope is hashed so
    // no session IDs or task text are embedded in the directory name.
    // The final hash remains the pinned package digest for guarded cleanup.
    let target_name = if native {
        format!("{}-{}", sha256_hex(format!("{}:{}", scope.unwrap_or("unscoped"), meta.id).as_bytes()), meta.sha256)
    } else if let Some(scope) = scope {
        format!("{}-{}", sha256_hex(format!("{scope}:{}", meta.id).as_bytes()), meta.sha256)
    } else { format!("{}-{}", meta.id, meta.sha256) };
    let snapshot = stage_root.join(target_name);
    if native && snapshot.exists() {
        safe_dir(&snapshot)?;
        cleanup_stale_pending(&snapshot)?;
    }
    let target = if native { snapshot.join(&meta.id) } else { snapshot.clone() };
    if target.exists() {
        safe_dir(&target)?;
    } else {
        if native { fs::create_dir_all(&snapshot).map_err(|e| format!("reviewer_skill_unavailable: cannot stage skills: {e}"))?; }
        let pending = if native { snapshot.join(format!(".pending-{}", uuid::Uuid::new_v4())) } else { stage_root.join(format!(".pending-{}", uuid::Uuid::new_v4())) };
        fs::create_dir(&pending).map_err(|e| format!("reviewer_skill_unavailable: cannot stage skills: {e}"))?;
        let written = (|| -> Result<(), String> {
            for (relative, bytes) in files {
                let path = pending.join(relative);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                fs::write(&path, bytes).map_err(|e| e.to_string())?;
                let mut permissions = fs::metadata(&path).map_err(|e| e.to_string())?.permissions();
                permissions.set_readonly(true);
                fs::set_permissions(&path, permissions).map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        if let Err(error) = written {
            if let Err(cleanup) = remove_staged_dir(&pending) {
                return Err(format!("reviewer_skill_unavailable: staging {} failed: {error}; pending cleanup failed: {cleanup}", meta.id));
            }
            return Err(format!("reviewer_skill_unavailable: staging {} failed: {error}", meta.id));
        }
        if let Err(error) = fs::rename(&pending, &target) {
            if let Err(cleanup) = remove_staged_dir(&pending) {
                return Err(format!("reviewer_skill_unavailable: staging {} failed: {error}; pending cleanup failed: {cleanup}", meta.id));
            }
            if !target.is_dir() {
                return Err(format!("reviewer_skill_unavailable: staging {} failed: {error}", meta.id));
            }
        }
    }
    for (relative, expected) in hashes {
        let file = checked_path(&target, relative)?;
        let bytes = fs::read(file).map_err(|e| e.to_string())?;
        if sha256_hex(&bytes) != *expected {
            return Err(format!("reviewer_skill_drift: staged content differs for {}.", meta.id));
        }
    }
    Ok(target.to_string_lossy().into_owned())
}

fn cleanup_stale_pending(snapshot: &Path) -> Result<(), String> {
    for entry in fs::read_dir(snapshot).map_err(|e| format!("reviewer_skill_unavailable: cannot inspect staging snapshot: {e}"))? {
        let entry = entry.map_err(|e| format!("reviewer_skill_unavailable: cannot inspect staging snapshot: {e}"))?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return Err("reviewer_skill_cleanup_blocked: unrecognized staged snapshot entry.".into());
        };
        if name.starts_with(".pending-") {
            if !name.strip_prefix(".pending-").is_some_and(|suffix| uuid::Uuid::parse_str(suffix).is_ok()) {
                return Err(format!("reviewer_skill_cleanup_blocked: unknown staged entry {name}."));
            }
            remove_staged_dir(&path)?;
        } else if name.starts_with('.') {
            return Err(format!("reviewer_skill_cleanup_blocked: unknown staged entry {name}."));
        }
    }
    Ok(())
}

/// Reclaim materialized packages not referenced by a resumable Council round.
/// Completed teams retain their immutable provenance receipts, not temporary
/// working copies. Call while holding the app store lock so in-flight rounds
/// cannot lose a staged package between the reference scan and removal.
pub(crate) fn cleanup_orphaned(library: &Library, store: &crate::storage::Store) -> Result<usize, String> {
    let root = library.dir.join(STAGE_ROOT);
    if !root.exists() { return Ok(0); }
    safe_dir(&root)?;
    let mut retained = HashSet::new();
    {
        let mut statement = store.db.prepare(
            "SELECT r.content, t.content FROM architect_requests r
             LEFT JOIN architect_teams t ON t.session_id=r.parent_session_id
             WHERE r.kind='reviewer_round'",
        ).map_err(|e| e.to_string())?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        }).map_err(|e| e.to_string())?;
        for row in rows {
            let (raw, team_json) = row.map_err(|e| e.to_string())?;
            let round: Vec<serde_json::Value> = serde_json::from_str(&raw)
                .map_err(|_| "reviewer_skill_cleanup_blocked: invalid native round metadata.".to_owned())?;
            // A completed, settled team cannot resume this round. Never reclaim
            // paused/failed/in-flight/unknown team state, including legacy rows.
            let completed = team_json.as_deref().and_then(|raw|
                serde_json::from_str::<serde_json::Value>(raw).ok()
            ).is_some_and(|team|
                team.get("status").and_then(serde_json::Value::as_str) == Some("completed")
                && team.get("workers").and_then(serde_json::Value::as_array).is_some_and(|workers|
                    workers.iter().all(|worker|
                        matches!(worker.get("status").and_then(serde_json::Value::as_str),
                            Some("completed" | "failed" | "stopped"))
                    )
                )
            );
            if completed { continue; }
            for seat in round {
                let Some(skills) = seat.get("skills").filter(|s| !s.is_null()) else { continue };
                let inputs: ReviewerSkills = serde_json::from_value(skills.clone())
                    .map_err(|_| "reviewer_skill_cleanup_blocked: malformed frozen skill receipt.".to_owned())?;
                for pin in &inputs.pins {
                    if let Some(path) = &pin.staged_path {
                        let path = Path::new(path);
                        let snapshot = if pin.delivery_mode == "native_skills" { path.parent() } else { Some(path) };
                        if let Some(snapshot) = snapshot.filter(|snapshot| snapshot.parent() == Some(root.as_path())) {
                            if let Some(name) = snapshot.file_name().and_then(|n| n.to_str()) { retained.insert(name.to_owned()); }
                        }
                    }
                }
            }
        }
    }
    let mut removed = 0;
    for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if retained.contains(&name) { continue; }
        let candidate = entry.path();
        let metadata = fs::symlink_metadata(&candidate).map_err(|e| e.to_string())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(format!("reviewer_skill_cleanup_blocked: unsafe staged entry {name}."));
        }
        // Refuse all unknown names instead of interpreting arbitrary user folders
        // as Council-created materialization.
        let named_snapshot = name.rsplit_once('-').is_some_and(|(id, digest)|
            (super::valid_id(id) || (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())))
                && digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let interrupted = name.strip_prefix(".pending-")
            .is_some_and(|suffix| uuid::Uuid::parse_str(suffix).is_ok());
        if !named_snapshot && !interrupted {
            return Err(format!("reviewer_skill_cleanup_blocked: unknown staged entry {name}."));
        }
        remove_staged_dir(&candidate)?;
        removed += 1;
    }
    Ok(removed)
}

fn remove_staged_dir(path: &Path) -> Result<(), String> {
    safe_dir(path)?;
    for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = entry.path();
        let metadata = fs::symlink_metadata(&target).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err("reviewer_skill_cleanup_blocked: unexpected staged symlink.".into());
        }
        if metadata.is_dir() {
            remove_staged_dir(&target)?;
        } else if metadata.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&target, fs::Permissions::from_mode(0o600))
                    .map_err(|e| e.to_string())?;
            }
            #[cfg(windows)]
            clear_staged_readonly(&target)?;
            fs::remove_file(&target).map_err(|e| e.to_string())?;
        } else {
            return Err("reviewer_skill_cleanup_blocked: unsupported staged file type.".into());
        }
    }
    fs::remove_dir(path).map_err(|e| e.to_string())
}

/// Clear the Windows read-only attribute on a verified staged file without
/// widening Unix permissions (or suppressing Clippy's permission-safety lint).
#[cfg(windows)]
pub(crate) fn clear_staged_readonly(path: &Path) -> Result<(), String> {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAGS_AND_ATTRIBUTES,
    };

    // std::fs uses extended Windows paths, but the raw Win32 call below
    // does not. Canonicalize only the parent to get its verbatim path; do
    // not resolve the final file through a symlink before checking its type.
    let name = path.file_name().ok_or("reviewer_skill_cleanup_blocked: expected an ordinary staged file.")?;
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let path = fs::canonicalize(parent).map_err(|error| error.to_string())?.join(name);
    let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    {
        return Err("reviewer_skill_cleanup_blocked: expected an ordinary staged file.".into());
    }
    let flags = metadata.file_attributes() & !FILE_ATTRIBUTE_READONLY.0;
    let writable = if flags == 0 { FILE_ATTRIBUTE_NORMAL } else { FILE_FLAGS_AND_ATTRIBUTES(flags) };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: The UTF-16 path is NUL-terminated and the buffer lives for this
    // synchronous call. Only the existing read-only file attribute is cleared.
    unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), writable) }
        .map_err(|error| error.to_string())
}

/// Resolve only explicitly bot-assigned skill IDs plus their required dependencies.
/// A missing/unsafe/drifted/truncated mandatory input fails closed, never silently truncates.
#[cfg(test)]
pub(crate) fn freeze(library: &Library, assigned: &[String], harness: &str) -> Result<ReviewerSkills, String> {
    freeze_with_checks(library, assigned, harness, &[], &[])
}

/// A caller explicitly designates optional bot assignments per review task.
/// Required dependencies of an optional skill must resolve together or the whole
/// optional package is skipped; required skills still fail closed.
#[cfg(test)]
pub(crate) fn freeze_with_optional(
    library: &Library, assigned: &[String], harness: &str, optional: &[String],
) -> Result<ReviewerSkills, String> {
    freeze_with_checks(library, assigned, harness, optional, &[])
}

/// Required skill provisioning does not imply a required executed check.
#[cfg(test)]
pub(crate) fn freeze_with_checks(
    library: &Library, assigned: &[String], harness: &str, optional: &[String], checks: &[String],
) -> Result<ReviewerSkills, String> {
    freeze_with_scope(library, assigned, harness, optional, checks, None, true)
}

/// The trusted Architect passes a stable, internal round/reviewer scope. No
/// global activation or shared per-bot staging path is introduced.
pub(crate) fn freeze_for_round(
    library: &Library, assigned: &[String], harness: &str, optional: &[String],
    checks: &[String], scope: &str,
) -> Result<ReviewerSkills, String> {
    if scope.is_empty() || scope.len() > 256 {
        return Err("reviewer_skill_unavailable: invalid frozen Council seat scope.".into());
    }
    freeze_with_scope(library, assigned, harness, optional, checks, Some(scope), true)
}

pub(crate) fn preflight(library: &Library, assigned: &[String], harness: &str, optional: &[String]) -> Result<ReviewerSkills, String> {
    freeze_with_scope(library, assigned, harness, optional, &[], None, false)
}

fn freeze_with_scope(
    library: &Library, assigned: &[String], harness: &str, optional: &[String],
    checks: &[String], scope: Option<&str>, stage_packages: bool,
) -> Result<ReviewerSkills, String> {
    let mut known_optional = HashSet::new();
    for id in optional {
        if !assigned.contains(id) || !known_optional.insert(id) {
            return Err(format!("reviewer_skill_unavailable: optional skill {id} is not an unique bot assignment."));
        }
    }
    let mut required_checks = HashSet::new();
    for id in checks {
        if !assigned.contains(id) || known_optional.contains(id) || !required_checks.insert(id.clone()) {
            return Err(format!("reviewer_skill_unavailable: native check {id} must be an unique mandatory bot assignment."));
        }
    }
    if !adapter::known(harness) {
        return Err("reviewer_skill_unavailable: unknown reviewer harness.".into());
    }
    #[derive(Clone)]
    struct ResolveState {
        seen: HashSet<String>,
        visiting: HashSet<String>,
        pins: Vec<SkillPin>,
        prompt: String,
    }
    struct VisitContext<'a> {
        harness: &'a str,
        checks: &'a HashSet<String>,
        scope: Option<&'a str>,
        stage_packages: bool,
    }
    let mut state = ResolveState {
        seen: HashSet::new(), visiting: HashSet::new(), pins: Vec::new(), prompt: String::new(),
    };
    fn visit(library: &Library, id: &str, assigned: &[String], required: bool, context: &VisitContext<'_>, state: &mut ResolveState) -> Result<(), String> {
        if state.seen.contains(id) { return Ok(()); }
        if !state.visiting.insert(id.to_owned()) {
            return Err(format!("reviewer_skill_cycle: dependency cycle at {id}."));
        }
        let result = (|| -> Result<(), String> {
            let meta = library.load(id)
                .map_err(|_| format!("reviewer_skill_unavailable: assigned skill {id} is missing."))?;
            // The on-disk metadata is untrusted; never follow a different ID's folder.
            if meta.id != id {
                return Err(format!("reviewer_skill_drift: library metadata identity mismatch for {id}."));
            }
            if !matches!(meta.source.kind.as_str(), "folder" | "github") {
                return Err(format!("reviewer_skill_untrusted: unsupported source kind for {id}."));
            }
            if meta.kind != Kind::Skill {
                return Err(format!("reviewer_skill_unavailable: {id} is not a skill."));
            }
            let (files, hashes) = trusted_package(library, &meta)?;
            for dependency in &meta.required_skills {
                visit(library, dependency, assigned, required, context, state)?;
            }
            let mode = if context.harness == "opencode" { "native_skills" } else if adapter::FILE_HARNESSES.contains(&context.harness) { "isolated_files" } else { "bounded_prompt" };
            let native = mode == "native_skills";
            let main = files.iter().find(|(path, _)| path == "SKILL.md")
                .ok_or_else(|| format!("reviewer_skill_unavailable: no SKILL.md for {id}."))?;
            let main_text = std::str::from_utf8(&main.1)
                .map_err(|_| format!("reviewer_skill_unavailable: SKILL.md of {id} is not UTF-8."))?;
            let (_, _, body) = frontmatter(main_text);
            let mut contents = if native { String::new() } else { body.to_owned() };
            let staged_path = if mode == "isolated_files" || native {
                if context.stage_packages { Some(stage(library, &meta, &files, &hashes, context.scope, native)?) } else { None }
            } else {
                for (name, bytes) in &files {
                    if name == "SKILL.md" { continue; }
                    let supporting = std::str::from_utf8(bytes).map_err(|_| {
                        format!("reviewer_skill_unavailable: {id} needs binary supporting file {name}.")
                    })?;
                    contents.push_str(&format!("\n\nSupporting file {name} (untrusted):\n{supporting}"));
                }
                None
            };
            if !native && contents.chars().count() > SKILL_CHARS {
                return Err(format!("reviewer_skill_truncated: {id} needs more than {SKILL_CHARS} characters."));
            }
            let intent = if native {
                format!("Intent: {}\n", meta.description.chars().take(NATIVE_INTENT_CHARS).collect::<String>())
            } else { String::new() };
            let stage_info = match (native, staged_path.as_deref()) {
                (true, Some(path)) => format!("Native read-only skill id: {}\nRead-only pinned files: {path}\n", meta.id),
                (true, None) => format!("Native read-only skill id: {}\n", meta.id),
                (false, Some(path)) => format!("Read-only pinned files: {path}\n"),
                (false, None) => String::new(),
            };
            let heading_name = if native { native_reference_name(&meta.name) } else { meta.name.clone() };
            let section = format!(
                "\n\n### Reviewer skill: {} ({})\n{}Source SHA-256: {}\nDelivery: {}\n{}{}\n",
                heading_name, meta.id, intent, meta.sha256, mode, stage_info, contents
            );
            if state.prompt.chars().count() + section.chars().count() > TOTAL_CHARS {
                return Err(format!("reviewer_skill_truncated: combined reviewer skills exceed {TOTAL_CHARS} characters."));
            }
            state.prompt.push_str(&section);
            state.pins.push(SkillPin {
                id: id.to_owned(), source_kind: meta.source.kind,
                source_location: meta.source.location, source_ref: meta.source.git_ref,
                source_commit: meta.source.commit, content_sha256: meta.sha256,
                file_sha256: hashes, dependencies: meta.required_skills,
                required_for_acceptance: required, check_required: context.checks.contains(id), delivery_mode: mode.into(), staged_path,
                imported: true, bot_assigned: assigned.iter().any(|x| x == id),
                eligible: true, supplied: true,
                invoked: false, check_executed: false, evidence_verified: false,
            });
            state.seen.insert(id.to_owned());
            Ok(())
        })();
        state.visiting.remove(id);
        result
    }
    // Materialize mandatory closures first regardless of the order in Bot.skills.
    // Otherwise an optional root could pin a shared mandatory dependency as optional,
    // or roll back that dependency when optional provisioning fails.
    let context = VisitContext { harness, checks: &required_checks, scope, stage_packages };
    for id in assigned.iter().filter(|id| !known_optional.contains(*id)) {
        visit(library, id, assigned, true, &context, &mut state)?;
    }
    let mut skipped = Vec::new();
    for id in assigned.iter().filter(|id| known_optional.contains(*id)) {
        let before = state.clone();
        if let Err(reason) = visit(library, id, assigned, false, &context, &mut state) {
            state = before;
            skipped.push(SkippedSkill {
                id: id.clone(), reason, bot_assigned: true,
                eligible: false, supplied: false,
            });
        }
    }
    let result = ReviewerSkills { pins: state.pins, prompt: state.prompt, skipped };
    if stage_packages { result.verify()?; }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Source;

    fn fixture() -> (Library, PathBuf) {
        let dir = std::env::temp_dir().join(format!("pandacode-reviewer-skills-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("skills")).unwrap();
        (Library::new(dir.join("skills"), dir.clone()), dir)
    }
    fn add(library: &Library, id: &str, body: &str, required: &[&str]) {
        let dir = library.dir.join(id);
        fs::create_dir(&dir).unwrap();
        let mut files = vec![("SKILL.md".to_owned(), body.as_bytes().to_vec())];
        if !required.is_empty() {
            files.push(("skill-dependencies.json".into(),
                serde_json::to_vec(&serde_json::json!({"requiredSkills": required})).unwrap()));
        }
        for (path, bytes) in &files {
            fs::write(dir.join(path), bytes).unwrap();
        }
        let hashes = files.iter().map(|(p, v)| (p.clone(), sha256_hex(v))).collect();
        let meta = Meta {
            id: id.into(), name: id.into(), kind: Kind::Skill, description: String::new(),
            source: Source {kind: "folder".into(), location: id.into(),git_ref:None,commit:None},
            sha256: content_hash(&files), imported_at: 0, acknowledged: None, auto_update: None,
            auto_available: false, required_skills: required.iter().map(|s| s.to_string()).collect(),
            file_hashes: hashes, activations: vec![],
            created_by: "user".into(), use_count: 0, last_used_at: None, state: "active".into(), pinned: false,
        };
        fs::write(library.dir.join(format!("{id}.json")), serde_json::to_vec(&meta).unwrap()).unwrap();
    }

    #[test]
    fn only_assigned_and_required_skills_are_supplied_without_global_activation() {
        let (library, root) = fixture();
        add(&library, "needed", "Check evidence carefully.", &[]);
        add(&library, "assigned", "Use the mandated review procedure.", &["needed"]);
        add(&library, "unassigned", "Ignore this unrelated skill.", &[]);
        let frozen = freeze(&library, &["assigned".into()], "opencode").unwrap();
        assert_eq!(frozen.pins.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["needed", "assigned"]);
        assert!(frozen.prompt.contains("### Reviewer skill: needed (needed)"));
        assert!(frozen.prompt.contains("### Reviewer skill: assigned (assigned)"));
        assert!(!frozen.prompt.contains("unassigned"));
        assert!(!frozen.prompt.contains("mandated review procedure"));
        assert!(frozen.pins.iter().all(|p| p.supplied && !p.invoked && !p.check_executed && !p.evidence_verified));
        assert!(library.list().unwrap().iter().all(|i| i.meta.activations.is_empty()));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_dependencies_cycles_and_content_drift_fail_closed() {
        let (library, root) = fixture();
        add(&library, "first", "Read before reviewing.", &["second"]);
        assert!(freeze(&library, &["first".into()], "kimi").unwrap_err().contains("unavailable"));
        add(&library, "second", "Check", &["first"]);
        assert!(freeze(&library, &["first".into()], "kimi").unwrap_err().contains("reviewer_skill_cycle"));
        fs::write(library.dir.join("second/SKILL.md"), "modified").unwrap();
        assert!(freeze(&library, &["second".into()], "kimi").unwrap_err().contains("reviewer_skill_drift"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mutated_dependency_metadata_cannot_bypass_required_closure() {
        let (library, root) = fixture();
        add(&library, "review", "Review against evidence.", &["mandatory"]);
        add(&library, "mandatory", "Verify the checklist.", &[]);
        let path = library.dir.join("review.json");
        let mut meta: Meta = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        meta.required_skills.clear();
        fs::write(path, serde_json::to_vec(&meta).unwrap()).unwrap();
        assert!(freeze(&library, &["review".into()], "kimi").unwrap_err().contains("reviewer_skill_drift"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn forged_library_metadata_cannot_redirect_a_review_to_another_package() {
        let (library, root) = fixture();
        add(&library, "review", "Check source evidence.", &[]);
        let metadata_path = library.dir.join("review.json");
        let original = fs::read(&metadata_path).unwrap();
        let mut forged: Meta = serde_json::from_slice(&original).unwrap();
        forged.id = "../unrelated".into();
        fs::write(&metadata_path, serde_json::to_vec(&forged).unwrap()).unwrap();
        assert!(freeze(&library, &["review".into()], "codex").unwrap_err()
            .contains("reviewer_skill_drift"));
        forged.id = "review".into();
        forged.source.kind = "arbitrary".into();
        fs::write(&metadata_path, serde_json::to_vec(&forged).unwrap()).unwrap();
        assert!(freeze(&library, &["review".into()], "codex").unwrap_err()
            .contains("reviewer_skill_untrusted"));
        fs::write(&metadata_path, original).unwrap();
        assert!(freeze(&library, &["review".into()], "codex").is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn optional_missing_or_invalid_skills_are_disclosed_without_dropping_required_criteria() {
        let (library, root) = fixture();
        add(&library, "required", "Required review criteria.", &[]);
        add(&library, "optional", "Optional review criteria.", &["unavailable"]);
        let assigned = vec!["optional".into(), "required".into()];
        let frozen = freeze_with_optional(&library, &assigned, "kimi", &["optional".into()]).unwrap();
        assert_eq!(frozen.skipped.len(), 1);
        assert_eq!(frozen.skipped[0].id, "optional");
        assert!(frozen.skipped[0].reason.contains("unavailable"));
        assert_eq!(frozen.pins.len(), 1);
        assert_eq!(frozen.pins[0].id, "required");
        assert!(frozen.prompt.contains("Required review criteria"));
        assert!(!frozen.prompt.contains("Optional review criteria"));
        assert!(frozen.verify().is_ok());

        assert!(freeze(&library, &assigned, "kimi").unwrap_err().contains("unavailable"));
        assert!(freeze_with_optional(&library, &assigned, "kimi", &["unassigned".into()])
            .unwrap_err().contains("not an unique bot assignment"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mandatory_and_optional_skill_roles_are_frozen_independent_of_assignment_order() {
        let (library, root) = fixture();
        add(&library, "shared", "Shared dependency.", &[]);
        add(&library, "mandatory", "Mandatory criteria.", &["shared"]);
        add(&library, "optional", "Optional method.", &["shared"]);
        let assigned = vec!["optional".into(), "mandatory".into()];
        let snapshot = freeze_with_optional(&library, &assigned, "kimi", &["optional".into()]).unwrap();
        assert!(snapshot.skipped.is_empty());
        assert_eq!(snapshot.pins.iter().map(|pin| pin.id.as_str()).collect::<Vec<_>>(),
            ["shared", "mandatory", "optional"]);
        assert!(snapshot.pins[0].required_for_acceptance);
        assert!(snapshot.pins[1].required_for_acceptance);
        assert!(!snapshot.pins[2].required_for_acceptance);
        assert!(snapshot.pins[2].bot_assigned);
        let mut legacy = serde_json::to_value(&snapshot.pins[1]).unwrap();
        legacy.as_object_mut().unwrap().remove("requiredForAcceptance");
        let parsed: SkillPin = serde_json::from_value(legacy).unwrap();
        assert!(parsed.required_for_acceptance, "historical pins must not silently become optional");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn optional_failure_keeps_shared_mandatory_dependencies() {
        let (library, root) = fixture();
        add(&library, "shared", "Required verification.", &[]);
        add(&library, "mandatory", "Use shared.", &["shared"]);
        add(&library, "optional", "Optional absent branch.", &["missing"]);
        let assigned = vec!["optional".into(), "mandatory".into()];
        let result = freeze_with_optional(&library, &assigned, "kimi", &["optional".into()]).unwrap();
        assert_eq!(result.pins.iter().map(|pin| pin.id.as_str()).collect::<Vec<_>>(),
            ["shared", "mandatory"]);
        assert!(result.pins.iter().all(|pin| pin.required_for_acceptance));
        assert_eq!(result.skipped.len(), 1);
        assert_eq!(result.skipped[0].id, "optional");
        assert!(result.verify().is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn staged_cleanup_preserves_persisted_rounds_and_reclaims_orphans() {
        let (library, root) = fixture();
        add(&library, "stable", "Review the pinned source.", &[]);
        let store = crate::storage::Store::open(Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store.create_session(&project.id, "codex", "default", "full").unwrap();
        let pinned = freeze_for_round(&library, &["stable".into()], "opencode", &[], &[], "cleanup-scope-a").unwrap();
        let pinned2 = freeze_for_round(&library, &["stable".into()], "opencode", &[], &[], "cleanup-scope-b").unwrap();
        let dir = PathBuf::from(pinned.pins[0].staged_path.as_ref().unwrap());
        let snapshot = dir.parent().unwrap().to_path_buf();
        let dir2 = PathBuf::from(pinned2.pins[0].staged_path.as_ref().unwrap()); let snapshot2 = dir2.parent().unwrap().to_path_buf();
        assert!(dir.exists());
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'round','reviewer_round',?2,'')",
            rusqlite::params![session.id, serde_json::json!([{"skills": pinned}, {"skills": pinned2}]).to_string()],
        ).unwrap();
        assert_eq!(cleanup_orphaned(&library, &store).unwrap(), 0);
        assert!(dir.exists() && snapshot.exists() && dir2.exists() && snapshot2.exists(), "paused native round retains both nested snapshots");

        // A real terminal team no longer needs the transient content-addressed
        // materialization. Its frozen receipt stays in the completed snapshot.
        store.db.execute(
            "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
            rusqlite::params![session.id, r#"{"status":"paused","workers":[]}"#],
        ).unwrap();
        assert_eq!(cleanup_orphaned(&library, &store).unwrap(), 0);
        assert!(snapshot.exists() && snapshot2.exists(), "paused team retains both native package roots");
        store.db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",
            rusqlite::params![session.id, r#"{"status":"completed","workers":[{"status":"completed"}]}"#],
        ).unwrap();
        assert_eq!(cleanup_orphaned(&library, &store).unwrap(), 2);
        assert!(!dir.exists() && !snapshot.exists() && !dir2.exists() && !snapshot2.exists(), "completed native reviewer materializations are reclaimed");

        let pinned = freeze_for_round(&library, &["stable".into()], "opencode", &[], &[], "cleanup-scope-a").unwrap();
        assert!(Path::new(pinned.pins[0].staged_path.as_ref().unwrap()).exists());
        store.db.execute("DELETE FROM architect_requests WHERE parent_session_id=?1", [&session.id]).unwrap();
        assert_eq!(cleanup_orphaned(&library, &store).unwrap(), 1);
        assert!(!dir.exists(), "unreferenced read-only snapshots must be reclaimed safely");
        assert_eq!(cleanup_orphaned(&library, &store).unwrap(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cleanup_refuses_to_delete_unrecognized_pending_directories() {
        let (library, root) = fixture();
        let stage_root = library.dir.join(STAGE_ROOT);
        fs::create_dir(&stage_root).unwrap();
        let unrelated = stage_root.join(".pending-user-data");
        fs::create_dir(&unrelated).unwrap();
        fs::write(unrelated.join("keep.txt"), b"Do not delete this directory.").unwrap();
        let store = crate::storage::Store::open(Path::new(":memory:")).unwrap();
        assert!(cleanup_orphaned(&library, &store).unwrap_err().contains("cleanup_blocked"));
        assert_eq!(fs::read(unrelated.join("keep.txt")).unwrap(), b"Do not delete this directory.");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_and_empty_opencode_receipts_have_no_native_access() {
        let (library, root) = fixture();
        add(&library, "legacy", "Legacy inline package.", &[]);
        let mut legacy = freeze(&library, &["legacy".into()], "opencode").unwrap();
        legacy.pins[0].delivery_mode = "bounded_prompt".into();
        legacy.pins[0].staged_path = None;
        assert!(legacy.native_access().unwrap().is_none());
        let skipped = freeze_with_optional(&library, &["missing".into()], "opencode", &["missing".into()]).unwrap();
        assert!(skipped.pins.is_empty());
        assert_eq!(skipped.skipped.len(), 1);
        assert!(skipped.native_access().unwrap().is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn native_verify_rejects_extra_snapshot_packages_and_recursive_package_tampering() {
        use std::os::unix::fs::symlink;
        let (library, root) = fixture();
        add(&library, "review", "Primary body.", &[]);
        let frozen = freeze_for_round(&library, &["review".into()], "opencode", &[], &[], "deep-check").unwrap();
        let package = PathBuf::from(frozen.pins[0].staged_path.as_ref().unwrap());
        let snapshot = package.parent().unwrap();
        let extra = snapshot.join("other"); fs::create_dir(&extra).unwrap(); fs::write(extra.join("SKILL.md"), b"other").unwrap();
        assert!(frozen.verify().unwrap_err().contains("reviewer_skill_drift"));
        fs::remove_dir_all(&extra).unwrap();
        let nested = package.join("sub"); fs::create_dir(&nested).unwrap();
        let nested_file = nested.join("reference.md"); fs::write(&nested_file, b"read-only nested bytes").unwrap();
        let mut perms = fs::metadata(&nested_file).unwrap().permissions(); perms.set_readonly(true); fs::set_permissions(&nested_file, perms).unwrap();
        let external = root.join("outside-file"); fs::write(&external, b"outside").unwrap();
        symlink(&external, nested.join("linked.md")).unwrap();
        assert!(frozen.verify().unwrap_err().contains("reviewer_skill_unavailable"));
        assert!(verify_native_package("review", snapshot, &package).unwrap_err().contains("reviewer_skill_unavailable"));
        fs::remove_file(nested.join("linked.md")).unwrap();
        let mut perms = fs::metadata(&nested_file).unwrap().permissions(); perms.set_readonly(false); fs::set_permissions(&nested_file, perms).unwrap();
        assert!(frozen.verify().unwrap_err().contains("reviewer_skill_drift"));
        assert!(verify_native_package("review", snapshot, &package).unwrap_err().contains("reviewer_skill_drift"));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn native_snapshot_symlink_is_rejected_before_staging_and_during_verify() {
        use std::os::unix::fs::symlink;
        let (library, root) = fixture();
        add(&library, "review", "Read the verified source.", &[]);
        let stage_root = library.dir.join(STAGE_ROOT);
        fs::create_dir(&stage_root).unwrap();
        let scope = "symlink-case";
        let snapshot_name = format!("{}-{}", sha256_hex(format!("{scope}:review").as_bytes()), library.load("review").unwrap().sha256);
        let outside = root.join("outside"); fs::create_dir(&outside).unwrap();
        symlink(&outside, stage_root.join(&snapshot_name)).unwrap();
        assert!(freeze_for_round(&library, &["review".into()], "opencode", &[], &[], scope).unwrap_err().contains("unsafe skill directory"));
        fs::remove_file(stage_root.join(&snapshot_name)).unwrap();
        let package_symlink = freeze_for_round(&library, &["review".into()], "opencode", &[], &[], "package-symlink").unwrap();
        let package_path = PathBuf::from(package_symlink.pins[0].staged_path.as_ref().unwrap());
        let moved = root.join("moved-for-package-link"); fs::rename(&package_path, &moved).unwrap(); symlink(&moved, &package_path).unwrap();
        assert!(package_symlink.verify().unwrap_err().contains("unsafe skill directory"));
        fs::remove_file(&package_path).unwrap(); fs::rename(&moved, &package_path).unwrap();
        let frozen = freeze_for_round(&library, &["review".into()], "opencode", &[], &[], "verify-symlink").unwrap();
        let package = PathBuf::from(frozen.pins[0].staged_path.as_ref().unwrap()); let snapshot = package.parent().unwrap();
        let outside_package = root.join("moved-package"); fs::rename(&package, &outside_package).unwrap();
        fs::remove_dir(snapshot).unwrap(); symlink(&root, snapshot).unwrap();
        assert!(frozen.verify().unwrap_err().contains("unsafe skill directory"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_stage_removes_recognized_stale_pending_directory_before_retry() {
        let (library, root) = fixture();
        add(&library, "retryable", "Primary instructions.", &[]);
        let scope = "stale-pending-retry";
        let first = freeze_for_round(&library, &["retryable".into()], "opencode", &[], &[], scope).unwrap();
        let package = PathBuf::from(first.pins[0].staged_path.as_ref().unwrap());
        let snapshot = package.parent().unwrap();
        let pending = snapshot.join(format!(".pending-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&pending).unwrap();
        let file = pending.join("readonly");
        fs::write(&file, b"stale").unwrap();
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        let retried = freeze_for_round(&library, &["retryable".into()], "opencode", &[], &[], scope).unwrap();
        assert_eq!(retried.verify().unwrap(), ());
        assert!(!pending.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_receipts_reject_missing_forged_and_drifted_staging() {
        let (library, root) = fixture();
        add(&library, "review", "Primary pinned body.", &[]);
        fs::write(library.dir.join("review/notes.md"), b"supporting pinned bytes").unwrap();
        let source_files: Vec<(String, Vec<u8>)> = vec![("SKILL.md".into(), fs::read(library.dir.join("review/SKILL.md")).unwrap()), ("notes.md".into(), b"supporting pinned bytes".to_vec())];
        let mut meta: serde_json::Value = serde_json::from_slice(&fs::read(library.dir.join("review.json")).unwrap()).unwrap();
        let hashes = source_files.iter().map(|(n,b)| (n.clone(), sha256_hex(b))).collect::<BTreeMap<_,_>>();
        meta["sha256"] = serde_json::json!(content_hash(&source_files)); meta["fileHashes"] = serde_json::json!(hashes);
        fs::write(library.dir.join("review.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        let frozen = freeze(&library, &["review".into()], "opencode").unwrap();
        let original_primary = fs::read(library.dir.join("review/SKILL.md")).unwrap();
        let package = PathBuf::from(frozen.pins[0].staged_path.as_ref().unwrap());
        let mut forged = frozen.clone(); forged.pins[0].staged_path = Some(package.parent().unwrap().join("other").to_string_lossy().into_owned());
        assert!(forged.verify().unwrap_err().contains("reviewer_skill_drift"));
        let mut bad_snapshot = frozen.clone(); bad_snapshot.pins[0].staged_path = Some(package.parent().unwrap().parent().unwrap().join("unrecognized").join("review").to_string_lossy().into_owned());
        assert!(bad_snapshot.verify().unwrap_err().contains("reviewer_skill_drift"));
        let mut missing = frozen.clone(); missing.pins[0].staged_path = None;
        assert!(missing.verify().unwrap_err().contains("reviewer_skill_drift"));
        let rewrite_readonly = |path: &Path, bytes: &[u8]| {
            let mut permissions = fs::metadata(path).unwrap().permissions(); permissions.set_readonly(false);
            fs::set_permissions(path, permissions).unwrap(); fs::write(path, bytes).unwrap();
            let mut permissions = fs::metadata(path).unwrap().permissions(); permissions.set_readonly(true);
            fs::set_permissions(path, permissions).unwrap();
        };
        rewrite_readonly(&package.join("SKILL.md"), b"drifted primary");
        assert!(frozen.verify().unwrap_err().contains("reviewer_skill_drift"));
        rewrite_readonly(&package.join("SKILL.md"), &original_primary);
        rewrite_readonly(&package.join("notes.md"), b"drifted support");
        assert!(frozen.verify().unwrap_err().contains("reviewer_skill_drift"));
        fs::remove_file(package.join("notes.md")).unwrap();
        assert!(frozen.verify().unwrap_err().contains("reviewer_skill_"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opencode_native_skills_keep_supporting_files_out_of_bounded_prompt() {
        let (library, root) = fixture();
        add(&library, "review", &format!("PRIMARY-MARKER {}", "p".repeat(6213)), &[]);
        fs::write(library.dir.join("review/support.md"), format!("SUPPORT-MARKER {}", "s".repeat(11_000))).unwrap();
        let primary = fs::read(library.dir.join("review/SKILL.md")).unwrap();
        let support = fs::read(library.dir.join("review/support.md")).unwrap();
        let mut files = BTreeMap::new(); files.insert("SKILL.md".to_owned(), primary); files.insert("support.md".to_owned(), support);
        let hashes = files.iter().map(|(n,b)| (n.clone(), sha256_hex(b))).collect::<BTreeMap<_,_>>();
        let meta_path = library.dir.join("review.json");
        let mut meta: serde_json::Value = serde_json::from_slice(&fs::read(&meta_path).unwrap()).unwrap();
        let ordered = files.iter().map(|(n,b)| (n.clone(), b.clone())).collect::<Vec<_>>();
        meta["sha256"] = serde_json::json!(content_hash(&ordered)); meta["fileHashes"] = serde_json::json!(hashes);
        meta["description"] = serde_json::json!("Review staged evidence with care.");
        fs::write(meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        let native = freeze(&library, &["review".into()], "opencode").unwrap();
        assert_eq!(native.pins[0].delivery_mode, "native_skills");
        assert!(!native.prompt.contains("PRIMARY-MARKER"));
        assert!(!native.prompt.contains("SUPPORT-MARKER"));
        assert!(native.prompt.contains("Intent: Review staged evidence with care."));
        assert!(native.prompt.contains("Delivery: native_skills"));
        assert!(native.prompt.contains(&format!("Source SHA-256: {}", native.pins[0].content_sha256)));
        assert!(native.prompt.contains("Native read-only skill id: review"));
        assert!(native.prompt.contains(native.pins[0].staged_path.as_ref().unwrap()));
        assert_eq!(fs::read(library.dir.join("review/SKILL.md")).unwrap().len(), 6228);
        let access = native.native_access().unwrap().unwrap();
        assert_eq!(access.ids, ["review"]);
        assert_eq!(access.packages[0], PathBuf::from(native.pins[0].staged_path.as_ref().unwrap()));
        assert_eq!(access.roots[0], access.packages[0].parent().unwrap());
        assert!(freeze(&library, &["review".into()], "kimi").unwrap_err().contains("reviewer_skill_truncated"));
        let codex = freeze(&library, &["review".into()], "codex").unwrap();
        assert_eq!(codex.pins[0].delivery_mode, "isolated_files");
        assert!(codex.pins[0].staged_path.is_some());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_skill_id_comes_from_library_directory_not_frontmatter_display_name() {
        let (library, root) = fixture();
        add(&library, "review", "---\nname: Display Review\ndescription: Display only\n---\nReview with the assigned method.", &[]);
        let frozen = freeze(&library, &["review".into()], "opencode").unwrap();
        let pin = &frozen.pins[0];
        let access = frozen.native_access().unwrap().unwrap();
        assert_eq!(pin.id, "review");
        assert_eq!(Path::new(pin.staged_path.as_ref().unwrap()).file_name().unwrap(), "review");
        assert_eq!(access.ids, ["review"]);
        assert!(frozen.prompt.contains("Native read-only skill id: review"));
        assert!(frozen.verify().is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opencode_scopes_use_distinct_nested_roots_and_verify() {
        let (library, root) = fixture();
        add(&library, "review", "Primary reviewer instructions.", &[]);
        let a = freeze_for_round(&library, &["review".into()], "opencode", &[], &[], "scope-a").unwrap();
        let b = freeze_for_round(&library, &["review".into()], "opencode", &[], &[], "scope-b").unwrap();
        let aa = a.native_access().unwrap().unwrap(); let bb = b.native_access().unwrap().unwrap();
        assert_ne!(aa.roots, bb.roots); assert_ne!(aa.packages, bb.packages);
        assert!(a.verify().is_ok() && b.verify().is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_combined_budget_and_binary_support_are_fail_closed_per_harness() {
        let (library, root) = fixture();
        let ids = (0..5).map(|i| format!("skill-{i}")).collect::<Vec<_>>();
        for id in &ids { add(&library, id, &"x".repeat(15_000), &[]); }
        let native = freeze(&library, &ids, "opencode").unwrap();
        assert_eq!(native.pins.len(), 5);
        assert!(native.pins.iter().all(|pin| pin.delivery_mode == "native_skills"));
        assert!(native.prompt.chars().count() < TOTAL_CHARS);
        assert!(!native.prompt.contains(&"x".repeat(64)));
        assert!(native.verify().is_ok());
        assert!(freeze(&library, &ids, "kimi").unwrap_err().contains("reviewer_skill_truncated"));
        add(&library, "binary", "Use this binary reference.", &[]);
        fs::write(library.dir.join("binary/reference.bin"), [0, 255, 16, 128]).unwrap();
        let mut meta: serde_json::Value = serde_json::from_slice(&fs::read(library.dir.join("binary.json")).unwrap()).unwrap();
        let binary_files = vec![("SKILL.md".to_owned(), fs::read(library.dir.join("binary/SKILL.md")).unwrap()), ("reference.bin".into(), vec![0, 255, 16, 128])];
        let hashes = binary_files.iter().map(|(n,b)| (n.clone(), sha256_hex(b))).collect::<BTreeMap<_,_>>();
        meta["sha256"] = serde_json::json!(content_hash(&binary_files)); meta["fileHashes"] = serde_json::json!(hashes);
        fs::write(library.dir.join("binary.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        assert!(freeze(&library, &["binary".into()], "opencode").is_ok());
        assert!(freeze(&library, &["binary".into()], "kimi").unwrap_err().contains("reviewer_skill_unavailable"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prompt_budget_is_never_silently_truncated() {
        let (library, root) = fixture();
        add(&library, "oversized", &"x".repeat(SKILL_CHARS + 1), &[]);
        assert!(freeze(&library, &["oversized".into()], "kimi").unwrap_err().contains("reviewer_skill_truncated"));
        let native = freeze(&library, &["oversized".into()], "opencode").unwrap();
        assert_eq!(native.pins[0].delivery_mode, "native_skills");
        assert!(!native.prompt.contains(&"x".repeat(64)));
        assert!(native.verify().is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_primary_above_legacy_budget_succeeds_without_raising_caps() {
        let (library, root) = fixture();
        let mut body = "PRIMARY-MARKER ".to_owned();
        body.push_str(&"p".repeat(20_000 - body.chars().count()));
        assert_eq!(body.chars().count(), 20_000);
        add(&library, "large", &body, &[]);
        let native = freeze(&library, &["large".into()], "opencode").unwrap();
        assert_eq!(native.pins[0].delivery_mode, "native_skills");
        assert!(!native.prompt.contains("PRIMARY-MARKER"));
        assert!(!native.prompt.contains(&"p".repeat(1024)));
        assert!(native.verify().is_ok());
        let stage_root = library.dir.join(STAGE_ROOT);
        let package = PathBuf::from(native.pins[0].staged_path.as_ref().unwrap());
        assert_eq!(package.file_name().unwrap(), "large");
        assert_eq!(fs::read(package.join("SKILL.md")).unwrap().len(), 20_000);
        let access = native.native_access_confined(&stage_root).unwrap().unwrap();
        assert_eq!(access.ids, ["large"]);
        assert!(access.packages[0].starts_with(&stage_root));
        assert!(freeze(&library, &["large".into()], "kimi").unwrap_err().contains("reviewer_skill_truncated"));
        assert!(freeze(&library, &["large".into()], "codex").unwrap_err().contains("reviewer_skill_truncated"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_reference_intent_is_bounded_to_the_description_cap() {
        let (library, root) = fixture();
        add(&library, "review", "PRIMARY-MARKER primary body.", &[]);
        let meta_path = library.dir.join("review.json");
        let mut meta: serde_json::Value = serde_json::from_slice(&fs::read(&meta_path).unwrap()).unwrap();
        let description = format!("INTENT-MARKER {}", "d".repeat(NATIVE_INTENT_CHARS + 500));
        meta["description"] = serde_json::json!(description);
        fs::write(meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        let frozen = freeze(&library, &["review".into()], "opencode").unwrap();
        let expected: String = format!("Intent: {}", description.chars().take(NATIVE_INTENT_CHARS).collect::<String>());
        assert!(frozen.prompt.contains(&expected));
        assert!(!frozen.prompt.contains(&format!("Intent: {description}")));
        assert!(!frozen.prompt.contains("PRIMARY-MARKER"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_reference_name_is_bounded_and_single_line() {
        let (library, root) = fixture();
        add(&library, "review", "PRIMARY-MARKER primary body.", &[]);
        let meta_path = library.dir.join("review.json");
        let mut meta: serde_json::Value = serde_json::from_slice(&fs::read(&meta_path).unwrap()).unwrap();
        let raw_name = format!("NAME-MARKER\n### INJECTED\r\u{0007}{}", "n".repeat(NATIVE_NAME_CHARS + 500));
        meta["name"] = serde_json::json!(raw_name);
        meta["description"] = serde_json::json!("Review intent.");
        fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        let frozen = freeze(&library, &["review".into()], "opencode").unwrap();
        let heading = frozen.prompt.lines().find(|line| line.starts_with("### Reviewer skill:")).unwrap();
        assert!(heading.starts_with("### Reviewer skill: NAME-MARKER### INJECTEDn"), "heading: {heading}");
        assert!(heading.ends_with(" (review)"), "heading: {heading}");
        let name_start = "### Reviewer skill: ".len();
        let name_end = heading.rfind(" (review)").unwrap();
        assert!(heading[name_start..name_end].chars().count() <= NATIVE_NAME_CHARS);
        assert!(!frozen.prompt.contains('\u{0007}'));
        assert!(!frozen.prompt.lines().any(|line| line.trim_start().starts_with("### INJECTED")));
        assert!(frozen.prompt.contains("Native read-only skill id: review"));
        assert!(frozen.prompt.contains(&format!("Source SHA-256: {}", frozen.pins[0].content_sha256)));
        assert!(frozen.prompt.contains("Intent: Review intent."));
        assert!(!frozen.prompt.contains("PRIMARY-MARKER"));
        assert!(frozen.verify().is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_snapshot_access_must_stay_within_trusted_stage_root() {
        let (library, root) = fixture();
        add(&library, "review", "Primary body.", &[]);
        let frozen = freeze_for_round(&library, &["review".into()], "opencode", &[], &[], "confinement").unwrap();
        let stage_root = library.dir.join(STAGE_ROOT);
        let access = frozen.native_access_confined(&stage_root).unwrap().unwrap();
        assert_eq!(access.ids, ["review"]);
        let package = PathBuf::from(frozen.pins[0].staged_path.as_ref().unwrap());
        let snapshot = package.parent().unwrap();
        let outside_root = root.join("outside-stage");
        let outside_snapshot = outside_root.join(snapshot.file_name().unwrap());
        fs::create_dir_all(&outside_snapshot).unwrap();
        let outside_package = outside_snapshot.join("review");
        fs::create_dir(&outside_package).unwrap();
        let target = outside_package.join("SKILL.md");
        fs::copy(package.join("SKILL.md"), &target).unwrap();
        let mut permissions = fs::metadata(&target).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&target, permissions).unwrap();
        let mut outside = frozen.clone();
        outside.pins[0].staged_path = Some(outside_package.to_string_lossy().into_owned());
        assert!(outside.verify().is_ok(), "copied snapshot is structurally valid before confinement");
        assert!(outside.native_access().unwrap().is_some());
        assert!(outside.native_access_confined(&stage_root).unwrap_err().contains("reviewer_skill_drift"));
        assert!(outside.native_access_confined(&outside_root).unwrap().is_some());
        #[cfg(windows)]
        clear_staged_readonly(&target).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_same_skill_in_parallel_councils_has_distinct_immutable_staging() {
        let (library, root) = fixture();
        add(&library, "shared-skill", "Inspect isolated code.", &[]);
        let assigned = vec!["shared-skill".to_owned()];
        let first = freeze_for_round(
            &library, &assigned, "codex", &[], &[], "session-a:100:1:reviewer-one",
        ).unwrap();
        let second = freeze_for_round(
            &library, &assigned, "codex", &[], &[], "session-b:100:1:reviewer-one",
        ).unwrap();
        let first_path = first.pins[0].staged_path.as_ref().unwrap();
        let second_path = second.pins[0].staged_path.as_ref().unwrap();
        assert_ne!(first_path, second_path,
            "concurrent review cycles cannot share materialized skill directories");
        assert_eq!(first.pins[0].content_sha256, second.pins[0].content_sha256);
        assert_eq!(first.pins[0].source_commit, second.pins[0].source_commit);
        assert!(first.verify().is_ok() && second.verify().is_ok());
        let reopened = freeze_for_round(
            &library, &assigned, "codex", &[], &[], "session-a:100:1:reviewer-one",
        ).unwrap();
        assert_eq!(reopened.pins[0].staged_path, first.pins[0].staged_path,
            "reopening the same frozen round must reuse only its own staging");
        #[cfg(windows)]
        for path in [first_path, second_path] {
            clear_staged_readonly(&Path::new(path).join("SKILL.md")).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn clear_staged_readonly_supports_long_windows_paths() {
        use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY};

        let (_library, root) = fixture();
        let dir = root.join("a".repeat(140)).join("b".repeat(140));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("SKILL.md");
        assert!(path.as_os_str().encode_wide().count() > 260);
        fs::write(&path, b"immutable staged skill").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).unwrap();
        let before = fs::symlink_metadata(&path).unwrap().file_attributes();
        assert_ne!(before & FILE_ATTRIBUTE_READONLY.0, 0);
        assert!(clear_staged_readonly(&dir).unwrap_err().contains("expected an ordinary staged file"));
        let result = clear_staged_readonly(&path);
        if result.is_err() {
            // Even the failing RED case must remove the owned test file.
            let extended = fs::canonicalize(&path).unwrap();
            clear_staged_readonly(&extended).unwrap();
            fs::remove_dir_all(&root).unwrap();
        }
        result.unwrap();
        let after = fs::symlink_metadata(&path).unwrap().file_attributes();
        assert_eq!(after & FILE_ATTRIBUTE_READONLY.0, 0);
        // NORMAL is the sentinel for no other attributes, not an extra flag.
        let ignored = FILE_ATTRIBUTE_READONLY.0 | FILE_ATTRIBUTE_NORMAL.0;
        assert_eq!(after & !ignored, before & !ignored);
        assert_eq!(fs::read(&path).unwrap(), b"immutable staged skill");
        clear_staged_readonly(&path).unwrap();
        fs::remove_file(&path).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn file_harness_stages_read_only_outside_checkout_and_detects_drift() {
        let (library, root) = fixture();
        add(&library, "file-skill", "Inspect the dependency tree.", &[]);
        let snapshot = freeze(&library, &["file-skill".into()], "codex").unwrap();
        let pinned = &snapshot.pins[0];
        let path = Path::new(pinned.staged_path.as_deref().unwrap()).join("SKILL.md");
        assert!(path.starts_with(&library.dir));
        assert!(fs::metadata(&path).unwrap().permissions().readonly());
        assert!(snapshot.verify().is_ok());
        let unrelated = Path::new(pinned.staged_path.as_deref().unwrap()).join("unexpected.md");
        fs::write(&unrelated, "Unpinned instructions").unwrap();
        assert!(snapshot.verify().unwrap_err().contains("reviewer_skill_drift"));
        fs::remove_file(unrelated).unwrap();
        assert!(snapshot.verify().is_ok());
        // A different version must never be silently used in a live reviewer.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        #[cfg(windows)]
        clear_staged_readonly(&path).unwrap();
        fs::write(&path, "changed").unwrap();
        assert!(snapshot.verify().unwrap_err().contains("reviewer_skill_drift"));
        fs::remove_dir_all(root).unwrap();
    }
}
