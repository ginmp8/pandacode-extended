//! Optional turn-end project checks: one fast command the checkout itself
//! declares through its manifests, run once by the app after a clean turn
//! when the user turned checks on in Settings → Agents. Bounded like every
//! external tool; a failure goes back to the agent through the ordinary
//! message queue, where the user can edit or cancel the repair request.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{io::Read, path::{Path, PathBuf}, process::Command, time::Duration};

use crate::workspace::run_process;

const OUTPUT_LIMIT: usize = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(120);
/// How much of a failed check's output rides back to the agent.
const TAIL_BYTES: usize = 4000;

const NO_PLAN: &str = "This project declares no fast check (no npm test script and no Cargo.toml).";

/// A bounded, deterministic snapshot of regular workspace files, excluding
/// root output directories, dependency/cache directories and Git metadata.
/// Ambiguous nested output names are included. Only the aggregate
/// digest is retained; this is not an immutable or full artifact snapshot.
const MAX_SOURCE_ENTRIES: usize = 20_000;
const MAX_SOURCE_FILES: usize = 8_192;
const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SOURCE_DEPTH: usize = 16;

// File mode and directory presence can change the behavior of a declared
// test without changing any regular file bytes (for example, an executable
// fixture becoming non-executable or an expected empty directory vanishing).
fn source_mode(metadata: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o7777
    }
    #[cfg(not(unix))]
    {
        u32::from(metadata.permissions().readonly())
    }
}

// An aliased inode can change through a path outside the observed source scope.
// On Unix, require one link before and after reading. This is not an immutable
// checkout; other platforms retain their existing regular-file checks.
fn native_regular_file(metadata: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.is_file() && metadata.nlink() == 1
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

// Anchor Unix reads at an opened checkout and refuse links at every component
// below it. This fences byte reads, not directory enumeration or concurrent edits.
fn open_native_source_file(root: &Path, path: &Path) -> Option<std::fs::File> {
    let relative = path.strip_prefix(root).ok()?;
    #[cfg(unix)]
    {
        use std::{ffi::CString, os::unix::{ffi::OsStrExt, fs::OpenOptionsExt, io::{AsRawFd, FromRawFd}}, path::Component};
        let mut dir = std::fs::OpenOptions::new().read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(root).ok()?;
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else { return None; };
            let name = CString::new(name.as_bytes()).ok()?;
            let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
            if components.peek().is_some() { flags |= libc::O_DIRECTORY; }
            // SAFETY: dir owns a live descriptor, name is NUL-terminated,
            // and these flags do not require a mode argument.
            let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
            if fd < 0 { return None; }
            // SAFETY: openat returned a new owned descriptor on success.
            let opened = unsafe { std::fs::File::from_raw_fd(fd) };
            if components.peek().is_none() { return Some(opened); }
            dir = opened;
        }
        None
    }
    #[cfg(not(unix))]
    {
        if relative.as_os_str().is_empty() { return None; }
        std::fs::OpenOptions::new().read(true).open(path).ok()
    }
}

// Revalidate the opened file after the path metadata check. This is not an
// immutable workspace or a fence against replacing directories by rename.
fn read_source_snapshot_file(root: &Path, path: &Path, original_size: u64, mode: u32) -> Option<Vec<u8>> {
    let file = open_native_source_file(root, path)?;
    let opened = file.metadata().ok()?;
    if !native_regular_file(&opened) || opened.len() != original_size
        || source_mode(&opened) != mode { return None; }
    let mut data = Vec::new();
    (&file).take(original_size.checked_add(1)?).read_to_end(&mut data).ok()?;
    let after = file.metadata().ok()?;
    if !native_regular_file(&after) || data.len() as u64 != original_size || after.len() != original_size
        || source_mode(&after) != mode { return None; }
    Some(data)
}

struct SourceEntry {
    path: PathBuf,
    size: Option<u64>, // None is a directory, including an empty directory.
    mode: u32,
}

pub(crate) fn source_snapshot_sha256(root: &Path) -> Option<String> {
    fn collect(
        dir: &Path, snapshot: &mut Vec<SourceEntry>, entries_seen: &mut usize,
        file_count: &mut usize, bytes: &mut u64, depth: usize,
    ) -> Option<()> {
        if depth > MAX_SOURCE_DEPTH { return None; }
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(dir).ok()? {
            // Enforce the entry budget before collecting/sorting a directory,
            // not after allocating for an arbitrarily large directory.
            *entries_seen = entries_seen.checked_add(1)?;
            if *entries_seen > MAX_SOURCE_ENTRIES { return None; }
            entries.push(entry.ok()?);
        }
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            let name = name.to_str()?;
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path).ok()?;
            // Only the workspace's own Git metadata is excluded. A nested
            // repository or a linked metadata entry has ambiguous source
            // ownership; do not inspect its private metadata or attest it.
            if name == ".git" {
                if depth == 0 && (metadata.is_dir() || metadata.is_file()) { continue; }
                return None;
            }
            // Never intentionally traverse symbolic links.
            if metadata.file_type().is_symlink() { return None; }
            if metadata.is_dir() {
                // Dependency/cache directories retain the existing bounded
                // exclusion. Generic output names are ambiguous under source
                // trees (for example src/build or src/vendor); only exclude
                // them at the workspace root. Nested generated output can
                // exhaust the budget or invalidate a receipt, never certify
                // an unobserved source mutation.
                if matches!(name,
                    "node_modules" | ".venv" | ".next" | ".turbo" |
                    ".cache" | ".vite-cache"
                ) || (depth == 0 && matches!(name,
                    "target" | "dist" | "build" | "coverage" | "vendor" | "out"
                )) { continue; }
                snapshot.push(SourceEntry { path: path.clone(), size: None, mode: source_mode(&metadata) });
                collect(&path, snapshot, entries_seen, file_count, bytes, depth + 1)?;
            } else if native_regular_file(&metadata) {
                *bytes = bytes.checked_add(metadata.len())?;
                *file_count = file_count.checked_add(1)?;
                if *bytes > MAX_SOURCE_BYTES || *file_count > MAX_SOURCE_FILES {
                    return None;
                }
                snapshot.push(SourceEntry { path, size: Some(metadata.len()), mode: source_mode(&metadata) });
            } else {
                // Devices, sockets, aliased Unix files and other unsupported files cannot be evidence.
                return None;
            }
        }
        Some(())
    }

    let root_metadata = std::fs::symlink_metadata(root).ok()?;
    if !root_metadata.is_dir() { return None; }
    let (mut snapshot, mut count, mut file_count, mut bytes) = (Vec::new(), 0, 0, 0);
    collect(root, &mut snapshot, &mut count, &mut file_count, &mut bytes, 0)?;
    if file_count == 0 { return None; }
    let mut sha = Sha256::new();
    // Older observations remain historical, but cannot attest the expanded scope.
    #[cfg(unix)]
    sha.update(b"pandacode:bounded-source-snapshot:v5");
    #[cfg(not(unix))]
    sha.update(b"pandacode:bounded-source-snapshot:v4");
    sha.update(source_mode(&root_metadata).to_le_bytes());
    for entry in snapshot {
        let relative = entry.path.strip_prefix(root).ok()?.to_str()?;
        let metadata = std::fs::symlink_metadata(&entry.path).ok()?;
        if source_mode(&metadata) != entry.mode { return None; }
        sha.update((relative.len() as u64).to_le_bytes());
        sha.update(relative.as_bytes());
        sha.update(entry.mode.to_le_bytes());
        let Some(original_size) = entry.size else {
            if !metadata.is_dir() { return None; }
            sha.update(b"D");
            continue;
        };
        // A file that grows after collection must not defeat the byte budget.
        if !native_regular_file(&metadata) || metadata.len() != original_size { return None; }
        let data = read_source_snapshot_file(root, &entry.path, original_size, entry.mode)?;
        sha.update(b"F");
        sha.update(original_size.to_le_bytes());
        sha.update(&data);
    }
    Some(format!("{:x}", sha.finalize()))
}

/// User-enabled project checks must not run in task-owned Architect workers
/// or Council child/reviewer sessions. No reviewer is granted shell tools.
pub(crate) fn eligible_turn_check_project(
    store: &crate::storage::Store, session_id: &str,
) -> crate::Result<String> {
    let session = store.session(session_id)?;
    // Use the same durable ownership boundary as ordinary Architect entry
    // points, including native-issued reviewer pins after scheduler loss.
    if crate::architect::ordinary_architect_session_is_owned(store, session_id)? {
        return Err("reviewer_policy_denied: task-owned or retired reviewers cannot run project checks.".into());
    }
    Ok(session.project_id)
}

/// Revalidate the exact workspace that the host actually checked. A project
/// can be relinked without changing its ID or the session's Council pins.
/// This is a pre/post execution guard, not an immutable artifact snapshot.
pub(crate) fn validate_native_check_workspace(
    store: &crate::storage::Store, session_id: &str, project_id: &str,
    expected_root: &Path,
) -> crate::Result<()> {
    if eligible_turn_check_project(store, session_id)? != project_id
        || store.workspace_root(project_id, Some(session_id))?.as_path() != expected_root
    {
        return Err("council_task_stale: host check workspace changed during execution.".into());
    }
    Ok(())
}

/// A queued ordinary check must not become a task-owned reviewer command or
/// silently run against a newly admitted native Council task. Revalidate the
/// same session and checkout immediately before launch and before returning
/// the ordinary observation. Native task checks have their own stricter pin.
pub(crate) fn validate_ordinary_turn_check_scope(
    store: &crate::storage::Store, session_id: &str, project_id: &str,
    expected_root: &Path,
) -> crate::Result<()> {
    validate_native_check_workspace(store, session_id, project_id, expected_root)?;
    if crate::architect::council_requests::active_native_task_for_checks(store, session_id)?.is_some() {
        return Err("council_task_stale: a native Council task was admitted after ordinary check preparation.".into());
    }
    Ok(())
}

/// One fast check a checkout declares through its own manifests.
#[derive(Clone)]
pub(crate) struct Plan {
    pub name: String,
    program: String,
    args: Vec<String>,
}

/// The npm `test` script when package.json declares one, otherwise `cargo
/// check` for a Rust checkout. Nothing is invented beyond the manifests.
pub(crate) fn plan(root: &Path) -> Option<Plan> {
    plan_with_package(root, std::fs::read_to_string(root.join("package.json")).ok())
}

fn native_plan(root: &Path) -> Option<Plan> {
    plan_with_package(root, native_manifest_bytes(root, &root.join("package.json"))
        .and_then(|bytes| String::from_utf8(bytes).ok()))
}

fn plan_with_package(root: &Path, package: Option<String>) -> Option<Plan> {
    if let Some(package) = package {
        let declares_test = serde_json::from_str::<Value>(&package)
            .ok()
            .is_some_and(|package| {
                package["scripts"]["test"]
                    .as_str()
                    .map(str::trim)
                    .is_some_and(|script| !script.is_empty())
            });
        if declares_test {
            return Some(Plan { name: "npm test".into(), program: "npm".into(), args: vec!["test".into(), "--silent".into()] });
        }
    }
    if root.join("Cargo.toml").is_file() {
        return Some(Plan { name: "cargo check".into(), program: "cargo".into(), args: vec!["check".into()] });
    }
    None
}

// A source snapshot is only a pre/post observation. The manifest may have
// become a FIFO, a link or an oversized file since that snapshot (including
// during the check itself). Bound native manifest reads independently; on Unix
// do not follow a replaced final symlink or block opening a replaced FIFO.
fn native_manifest_bytes(root: &Path, path: &Path) -> Option<Vec<u8>> {
    let before = std::fs::symlink_metadata(path).ok()?;
    if !native_regular_file(&before) || before.len() > MAX_SOURCE_BYTES { return None; }
    let file = open_native_source_file(root, path)?;
    let opened = file.metadata().ok()?;
    if !native_regular_file(&opened) || opened.len() != before.len() { return None; }
    let mut bytes = Vec::new();
    (&file).take(before.len().checked_add(1)?).read_to_end(&mut bytes).ok()?;
    let after = file.metadata().ok()?;
    if !native_regular_file(&after) || bytes.len() as u64 != before.len() || after.len() != before.len() { return None; }
    Some(bytes)
}

/// Runs the checkout's declared check and reports the outcome as data for the
/// composer queue. A missing plan is a result, not an error.
/// A host-executed observation only: never a reviewer score, Council pass,
/// or proof that the whole source tree was reviewed. The SHA-256 covers
/// just the manifest declaring this bounded, user-enabled check.
fn manifest_sha256(root: &Path, plan: &Plan, native_scope: bool) -> Option<String> {
    let name = match plan.name.as_str() {
        "npm test" => "package.json",
        "cargo check" => "Cargo.toml",
        _ => return None,
    };
    let path = root.join(name);
    let bytes = if native_scope { native_manifest_bytes(root, &path) } else { std::fs::read(path).ok() }?;
    Some(format!("{:x}", Sha256::digest(bytes)))
}

/// Read-only identity of the currently declared native check and bounded source.
/// This observes bytes without running a command or establishing artifact approval.
pub(crate) struct NativeCheckIdentity {
    pub name: String,
    pub manifest_sha256: String,
    pub source_snapshot_sha256: String,
}

pub(crate) fn current_native_check_identity(root: &Path) -> Option<NativeCheckIdentity> {
    let source_snapshot_sha256 = source_snapshot_sha256(root)?;
    let declared = native_plan(root)?;
    let manifest_sha256 = manifest_sha256(root, &declared, true)?;
    Some(NativeCheckIdentity {
        name: declared.name,
        manifest_sha256,
        source_snapshot_sha256,
    })
}

/// Recheck the observed bounded checkout immediately before admitting a new
/// native task receipt. The execution report and its persistence are separate
/// operations; neither a prior passing process nor a new observation ID can
/// attest bytes changed in between. This is not a full immutable artifact.
pub(crate) fn validate_native_check_observation(
    root: &Path, check_name: &str, manifest_hash: &str, source_hash: &str,
) -> crate::Result<()> {
    let matches = source_snapshot_sha256(root).as_deref() == Some(source_hash)
        && native_plan(root).is_some_and(|current| {
            current.name == check_name
                && manifest_sha256(root, &current, true).as_deref() == Some(manifest_hash)
        });
    if !matches {
        return Err("council_task_stale: host check source or manifest changed before receipt persistence.".into());
    }
    Ok(())
}

pub(crate) fn turn_report(root: &Path) -> Value {
    let Some(plan) = plan(root) else {
        return json!({"checked": false, "reason": NO_PLAN});
    };
    report_for_plan(root, &plan)
}

/// In-process evidence from the host runner. The private fields prevent other
/// production modules from manufacturing this authority out of client JSON.
/// The exact checkout is carried with the execution, not supplied at receipt time.
pub(crate) struct NativeTaskCheckReport {
    workspace: PathBuf,
    report: Value,
    binding: crate::architect::council_requests::NativeHostCheckBinding,
}

impl NativeTaskCheckReport {
    pub(crate) fn workspace(&self) -> &Path {
        &self.workspace
    }

    pub(crate) fn as_json(&self) -> &Value {
        &self.report
    }

    pub(crate) fn binding(&self) -> &crate::architect::council_requests::NativeHostCheckBinding {
        &self.binding
    }
}

/// Only admitted native Council tasks pay for a bounded source snapshot.
/// Ordinary turn checks retain their existing manifest-only behavior.
pub(crate) fn turn_report_for_native_task(
    root: &Path, binding: crate::architect::council_requests::NativeHostCheckBinding,
) -> NativeTaskCheckReport {
    let mut report = if root != binding.workspace()
        || root.canonicalize().ok().as_deref() != Some(binding.workspace())
    {
        json!({"checked": false, "reason": "council_task_stale: host check workspace changed before execution."})
    } else {
        native_task_report(root, native_plan)
    };
    if let Some(observation) = report.get_mut("hostObservation") {
        observation["nativeRequestId"] = json!(binding.request_id);
    }
    NativeTaskCheckReport { workspace: root.to_path_buf(), report, binding }
}

/// Only the existing, explicitly enabled host path invokes this runner.
/// A missing or changed check manifest cannot produce an execution receipt;
/// failures are observed failures, not passing evidence.
fn report_for_plan(root: &Path, plan: &Plan) -> Value {
    report_for_plan_inner(root, plan, None)
}

/// Establish the bounded source scope before reading a check manifest or
/// starting its process. An unsupported native evidence scope must not
/// execute a command that cannot produce a task-bound observation.
fn native_task_report(root: &Path, select_plan: impl FnOnce(&Path) -> Option<Plan>) -> Value {
    let Some(source_before) = source_snapshot_sha256(root) else {
        return json!({"checked": false, "reason": "council_task_denied: native check source scope is unavailable or exceeds its bounds."});
    };
    let Some(plan) = select_plan(root) else {
        return json!({"checked": false, "reason": NO_PLAN});
    };
    report_for_plan_inner(root, &plan, Some(source_before))
}

fn report_for_plan_inner(root: &Path, plan: &Plan, source_before: Option<String>) -> Value {
    let snapshot_sources = source_before.is_some();
    let before = manifest_sha256(root, plan, snapshot_sources);
    if snapshot_sources && before.is_none() {
        return json!({"checked": false, "reason": "council_task_stale: native check manifest is unavailable before execution."});
    }
    // Plan selection and manifest inspection happen after the first snapshot.
    // Fail before launch if that bounded source scope has already changed.
    // The post-execution check still applies; this is not an immutable workspace.
    if source_before.as_deref().is_some_and(|expected|
        source_snapshot_sha256(root).as_deref() != Some(expected))
    {
        return json!({"checked": false, "reason": "council_task_stale: native check source scope changed before execution."});
    }
    match run(root, plan) {
        Ok(mut report) => {
            if let (Some(a), Some(b)) = (before, manifest_sha256(root, plan, snapshot_sources)) {
                if a == b {
                    // A missing, oversized, linked or concurrently mutated source
                    // snapshot is explicitly NOT a verified native task receipt.
                    let source = if snapshot_sources {
                        match (source_before, source_snapshot_sha256(root)) {
                            (Some(before), Some(after)) if before == after => Some(before),
                            _ => return report,
                        }
                    } else {
                        None
                    };
                    let scope = if snapshot_sources {
                        "bounded_source_snapshot_not_full_artifact_verification"
                    } else {
                        "manifest_only_not_artifact_verification"
                    };
                    report["hostObservation"] = json!({
                        "kind": "manifest_declared_check",
                        "name": plan.name,
                        "manifestSha256": a,
                        "observedAt": crate::storage::now(),
                        "passed": report["ok"] == true,
                        "outputTruncated": report["truncated"] == true,
                        "provenance": "native_host",
                        "scope": scope,
                    });
                    if let Some(source) = source {
                        report["hostObservation"]["sourceSnapshotSha256"] = json!(source);
                        // Identity belongs to the completed execution, not a later persistence attempt.
                        report["hostObservation"]["observationId"] = json!(crate::storage::id());
                    }
                }
            }
            report
        }
        // No started/completed process: no observed test/build evidence.
        Err(error) => json!({"checked": false, "reason": error}),
    }
}

fn run(root: &Path, plan: &Plan) -> Result<Value, String> {
    // npm is npm.cmd on Windows, which std cannot exec directly.
    let mut command = if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.arg("/C").arg(&plan.program).args(&plan.args);
        command
    } else {
        let mut command = Command::new(&plan.program);
        command.args(&plan.args);
        command
    };
    command.current_dir(root);
    let output = run_process(command, &plan.name, OUTPUT_LIMIT, TIMEOUT)?;
    let ok = output.status.success();
    let stdout = String::from_utf8_lossy(&output.stdout.bytes);
    let combined = if stdout.trim().is_empty() {
        String::from_utf8_lossy(&output.stderr.bytes).into_owned()
    } else {
        stdout.into_owned()
    };
    Ok(json!({
        "checked": true,
        "name": plan.name,
        "ok": ok,
        "output": if ok { String::new() } else { tail(&combined) },
        "truncated": output.stdout.truncated || output.stderr.truncated,
    }))
}

/// The last `TAIL_BYTES` bytes of a failed check's output, cut at a char
/// boundary: summaries and error counts sit at the end.
fn tail(text: &str) -> String {
    let text = text.trim();
    if text.len() <= TAIL_BYTES {
        return text.to_owned();
    }
    let mut start = text.len() - TAIL_BYTES;
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    text[start..].to_owned()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::{PermissionsExt, OpenOptionsExt}, path::PathBuf, sync::mpsc};

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("pandacode-turn-checks-{name}"));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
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

    fn fake(path: &Path, body: &str) {
        fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    // Unblock a regressed blocking manifest read without sleeping in the
    // assertion or hanging the test suite. Opening a FIFO writer succeeds
    // only when a reader has actually attempted to open that same FIFO.
    fn observe_manifest_fifo_read(path: &Path, operation: impl FnOnce() -> Value) -> (Value, bool) {
        use std::{io::Write, os::unix::fs::{FileTypeExt, OpenOptionsExt}, sync::mpsc};
        std::thread::scope(|scope| {
            let (done, stop) = mpsc::channel::<()>();
            let reader = scope.spawn(move || loop {
                if !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) { return false; }
                if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_fifo()) {
                    match fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(path) {
                        Ok(mut writer) => {
                            let _ = writer.write_all(br#"{"scripts":{"test":"exit 0"}}"#);
                            return true;
                        }
                        Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {}
                        Err(error) => panic!("unexpected FIFO probe error: {error}"),
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            });
            let report = operation();
            drop(done);
            (report, reader.join().unwrap())
        })
    }

    #[test]
    fn source_snapshot_read_rejects_replaced_ancestor_directory() {
        let temp = Scratch::new("native-snapshot-replaced-ancestor");
        let root = temp.path().join("checkout");
        let source = root.join("src/nested/source.txt");
        let external = temp.path().join("external");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::create_dir_all(external.join("nested")).unwrap();
        fs::write(&source, b"original").unwrap();
        let outside = external.join("nested/source.txt");
        fs::write(&outside, b"external").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
        let before = fs::symlink_metadata(&source).unwrap();
        assert_eq!(read_source_snapshot_file(&root, &source, before.len(), source_mode(&before)).as_deref(), Some(b"original".as_slice()));
        fs::rename(root.join("src"), root.join("retired")).unwrap();
        std::os::unix::fs::symlink(&external, root.join("src")).unwrap();
        assert!(read_source_snapshot_file(&root, &source, before.len(), source_mode(&before)).is_none(),
            "a replaced ancestor must not expose bytes outside the checkout");
    }
    #[test]
    fn source_snapshot_read_rejects_replaced_workspace_root() {
        let temp = Scratch::new("native-snapshot-replaced-root");
        let root = temp.path().join("checkout");
        let source = root.join("source.txt");
        let external = temp.path().join("external");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&external).unwrap();
        fs::write(&source, b"original").unwrap();
        let outside = external.join("source.txt");
        fs::write(&outside, b"external").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
        let before = fs::symlink_metadata(&source).unwrap();
        fs::rename(&root, temp.path().join("retired")).unwrap();
        std::os::unix::fs::symlink(&external, &root).unwrap();
        assert!(read_source_snapshot_file(&root, &source, before.len(), source_mode(&before)).is_none(),
            "a replaced checkout root must not expose bytes outside the checkout");
    }
    #[test]
    fn native_manifest_read_rejects_replaced_workspace_root() {
        let temp = Scratch::new("native-manifest-replaced-root");
        let root = temp.path().join("checkout");
        let external = temp.path().join("external");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&external).unwrap();
        let manifest = root.join("package.json");
        let bytes = br#"{"scripts":{"test":"exit 0"}}"#;
        fs::write(&manifest, bytes).unwrap();
        fs::write(external.join("package.json"), bytes).unwrap();
        assert_eq!(native_manifest_bytes(&root, &manifest).as_deref(), Some(bytes.as_slice()));
        fs::rename(&root, temp.path().join("retired")).unwrap();
        std::os::unix::fs::symlink(&external, &root).unwrap();
        assert!(native_manifest_bytes(&root, &manifest).is_none(),
            "a replaced checkout root must not expose a foreign manifest");
    }

    #[test]
    fn source_snapshot_read_rejects_final_symlink_replacement() {
        let temp = Scratch::new("native-snapshot-replaced-symlink");
        let source = temp.path().join("source.txt");
        let target = temp.path().join("other.txt");
        fs::write(&source, b"original").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();
        let before = fs::symlink_metadata(&source).unwrap();
        fs::rename(&source, &target).unwrap();
        std::os::unix::fs::symlink(&target, &source).unwrap();
        assert!(read_source_snapshot_file(temp.path(), &source, before.len(), source_mode(&before)).is_none(),
            "a replaced final symlink must not attest its target's bytes");
    }
    #[test]
    fn source_snapshot_read_does_not_block_on_final_fifo_replacement() {
        let temp = Scratch::new("native-snapshot-replaced-fifo");
        let source = temp.path().join("source.txt");
        fs::write(&source, b"original").unwrap();
        let before = fs::symlink_metadata(&source).unwrap();
        fs::remove_file(&source).unwrap();
        assert!(Command::new("mkfifo").arg(&source).status().unwrap().success());
        let (result, rescued) = std::thread::scope(|scope| {
            let (done, stop) = mpsc::channel::<()>();
            let source_path = &source;
            let rescue = scope.spawn(move || {
                if !matches!(stop.recv_timeout(Duration::from_secs(2)), Err(mpsc::RecvTimeoutError::Timeout)) {
                    return false;
                }
                loop {
                    if !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) { return false; }
                    match fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(source_path) {
                        Ok(_writer) => return true,
                        Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {},
                        Err(error) => panic!("unexpected FIFO rescue error: {error}"),
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            let result = read_source_snapshot_file(temp.path(), &source, before.len(), source_mode(&before));
            drop(done);
            (result, rescue.join().unwrap())
        });
        assert!(result.is_none());
        assert!(!rescued, "native source verification must not wait for a FIFO writer");
    }
    #[test]
    fn source_snapshot_read_preserves_regular_bytes_and_mode_guard() {
        let temp = Scratch::new("native-snapshot-regular-control");
        let source = temp.path().join("source.txt");
        fs::write(&source, b"original").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();
        let before = fs::symlink_metadata(&source).unwrap();
        assert_eq!(read_source_snapshot_file(temp.path(), &source, before.len(), source_mode(&before)).as_deref(), Some(b"original".as_slice()));
        fs::set_permissions(&source, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(read_source_snapshot_file(temp.path(), &source, before.len(), source_mode(&before)).is_none());
    }

    #[test]
    fn native_source_snapshot_rejects_hardlinked_files() {
        let temp = Scratch::new("native-snapshot-hardlink");
        let root = temp.path().join("checkout");
        fs::create_dir(&root).unwrap();
        let source = root.join("source.txt");
        let outside = temp.path().join("outside.txt");
        fs::write(&outside, b"original").unwrap();
        fs::copy(&outside, &source).unwrap();
        let regular = source_snapshot_sha256(&root).expect("independent source is supported");
        fs::remove_file(&source).unwrap();
        fs::hard_link(&outside, &source).unwrap();
        assert!(source_snapshot_sha256(&root).is_none(),
            "identical bytes must not attest an inode with an unobserved alias");
        fs::remove_file(&source).unwrap();
        fs::copy(&outside, &source).unwrap();
        assert_eq!(source_snapshot_sha256(&root).as_deref(), Some(regular.as_str()));
    }

    #[test]
    fn native_source_read_rejects_hardlink_after_metadata_collection() {
        let temp = Scratch::new("native-source-hardlink-after-collection");
        let root = temp.path().join("checkout");
        fs::create_dir(&root).unwrap();
        let source = root.join("source.txt");
        let outside = temp.path().join("outside.txt");
        fs::write(&outside, b"original").unwrap();
        fs::copy(&outside, &source).unwrap();
        let before = fs::symlink_metadata(&source).unwrap();
        assert_eq!(read_source_snapshot_file(&root, &source, before.len(), source_mode(&before)).as_deref(), Some(b"original".as_slice()));
        fs::remove_file(&source).unwrap();
        fs::hard_link(&outside, &source).unwrap();
        assert!(read_source_snapshot_file(&root, &source, before.len(), source_mode(&before)).is_none(),
            "a hardlink substituted after collection cannot be observed as an independent source");
    }

    #[test]
    fn native_manifest_read_rejects_hardlinked_manifest() {
        let temp = Scratch::new("native-manifest-hardlink");
        let root = temp.path().join("checkout");
        fs::create_dir(&root).unwrap();
        let manifest = root.join("package.json");
        let outside = temp.path().join("outside.json");
        let bytes = br#"{"scripts":{"test":"exit 0"}}"#;
        fs::write(&outside, bytes).unwrap();
        fs::hard_link(&outside, &manifest).unwrap();
        assert!(native_manifest_bytes(&root, &manifest).is_none(),
            "native plan and receipt reads must reject aliased manifests");
        fs::remove_file(&manifest).unwrap();
        fs::copy(&outside, &manifest).unwrap();
        assert_eq!(native_manifest_bytes(&root, &manifest).as_deref(), Some(bytes.as_slice()));
    }

    #[test]
    fn native_source_snapshot_does_not_reuse_old_unix_digest_scope() {
        let temp = Scratch::new("native-source-hardlink-version");
        let root = temp.path();
        let source = root.join("source.txt");
        let bytes = b"original";
        fs::write(&source, bytes).unwrap();
        let mut old = Sha256::new();
        old.update(b"pandacode:bounded-source-snapshot:v4");
        old.update(source_mode(&fs::symlink_metadata(root).unwrap()).to_le_bytes());
        old.update(("source.txt".len() as u64).to_le_bytes());
        old.update(b"source.txt");
        old.update(source_mode(&fs::symlink_metadata(&source).unwrap()).to_le_bytes());
        old.update(b"F");
        old.update((bytes.len() as u64).to_le_bytes());
        old.update(bytes);
        assert_ne!(source_snapshot_sha256(root).unwrap(), format!("{:x}", old.finalize()),
            "older observations did not bind the strengthened source scope");
    }

    #[test]
    fn native_task_check_does_not_read_a_fifo_substituted_after_plan_selection() {
        let temp = Scratch::new("native-prelaunch-manifest-fifo");
        let root = temp.path();
        let manifest = root.join("package.json");
        fs::write(&manifest, r#"{"scripts":{"test":"exit 0"}}"#).unwrap();
        fs::create_dir(root.join("target")).unwrap();
        let marker = root.join("target/launched");
        let runner = root.join("runner.sh");
        fake(&runner, "printf launched > target/launched\nexit 0");
        let plan = Plan { name: "npm test".into(), program: runner.to_string_lossy().into_owned(), args: vec![] };
        let (report, read_fifo) = observe_manifest_fifo_read(&manifest, || native_task_report(root, |_| {
            fs::remove_file(&manifest).unwrap();
            assert!(Command::new("mkfifo").arg(&manifest).status().unwrap().success());
            Some(plan.clone())
        }));
        assert!(!marker.exists(), "an invalid manifest must not launch a check");
        assert_eq!(report["checked"], false, "{report}");
        assert!(report.get("hostObservation").is_none());
        assert!(!read_fifo, "native prelaunch verification must not open a FIFO for reading");
    }

    #[test]
    fn native_task_check_does_not_read_a_fifo_substituted_by_the_completed_check() {
        let temp = Scratch::new("native-postlaunch-manifest-fifo");
        let root = temp.path();
        let manifest = root.join("package.json");
        fs::write(&manifest, r#"{"scripts":{"test":"exit 0"}}"#).unwrap();
        fs::create_dir(root.join("target")).unwrap();
        let marker = root.join("target/launched");
        let runner = root.join("runner.sh");
        fake(&runner, "set -e\nprintf launched > target/launched\nrm package.json\nmkfifo package.json");
        let plan = Plan { name: "npm test".into(), program: runner.to_string_lossy().into_owned(), args: vec![] };
        let (report, read_fifo) = observe_manifest_fifo_read(&manifest, || native_task_report(root, |_| Some(plan.clone())));
        assert!(marker.exists(), "the declared check must actually execute");
        assert_eq!(report["checked"], true, "{report}");
        assert_eq!(report["ok"], true, "{report}");
        assert!(report.get("hostObservation").is_none());
        assert!(!read_fifo, "native postlaunch verification must not open a FIFO for reading");
    }

    #[test]
    fn native_and_ordinary_regular_manifests_still_observe_real_checks() {
        let temp = Scratch::new("native-regular-manifest-control");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"exit 0"}}"#).unwrap();
        let runner = root.join("runner.sh");
        fake(&runner, "exit 0");
        let plan = Plan { name: "npm test".into(), program: runner.to_string_lossy().into_owned(), args: vec![] };
        let native = native_task_report(root, |_| Some(plan.clone()));
        let ordinary = report_for_plan(root, &plan);
        assert_eq!(native["hostObservation"]["scope"], "bounded_source_snapshot_not_full_artifact_verification");
        assert_eq!(ordinary["hostObservation"]["scope"], "manifest_only_not_artifact_verification");
        assert_eq!(native["hostObservation"]["passed"], true);
        assert_eq!(ordinary["hostObservation"]["passed"], true);
        assert_eq!(native["hostObservation"]["manifestSha256"], ordinary["hostObservation"]["manifestSha256"]);
        let identity = current_native_check_identity(root).unwrap();
        assert_eq!(identity.name, "npm test");
        validate_native_check_observation(root, &identity.name, &identity.manifest_sha256, &identity.source_snapshot_sha256).unwrap();
    }

    #[test]
    fn native_manifest_reads_reject_links_and_oversized_files() {
        let temp = Scratch::new("native-manifest-scope");
        let root = temp.path();
        let manifest = root.join("package.json");
        let regular = root.join("regular.json");
        let bytes = br#"{"scripts":{"test":"exit 0"}}"#;
        fs::write(&regular, bytes).unwrap();
        std::os::unix::fs::symlink(&regular, &manifest).unwrap();
        assert!(native_plan(root).is_none());
        assert!(plan(root).is_some(), "ordinary manifest selection stays compatible");
        fs::remove_file(&manifest).unwrap();
        fs::File::create(&manifest).unwrap().set_len(MAX_SOURCE_BYTES + 1).unwrap();
        assert!(native_manifest_bytes(root, &manifest).is_none());
        fs::write(&manifest, bytes).unwrap();
        assert_eq!(native_manifest_bytes(root, &manifest).as_deref(), Some(bytes.as_slice()));
        assert_eq!(native_plan(root).unwrap().name, "npm test");
    }

    #[test]
    fn native_task_check_rechecks_source_after_plan_selection_before_launch() {
        let temp = Scratch::new("native-prelaunch-drift");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"exit 0"}}"#).unwrap();
        let source = root.join("source.txt");
        fs::write(&source, "original").unwrap();
        fs::create_dir(root.join("target")).unwrap();
        let marker = root.join("target/launched");
        let runner = root.join("runner.sh");
        fake(&runner, "printf launched > target/launched\nexit 0");
        let plan = Plan { name: "npm test".into(), program: runner.to_string_lossy().into_owned(), args: vec![] };

        let report = native_task_report(root, |_| {
            fs::write(&source, "modified").unwrap();
            Some(plan.clone())
        });
        assert!(!marker.exists(), "source drift must prevent the process from starting");
        assert_eq!(report["checked"], false, "{report}");
        assert!(report.get("hostObservation").is_none());
        assert!(report["reason"].as_str().unwrap().contains("source"));

        fs::write(&source, "original").unwrap();
        let report = native_task_report(root, |_| {
            std::os::unix::fs::symlink(&source, root.join("linked.txt")).unwrap();
            Some(plan.clone())
        });
        assert!(!marker.exists(), "an unsupported source scope must prevent launch");
        assert_eq!(report["checked"], false, "{report}");
        assert!(report.get("hostObservation").is_none());
        fs::remove_file(root.join("linked.txt")).unwrap();

        let report = native_task_report(root, |_| Some(plan.clone()));
        assert!(marker.exists());
        assert_eq!(report["checked"], true, "{report}");
        assert_eq!(report["hostObservation"]["passed"], true, "{report}");
        assert_eq!(report["hostObservation"]["scope"], "bounded_source_snapshot_not_full_artifact_verification");
        fs::remove_file(&marker).unwrap();
        let report = report_for_plan(root, &plan);
        assert!(marker.exists());
        assert_eq!(report["checked"], true, "{report}");
        assert_eq!(report["hostObservation"]["scope"], "manifest_only_not_artifact_verification");
    }

    #[test]
    fn the_checkout_manifests_decide_the_check() {
        let temp = Scratch::new("plan");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"vitest run"}}"#).unwrap();
        let found = plan(root).unwrap();
        assert_eq!(found.name, "npm test");
        assert_eq!(found.args, vec!["test", "--silent"]);

        // An empty or malformed test script counts as no script at all.
        fs::write(root.join("package.json"), r#"{"scripts":{"test":""}}"#).unwrap();
        assert!(plan(root).is_none());
        fs::write(root.join("package.json"), "not json").unwrap();
        assert!(plan(root).is_none());

        // A Rust checkout falls back to cargo check.
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let found = plan(root).unwrap();
        assert_eq!(found.name, "cargo check");
    }

    #[test]
    fn a_failing_check_carries_a_bounded_tail_and_a_passing_one_nothing() {
        let temp = Scratch::new("run");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"noop"}}"#).unwrap();
        let failing = root.join("npm");
        fake(&failing, "echo '  3 tests failed  ' >&2\nexit 1");
        let plan = Plan { name: "npm test".into(), program: failing.to_str().unwrap().into(), args: vec![] };
        let report = run(root, &plan).unwrap();
        assert_eq!(report["checked"], true);
        assert_eq!(report["ok"], false);
        assert_eq!(report["output"], "3 tests failed");

        fake(&failing, "echo 'all quiet on stdout'\nexit 0");
        let report = run(root, &plan).unwrap();
        assert_eq!(report["ok"], true);
        assert_eq!(report["output"], "");

        let long = "x".repeat(TAIL_BYTES + 500);
        fake(&failing, &format!("printf '%s' '{long}'\nexit 1"));
        let report = run(root, &plan).unwrap();
        assert_eq!(report["output"].as_str().unwrap().len(), TAIL_BYTES);
    }

    #[test]
    fn a_check_that_cannot_run_is_skipped_not_failed() {
        let temp = Scratch::new("spawn");
        let report = turn_report(temp.path());
        assert_eq!(report["checked"], false);
        assert!(report["reason"].as_str().unwrap().contains("no fast check"));

        let plan = Plan { name: "npm test".into(), program: "/nonexistent/pandacode-npm".into(), args: vec![] };
        let report = run(temp.path(), &plan).unwrap_err();
        assert!(report.contains("Could not start"), "{report}");
    }

    #[test]
    fn native_host_evidence_requires_real_execution_and_unchanged_manifest() {
        let temp = Scratch::new("native-host-evidence");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        let runner = root.join("fake-npm");
        let plan = Plan {
            name: "npm test".into(),
            program: runner.to_str().unwrap().into(),
            args: vec![],
        };
        fake(&runner, "echo tests passed\nexit 0");
        let passed = report_for_plan(root, &plan);
        assert_eq!(passed["checked"], true);
        assert_eq!(passed["hostObservation"]["passed"], true);
        assert_eq!(passed["hostObservation"]["provenance"], "native_host");
        assert_eq!(passed["hostObservation"]["manifestSha256"].as_str().unwrap().len(), 64);
        assert_eq!(passed["hostObservation"]["scope"], "manifest_only_not_artifact_verification");

        fake(&runner, "echo tests failed >&2\nexit 1");
        let failed = report_for_plan(root, &plan);
        assert_eq!(failed["checked"], true);
        assert_eq!(failed["hostObservation"]["passed"], false);
        assert_eq!(failed["ok"], false);

        // A script that edits the manifest after starting is not proof that
        // its original immutable input still identifies the finished check.
        fake(&runner, "echo 'changed' > package.json\nexit 0");
        let mutated = report_for_plan(root, &plan);
        assert_eq!(mutated["checked"], true);
        assert!(mutated.get("hostObservation").is_none());

        // An executable that cannot even start never receives a receipt.
        let unavailable = Plan {
            name: "cargo check".into(), program: "/nonexistent/pandacode-cargo".into(),
            args: vec![],
        };
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"example\"").unwrap();
        let missing = report_for_plan(root, &unavailable);
        assert_eq!(missing["checked"], false);
        assert!(missing.get("hostObservation").is_none());
    }

    #[test]
    fn native_task_check_requires_a_stable_bounded_source_snapshot() {
        let temp = Scratch::new("native-task-source");
        let root = temp.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        fs::write(root.join("src/app.ts"), "export const value = 1;").unwrap();
        let runner = root.join("fake-npm");
        let plan = Plan {
            name: "npm test".into(), program: runner.to_str().unwrap().into(), args: vec![],
        };
        fake(&runner,
            "if [ -f mutate-source ]; then echo 'export const value = 2;' > src/app.ts; fi\necho tests passed\nexit 0");
        let first = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(first["checked"], true);
        assert_eq!(first["hostObservation"]["passed"], true);
        assert_eq!(first["hostObservation"]["scope"],
            "bounded_source_snapshot_not_full_artifact_verification");
        let original = first["hostObservation"]["sourceSnapshotSha256"].as_str().unwrap().to_owned();
        assert_eq!(original.len(), 64);
        let repeated = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(repeated["hostObservation"]["sourceSnapshotSha256"], original);
        assert!(first["hostObservation"]["observationId"].as_str().is_some());
        assert!(repeated["hostObservation"]["observationId"].as_str().is_some());
        assert_ne!(first["hostObservation"]["observationId"], repeated["hostObservation"]["observationId"],
            "separate native executions must have distinct observation identities");

        let manifest = first["hostObservation"]["manifestSha256"].as_str().unwrap();
        validate_native_check_observation(root, "npm test", manifest, &original).unwrap();
        assert!(validate_native_check_observation(root, "cargo check", manifest, &original).is_err());
        assert!(validate_native_check_observation(root, "npm test", &"a".repeat(64), &original).is_err());
        // The completed execution cannot attest a later checkout edit.
        fs::write(root.join("src/app.ts"), "export const value = 9;").unwrap();
        assert!(validate_native_check_observation(root, "npm test", manifest, &original).is_err());
        fs::write(root.join("src/app.ts"), "export const value = 1;").unwrap();
        validate_native_check_observation(root, "npm test", manifest, &original).unwrap();

        // The process completed, but it changed what was under review.
        fs::write(root.join("mutate-source"), "yes").unwrap();
        let mutated = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(mutated["checked"], true, "{mutated}");
        assert!(mutated.get("hostObservation").is_none(),
            "a passing process cannot certify a changed source snapshot");
        fs::remove_file(root.join("mutate-source")).unwrap();
        let after_change = native_task_report(root, |_| Some(plan.clone()));
        assert_ne!(after_change["hostObservation"]["sourceSnapshotSha256"], original);

        // A symlink makes the source scope ambiguous. Reject the native
        // check before even selecting its command, without breaking the
        // ordinary manifest-declared check.
        std::os::unix::fs::symlink(root.join("src/app.ts"), root.join("src/alias.ts")).unwrap();
        let linked = native_task_report(root, |_| panic!("invalid native scope must not select a command"));
        assert_eq!(linked["checked"], false);
        assert!(linked["reason"].as_str().unwrap().contains("source scope"));
        assert!(linked.get("hostObservation").is_none());
        assert_eq!(report_for_plan(root, &plan)["hostObservation"]["scope"],
            "manifest_only_not_artifact_verification");
    }

    #[test]
    fn native_task_check_rejects_ambiguous_git_metadata_before_planning() {
        let temp = Scratch::new("native-git-scope");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        fs::write(root.join(".git"), "gitdir: elsewhere").unwrap();
        assert!(source_snapshot_sha256(root).is_some(), "linked worktree metadata is excluded");
        fs::create_dir(root.join("nested")).unwrap();
        let nested_git = root.join("nested/.git");
        for directory in [false, true] {
            if directory {
                fs::create_dir(&nested_git).unwrap();
            } else {
                fs::write(&nested_git, "gitdir: elsewhere").unwrap();
            }
            assert!(source_snapshot_sha256(root).is_none());
            let denied = native_task_report(root, |_| panic!("nested Git scope must not select a command"));
            assert_eq!(denied["checked"], false);
            assert!(denied.get("hostObservation").is_none());
            if directory {
                fs::remove_dir(&nested_git).unwrap();
            } else {
                fs::remove_file(&nested_git).unwrap();
            }
        }
        assert!(source_snapshot_sha256(root).is_some());
        fs::remove_file(root.join(".git")).unwrap();
        std::os::unix::fs::symlink(root.join("nested"), root.join(".git")).unwrap();
        assert!(source_snapshot_sha256(root).is_none());
        let denied = native_task_report(root, |_| panic!("linked Git metadata must not select a command"));
        assert_eq!(denied["checked"], false);
        assert!(denied.get("hostObservation").is_none());
    }

    #[test]
    fn native_task_check_rejects_oversized_source_before_planning() {
        let temp = Scratch::new("native-source-preflight-limit");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        fs::File::create(root.join("oversized.bin")).unwrap()
            .set_len(MAX_SOURCE_BYTES + 1).unwrap();
        let denied = native_task_report(root, |_| panic!("oversized scope must not select a command"));
        assert_eq!(denied["checked"], false);
        assert!(denied.get("hostObservation").is_none());
        fs::remove_file(root.join("oversized.bin")).unwrap();
        let runner = root.join("fake-npm");
        fake(&runner, "echo checked\nexit 0");
        let plan = Plan {
            name: "npm test".into(), program: runner.to_str().unwrap().into(), args: vec![],
        };
        let observed = native_task_report(root, |_| Some(plan));
        assert_eq!(observed["hostObservation"]["passed"], true);
    }

    #[test]
    fn native_task_check_never_certifies_changed_review_documentation() {
        let temp = Scratch::new("native-document-snapshot");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        fs::write(root.join("README.md"), "Original requirements").unwrap();
        let runner = root.join("fake-npm");
        fake(&runner,
            "if [ -f mutate-document ]; then echo 'Replaced requirements' > README.md; fi\necho checked\nexit 0");
        let plan = Plan {
            name: "npm test".into(), program: runner.to_str().unwrap().into(), args: vec![],
        };
        let original = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(original["hostObservation"]["passed"], true);
        let original_hash = original["hostObservation"]["sourceSnapshotSha256"].as_str().unwrap();
        fs::write(root.join("mutate-document"), "yes").unwrap();
        let changed = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(changed["checked"], true, "{changed}");
        assert!(changed.get("hostObservation").is_none(),
            "a changed review document must invalidate the host's bounded source receipt");
        fs::remove_file(root.join("mutate-document")).unwrap();
        let refreshed = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(refreshed["hostObservation"]["passed"], true);
        assert_ne!(refreshed["hostObservation"]["sourceSnapshotSha256"], original_hash);
    }

    #[test]
    fn native_task_check_covers_binary_and_extensionless_workspace_artifacts() {
        let temp = Scratch::new("native-artifact-snapshot");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        fs::write(root.join("LICENSE"), "original license").unwrap();
        fs::write(root.join("logo.bin"), [0_u8, 1, 2]).unwrap();
        fs::create_dir(root.join("build")).unwrap();
        fs::write(root.join("build/generated.bin"), [0_u8]).unwrap();
        let runner = root.join("fake-npm");
        fake(&runner,
            "if [ -f mutate-asset ]; then printf changed > logo.bin; fi\nif [ -f mutate-license ]; then echo changed > LICENSE; fi\necho generated > build/generated.bin\nexit 0");
        let plan = Plan {
            name: "npm test".into(), program: runner.to_str().unwrap().into(), args: vec![],
        };
        let original = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(original["hostObservation"]["passed"], true);
        let repeated = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(repeated["hostObservation"]["sourceSnapshotSha256"],
            original["hostObservation"]["sourceSnapshotSha256"]);
        fs::write(root.join("mutate-asset"), "yes").unwrap();
        let changed = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(changed["checked"], true);
        assert!(changed.get("hostObservation").is_none());
        fs::remove_file(root.join("mutate-asset")).unwrap();
        fs::write(root.join("mutate-license"), "yes").unwrap();
        let changed = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(changed["checked"], true);
        assert!(changed.get("hostObservation").is_none());
        fs::remove_file(root.join("mutate-license")).unwrap();
        let refreshed = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(refreshed["hostObservation"]["passed"], true);
        assert_ne!(refreshed["hostObservation"]["sourceSnapshotSha256"],
            original["hostObservation"]["sourceSnapshotSha256"]);
        let oversized = fs::File::create(root.join("oversized.bin")).unwrap();
        oversized.set_len(MAX_SOURCE_BYTES + 1).unwrap();
        assert!(source_snapshot_sha256(root).is_none());
    }

    #[test]
    fn native_task_check_covers_nested_source_directories_named_like_outputs() {
        let temp = Scratch::new("native-nested-source-snapshot");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        fs::create_dir(root.join("build")).unwrap();
        fs::write(root.join("build/generated.txt"), "before").unwrap();
        let nested = ["build", "dist", "target", "vendor", "coverage", "out"];
        for name in nested {
            let directory = root.join("src").join(name);
            fs::create_dir_all(&directory).unwrap();
            fs::write(directory.join("fixture.txt"), "original").unwrap();
        }
        let runner = root.join("fake-npm");
        fake(&runner, "echo generated > build/generated.txt\nexit 0");
        let plan = Plan {
            name: "npm test".into(), program: runner.to_str().unwrap().into(), args: vec![],
        };
        let first = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(first["hostObservation"]["passed"], true);
        let digest = first["hostObservation"]["sourceSnapshotSha256"].as_str().unwrap();
        let manifest = first["hostObservation"]["manifestSha256"].as_str().unwrap();
        for name in nested {
            let fixture = root.join("src").join(name).join("fixture.txt");
            fs::write(&fixture, "modified").unwrap();
            assert!(validate_native_check_observation(root, "npm test", manifest, digest).is_err(),
                "nested source under {name} must invalidate a previous receipt");
            fs::write(&fixture, "original").unwrap();
            validate_native_check_observation(root, "npm test", manifest, digest).unwrap();
        }
        // A passing process that changes a nested source file must not
        // produce a receipt, even if the directory name resembles output.
        fake(&runner, "echo changed > src/build/fixture.txt\necho generated > build/generated.txt\nexit 0");
        let changed = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(changed["checked"], true);
        assert_eq!(changed["ok"], true);
        assert!(changed.get("hostObservation").is_none());
    }

    #[test]
    fn native_task_check_covers_file_modes_and_empty_directories() {
        let temp = Scratch::new("native-source-metadata");
        let root = temp.path();
        fs::write(root.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        let fixture = root.join("fixture.sh");
        fake(&fixture, "exit 0");
        fs::create_dir(root.join("empty-fixture")).unwrap();
        let runner = root.join("fake-npm");
        fake(&runner, "echo checked\nexit 0");
        let plan = Plan {
            name: "npm test".into(), program: runner.to_str().unwrap().into(), args: vec![],
        };
        let original = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(original["hostObservation"]["passed"], true);
        let digest = original["hostObservation"]["sourceSnapshotSha256"].as_str().unwrap();
        let manifest = original["hostObservation"]["manifestSha256"].as_str().unwrap();

        // A chmod alone must invalidate a delayed receipt, even with identical bytes.
        fs::set_permissions(&fixture, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(validate_native_check_observation(root, "npm test", manifest, digest).is_err());
        fs::set_permissions(&fixture, fs::Permissions::from_mode(0o755)).unwrap();
        validate_native_check_observation(root, "npm test", manifest, digest).unwrap();

        fs::remove_dir(root.join("empty-fixture")).unwrap();
        assert!(validate_native_check_observation(root, "npm test", manifest, digest).is_err());
        fs::create_dir(root.join("empty-fixture")).unwrap();
        validate_native_check_observation(root, "npm test", manifest, digest).unwrap();

        // A successful process that changes only metadata is not a valid new observation.
        fake(&runner, "chmod 600 fixture.sh\nexit 0");
        let changed = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(changed["checked"], true);
        assert_eq!(changed["ok"], true);
        assert!(changed.get("hostObservation").is_none());

        fake(&runner, "rmdir empty-fixture\nexit 0");
        let changed = native_task_report(root, |_| Some(plan.clone()));
        assert_eq!(changed["checked"], true);
        assert_eq!(changed["ok"], true);
        assert!(changed.get("hostObservation").is_none());
    }

    #[test]
    fn native_turn_checks_deny_task_owned_child_and_leaf_sessions() {
        let temp = Scratch::new("task-owned-check-denial");
        let store = crate::storage::Store::open(&temp.path().join("state.sqlite")).unwrap();
        let project = store.add_project(temp.path()).unwrap();
        let root = store.create_session(&project.id, "codex", "default", "ask").unwrap();
        let child = store.create_session(&project.id, "codex", "default", "plan").unwrap();
        let leaf = store.create_session(&project.id, "codex", "default", "plan").unwrap();
        assert_eq!(eligible_turn_check_project(&store, &root.id).unwrap(), project.id);
        for (parent, worker, session) in [
            (&root.id, "child-coordinator", &child.id),
            (&child.id, "read-only-leaf", &leaf.id),
        ] {
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,?2,?3)",
                rusqlite::params![parent, worker, session],
            ).unwrap();
        }
        for session in [&child.id, &leaf.id] {
            let denied = eligible_turn_check_project(&store, session).unwrap_err();
            assert!(denied.contains("reviewer_policy_denied"), "{denied}");
        }
        assert_eq!(eligible_turn_check_project(&store, &root.id).unwrap(), project.id,
            "ordinary user-owned tasks retain their existing check behavior");

        // A recovered leaf loses its scheduler owner but not its historical
        // task-only identity. This durable marker must survive detachment.
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'native-council-revoked-leaf','council_revoked_leaf','{}',?1)",
            [&leaf.id],
        ).unwrap();
        store.db.execute("DELETE FROM architect_workers WHERE session_id=?1", [&leaf.id]).unwrap();
        assert!(crate::architect::parent_of(&store, &leaf.id).unwrap().is_none());
        let denied = eligible_turn_check_project(&store, &leaf.id).unwrap_err();
        assert!(denied.contains("reviewer_policy_denied"), "{denied}");
        assert_eq!(eligible_turn_check_project(&store, &root.id).unwrap(), project.id);
    }

    #[test]
    fn native_turn_checks_deny_reserved_child_without_scheduler_owner() {
        let temp = Scratch::new("reserved-child-check-denial");
        let store = crate::storage::Store::open(&temp.path().join("state.sqlite")).unwrap();
        let project = store.add_project(temp.path()).unwrap();
        let root = store.create_session(&project.id, "codex", "default", "ask").unwrap();
        let child = store.create_session(&project.id, "codex", "default", "plan").unwrap();
        let ordinary = store.create_session(&project.id, "codex", "default", "ask").unwrap();
        let queued_root = store.workspace_root(&project.id, Some(&child.id)).unwrap();
        validate_ordinary_turn_check_scope(&store, &child.id, &project.id, &queued_root).unwrap();
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'native-council-child:123:bot','council_child','{}',?2)",
            rusqlite::params![&root.id, &child.id],
        ).unwrap();
        // A missing scheduler owner cannot make a reserved child a user task.
        assert!(crate::architect::parent_of(&store, &child.id).unwrap().is_none());
        assert!(validate_ordinary_turn_check_scope(&store, &child.id, &project.id, &queued_root)
            .unwrap_err().contains("reviewer_policy_denied"));
        let denied = eligible_turn_check_project(&store, &child.id).unwrap_err();
        assert!(denied.contains("reviewer_policy_denied"), "{denied}");
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'ordinary-dispatch','dispatch','{}',?2)",
            rusqlite::params![&root.id, &ordinary.id],
        ).unwrap();
        assert_eq!(eligible_turn_check_project(&store, &root.id).unwrap(), project.id);
        assert_eq!(eligible_turn_check_project(&store, &ordinary.id).unwrap(), project.id);
    }

    #[test]
    fn native_turn_checks_deny_retained_reviewer_pin_without_scheduler_or_team() {
        let temp = Scratch::new("retained-reviewer-check-denial");
        let store = crate::storage::Store::open(&temp.path().join("state.sqlite")).unwrap();
        let project = store.add_project(temp.path()).unwrap();
        let root = store.create_session(&project.id, "codex", "default", "ask").unwrap();
        let leaf = store.create_session(&project.id, "codex", "default", "plan").unwrap();
        let ordinary = store.create_session(&project.id, "codex", "default", "ask").unwrap();
        let queued_root = store.workspace_root(&project.id, Some(&leaf.id)).unwrap();
        validate_ordinary_turn_check_scope(&store, &leaf.id, &project.id, &queued_root).unwrap();
        let grant = json!({
            "councilCycleId": format!("{}:123", root.id),
            "seatId": "review-seat",
            "nativeSessionId": &leaf.id,
            "artifactRevision": "frozen",
            "toolPolicy": "native_read_only"
        }).to_string();
        // The durable grant is deliberately the only retained ownership form.
        // Its worker_id is a logical seat, not the native session ID.
        for (kind, key) in [
            ("reviewer_authority", "native-reviewer-authority:review-seat"),
            ("dispatch", "native-reviewer-authority:review-seat"),
            ("reviewer_authority", "retained-record"),
        ] {
            store.db.execute(
                "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                 VALUES(?1,?2,?3,?4,'review-seat')",
                rusqlite::params![&root.id, key, kind, &grant],
            ).unwrap();
            assert!(crate::architect::parent_of(&store, &leaf.id).unwrap().is_none());
            assert!(crate::architect::check_manual(&store, &leaf.id).is_err());
            assert!(eligible_turn_check_project(&store, &leaf.id).unwrap_err()
                .contains("reviewer_policy_denied"));
            assert!(validate_ordinary_turn_check_scope(&store, &leaf.id, &project.id, &queued_root)
                .unwrap_err().contains("reviewer_policy_denied"));
            assert_eq!(eligible_turn_check_project(&store, &root.id).unwrap(), project.id);
            assert_eq!(eligible_turn_check_project(&store, &ordinary.id).unwrap(), project.id);
            store.db.execute(
                "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                rusqlite::params![&root.id, key],
            ).unwrap();
        }
        // Unrelated dispatch JSON or a historical unpinned grant does not
        // assign an ordinary session to a Council.
        for (kind, key, content) in [
            ("dispatch", "ordinary-dispatch", grant.as_str()),
            ("reviewer_authority", "native-reviewer-authority:legacy", r#"{"seatId":"legacy"}"#),
            ("reviewer_authority", "native-reviewer-authority:malformed", "{"),
        ] {
            store.db.execute(
                "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                 VALUES(?1,?2,?3,?4,'review-seat')",
                rusqlite::params![&root.id, key, kind, content],
            ).unwrap();
        }
        assert_eq!(eligible_turn_check_project(&store, &leaf.id).unwrap(), project.id);
        assert_eq!(eligible_turn_check_project(&store, &ordinary.id).unwrap(), project.id);
    }

    #[test]
    fn native_host_check_rejects_relinked_workspace_even_with_same_project_id() {
        let temp = Scratch::new("native-check-relink");
        let original = temp.path().join("original");
        let replacement = temp.path().join("replacement");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&replacement).unwrap();
        let store = crate::storage::Store::open(&temp.path().join("state.sqlite")).unwrap();
        let project = store.add_project(&original).unwrap();
        let root = store.create_session(&project.id, "codex", "default", "ask").unwrap();
        let checked_root = store.workspace_root(&project.id, Some(&root.id)).unwrap();
        validate_native_check_workspace(&store, &root.id, &project.id, &checked_root).unwrap();

        fs::write(original.join("package.json"), r#"{"scripts":{"test":"echo ok"}}"#).unwrap();
        let runner = original.join("fake-npm");
        fake(&runner, "echo checked\nexit 0");
        let plan = Plan {
            name: "npm test".into(),
            program: runner.to_str().unwrap().into(),
            args: vec![],
        };
        let report = native_task_report(&checked_root, |_| Some(plan));
        assert_eq!(report["hostObservation"]["passed"], true);
        assert_eq!(report["hostObservation"]["scope"],
            "bounded_source_snapshot_not_full_artifact_verification");
        let manifest = report["hostObservation"]["manifestSha256"].as_str().unwrap();
        let source = report["hostObservation"]["sourceSnapshotSha256"].as_str().unwrap();
        validate_native_check_observation(&checked_root, "npm test", manifest, source).unwrap();

        store.relink_project(&project.id, &replacement).unwrap();
        assert_eq!(eligible_turn_check_project(&store, &root.id).unwrap(), project.id);
        let error = validate_native_check_workspace(&store, &root.id, &project.id, &checked_root)
            .unwrap_err();
        assert!(error.contains("council_task_stale"), "{error}");
        assert!(validate_ordinary_turn_check_scope(&store, &root.id, &project.id, &checked_root)
            .unwrap_err().contains("council_task_stale"));

        // A fresh observation can still target the newly resolved workspace.
        let fresh = store.workspace_root(&project.id, Some(&root.id)).unwrap();
        validate_native_check_workspace(&store, &root.id, &project.id, &fresh).unwrap();
    }

    #[test]
    fn tails_cut_at_char_boundaries() {
        let text = "ж".repeat(TAIL_BYTES); // 2 bytes each, so the cut lands mid-character
        let cut = tail(&text);
        assert_eq!(cut.chars().count(), TAIL_BYTES / 2);
        assert_eq!(tail("done"), "done");
    }
}
