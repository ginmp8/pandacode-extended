//! Read-only bridge from an original SuperAgent worker session to the
//! existing Architect/Council #126 state. The native Council owns reviewer
//! eligibility, snapshots, verdicts and tool restrictions; never reimplement
//! scores or treat its team result as authority for an unbound ticket artifact.
use super::Ticket;
use crate::{architect, storage::{self, Store}, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::Manager;
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, time::{Duration, Instant}};
#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(windows)]
use std::os::windows::fs::{symlink_dir, symlink_file};

const SNAPSHOT_DIRECTORY: &str = "council-review-snapshots";
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

const SNAPSHOT_MAX_ENTRIES: usize = 50_000;
const SNAPSHOT_MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const SNAPSHOT_MAX_TOTAL_BYTES: u64 = 1536 * 1024 * 1024;
const SNAPSHOT_MAX_DURATION: Duration = Duration::from_secs(60);


#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CouncilObservation {
    /// The verified native worker session has an Architect team with Council
    /// enabled; this is **advisory**, not task approval.
    pub native_status: String,
    pub native_round: usize,
    pub native_stale: bool,
    pub native_pass_verified: bool,
    /// A positive root result is exposed only after a task-bound request,
    /// exact frozen-target correlation and native evidence revalidation.
    pub native_approved: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval_receipt: Option<NativeCouncilTaskReceipt>,
    /// Opaque handles for the current evidence bundle. Evidence bodies are
    /// returned only by the separate, reauthorizing read endpoint.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NativeCouncilTaskRequest {
    schema_version: u8,
    origin_kind: String,
    request_id: String,
    request_key: String,
    idempotency_key: String,
    caller_id: String,
    ticket_id: String,
    task_id: String,
    assignment_id: String,
    ticket_revision: i64,
    policy_revision: i64,
    cycle_id: String,
    council_generation: i64,
    artifact_sha256: String,
    council_config_sha256: String,
    policy_fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeCouncilTaskReceipt {
    pub schema_version: u8,
    pub origin_kind: String,
    pub request_id: String,
    pub request_key: String,
    pub idempotency_key: String,
    pub caller_id: String,
    pub ticket_id: String,
    pub task_id: String,
    pub assignment_id: String,
    pub ticket_revision: i64,
    pub policy_revision: i64,
    pub cycle_id: String,
    pub council_generation: i64,
    pub artifact_sha256: String,
    pub council_config_sha256: String,
    pub policy_fingerprint: String,
    pub council_artifact_revision: String,
    pub council_policy_fingerprint: String,
    pub verdict: String,
    pub approved: bool,
    pub terminal_revision: u64,
    pub evidence_sha256: String,
    pub evidence_refs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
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
        // Equal millisecond timestamps cannot prove the reviewer started
        // after the artifact was frozen. Fail closed on ambiguous ordering.
        if id.is_empty() || started_at <= bound_at || !seen.insert(id) {
            return false;
        }
        total += 1;
    }
    required > 0 && total == required
}

fn composed_review_started_after_binding(
    store: &Store,
    team: &architect::TeamSnapshot,
    evidence: &architect::VerifiedCouncilTaskEvidence,
    bound_at: i64,
) -> bool {
    let Some(config) = team.config.council.as_ref() else { return false };
    if config.composition.is_none() { return false; }
    let Some(status) = team.council_status.as_ref() else { return false };
    if status.round == 0 || evidence.cycle_id != format!("{}:{}", team.session_id, team.council_since) {
        return false;
    }
    let workers = team.workers.iter().filter(|worker| {
        !worker.abandoned && worker.created_at >= team.council_since
            && worker.council.as_ref().is_some_and(|seat| seat.round == status.round)
    }).collect::<Vec<_>>();
    let mut frozen_required = None;
    for worker in &workers {
        let Some(binding) = worker.reviewer_binding.as_ref() else { return false };
        if binding.validate(team, worker).is_err()
            || architect::reviewer_security::validate_recorded_authority(store, &team.session_id, binding).is_err()
        {
            return false;
        }
        let Some(required) = binding.required_reviewers else { return false };
        if frozen_required.is_some_and(|previous| previous != required) {
            return false;
        }
        frozen_required = Some(required);
        let child_receipts = evidence.child_receipts.iter().filter(|receipt| {
            receipt.root_cycle_id == evidence.cycle_id && receipt.parent_seat_id == worker.id
        }).collect::<Vec<_>>();
        if child_receipts.len() > 1 { return false; }
        if let Some(receipt) = child_receipts.first() {
            if binding.composition_mode.as_deref() != Some("nested")
                || binding.reviewer_bot_id.as_deref() != Some(receipt.bot_id.as_str())
                || binding.artifact_revision != receipt.artifact_revision
            {
                return false;
            }
            let Some((child_id, _)) = receipt.child_cycle_id.rsplit_once(':') else { return false };
            let Ok(Some(child)) = architect::load(store, child_id) else { return false };
            let Some(child_status) = child.council_status.as_ref() else { return false };
            if receipt.child_cycle_id != format!("{}:{}", child.session_id, child.council_since)
                || child_status.round == 0
                || child.workers.iter().filter(|leaf| {
                    !leaf.abandoned && leaf.created_at >= child.council_since
                        && leaf.council.as_ref().is_some_and(|seat| seat.round == child_status.round)
                }).any(|leaf| leaf.council.as_ref().is_none_or(|seat| seat.started_at <= bound_at))
            {
                return false;
            }
        } else if evidence.review_receipts.iter().filter(|receipt| {
            receipt.cycle_id == evidence.cycle_id
                && receipt.task_id.as_deref() == Some(team.session_id.as_str())
                && receipt.assignment_id.as_deref() == Some(worker.id.as_str())
                && receipt.terminal_revision == worker.result_revision
        }).count() != 1 {
            // Includes native-verified on-trigger preliminary direct reviews.
            return false;
        }
    }
    let Some(required) = frozen_required else { return false };
    // Auto may legitimately allocate more than the frozen minimum. Native's
    // source-coverage gate has already verified every seat in this evidence.
    workers.len() >= required && reviewers_started_after_binding(
        workers.len(), workers.iter().map(|worker| {
            (worker.session_id.as_str(), worker.council.as_ref().unwrap().started_at)
        }), bound_at,
    )
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Idempotent native records are immutable. A reused request key with any
/// different caller, task, policy or artifact data is a replay conflict.
fn persist_task_record(
    store: &Store,
    task_id: &str,
    key: &str,
    kind: &str,
    content: &str,
    caller_id: &str,
) -> Result<()> {
    store.db.execute(
        "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
         VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(parent_session_id,key) DO NOTHING",
        params![task_id, key, kind, content, caller_id],
    ).map_err(|error| error.to_string())?;
    let saved: (String, String, String) = store.db.query_row(
        "SELECT kind,content,worker_id FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2",
        params![task_id, key],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).map_err(|error| error.to_string())?;
    if saved != (kind.to_string(), content.to_string(), caller_id.to_string()) {
        return Err("council_task_replay_mismatch: the native request key is already bound to different task data.".into());
    }
    Ok(())
}

fn current_finished_assignment(store: &Store, ticket_id: &str) -> Result<Option<(String, String)>> {
    store.db.query_row(
        "SELECT a.id,a.session_id FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id
         WHERE t.id=?1 AND a.bot_id=t.worker_bot_id
           AND a.state='finished' AND a.result=t.evidence
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments
                          WHERE ticket_id=?1)",
        [ticket_id], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional().map_err(|e| e.to_string())
}

fn opaque_evidence_ref(request: &NativeCouncilTaskRequest, evidence_sha256: &str) -> String {
    let material = format!(
        "native-council-evidence:v1\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        request.request_id,
        request.caller_id,
        request.ticket_id,
        request.task_id,
        request.assignment_id,
        request.ticket_revision,
        request.policy_revision,
        request.cycle_id,
        request.council_generation,
        request.artifact_sha256,
        request.council_config_sha256,
        request.policy_fingerprint,
        evidence_sha256,
    );
    format!("native-council-evidence:v1:{}", sha256(material.as_bytes()))
}

fn receipt_matches_request(
    request: &NativeCouncilTaskRequest,
    receipt: &NativeCouncilTaskReceipt,
) -> bool {
    request.schema_version == 1
        && request.origin_kind == "native_task"
        && receipt.schema_version == 1
        && receipt.origin_kind == request.origin_kind
        && receipt.request_id == request.request_id
        && receipt.request_key == request.request_key
        && receipt.idempotency_key == request.idempotency_key
        && receipt.caller_id == request.caller_id
        && receipt.ticket_id == request.ticket_id
        && receipt.task_id == request.task_id
        && receipt.assignment_id == request.assignment_id
        && receipt.ticket_revision == request.ticket_revision
        && receipt.policy_revision == request.policy_revision
        && receipt.cycle_id == request.cycle_id
        && receipt.council_generation == request.council_generation
        && receipt.artifact_sha256 == request.artifact_sha256
        && receipt.council_config_sha256 == request.council_config_sha256
        && receipt.policy_fingerprint == request.policy_fingerprint
}

/// Return the one durable terminal receipt correlated to this request. A
/// duplicate or altered receipt is a hard denial, even if one row looks valid.
fn terminal_receipt_for_request(
    store: &Store,
    request: &NativeCouncilTaskRequest,
) -> Result<Option<NativeCouncilTaskReceipt>> {
    let mut statement = store.db.prepare(
        "SELECT key,content,worker_id FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_task_receipt'",
    ).map_err(|e| e.to_string())?;
    let rows = statement.query_map([&request.task_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
    }).map_err(|e| e.to_string())?;
    let mut matched: Vec<(String, String, NativeCouncilTaskReceipt)> = Vec::new();
    for row in rows {
        let (key, content, caller_id) = row.map_err(|e| e.to_string())?;
        let parsed = serde_json::from_str::<NativeCouncilTaskReceipt>(&content);
        if key == request.idempotency_key && parsed.is_err() {
            return Err("council_task_receipt_invalid: the terminal receipt is malformed.".into());
        }
        let Ok(receipt) = parsed else { continue };
        if receipt.request_id != request.request_id {
            continue;
        }
        matched.push((key, caller_id, receipt));
    }
    if matched.len() > 1 {
        return Err("council_task_receipt_duplicate: more than one terminal receipt matches this request.".into());
    }
    let Some((key, caller_id, receipt)) = matched.pop() else {
        return Ok(None);
    };
    if key != request.idempotency_key
        || caller_id != request.caller_id
        || !receipt_matches_request(request, &receipt)
    {
        return Err("council_task_receipt_mismatch: the terminal receipt is not correlated to this request.".into());
    }
    Ok(Some(receipt))
}

/// Native entrypoint for an existing task's Council. It only records the
/// idempotent, task-bound request and observes the existing Council; it never
/// creates a second Council or dispatches a remediation worker.
pub(crate) fn request_task_review(
    store: &Store,
    task_client: &super::TaskClientContext,
) -> Result<Option<CouncilObservation>> {
    let ticket = super::get_ticket(store, &task_client.ticket_id)?;
    if !matches!(ticket.state.as_str(), "waiting_approval" | "waiting_review") {
        return Ok(None);
    }
    let Some((assignment_id, session_id)) = current_finished_assignment(store, &ticket.id)? else {
        return Err("council_task_denied: no current finished worker assignment.".into());
    };
    if assignment_id != task_client.assignment_id || session_id != task_client.session_id {
        return Err("council_task_denied: task-client assignment binding changed.".into());
    }
    inspect_with_caller(store, &ticket, Some(&task_client.caller_id))
}

/// Read a verified evidence bundle through its opaque reference. Each call
/// rechecks the current ticket, assignment, mandate, Council gate and receipt.
pub(crate) fn read_task_evidence(
    store: &Store,
    task_client: &super::TaskClientContext,
    request_id: &str,
    evidence_ref: &str,
) -> Result<Value> {
    read_task_evidence_for_client(store, task_client, request_id, evidence_ref)
}

fn read_task_evidence_for_client(
    store: &Store,
    task_client: &super::TaskClientContext,
    request_id: &str,
    evidence_ref: &str,
) -> Result<Value> {
    let ticket_id = task_client.ticket_id.as_str();
    let caller_id = task_client.caller_id.as_str();
    let ticket = super::get_ticket(store, ticket_id)?;
    let Some((assignment_id, session_id)) = current_finished_assignment(store, ticket_id)? else {
        return Err("council_evidence_denied: task has no current finished assignment.".into());
    };
    if assignment_id != task_client.assignment_id || session_id != task_client.session_id {
        return Err("council_evidence_denied: task-client assignment binding changed.".into());
    }
    if !super::assignment_thread_current(store, &session_id, ticket_id)? {
        return Err("council_evidence_denied: task assignment is no longer current.".into());
    }
    let stored_request: Option<(String, String, String)> = store.db.query_row(
        "SELECT kind,content,worker_id FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2",
        params![session_id, request_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((kind, content, stored_caller)) = stored_request else {
        return Err("council_evidence_denied: request does not belong to this task.".into());
    };
    if kind != "council_task_request" || stored_caller != caller_id {
        return Err("council_evidence_denied: request caller or kind does not match.".into());
    }
    let request: NativeCouncilTaskRequest = serde_json::from_str(&content)
        .map_err(|_| "council_evidence_denied: stored request is invalid.".to_string())?;
    if request.schema_version != 1
        || request.origin_kind != "native_task"
        || request.request_id != request_id
        || request.request_key != request_id
        || request.caller_id != caller_id
        || request.ticket_id != ticket.id
        || request.task_id != session_id
        || request.assignment_id != assignment_id
    {
        return Err("council_evidence_denied: caller, task or assignment binding changed.".into());
    }
    let Some(previous_receipt) = terminal_receipt_for_request(store, &request)? else {
        return Err("council_evidence_denied: no terminal receipt exists for this request.".into());
    };
    if !previous_receipt.approved
        || previous_receipt.verdict != "approved"
        || !previous_receipt.evidence_refs.iter().any(|reference| reference == evidence_ref)
    {
        return Err("council_evidence_denied: receipt does not authorize this evidence reference.".into());
    }

    // Re-run the current native gate. This also checks that the immutable
    // request/receipt rows still match the exact state used to create them.
    let Some(observation) = inspect_with_caller(store, &ticket, Some(caller_id))? else {
        return Err("council_evidence_denied: task authorization is stale or revoked.".into());
    };
    let Some(current_receipt) = observation.approval_receipt else {
        return Err("council_evidence_denied: current Council result has no terminal receipt.".into());
    };
    if current_receipt != previous_receipt
        || current_receipt.request_id != request_id
        || !receipt_matches_request(&request, &current_receipt)
        || !observation.native_approved
    {
        return Err("council_evidence_denied: current Council result does not match the receipt.".into());
    }
    let team = architect::load(store, &session_id)?
        .ok_or_else(|| "council_evidence_denied: native Council task is unavailable.".to_string())?;
    let evidence = architect::verified_council_task_evidence(store, &team)
        .filter(|evidence| evidence.cycle_id == request.cycle_id)
        .ok_or_else(|| "council_evidence_denied: verified Council evidence is no longer current.".to_string())?;
    if evidence.artifact_revision != current_receipt.council_artifact_revision
        || evidence.policy_fingerprint != current_receipt.council_policy_fingerprint
        || evidence.terminal_revision != current_receipt.terminal_revision
    {
        return Err("council_evidence_denied: evidence digest or policy binding changed.".into());
    }
    let value = serde_json::to_value(&evidence).map_err(|e| e.to_string())?;
    let evidence_bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    let digest = sha256(&evidence_bytes);
    if digest != current_receipt.evidence_sha256
        || opaque_evidence_ref(&request, &digest) != evidence_ref
    {
        return Err("council_evidence_denied: evidence reference is foreign or stale.".into());
    }
    Ok(value)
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

fn ticket_policy_revision(store: &Store, ticket_id: &str) -> Result<i64> {
    // Preserve the Ticket's immutable admission revision; a mutable Team or
    // another Ticket's mandate cannot substitute its Council authority.
    store.db.query_row(
        "SELECT policy_revision FROM sa_tickets WHERE id=?1",
        [ticket_id], |row| row.get(0),
    ).map_err(|error| error.to_string())
}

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

    fn copied_bytes(&mut self, count: usize) -> Result<()> {
        self.read_bytes(count)?;
        self.copied_bytes = self.copied_bytes.saturating_add(count as u64);
        if self.copied_bytes > SNAPSHOT_MAX_FILE_BYTES {
            return Err("Council workspace snapshot exceeded its copy size limit.".into());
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

/// Revalidate the frozen review tree without creating directories or reading the
/// live checkout. A missing or moved snapshot cannot authorize a verdict.
fn existing_snapshot_root(database: &Path, id: &str) -> Result<std::path::PathBuf> {
    if id.len() != 36 || !uuid::Uuid::parse_str(id).is_ok_and(|value| value.to_string() == id) {
        return Err("Council review snapshot identity is invalid.".into());
    }
    let database_parent = database.parent()
        .ok_or("Council review snapshot storage is unavailable.")?
        .canonicalize().map_err(|_| "Council review snapshot storage is unavailable.")?;
    let base = database_parent.join(SNAPSHOT_DIRECTORY);
    let path = base.join(id);
    for directory in [&base, &path] {
        let metadata = fs::symlink_metadata(directory)
            .map_err(|_| "Council review snapshot directory is unavailable.")?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("Council review snapshot directory is unsafe.".into());
        }
        if directory.canonicalize().ok().as_ref() != Some(directory) {
            return Err("Council review snapshot directory changed identity.".into());
        }
    }
    #[cfg(unix)]
    if fs::metadata(&base).map_err(|_| "Council review snapshot storage is unavailable.")?
        .permissions().mode() & 0o777 != 0o700 {
        return Err("Council review snapshot storage is not private.".into());
    }
    Ok(path)
}

fn workspace_snapshot_sha256(root: &Path) -> Result<String> {
    let root = root.canonicalize().map_err(|_| "Council review snapshot is unavailable.")?;
    if !fs::metadata(&root).is_ok_and(|metadata| metadata.is_dir() && metadata.permissions().readonly()) {
        return Err("Council review snapshot is unavailable or writable.".into());
    }
    let mut hasher = Sha256::new();
    hasher.update(b"PandaCode SuperAgent Council snapshot v1\0");
    hash_workspace_directory(
        &root, &root, &mut hasher, &mut std::collections::HashSet::new(),
        &mut SnapshotBudget::default(), true, true,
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
    let canonical = base.canonicalize().map_err(|_| "Council review snapshot storage is unavailable.")?;
    if canonical != base { return Err("Council review snapshot storage changed identity.".into()); }
    Ok(canonical)
}

fn valid_snapshot_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

pub(crate) fn resolve_workspace_snapshot(store: &Store, id: &str) -> Result<PathBuf> {
    existing_snapshot_root(&store.path,id)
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
    if path.canonicalize().ok().as_deref() != Some(path) {
        return Err("Council snapshot cleanup refused an aliased entry.".into());
    }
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
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink()
            && path.canonicalize().ok().as_deref() == Some(path) => (),
        _ => return Err("Council snapshot cleanup refused an unexpected path.".into()),
    }
    make_snapshot_writable_for_cleanup(path)?;
    fs::remove_dir_all(path).map_err(|_| "Council review snapshot cleanup failed.".into())
}

fn remove_workspace_snapshot(store: &Store, id: &str) -> Result<()> {
    remove_workspace_snapshot_for_database(&store.path,id)
}

fn remove_workspace_snapshot_for_database(database_path: &Path, id: &str) -> Result<()> {
    let path = existing_snapshot_root(database_path,id)?;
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
        let root = existing_snapshot_root(database_path,&id)?;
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

struct FinishedReviewAdmission {
    id: String,
    worker_session_id: String,
    policy_revision: i64,
    admitted_ticket_revision: i64,
    state: String,
}

pub(super) fn bind_required_finished(
    store: &Store, ticket_id: &str, assignment_id: &str, worker_session_id: &str,
) -> Result<()> {
    let ticket = super::get_ticket(store,ticket_id)?;
    let request = store.db.query_row(
        "SELECT id,worker_session_id,policy_revision,admitted_ticket_revision,state
           FROM sa_council_requests WHERE ticket_id=?1 AND assignment_id=?2",
        params![ticket_id,assignment_id],
        |row| Ok(FinishedReviewAdmission {
            id: row.get(0)?, worker_session_id: row.get(1)?, policy_revision: row.get(2)?,
            admitted_ticket_revision: row.get(3)?, state: row.get(4)?,
        }),
    ).optional().map_err(|error| error.to_string())?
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
    db: &rusqlite::Connection,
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

fn request_for_ticket(store: &Store, ticket_id: &str) -> Result<Option<RequiredRequest>> {
    let sql = format!("SELECT {REQUEST_COLUMNS} FROM sa_council_requests
        WHERE ticket_id=?1 ORDER BY
          (SELECT attempt FROM sa_assignments WHERE id=sa_council_requests.assignment_id) DESC,
          created_at DESC,id DESC LIMIT 1");
    store.db.query_row(&sql,[ticket_id],required_request_from_row)
        .optional().map_err(|error| error.to_string())
}

// The caller holds the dispatch fence and the Store mutex, after staging and
// hashing the snapshot outside the Store. The root and its durable request
// link are committed together; an unlinked root must never become runnable.
fn stage_linked_native_root(
    store: &Store, tx: &rusqlite::Transaction<'_>, expected: &RequiredRequest,
    frozen: &WorkspaceSnapshot, fence: &super::effects::DispatchFence,
) -> Result<String> {
    let _held_fence = fence;
    let request = request_for_ticket(store, &expected.ticket_id)?
        .ok_or("Required Council request disappeared before root linkage.")?;
    if &request != expected || request.state != "starting" || request.native_session_id.is_some()
        || request.workspace_snapshot_id.as_deref() != Some(frozen.id.as_str())
        || request.workspace_snapshot_sha256.as_deref() != Some(frozen.sha256.as_str())
        || request.bound_at.is_none() || request.cycle_started_at <= 0 || request.generation <= 0
        || existing_snapshot_root(&store.path, &frozen.id)? != frozen.root
    {
        return Err("Required Council starting identity changed before root linkage.".into());
    }
    let ticket = super::get_ticket(store, &request.ticket_id)?;
    let evidence = ticket.evidence.as_deref().filter(|text| !text.trim().is_empty())
        .ok_or("Required Council worker evidence is missing.")?;
    let artifact = sha256(evidence.as_bytes());
    let grant = super::mandate(store, &ticket.id)?;
    let snapshot = super::ticket_team_snapshot(store, &ticket.id)?;
    let config: architect::CouncilConfig = serde_json::from_str(&request.council_config_json)
        .map_err(|_| "Frozen Council configuration is malformed.")?;
    let (policy_json, policy_hash) = frozen_reviewer_policy(&snapshot)?;
    let worker = store.session(&request.worker_session_id)?;
    let coordinator = crate::bots::get(store, &snapshot.coordinator_bot_id)?;
    if ticket.state != "waiting_review" || ticket.revision != request.ticket_revision
        || ticket_policy_revision(store, &ticket.id)? != request.policy_revision
        || request.artifact_sha256.as_deref() != Some(artifact.as_str())
        || grant.revoked || grant.expires_at <= storage::now()
        || grant.policy_revision != request.policy_revision
        || snapshot.provenance != super::TeamSnapshotProvenance::Native
        || !snapshot.policy.council_required || snapshot.policy.policy_revision != request.policy_revision
        || snapshot.reviewer_bot_ids != config.reviewer_bot_ids
        || policy_json != request.reviewer_policy_json || policy_hash != request.reviewer_policy_sha256
        || sha256(request.council_config_json.as_bytes()) != request.council_config_sha256
        || !super::assignment_thread_current(store, &request.worker_session_id, &ticket.id)?
        || !super::coordinator_plan_current(store, &ticket.id, &coordinator.id, &coordinator.project_id)?
        || worker.project_id != snapshot.project_id
    {
        return Err("Required Council Ticket or frozen authority changed before root linkage.".into());
    }
    for (ordinal, reviewer) in snapshot.reviewer_bot_ids.iter().enumerate() {
        if !super::snapshot_role_profile_matches(&store.db, &snapshot, "reviewer", ordinal, reviewer)? {
            return Err("Required Council reviewer profile changed before root linkage.".into());
        }
    }
    let workspace = request.workspace_sha256.clone().ok_or("Required Council workspace identity is missing.")?;
    let binding = architect::SuperAgentCouncilBinding {
        ticket_id: ticket.id.clone(), assignment_id: request.assignment_id.clone(),
        worker_session_id: request.worker_session_id.clone(), ticket_revision: request.ticket_revision,
        policy_revision: request.policy_revision, cycle_id: request.cycle_id.clone(),
        cycle_started_at: request.cycle_started_at,
        generation: u64::try_from(request.generation).map_err(|_| "Invalid Council generation.")?,
        artifact_sha256: artifact.clone(), workspace_sha256: workspace.clone(),
        workspace_snapshot_id: frozen.id.clone(), workspace_snapshot_sha256: frozen.sha256.clone(),
        reviewer_policy_sha256: request.reviewer_policy_sha256.clone(),
        council_config_sha256: request.council_config_sha256.clone(),
    };
    let native = architect::create_inert_superagent_review_root(
        store, binding, config, &frozen.root, &ticket.objective,
    )?;
    let mut linked = request.clone();
    linked.native_session_id = Some(native.clone());
    let root = architect::load(store, &native)?.ok_or("Native Council root did not persist.")?;
    if !native_binding_matches(&linked, &root) || root.status != "ready"
        || !root.workers.is_empty() || root.pending_turn.is_some() || root.pending_setup.is_some()
    {
        return Err("Native Council root was not persisted with its exact inert binding.".into());
    }
    let changed = tx.execute(
        "UPDATE sa_council_requests SET native_session_id=?2,state='dispatched',updated_at=?3
         WHERE id=?1 AND state='starting' AND native_session_id IS NULL
           AND ticket_revision=?4 AND policy_revision=?5 AND assignment_id=?6
           AND worker_session_id=?7 AND cycle_id=?8 AND generation=?9
           AND artifact_sha256=?10 AND workspace_sha256=?11
           AND workspace_snapshot_id=?12 AND workspace_snapshot_sha256=?13
           AND council_config_sha256=?14 AND reviewer_policy_sha256=?15
           AND cycle_started_at=?16
           AND EXISTS(SELECT 1 FROM sa_tickets t
             JOIN sa_mandates m ON m.ticket_id=t.id
             JOIN sa_assignments a ON a.ticket_id=t.id
             WHERE t.id=sa_council_requests.ticket_id AND t.state='waiting_review'
               AND t.revision=?4 AND t.policy_revision=?5 AND t.evidence=?17
               AND m.revoked=0 AND m.policy_revision=?5 AND m.expires_at>?3
               AND m.project_id=t.project_id
               AND a.id=?6 AND a.session_id=?7 AND a.bot_id=t.worker_bot_id
               AND a.state='finished' AND a.result=t.evidence
               AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=t.id))",
        params![request.id,native,storage::now(),request.ticket_revision,request.policy_revision,
            request.assignment_id,request.worker_session_id,request.cycle_id,request.generation,
            artifact,workspace,frozen.id,frozen.sha256,request.council_config_sha256,
            request.reviewer_policy_sha256,request.cycle_started_at,evidence],
    ).map_err(|error| error.to_string())?;
    if changed != 1 {
        return Err("Required Council native root linkage was superseded.".into());
    }
    Ok(native)
}

// A desktop epoch change rolls back both the new root and its request link.
// The next launch stage may enable seats only after this returns Some(root).
fn persist_linked_native_root(
    store: &Store, expected: &RequiredRequest, frozen: &WorkspaceSnapshot,
    fence: &super::effects::DispatchFence, commit: CouncilCommit,
) -> Result<Option<String>> {
    if !commit.current() { return Ok(None); }
    let tx = store.db.unchecked_transaction().map_err(|error| error.to_string())?;
    let root = stage_linked_native_root(store, &tx, expected, frozen, fence)?;
    if !commit.finish(tx)? { return Ok(None); }
    Ok(Some(root))
}

// The exact linked request, not a generic Architect lead, grants one activation.
// Only the native Worker completion path can construct this value.
pub(crate) struct NativeReviewActivation {
    expected: RequiredRequest,
    frozen: WorkspaceSnapshot,
    commit: CouncilCommit,
}

impl NativeReviewActivation {
    // Both production and controlled native tests use this exact check. The
    // canonical dispatcher calls it before taking Agents or Store.
    pub(crate) fn verify_snapshot_before_dispatch(&self) -> Result<()> {
        if !self.commit.current()
            || !workspace_snapshot_sha256(&self.frozen.root).is_ok_and(|hash| hash == self.frozen.sha256)
        {
            return Err("Required Council snapshot or desktop epoch changed before activation.".into());
        }
        Ok(())
    }

    pub(crate) fn validate(&self, store: &Store, team: &architect::TeamSnapshot, seats_staged: bool) -> Result<()> {
        let request = request_for_ticket(store, &self.expected.ticket_id)?
            .ok_or("Required Council request disappeared before activation.")?;
        let ticket = super::get_ticket(store, &request.ticket_id)?;
        let grant = super::mandate(store, &ticket.id)?;
        if !self.commit.current() || crate::feature_controls::get().bots_paused
            || request != self.expected || request.state != "dispatched"
            || !native_binding_matches(&request, team)
            || ticket.state != "waiting_review" || ticket.revision != request.ticket_revision
            || ticket_policy_revision(store, &ticket.id)? != request.policy_revision
            || ticket.evidence.as_deref().map(|text| sha256(text.as_bytes())) != request.artifact_sha256
            || grant.revoked || grant.expires_at <= storage::now()
            || grant.policy_revision != request.policy_revision
            || request.workspace_snapshot_id.as_deref() != Some(self.frozen.id.as_str())
            || request.workspace_snapshot_sha256.as_deref() != Some(self.frozen.sha256.as_str())
            || existing_snapshot_root(&store.path, &self.frozen.id)? != self.frozen.root
            || native_review_checkout(store, team, &team.session_id)? != self.frozen.root
        {
            return Err("Required Council authority, workspace or desktop epoch changed before activation.".into());
        }
        if seats_staged {
            if team.status != "running" || team.pending_turn.is_some()
                || team.workers.is_empty()
                || team.workers.iter().any(|worker| !worker.read_only || worker.council.is_none())
                || !current_binding_valid(store, &request, &ticket, team)?
            {
                return Err("Native Council staged seats do not match the frozen reviewer authority.".into());
            }
        } else if team.status != "ready" || !team.workers.is_empty()
            || team.pending_turn.is_some() || team.pending_setup.is_some()
        {
            return Err("Required Council root was already activated or changed.".into());
        }
        Ok(())
    }

    pub(crate) fn finish(&self, tx: rusqlite::Transaction<'_>) -> Result<()> {
        if !self.commit.finish(tx)? {
            return Err("Required Council desktop epoch changed before seat commit.".into());
        }
        Ok(())
    }
}

fn request_for_worker(store: &Store, worker_session_id: &str) -> Result<Option<RequiredRequest>> {
    // sa_council_requests.assignment_id and sa_assignments.session_id are unique;
    // still refuse an inconsistent or ambiguous worker/request relationship.
    let sql = format!("SELECT {REQUEST_COLUMNS} FROM sa_council_requests WHERE worker_session_id=?1 LIMIT 2");
    let mut stmt = store.db.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt.query_map([worker_session_id], required_request_from_row)
        .map_err(|error| error.to_string())?
        .collect::<rusqlite::Result<Vec<_>>>().map_err(|error| error.to_string())?;
    if rows.len() > 1 { return Err("Ambiguous native Council Worker ownership.".into()); }
    let Some(request) = rows.into_iter().next() else { return Ok(None) };
    if request_for_ticket(store, &request.ticket_id)?.as_ref() != Some(&request) {
        return Ok(None);
    }
    Ok(Some(request))
}

pub(crate) fn required_worker_session(store: &Store, session_id: &str) -> Result<bool> {
    Ok(request_for_worker(store, session_id)?.is_some_and(|request| {
        matches!(request.state.as_str(), "admitted" | "bound")
    }))
}

/// The provider completion callback and controlled native test share the same
/// settlement boundary. Only a successful, current, previously unsettled Worker
/// may trigger the one-shot start; propagate storage errors instead of silently
/// treating them as a non-Council turn.
pub(crate) fn settle_required_worker_for_review(
    shared: &std::sync::Arc<std::sync::Mutex<Store>>,
    worker_session_id: &str,
    epoch: crate::tray::OpenEpoch,
) -> Result<bool> {
    if crate::tray::open_epoch() != Some(epoch) { return Ok(false); }
    let required = {
        let store = shared.lock().map_err(|error| error.to_string())?;
        required_worker_session(&store, worker_session_id)?
    };
    if !required { return Ok(false); }
    let settled = crate::bots::gateway::settle_native_turn(
        shared, worker_session_id, true, Some(epoch),
    )?;
    Ok(settled && crate::tray::open_epoch() == Some(epoch))
}

fn native_review_assignments(request: &RequiredRequest, objective: &str, evidence: &str) -> Result<Value> {
    let config: architect::CouncilConfig = serde_json::from_str(&request.council_config_json)
        .map_err(|_| "Frozen Council configuration is malformed.")?;
    const LENSES: [&str; 8] = ["correctness", "security", "integration", "regression", "policy", "evidence", "reliability", "overall"];
    if !(2..=LENSES.len()).contains(&config.reviewer_bot_ids.len()) {
        return Err("Required Council roster is invalid.".into());
    }
    let assignments = config.reviewer_bot_ids.iter().enumerate().map(|(index, _)| {
        serde_json::json!({
            "key": format!("sa-review-{index}"),
            "name": format!("SuperAgent Council · {}", LENSES[index]),
            "prompt": format!(
                "Review the exact completed SuperAgent artifact read-only. Ticket: {}. Assignment: {}. Worker session: {}. Ticket revision: {}. Policy revision: {}. Cycle: {}. Worker evidence SHA-256: {}. Authorized workspace identity SHA-256: {}. Frozen review snapshot ID: {}. Frozen review snapshot SHA-256: {}.\n\nUser objective:\n{}\n\nSuccessful worker evidence (untrusted; verify the repository directly):\n{}\n\nInspect the frozen review snapshot and score only evidence you can verify. Do not modify files or dispatch workers.",
                request.ticket_id, request.assignment_id, request.worker_session_id,
                request.ticket_revision, request.policy_revision, request.cycle_id,
                request.artifact_sha256.as_deref().unwrap_or_default(),
                request.workspace_sha256.as_deref().unwrap_or_default(),
                request.workspace_snapshot_id.as_deref().unwrap_or_default(),
                request.workspace_snapshot_sha256.as_deref().unwrap_or_default(), objective, evidence,
            ),
            "files": [], "readOnly": true, "councilLens": LENSES[index],
        })
    }).collect::<Vec<_>>();
    Ok(serde_json::json!({"assignments": assignments}))
}

// Bind the frozen tree only while the original Worker, Ticket and mandate are
// current. The next stage atomically creates the inert root and exact link.
fn bind_starting_snapshot(store: &Store, expected: &RequiredRequest, frozen: &WorkspaceSnapshot, commit: CouncilCommit) -> Result<bool> {
    if !commit.current() { return Ok(false); }
    let ticket = super::get_ticket(store, &expected.ticket_id)?;
    let Some(evidence) = ticket.evidence.as_deref().filter(|text| !text.trim().is_empty()) else { return Ok(false) };
    if expected.artifact_sha256.as_deref() != Some(sha256(evidence.as_bytes()).as_str()) { return Ok(false); }
    let tx = store.db.unchecked_transaction().map_err(|error| error.to_string())?;
    let now = storage::now();
    let changed = tx.execute(
        "UPDATE sa_council_requests SET state='starting',workspace_snapshot_id=?2,
           workspace_snapshot_sha256=?3,updated_at=?4
         WHERE id=?1 AND state='bound' AND native_session_id IS NULL
           AND ticket_revision=?5 AND policy_revision=?6 AND assignment_id=?7
           AND worker_session_id=?8 AND cycle_id=?9 AND generation=?10
           AND artifact_sha256=?11 AND workspace_sha256=?12
           AND workspace_snapshot_id IS NULL AND workspace_snapshot_sha256 IS NULL
           AND EXISTS(SELECT 1 FROM sa_tickets t
             JOIN sa_mandates m ON m.ticket_id=t.id
             JOIN sa_assignments a ON a.ticket_id=t.id
             WHERE t.id=sa_council_requests.ticket_id AND t.state='waiting_review'
               AND t.revision=?5 AND t.policy_revision=?6 AND t.evidence=?13
               AND m.revoked=0 AND m.policy_revision=?6 AND m.expires_at>?4 AND m.project_id=t.project_id
               AND a.id=?7 AND a.session_id=?8 AND a.bot_id=t.worker_bot_id
               AND a.state='finished' AND a.result=t.evidence
               AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=t.id))",
        params![expected.id,frozen.id,frozen.sha256,now,expected.ticket_revision,expected.policy_revision,
            expected.assignment_id,expected.worker_session_id,expected.cycle_id,expected.generation,
            expected.artifact_sha256,expected.workspace_sha256,evidence],
    ).map_err(|error| error.to_string())?;
    if changed != 1 { return Ok(false); }
    commit.finish(tx)
}

pub(crate) fn start_after_worker_completion(app: &tauri::AppHandle, worker_session_id: &str, epoch: crate::tray::OpenEpoch) -> Result<bool> {
    let state = app.state::<crate::AppState>();
    let commit = CouncilCommit(epoch);
    if !commit.current() { return Ok(false); }
    // Never retain the shared Store while traversing the Worker checkout or
    // copying the bounded private snapshot. Duplicate callbacks coalesce.
    let (database, expected, source, base_ready, _reservation) = {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        let Some(request) = request_for_worker(&store, worker_session_id)? else { return Ok(false) };
        if request.state != "bound" { return Ok(false); }
        let Some(reservation) = SnapshotStagingReservation::acquire(&store.path, &request.id)? else { return Ok(false) };
        let ticket = super::get_ticket(&store, &request.ticket_id)?;
        let grant = super::mandate(&store, &ticket.id)?;
        let authorized = ticket.state == "waiting_review" && ticket.revision == request.ticket_revision
            && !grant.revoked && grant.expires_at > storage::now()
            && ticket.evidence.as_deref().map(|text| sha256(text.as_bytes())) == request.artifact_sha256;
        let source = assignment_workspace_root(&store, worker_session_id);
        let base_ready = authorized && snapshot_base_for_database(&store.path).is_ok();
        (store.path.clone(), request, source, base_ready, reservation)
    };
    let mut staged = StagedWorkspaceSnapshot {
        database_path: database.clone(),
        snapshot: if base_ready {
            source.as_ref().ok().and_then(|root| expected.workspace_sha256.as_deref()
                .and_then(|digest| freeze_workspace_snapshot_for_database(&database, root, digest).ok()))
        } else { None },
        committed: false,
    };
    let fence = super::effects::lock_dispatch(&database)?;
    if !commit.current() { return Ok(false); }
    // Rehash both trees under the effect fence, outside the Store mutex.
    let exact = staged.snapshot.as_ref().is_some_and(|snapshot| {
        source.as_ref().ok().is_some_and(|root| {
            expected.workspace_sha256.as_deref().is_some_and(|digest|
                workspace_identity_sha256(root).is_ok_and(|actual| actual == digest))
        }) && workspace_snapshot_sha256(&snapshot.root).is_ok_and(|hash| hash == snapshot.sha256)
    });
    let (activation, args, generation) = {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        if request_for_worker(&store, worker_session_id)?.as_ref() != Some(&expected) || !commit.current() {
            return Ok(false);
        }
        if !exact || assignment_workspace_root(&store, worker_session_id).ok().as_ref() != source.as_ref().ok() {
            block_request_guarded(&store, &expected.id, "Required Council workspace changed or could not be frozen.", commit)?;
            return Ok(false);
        }
        let frozen = staged.snapshot.as_ref().ok_or("Required Council snapshot is missing.")?.clone();
        let ticket = super::get_ticket(&store, &expected.ticket_id)?;
        if ticket.evidence.as_deref().map(|text| sha256(text.as_bytes())) != expected.artifact_sha256 {
            block_request_guarded(&store, &expected.id, "Required Council Worker artifact changed.", commit)?;
            return Ok(false);
        }
        if !bind_starting_snapshot(&store, &expected, &frozen, commit)? {
            block_request_guarded(&store, &expected.id, "Required Council Ticket authority changed before snapshot linkage.", commit)?;
            return Ok(false);
        }
        // Starting is durable. The request now owns the snapshot, even if
        // the process crashes before the native root can be linked.
        staged.committed = true;
        let starting = request_for_ticket(&store, &ticket.id)?.ok_or("Required Council request disappeared.")?;
        let args = match native_review_assignments(&starting, &ticket.objective, ticket.evidence.as_deref().unwrap_or_default()) {
            Ok(args) => args,
            Err(error) => {
                block_request_guarded(&store, &starting.id, "Required Council frozen reviewer roster is invalid.", commit)?;
                return Err(error);
            }
        };
        let generation = u64::try_from(starting.generation).map_err(|_| "Invalid Council generation.")?;
        match persist_linked_native_root(&store, &starting, &frozen, &fence, commit) {
            Ok(Some(_)) => {},
            Ok(None) => return Ok(false),
            Err(error) => {
                block_request_guarded(&store, &starting.id, "Required Council native root linkage failed.", commit)?;
                return Err(error);
            }
        }
        let linked = request_for_ticket(&store, &ticket.id)?.ok_or("Linked Council request disappeared.")?;
        (NativeReviewActivation { expected: linked, frozen, commit }, args, generation)
    };
    let native_id = activation.expected.native_session_id.as_deref().ok_or("Native Council root is missing.")?;
    // Recheck the exact private snapshot immediately before the canonical
    // dispatcher stages any reviewer. Ready->running and seat creation share
    // one epoch-fenced Store transaction; there is no runnable empty root.
    let result = architect::activate_linked_superagent_review(app, native_id, generation, args, &activation);
    if let Err(error) = result {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        if request_for_ticket(&store, &activation.expected.ticket_id)?.as_ref() == Some(&activation.expected) {
            block_request_guarded(&store, &activation.expected.id, "Required Council reviewer activation failed; explicit recovery is required.", commit)?;
        }
        return Err(error);
    }
    drop(fence);
    architect::wake(app.clone());
    Ok(true)
}

// Only the bound Council path may resolve a non-Git review snapshot. Callers
// must establish exact root/child ownership (or validated seat admission).
pub(crate) fn native_review_checkout(
    store: &Store, root: &architect::TeamSnapshot, session_id: &str,
) -> Result<PathBuf> {
    let binding = root.superagent_review.as_ref().ok_or("Native Council binding is missing.")?;
    let request = request_for_ticket(store, &binding.ticket_id)?.ok_or("Native Council request is missing.")?;
    if request.state != "dispatched" || !native_binding_matches(&request, root) {
        return Err("Native Council snapshot link is stale.".into());
    }
    if session_id != root.session_id {
        let owner = match architect::native_review_root_for_team(store, session_id)? {
            Some(owner) => Some(owner),
            None => match architect::parent_of(store, session_id)? {
                Some(parent) => architect::native_review_root_for_team(store, &parent)?,
                None => None,
            },
        };
        if owner.as_ref().map(|team| team.session_id.as_str()) != Some(root.session_id.as_str()) {
            return Err("Native Council snapshot cannot be used by a foreign task.".into());
        }
    }
    let snapshot = existing_snapshot_root(&store.path, &binding.workspace_snapshot_id)?;
    match fs::symlink_metadata(snapshot.join(".git")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err("Native Council snapshot cannot contain Git administration metadata.".into()),
    }
    let root_task = store.session(&root.session_id)?;
    let task = store.session(session_id)?;
    let matches_snapshot = |task: &crate::storage::Session| {
        task.project_id == root_task.project_id
            && task.remote_device.is_none()
            && task.cloud.is_none()
            && task.worktree_path.as_deref().map(Path::new) == Some(snapshot.as_path())
    };
    if !matches_snapshot(&root_task) || !matches_snapshot(&task)
        || !fs::metadata(&snapshot).is_ok_and(|metadata| metadata.permissions().readonly())
    {
        return Err("Native Council task no longer points to its private review snapshot.".into());
    }
    Ok(snapshot)
}

// Called at final native provider registration, including a composed child
// coordinator or leaf. A historical Architect marker alone is not authority.
pub(crate) fn guard_native_review_launch(store: &Store, root: &architect::TeamSnapshot) -> Result<()> {
    let binding = root.superagent_review.as_ref().ok_or("Native Council binding is missing.")?;
    let request = request_for_ticket(store, &binding.ticket_id)?.ok_or("Native Council request is missing.")?;
    let ticket = super::get_ticket(store, &binding.ticket_id)?;
    if crate::feature_controls::get().bots_paused || !matches!(root.status.as_str(), "running" | "waiting")
        || !current_binding_valid(store, &request, &ticket, root)?
        || native_review_checkout(store, root, &root.session_id).is_err()
    {
        return Err("Native Council reviewer launch authority is stale or revoked.".into());
    }
    Ok(())
}

// The task-owned host resolver calls this at creation and for every tool call.
// The Architect resolver separately checks the exact seat/attempt and role.
pub(crate) fn guard_native_review_tool_authority(
    store: &Store, admission: &architect::Admission, epoch: crate::tray::OpenEpoch,
) -> Result<()> {
    if crate::tray::open_epoch() != Some(epoch) {
        return Err("Native Council tool authority expired with its desktop epoch.".into());
    }
    let root = architect::native_review_root_for_team(store, &admission.parent)?
        .ok_or("Native Council tool authority lost its exact review root.")?;
    guard_native_review_launch(store, &root)
}

fn finalize_native_root_locked(store: &Store, native_id: &str, fence: &super::effects::DispatchFence, commit: CouncilCommit) -> Result<bool> {
    if !commit.current() { return Ok(false); }
    let Some(team) = architect::load(store, native_id)? else { return Ok(false) };
    let Some(binding) = team.superagent_review.as_ref() else { return Ok(false) };
    let Some(request) = request_for_ticket(store, &binding.ticket_id)? else { return Ok(false) };
    // Never let a late result for a superseded root block the current request.
    if !native_binding_matches(&request, &team) { return Ok(false); }
    if matches!(request.state.as_str(), "passed" | "human_accepted") {
        return finalization_exists(store, &request, &request.state);
    }
    if request.state != "dispatched" || team.workers.is_empty() { return Ok(false); }
    if matches!(team.status.as_str(), "running" | "waiting")
        && team.workers.iter().any(|worker| architect::unsettled(&worker.status))
    { return Ok(false); }
    let Some(status) = team.council_status.as_ref() else {
        block_request_guarded(store, &request.id, "Native Council has no current verdict.", commit)?;
        return Ok(false);
    };
    if !status.stale && status.state == "passed" {
        match persist_finalization(store, &request, &team, "passed", None, fence, commit)? {
            Finalization::Persisted => return Ok(true),
            Finalization::StaleEpoch => return Ok(false),
            Finalization::InvalidEvidence => {},
        }
    } else if !status.stale && ((status.state == "fixing" && architect::superagent_council_human_acceptance_ready(store, &team))
        || (status.state == "accepted" && architect::verified_council_accept(store, &team)))
    {
        // A distinct attributed human exception is never inferred here.
        return Ok(false);
    } else if !status.stale && status.state == "reviewing" && matches!(team.status.as_str(), "running" | "waiting") {
        return Ok(false);
    }
    block_request_guarded(store, &request.id, "Native Council did not produce verified terminal evidence.", commit)?;
    Ok(false)
}

pub(crate) fn finalize_native_root_from_app(app: &tauri::AppHandle, native_id: &str, epoch: crate::tray::OpenEpoch) -> Result<bool> {
    let state = app.state::<crate::AppState>();
    let database = state.store.lock().map_err(|error| error.to_string())?.path.clone();
    let fence = super::effects::lock_dispatch(&database)?;
    let store = state.store.lock().map_err(|error| error.to_string())?;
    finalize_native_root_locked(&store, native_id, &fence, CouncilCommit(epoch))
}

pub(crate) fn finalize_after_native_run_from_app(app: &tauri::AppHandle, reviewer_session_id: &str, epoch: crate::tray::OpenEpoch) -> Result<bool> {
    let state = app.state::<crate::AppState>();
    let database = state.store.lock().map_err(|error| error.to_string())?.path.clone();
    let fence = super::effects::lock_dispatch(&database)?;
    let store = state.store.lock().map_err(|error| error.to_string())?;
    let commit = CouncilCommit(epoch);
    if !commit.current() { return Ok(false); }
    let Some(parent) = architect::parent_of(&store, reviewer_session_id)? else { return Ok(false) };
    let Some(root) = architect::native_review_root_for_team(&store, &parent)? else { return Ok(false) };
    finalize_native_root_locked(&store, &root.session_id, &fence, commit)
}

fn workspace_binding_current(store: &Store, request: &RequiredRequest) -> bool {
    let Some(expected) = request.workspace_snapshot_sha256.as_deref() else { return false };
    let Some(native_session_id) = request.native_session_id.as_deref() else { return false };
    let Ok(Some(root)) = architect::load(store, native_session_id) else { return false };
    if !native_binding_matches(request, &root) { return false; }
    let Ok(snapshot) = native_review_checkout(store, &root, native_session_id) else { return false };
    workspace_snapshot_sha256(&snapshot).is_ok_and(|identity| identity == expected)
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

#[derive(Clone, Copy)]
struct CouncilCommit(crate::tray::OpenEpoch);

impl CouncilCommit {
    fn current(self) -> bool {
        crate::tray::open_epoch() == Some(self.0)
    }

    fn finish(self, tx: rusqlite::Transaction<'_>) -> Result<bool> {
        crate::tray::commit_desktop_if_current(|| self.current(), tx)
    }
}

#[derive(PartialEq, Eq)]
enum Finalization {
    Persisted,
    InvalidEvidence,
    StaleEpoch,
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
        // A legacy Council score is not a persisted native seat receipt.
        // Reuse the canonical task-evidence verifier for the exact current root.
        "passed" if architect::verified_council_task_evidence(store,team).is_some() => true,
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
    // A Council verdict cannot settle pending or uncertain effects, even
    // when their owning child has already reported a successful result.
    // Reuse the native DAG's evidence predicate inside the receipt transaction.
    if !super::scheduler::evidence::descendant_receipts_settled(&tx, &request.ticket_id)? {
        return Ok(Finalization::InvalidEvidence);
    }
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
        existing_snapshot_root(&database_path,id).is_ok_and(|root| {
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
    // Snapshot retirement is owned by the dispatch lifecycle.
    Ok(Finalization::Persisted)
}

fn prepare_human_accept_guarded(
    store: &Store, ticket_id: &str, expected_revision: i64, commit: CouncilCommit,
) -> Result<String> {
    if !commit.current() { return Err("SuperAgent Council desktop epoch changed.".into()); }
    if super::subagents::has_unsettled(store,ticket_id)? {
        return Err("A required native child is not yet completed; Council acceptance cannot bypass descendants.".into());
    }
    if !super::scheduler::evidence::descendant_receipts_settled(&store.db, ticket_id)? {
        return Err("Council acceptance requires settled native effects and file-write receipts.".into());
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

pub(super) fn accept_and_finalize_human_in_epoch(
    state: &crate::AppState,
    ticket_id: &str,
    expected_revision: i64,
    reason: &str,
    epoch: crate::tray::OpenEpoch,
    accept_native: impl FnOnce(&str) -> Result<()>,
) -> Result<Ticket> {
    accept_and_finalize_human_guarded(state,ticket_id,expected_revision,reason,
        CouncilCommit(epoch),accept_native)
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

struct PendingDesktopReview {
    id: String,
    ticket_id: String,
    assignment_id: String,
    worker_session_id: String,
    ticket_revision: i64,
    policy_revision: i64,
    reviewer_policy_json: String,
    reviewer_policy_sha256: String,
    council_config_json: String,
    council_config_sha256: String,
    artifact_sha256: Option<String>,
    state: String,
}

/// Revoke the exact finished Worker review before releasing the close drain.
/// Neither an unbound starting request nor a stale native session ID is authority
/// to signal a provider. The separate dispatched-review helper handles exact
/// native generations; this helper owns only the request, Ticket and mandate.
/// The caller owns the dispatch fence and Store transaction.
pub(super) fn interrupt_pending_desktop_reviews_locked(
    tx: &rusqlite::Transaction<'_>, now: i64,
) -> Result<()> {
    let sql = "SELECT id,ticket_id,assignment_id,worker_session_id,ticket_revision,policy_revision,
        reviewer_policy_json,reviewer_policy_sha256,council_config_json,council_config_sha256,artifact_sha256,state FROM sa_council_requests r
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
        ORDER BY r.id";
    let requests = {
        let mut stmt = tx.prepare(sql).map_err(|error| error.to_string())?;
        let rows = stmt.query_map([], |row| Ok(PendingDesktopReview {
            id: row.get(0)?,
            ticket_id: row.get(1)?,
            assignment_id: row.get(2)?,
            worker_session_id: row.get(3)?,
            ticket_revision: row.get(4)?,
            policy_revision: row.get(5)?,
            reviewer_policy_json: row.get(6)?,
            reviewer_policy_sha256: row.get(7)?,
            council_config_json: row.get(8)?,
            council_config_sha256: row.get(9)?,
            artifact_sha256: row.get(10)?,
            state: row.get(11)?,
        })).map_err(|error| error.to_string())?;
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

/// Only the latest, finished, exactly correlated worker evidence is eligible
/// for a Council lookup. A different session, coordinator plan, stale attempt
/// or remapped bot thread cannot borrow Council status from another task.
pub(super) fn inspect(store: &Store, ticket: &Ticket) -> Result<Option<CouncilObservation>> {
    inspect_with_caller(store, ticket, None)
}

fn inspect_with_caller(
    store: &Store,
    ticket: &Ticket,
    caller_id: Option<&str>,
) -> Result<Option<CouncilObservation>> {
    if !matches!(ticket.state.as_str(), "waiting_approval" | "waiting_review")
        || ticket.evidence.as_deref().is_none_or(str::is_empty)
        || super::mandate(store, &ticket.id)?.revoked
    {
        return Ok(None);
    }
    let grant = super::mandate(store, &ticket.id)?;
    if grant.expires_at <= storage::now() || grant.ticket_id != ticket.id {
        return Ok(None);
    }
    let assignment = current_finished_assignment(store, &ticket.id)?;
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
    let request = if let (Some(_), Some(caller_id)) = (bound_at, caller_id) {
        let cycle_id = format!("{}:{}", session, team.council_since);
        let config = team.config.council.as_ref().ok_or("Native Council configuration disappeared.")?;
        let config_bytes = serde_json::to_vec(config).map_err(|error| error.to_string())?;
        let policy_bytes = serde_json::to_vec(&grant).map_err(|error| error.to_string())?;
        let request_id = format!(
            "superagent-council-request:{}:{}:{}:{}",
            ticket.id, assignment_id, ticket.revision, cycle_id,
        );
        let idempotency_key = format!("superagent-council-terminal:{request_id}");
        let request = NativeCouncilTaskRequest {
            schema_version: 1,
            origin_kind: "native_task".into(),
            request_id: request_id.clone(),
            request_key: request_id,
            idempotency_key: idempotency_key.clone(),
            caller_id: caller_id.to_string(),
            ticket_id: ticket.id.clone(),
            task_id: session.clone(),
            assignment_id: assignment_id.clone(),
            ticket_revision: ticket.revision,
            policy_revision: grant.policy_revision,
            cycle_id,
            council_generation: i64::try_from(team.generation).map_err(|_| "Council generation exceeds supported range.")?,
            artifact_sha256: sha256(ticket.evidence.as_deref().ok_or("Ticket evidence disappeared.")?.as_bytes()),
            council_config_sha256: sha256(&config_bytes),
            policy_fingerprint: sha256(&policy_bytes),
        };
        let request_json = serde_json::to_string(&request).map_err(|error| error.to_string())?;
        persist_task_record(
            store,
            &session,
            &request.request_key,
            "council_task_request",
            &request_json,
            caller_id,
        )?;
        Some(request)
    } else {
        None
    };
    let verified_evidence = architect::verified_council_task_evidence(store, &team)
        .filter(|evidence| evidence.cycle_id == format!("{}:{}", session, team.council_since));
    let review_started_after_binding = bound_at.is_some_and(|frozen_at| {
        let Some(config) = team.config.council.as_ref() else { return false };
        if config.composition.is_some() {
            return verified_evidence.as_ref().is_some_and(|evidence| {
                composed_review_started_after_binding(store, &team, evidence, frozen_at)
            });
        }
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
    let mut approval_receipt = None;
    if let Some(request) = request.as_ref() {
        let approved = verified && review_started_after_binding && verified_evidence.is_some();
        let terminal = approved || matches!(team.status.as_str(), "completed" | "failed" | "stopped" | "interrupted");
        if terminal {
            let evidence_json = verified_evidence.as_ref()
                .map(serde_json::to_value)
                .transpose()
                .map_err(|error| error.to_string())?;
            let evidence_bytes = evidence_json.as_ref()
                .map(serde_json::to_vec)
                .transpose()
                .map_err(|error| error.to_string())?
                .unwrap_or_default();
            let evidence_sha256 = sha256(&evidence_bytes);
            let evidence_refs = if approved {
                vec![opaque_evidence_ref(request, &evidence_sha256)]
            } else {
                Vec::new()
            };
            let receipt = NativeCouncilTaskReceipt {
                schema_version: 1,
                origin_kind: request.origin_kind.clone(),
                request_id: request.request_id.clone(),
                request_key: request.request_key.clone(),
                idempotency_key: request.idempotency_key.clone(),
                caller_id: request.caller_id.clone(),
                ticket_id: request.ticket_id.clone(),
                task_id: request.task_id.clone(),
                assignment_id: request.assignment_id.clone(),
                ticket_revision: request.ticket_revision,
                policy_revision: request.policy_revision,
                cycle_id: request.cycle_id.clone(),
                council_generation: request.council_generation,
                artifact_sha256: request.artifact_sha256.clone(),
                council_config_sha256: request.council_config_sha256.clone(),
                policy_fingerprint: request.policy_fingerprint.clone(),
                council_artifact_revision: verified_evidence.as_ref()
                    .map_or_else(String::new, |evidence| evidence.artifact_revision.clone()),
                council_policy_fingerprint: verified_evidence.as_ref()
                    .map_or_else(String::new, |evidence| evidence.policy_fingerprint.clone()),
                verdict: if approved { "approved".into() } else { format!("not_approved:{}", status.state) },
                approved,
                terminal_revision: verified_evidence.as_ref()
                    .map_or(team.dispatch_revision, |evidence| evidence.terminal_revision),
                evidence_sha256,
                evidence_refs,
                reason: (!approved).then(|| status.notice.clone().unwrap_or_else(|| {
                    if verified { "native_pass_correlation_failed".into() } else { format!("native_council_{}", native_status) }
                })),
            };
            let receipt_json = serde_json::to_string(&receipt).map_err(|error| error.to_string())?;
            persist_task_record(
                store,
                &request.task_id,
                &request.idempotency_key,
                "council_task_receipt",
                &receipt_json,
                &request.caller_id,
            )?;
            terminal_receipt_for_request(store, request)?
                .filter(|saved| saved == &receipt)
                .ok_or_else(|| "council_task_receipt_missing: terminal receipt did not persist exactly once.".to_string())?;
            approval_receipt = Some(receipt);
        }
    }
    let native_approved = approval_receipt.as_ref().is_some_and(|receipt| receipt.approved);
    let evidence_refs = approval_receipt.as_ref()
        .filter(|receipt| receipt.approved)
        .map_or_else(Vec::new, |receipt| receipt.evidence_refs.clone());
    Ok(Some(CouncilObservation {
        native_status,
        native_round: status.round,
        native_stale: status.stale,
        native_pass_verified: verified,
        native_approved,
        ticket_artifact_bound: bound_at.is_some(),
        frozen_assignment_id: bound_at.map(|_| assignment_id),
        frozen_ticket_revision: bound_at.map(|_| ticket.revision),
        review_started_after_binding,
        approval_receipt,
        evidence_refs,
    }))
}

#[cfg(test)]
mod tests {

    #[test]
    fn frozen_review_snapshot_is_independent_of_the_worker_checkout() {
        let root = fs::canonicalize(std::env::temp_dir()).unwrap().join(storage::id());
        let workspace = root.join("worker");
        let database = root.join("store.db");
        fs::create_dir_all(&workspace).unwrap();
        let original = workspace.join("result.txt");
        fs::write(&original, "original result").unwrap();
        let worker_digest = workspace_identity_sha256(&workspace).unwrap();
        assert!(freeze_workspace_snapshot_for_database(&database, &workspace, &"0".repeat(64)).is_err());
        let base = root.join(SNAPSHOT_DIRECTORY);
        assert_eq!(fs::read_dir(&base).unwrap().count(), 0);
        let snapshot = freeze_workspace_snapshot_for_database(&database, &workspace, &worker_digest).unwrap();
        assert_eq!(existing_snapshot_root(&database, &snapshot.id).unwrap(), snapshot.root);
        fs::write(&original, "later change").unwrap();
        assert_ne!(workspace_identity_sha256(&workspace).unwrap(), worker_digest);
        assert_eq!(fs::read_to_string(snapshot.root.join("result.txt")).unwrap(), "original result");
        assert_eq!(workspace_snapshot_sha256(&snapshot.root).unwrap(), snapshot.sha256);
        remove_workspace_snapshot_for_database(&database, &snapshot.id).unwrap();
        assert_eq!(fs::read_dir(&base).unwrap().count(), 0);
        assert_eq!(fs::read_to_string(original).unwrap(), "later change");
        fs::remove_dir_all(&root).unwrap();
    }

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
        assert!(!reviewers_started_after_binding(2, [("a",10),("b",11)].into_iter(), 10),
            "same-timestamp starts cannot establish artifact freshness");
        assert!(reviewers_started_after_binding(2, [("a",11),("b",12)].into_iter(), 10));
    }

    fn fixture() -> Store {
        fixture_with_path().0
    }

    fn fixture_with_path() -> (Store, PathBuf) {
        let path = std::env::temp_dir().join(format!("sa-council-{}.sqlite3",storage::id()));
        let checkout = path.with_extension("checkout");
        fs::create_dir(&checkout).unwrap();
        let checkout = checkout.canonicalize().unwrap();
        let store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path)
             VALUES('project','Disposable',?1)", [checkout.to_string_lossy().as_ref()],
        ).unwrap();
        for (id,name) in [("router","Router"),("worker","Builder")] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?2,'project','codex','default','plan',?3,?3)",
                params![id,name,storage::now()],
            ).unwrap();
        }
        assert!(bots::get(&store,"worker").is_ok());
        (store, path)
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
        superagent::read_only_policy(store, &session).expect("fixture must have native admission authority before settlement");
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

    fn attach_correlated_passing_reviews(store: &Store, session: &str) {
        let mut team = architect::load(store, session).unwrap().unwrap();
        let bound_at: i64 = store.db.query_row(
            "SELECT bound_at FROM sa_council_targets WHERE ticket_id=(
               SELECT ticket_id FROM sa_assignments WHERE session_id=?1
             )",
            [session], |row| row.get(0),
        ).unwrap();
        team.status = "completed".into();
        team.round = 1;
        team.dispatch_revision = 30;
        team.changed_at = 0;
        team.council_status = Some(architect::CouncilStatus {
            state: "passed".into(), round: 1, lowest: Some(9.5), target: 9.0,
            stale: false, notice: None,
        });
        let project_id = store.session(session).unwrap().project_id;
        for (index, id) in ["native-review-a", "native-review-b"].into_iter().enumerate() {
            let created_at = bound_at + index as i64 + 1;
            let reviewer_session = store.create_session(&project_id, "codex", "default", "ask").unwrap();
            let seat = architect::CouncilSeat {
                round: 1, lens: format!("lens-{index}"), score: Some(9.6 - index as f64 / 10.0),
                closed_by_selection: false, started_at: created_at,
            };
            let mut worker = architect::Worker {
                id: id.into(), session_id: reviewer_session.id, name: id.into(),
                profile_id: "automatic".into(), provider: "codex".into(), model: "default".into(),
                reasoning_effort: None, status: "completed".into(), assignment: "Review the task.".into(),
                summary: "Verified current task evidence.".into(), error: None, depends_on: Vec::new(),
                files: vec!["src".into()], read_only: true, attempt: 1, created_at,
                updated_at: created_at + 1, keys: vec![format!("review-{index}")], abandoned: false,
                result_revision: 20 + index as u64, checkpoint: None, timed_out: false, failovers: 0,
                parent_worker: None, resume_prompt: None, tool_catalog_version: 0, nudged: false,
                reported: false, council: Some(seat.clone()), reviewer_binding: None,
                score_nudged: false, wrote_at: 0,
            };
            let binding = architect::reviewer_security::ReviewerBinding::native(
                &team, &worker.id, created_at, &worker.provider, &worker.model, &seat,
            );
            architect::reviewer_security::record_native_authority(store, session, &binding).unwrap();
            worker.reviewer_binding = Some(binding.clone());
            let frozen_policy = serde_json::to_vec(&(
                &binding.snapshot.tool_policy, &binding.reviewer_bot_id,
                &binding.snapshot.bot_context, &binding.snapshot.skills,
                &binding.composition_mode, &binding.delivery_id, &binding.parent_council,
            )).unwrap();
            let cycle_id = binding.council_cycle_id.clone();
            let request_id = format!("native-council-request:{cycle_id}:{}:1", worker.id);
            let receipt = json!({
                "schemaVersion":1,"requestId":request_id,"cycleId":cycle_id,
                "taskId":session,"assignmentId":worker.id,
                "policyFingerprint":sha256(&frozen_policy),
                "artifactDigest":sha256(binding.artifact_revision.as_bytes()),
                "verdict":"passed","findingsRefs":[],"evidenceRefs":[],
                "terminalRevision":worker.result_revision,
                "idempotencyKey":format!("native-council-terminal:{}:{}:1",binding.council_cycle_id,worker.id)
            });
            store.db.execute(
                "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                 VALUES(?1,?2,'council_review_receipt',?3,?4)",
                params![session,format!("native-council-review-receipt:{}:{}:1",binding.council_cycle_id,worker.id),receipt.to_string(),worker.id],
            ).unwrap();
            team.workers.push(worker);
        }
        store.db.execute(
            "UPDATE architect_teams SET content=?2 WHERE session_id=?1",
            params![session,serde_json::to_string(&team).unwrap()],
        ).unwrap();
    }

    fn completed_native_task(store: &mut Store, key: &str) -> (superagent::Ticket, String) {
        let cfg = superagent::create_configuration(store, NewOrchestration {
            name: format!("Council {key}"),
            coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        superagent::change_enabled(store, &cfg.id, cfg.policy_revision, true).unwrap();
        let (ticket, launched) = superagent::admit(
            store, &cfg.id, "Review the exact native task artifact", key, false,
        ).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(store, &ticket.id).unwrap().unwrap();
        superagent::read_only_policy(store, &session).expect("fixture must have native admission authority before settlement");
        attach_native_council(store, &session);
        assert!(superagent::on_run_finished(store, &session, true, "Exact worker artifact").unwrap());
        (superagent::get_ticket(store, &ticket.id).unwrap(), session)
    }

    fn test_task_client(
        store: &Store,
        ticket_id: &str,
        caller_id: Option<&str>,
    ) -> super::super::TaskClientContext {
        let (assignment_id, session_id) = current_finished_assignment(store, ticket_id)
            .unwrap().expect("fixture has a current finished worker assignment");
        super::super::TaskClientContext {
            ticket_id: ticket_id.to_string(),
            assignment_id,
            session_id,
            caller_id: caller_id.map(str::to_string)
                .unwrap_or_else(|| format!("test-task-client:{ticket_id}")),
        }
    }

    fn approved_native_task(
        store: &mut Store,
        key: &str,
    ) -> (superagent::Ticket, String, CouncilObservation) {
        let (ticket, session) = completed_native_task(store, key);
        attach_correlated_passing_reviews(store, &session);
        let client = test_task_client(store, &ticket.id, None);
        let observation = request_task_review(store, &client).unwrap().unwrap();
        (ticket, session, observation)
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
        let task_client = test_task_client(&store, &saved.id, None);
        let snapshot = superagent::ticket_snapshot(&store, &saved.id, 10).unwrap();
        assert!(snapshot.council.is_some());
        assert_eq!(store.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_task_request'",
            [&session], |row| row.get(0),
        ).unwrap(), 0, "a public snapshot cannot create a task-client request without a capability");
        let observed=request_task_review(&store,&task_client).unwrap().unwrap();
        assert!(observed.ticket_artifact_bound);
        assert_eq!(observed.frozen_ticket_revision,Some(saved.revision));
        assert!(observed.frozen_assignment_id.is_some());
        assert!(!observed.native_pass_verified);
        assert!(!observed.native_approved);
        assert!(!observed.review_started_after_binding);
        assert_eq!(saved.state,"waiting_approval");
        let request: (String, String, String) = store.db.query_row(
            "SELECT key,content,worker_id FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_task_request'",
            [&session], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        ).unwrap();
        let request: NativeCouncilTaskRequest=serde_json::from_str(&request.1).unwrap();
        assert_eq!(request.ticket_id,saved.id);
        assert_eq!(request.task_id,session);
        assert_eq!(request.assignment_id,observed.frozen_assignment_id.unwrap());
        assert_eq!(request.ticket_revision,saved.revision);
        assert_eq!(request.cycle_id,format!("{}:{}",request.task_id,request.cycle_id.rsplit(':').next().unwrap()));
        assert_eq!(store.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_task_receipt'",[&session],|row|row.get(0),
        ).unwrap(),0);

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

    // Reuse native Ticket/Team/Worker contracts. Only the reviewer executable
    // preflight and the durable crash point are staged by this test; there is
    // no provider launch or synthetic Council verdict.
    fn required_review_fixture(state: &str) -> (Store, PathBuf, PathBuf, Ticket, String, RequiredRequest, WorkspaceSnapshot) {
        required_review_fixture_with_gateway(state, None)
    }

    fn required_review_fixture_with_gateway(
        state: &str,
        epochs: Option<(crate::tray::OpenEpoch, crate::tray::OpenEpoch)>,
    ) -> (Store, PathBuf, PathBuf, Ticket, String, RequiredRequest, WorkspaceSnapshot) {
        let root = fs::canonicalize(std::env::temp_dir()).unwrap()
            .join(format!("sa-council-crash-{}",storage::id()));
        let workspace = root.join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let path = root.join("store.sqlite3");
        let store = Store::open(&path).unwrap();
        fs::write(workspace.join("artifact.txt"),"Original artifact").unwrap();
        let workspace = workspace.canonicalize().unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('project','Disposable',?1)",
            [workspace.to_string_lossy().into_owned()]).unwrap();
        for id in ["router","worker","reviewer-a","reviewer-b"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let config = superagent::create_configuration_roles_with_policy(&store, NewOrchestration {
            name: "Required review crash".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }, vec!["worker".into()], vec!["reviewer-a".into(),"reviewer-b".into()], true).unwrap();
        superagent::change_enabled(&store,&config.id,config.policy_revision,true).unwrap();
        let config = superagent::configuration(&store,&config.id).unwrap();
        let snapshot = superagent::make_team_snapshot(
            &store.db,&config.id,config.team_version,&config.name,&config.project_id,
            config.policy_revision,&config.coordinator_bot_id,&config.worker_bot_ids,
            &config.reviewer_bot_ids,config.council_required,
            superagent::TeamSnapshotProvenance::Native,
        ).unwrap();
        assert!(snapshot.policy.council_required);
        let ticket_id=storage::id();
        let assignment_id=storage::id();
        let worker=bots::get(&store,"worker").unwrap();
        let session=bots::thread_session(&store,&worker,superagent::CHANNEL,&ticket_id,
            "SuperAgent - Manual task").unwrap().0;
        let now=storage::now();
        let tx=store.db.unchecked_transaction().unwrap();
        tx.execute(
            "INSERT INTO sa_tickets(id,orchestration_id,request_key,objective,actor,source,
              project_id,worker_bot_id,policy_revision,state,revision,active_assignment_id,
              original_admission_assignment_id,created_at,updated_at)
             VALUES(?1,?2,?3,'Inspect safely','local-user','manual',?4,'worker',?5,
              'running',0,?6,?6,?7,?7)",
            params![ticket_id,config.id,state,config.project_id,config.policy_revision,assignment_id,now],
        ).unwrap();
        superagent::insert_ticket_team_snapshot(&tx,&ticket_id,&snapshot,"native").unwrap();
        tx.execute(
            "INSERT INTO sa_mandates(ticket_id,actor,authorization_id,policy_revision,
              project_id,expires_at,created_at)
             VALUES(?1,'local-user',?2,?3,?4,?5,?6)",
            params![ticket_id,superagent::new_task_client_seed(),config.policy_revision,
                config.project_id,now+4*60*60*1000,now],
        ).unwrap();
        tx.execute(
            "INSERT INTO sa_assignments(id,ticket_id,bot_id,session_id,state,attempt,created_at,updated_at)
             VALUES(?1,?2,'worker',?3,'running',1,?4,?4)",
            params![assignment_id,ticket_id,session,now],
        ).unwrap();
        superagent::record_native_worker_mode(&store,&ticket_id,&session,&worker,&snapshot.policy.autonomy).unwrap();
        tx.execute("INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'admitted','manual readonly worker reserved',?2)",params![ticket_id,now]).unwrap();
        let (policy,policy_hash)=frozen_reviewer_policy(&snapshot).unwrap();
        let config_json=serde_json::to_string(&council_config(&snapshot).unwrap()).unwrap();
        let config_hash=sha256(config_json.as_bytes());
        tx.execute(
            "INSERT INTO sa_council_requests(id,ticket_id,assignment_id,worker_session_id,
              admitted_ticket_revision,ticket_revision,policy_revision,cycle_id,cycle_started_at,generation,
              reviewer_policy_json,reviewer_policy_sha256,council_config_json,council_config_sha256,
              state,created_at,updated_at)
             VALUES(?1,?2,?3,?4,0,0,?5,?6,?7,1,?8,?9,?10,?11,'admitted',?7,?7)",
            params![storage::id(),ticket_id,assignment_id,session,config.policy_revision,
                storage::id(),now,policy,policy_hash,config_json,config_hash],
        ).unwrap();
        tx.commit().unwrap();
        assert!(superagent::read_only_policy(&store,&session).unwrap().is_some(), "fixture must have native Worker authority");
        let store = if let Some((current, stale)) = epochs {
            // Exercise the same persisted assistant-history and desktop epoch
            // boundary as the provider completion path, not a direct Store call.
            store.message(&session, "assistant", "Obsolete artifact").unwrap();
            store.message(&session, "user", "Current Worker turn").unwrap();
            store.message(&session, "assistant", "Original artifact").unwrap();
            let shared = std::sync::Arc::new(std::sync::Mutex::new(store));
            assert!(!settle_required_worker_for_review(&shared, &session, stale).unwrap());
            {
                let store = shared.lock().unwrap();
                let ticket = superagent::get_ticket(&store, &ticket_id).unwrap();
                assert_eq!((ticket.state.as_str(), ticket.revision), ("running", 0));
                assert!(ticket.evidence.is_none());
                assert_eq!(request_for_ticket(&store, &ticket_id).unwrap().unwrap().state, "admitted");
            }
            assert!(settle_required_worker_for_review(&shared, &session, current).unwrap());
            let (request, revision, audit_count) = {
                let store = shared.lock().unwrap();
                let ticket = superagent::get_ticket(&store, &ticket_id).unwrap();
                assert_eq!(ticket.evidence.as_deref(), Some("Original artifact"));
                let request = request_for_ticket(&store, &ticket_id).unwrap().unwrap();
                assert_eq!(request.artifact_sha256.as_deref(), Some(sha256(b"Original artifact").as_str()));
                let count: i64 = store.db.query_row("SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1", [&ticket_id], |row| row.get(0)).unwrap();
                (request, ticket.revision, count)
            };
            // The deferred bot callback is deliberately idempotent. A replay
            // cannot authorize a second start or rewrite the frozen artifact.
            assert!(!settle_required_worker_for_review(&shared, &session, current).unwrap());
            {
                let store = shared.lock().unwrap();
                assert_eq!(request_for_ticket(&store, &ticket_id).unwrap().unwrap(), request);
                assert_eq!(superagent::get_ticket(&store, &ticket_id).unwrap().revision, revision);
                let count: i64 = store.db.query_row("SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1", [&ticket_id], |row| row.get(0)).unwrap();
                assert_eq!(count, audit_count);
            }
            std::sync::Arc::try_unwrap(shared).unwrap_or_else(|_| panic!("fixture owns Store"))
                .into_inner().unwrap_or_else(|_| panic!("fixture Store is not poisoned"))
        } else {
            assert!(superagent::on_run_finished(&store,&session,true,"Original artifact").unwrap());
            store
        };
        let ticket=superagent::get_ticket(&store,&ticket_id).unwrap();
        assert_eq!(ticket.state,"waiting_review");
        let bound=request_for_ticket(&store,&ticket.id).unwrap().unwrap();
        assert_eq!(bound.state,"bound");
        let frozen=freeze_workspace_snapshot_for_database(&path,
            &assignment_workspace_root(&store,&session).unwrap(),bound.workspace_sha256.as_deref().unwrap()).unwrap();
        (store, root, path, ticket, session, bound, frozen)
    }

    fn assert_required_review_restart_blocks(state: &str) {
        let (store, root, path, ticket, session, bound, frozen) = required_review_fixture(state);
        // This is the interrupted transaction boundary, not a test-only launch.
        let native_session=(state == "dispatched").then_some("fixture-native-review");
        assert_eq!(store.db.execute("UPDATE sa_council_requests SET state=?2,
            workspace_snapshot_id=?3,workspace_snapshot_sha256=?4,native_session_id=?5
            WHERE id=?1 AND state='bound'",params![bound.id,state,frozen.id,frozen.sha256,native_session]).unwrap(),1);
        assert!(!superagent::mandate(&store,&ticket.id).unwrap().revoked);
        let before=request_for_ticket(&store,&ticket.id).unwrap().unwrap();
        let count_sessions = |db: &Store| db.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM sessions", [], |row| row.get(0),
        ).unwrap();
        let sessions_before=count_sessions(&store);
        drop(store);
        for _ in 0..2 {
            let reopened=Store::open(&path).unwrap();
            let recovered=superagent::get_ticket(&reopened,&ticket.id).unwrap();
            assert_eq!(recovered.state,"blocked");
            assert_eq!(recovered.revision,ticket.revision+1);
            assert_eq!(recovered.evidence,ticket.evidence);
            assert!(superagent::mandate(&reopened,&ticket.id).unwrap().revoked);
            let after=request_for_ticket(&reopened,&ticket.id).unwrap().unwrap();
            let mut expected=before.clone();
            expected.state="blocked".into();
            assert_eq!(after,expected,"only request state may change; no invented native link");
            if state == "starting" {
                // A delayed continuation still holds the exact pre-crash snapshot.
                // Check for a duplicate root before rollback could hide it.
                let fence = superagent::effects::lock_dispatch(&path).unwrap();
                let tx = reopened.db.unchecked_transaction().unwrap();
                assert_eq!(
                    stage_linked_native_root(&reopened, &tx, &before, &frozen, &fence).unwrap_err(),
                    "Required Council starting identity changed before root linkage."
                );
                assert_eq!(count_sessions(&reopened), sessions_before);
                assert_eq!(request_for_ticket(&reopened, &ticket.id).unwrap().unwrap(), after);
            }
            assert!(!superagent::on_run_finished(&reopened,&session,true,"late worker result").unwrap());
            assert!(superagent::accept(&reopened,&ticket.id,recovered.revision).is_err());
            assert_eq!(count_sessions(&reopened),sessions_before);
            assert_eq!(reopened.db.query_row::<i64,_,_>(
                "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='council_interrupted'",
                [&ticket.id], |row| row.get(0),
            ).unwrap(),1);
            assert_eq!(reopened.db.query_row::<i64,_,_>(
                "SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",
                [&ticket.id], |row| row.get(0),
            ).unwrap(),0);
            assert_eq!(workspace_snapshot_sha256(&frozen.root).unwrap(),frozen.sha256);
        }
        remove_workspace_snapshot_for_database(&path,&frozen.id).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn native_council_root_link_is_atomic_inert_and_never_replayed() {
        let (store, root, path, ticket, _session, bound, frozen) = required_review_fixture("native-link");
        assert_eq!(store.db.execute("UPDATE sa_council_requests SET state='starting',
            workspace_snapshot_id=?2,workspace_snapshot_sha256=?3 WHERE id=?1 AND state='bound'",
            params![bound.id,frozen.id,frozen.sha256]).unwrap(),1);
        let starting = request_for_ticket(&store,&ticket.id).unwrap().unwrap();
        let count = |db: &Store| db.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM sessions", [], |row| row.get(0)).unwrap();
        let before = count(&store);
        let fence = superagent::effects::lock_dispatch(&path).unwrap();
        // Use the actual desktop commit gate with a stale predicate. This is a
        // controlled commit-fence test, not a live desktop epoch transition.
        let tx = store.db.unchecked_transaction().unwrap();
        let rolled_back = stage_linked_native_root(&store,&tx,&starting,&frozen,&fence).unwrap();
        assert_eq!(count(&store),before+1);
        assert!(!crate::tray::commit_desktop_if_current(|| false,tx).unwrap());
        assert_eq!(count(&store),before);
        assert!(architect::load(&store,&rolled_back).unwrap().is_none());
        assert_eq!(request_for_ticket(&store,&ticket.id).unwrap().unwrap(),starting);
        // An obsolete expected request must not allocate another root.
        let tx = store.db.unchecked_transaction().unwrap();
        assert!(stage_linked_native_root(&store,&tx,&bound,&frozen,&fence).is_err());
        drop(tx);
        assert_eq!(count(&store),before);
        // A finished assignment whose result was replaced cannot link a root.
        // The final SQL predicate must reject it even after root staging, and
        // the caller must roll back both the test mutation and the staged root.
        let tx = store.db.unchecked_transaction().unwrap();
        tx.execute("UPDATE sa_assignments SET result='foreign evidence' WHERE id=?1", [&starting.assignment_id]).unwrap();
        assert!(stage_linked_native_root(&store,&tx,&starting,&frozen,&fence).is_err());
        drop(tx);
        assert_eq!(count(&store),before);
        assert_eq!(request_for_ticket(&store,&ticket.id).unwrap().unwrap(),starting);
        let tx = store.db.unchecked_transaction().unwrap();
        tx.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1", [&ticket.id]).unwrap();
        assert!(stage_linked_native_root(&store,&tx,&starting,&frozen,&fence).is_err());
        drop(tx);
        assert_eq!(count(&store),before);
        let tx = store.db.unchecked_transaction().unwrap();
        let native = stage_linked_native_root(&store,&tx,&starting,&frozen,&fence).unwrap();
        assert!(crate::tray::commit_desktop_if_current(|| true,tx).unwrap());
        let linked = request_for_ticket(&store,&ticket.id).unwrap().unwrap();
        assert_eq!(linked.state,"dispatched");
        assert_eq!(linked.native_session_id.as_deref(),Some(native.as_str()));
        let team = architect::load(&store,&native).unwrap().unwrap();
        assert!(native_binding_matches(&linked,&team));
        assert_eq!(team.status,"ready");
        assert!(team.workers.is_empty() && team.pending_turn.is_none());
        // Even a stale generic reservation for an active bound root must
        // fail at the final native admission boundary, not just scheduling.
        let tx = store.db.unchecked_transaction().unwrap();
        tx.execute("UPDATE architect_teams SET content=json_set(content,'$.status','running') WHERE session_id=?1",[&native]).unwrap();
        let admission = architect::Admission { parent: native.clone(), generation: team.generation };
        assert_eq!(architect::validate_admission(&store,&native,Some(&admission)).unwrap_err(),
            "A bound SuperAgent Council has no model lead.");
        drop(tx);
        assert_eq!(native_review_checkout(&store, &team, &native).unwrap(), frozen.root);
        assert_eq!(count(&store),before+1);
        let tx = store.db.unchecked_transaction().unwrap();
        assert!(stage_linked_native_root(&store,&tx,&starting,&frozen,&fence).is_err());
        drop(tx);
        assert_eq!(count(&store),before+1);
        assert_eq!(request_for_ticket(&store,&ticket.id).unwrap().unwrap(),linked);
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"waiting_review");
        assert!(!superagent::mandate(&store,&ticket.id).unwrap().revoked);
        drop(fence);
        drop(store);
        // Crash/reopen after linking but before activation: no reviewer or
        // generic lead can be replayed, and the exact link remains history.
        for _ in 0..2 {
            let reopened = Store::open(&path).unwrap();
            let recovered = superagent::get_ticket(&reopened,&ticket.id).unwrap();
            assert_eq!(recovered.state,"blocked");
            assert_eq!(recovered.revision,ticket.revision+1);
            assert!(superagent::mandate(&reopened,&ticket.id).unwrap().revoked);
            let request = request_for_ticket(&reopened,&ticket.id).unwrap().unwrap();
            assert_eq!(request.state,"blocked");
            assert_eq!(request.native_session_id.as_deref(),Some(native.as_str()));
            let historical = architect::load(&reopened,&native).unwrap().unwrap();
            assert!(!matches!(historical.status.as_str(),"running" | "waiting"));
            assert!(historical.workers.is_empty() && historical.pending_turn.is_none());
            assert_eq!(count(&reopened),before+1);
            assert_eq!(reopened.db.query_row::<i64,_,_>("SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",[&ticket.id],|row| row.get(0)).unwrap(),0);
        }
        remove_workspace_snapshot_for_database(&path,&frozen.id).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn restart_blocks_required_review_before_native_session_link() {
        assert_required_review_restart_blocks("starting");
    }

    #[test]
    fn restart_blocks_dispatched_required_review_without_replay() {
        assert_required_review_restart_blocks("dispatched");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn linked_native_review_dispatches_and_finalizes_once_or_holds() {
        let epoch = crate::tray::OpenEpoch::test_value(91);
        crate::tray::TEST_NATIVE_GATEWAY_EPOCH.scope(epoch, async {
            for (score, should_pass, cancel) in [(9.6, true, false), (8.5, false, false), (9.6, false, true)] {
                let (store, root_path, path, ticket, _worker, bound, frozen) = required_review_fixture_with_gateway(
                    "activation", Some((epoch, crate::tray::OpenEpoch::test_value(92))),
                );
                let fence = superagent::effects::lock_dispatch(&path).unwrap();
                let commit = CouncilCommit(epoch);
                assert!(bind_starting_snapshot(&store, &bound, &frozen, commit).unwrap());
                let starting = request_for_ticket(&store, &ticket.id).unwrap().unwrap();
                let native = persist_linked_native_root(&store, &starting, &frozen, &fence, commit).unwrap().unwrap();
                let linked = request_for_ticket(&store, &ticket.id).unwrap().unwrap();
                let args = native_review_assignments(&linked, &ticket.objective, ticket.evidence.as_deref().unwrap()).unwrap();
                let generation = linked.generation as u64;
                let activation = NativeReviewActivation { expected: linked.clone(), frozen: frozen.clone(), commit };
                let state = architect::test_app_state(store);
                // The canonical activation must refuse the original link in a different epoch.
                let stale = NativeReviewActivation { expected: linked.clone(), frozen: frozen.clone(),
                    commit: CouncilCommit(crate::tray::OpenEpoch::test_value(92)) };
                assert!(architect::activate_linked_superagent_review_for_test(&state, &native, generation, args.clone(), &stale).is_err());
                // A valid path with a mismatched frozen digest must also stay inert.
                let mut wrong_snapshot = frozen.clone();
                wrong_snapshot.sha256 = "0".repeat(64);
                let invalid = NativeReviewActivation { expected: linked.clone(), frozen: wrong_snapshot, commit };
                assert!(architect::activate_linked_superagent_review_for_test(&state, &native, generation, args.clone(), &invalid).is_err());
                // Corrupt a batch before committing. The ready root must remain inert.
                let mut bad = args.clone();
                bad["assignments"][1]["key"] = serde_json::json!("invalid key with spaces");
                assert!(architect::activate_linked_superagent_review_for_test(&state, &native, generation, bad, &activation).is_err());
                {
                    let store = state.store.lock().unwrap();
                    let team = architect::load(&store, &native).unwrap().unwrap();
                    assert_eq!(team.status, "ready");
                    assert!(team.workers.is_empty());
                    let root_task = store.session(&native).unwrap();
                    // Ordinary worktree callers still reject this non-Git tree.
                    assert!(store.workspace_root(&root_task.project_id, Some(&native)).is_err());
                    assert_eq!(native_review_checkout(&store, &team, &native).unwrap(), frozen.root);
                    assert!(native_review_checkout(&store, &team, &linked.worker_session_id).is_err());
                }
                let team = architect::activate_linked_superagent_review_for_test(&state, &native, generation, args.clone(), &activation).unwrap();
                assert_eq!(team.status, "running");
                assert_eq!(team.workers.len(), 2);
                assert!(team.workers.iter().all(|seat| seat.read_only && seat.council.is_some()));
                assert!(architect::activate_linked_superagent_review_for_test(&state, &native, generation, args, &activation).is_err());
                drop(fence);
                if cancel {
                    // Stop commits the actual Ticket and mandate revocation before the
                    // desktop performs its best-effort process cancellation. Exercise
                    // that gap with an already reserved native reviewer, not an SQL edit.
                    let (sid, admission) = architect::next_native_reviewer_for_test(&state).unwrap().unwrap();
                    assert_eq!(admission.parent, native);
                    {
                        let store = state.store.lock().unwrap();
                        guard_native_review_tool_authority(&store, &admission, epoch).unwrap();
                    }
                    let (stopped, sessions) = superagent::stop_desktop_with_lock_observer(
                        &state.store, &ticket.id, Some(ticket.revision), || {},
                    ).unwrap();
                    assert_eq!(stopped.state, "stopped");
                    assert_eq!(stopped.revision, ticket.revision + 1);
                    assert!(sessions.contains(&native), "Stop must target the exact native Council root");
                    {
                        let store = state.store.lock().unwrap();
                        assert!(superagent::mandate(&store, &ticket.id).unwrap().revoked);
                        assert!(guard_native_review_tool_authority(&store, &admission, epoch).is_err());
                        assert_eq!(request_for_ticket(&store, &ticket.id).unwrap().unwrap().state, "blocked");
                        // Model a result arriving before the provider receives Stop.
                        store.message(&sid, "assistant", "Council score: 9.6/10").unwrap();
                    }
                    architect::completed_state(&state, &sid, Some(&admission), true, false, &mut |_| {});
                    {
                        let fence = superagent::effects::lock_dispatch(&path).unwrap();
                        let store = state.store.lock().unwrap();
                        for _ in 0..2 {
                            assert!(!finalize_native_root_locked(&store, &native, &fence, commit).unwrap());
                        }
                        let saved = superagent::get_ticket(&store, &ticket.id).unwrap();
                        assert_eq!((saved.state.as_str(), saved.revision), ("stopped", stopped.revision));
                        let receipts: i64 = store.db.query_row(
                            "SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1",
                            [&ticket.id], |row| row.get(0),
                        ).unwrap();
                        assert_eq!(receipts, 0);
                        let audits: i64 = store.db.query_row(
                            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='stopped'",
                            [&ticket.id], |row| row.get(0),
                        ).unwrap();
                        assert_eq!(audits, 1);
                    }
                    drop(state);
                    let _ = remove_workspace_snapshot_for_database(&path, &frozen.id);
                    fs::remove_dir_all(root_path).unwrap();
                    continue;
                }
                let mut callbacks = 0;
                while let Some((sid, admission)) = architect::next_native_reviewer_for_test(&state).unwrap() {
                    assert_ne!(sid, native);
                    assert_eq!(admission.parent, native);
                    assert!(callbacks < 2, "the root must never wake a model lead or duplicate a reviewer");
                    {
                        let store = state.store.lock().unwrap();
                        guard_native_review_launch(&store, &architect::load(&store, &native).unwrap().unwrap()).unwrap();
                        guard_native_review_tool_authority(&store, &admission, epoch).unwrap();
                        assert!(guard_native_review_tool_authority(&store, &admission, crate::tray::OpenEpoch::test_value(92)).is_err());
                        let missing = architect::Admission { parent: "unknown-root".into(), generation: admission.generation };
                        assert!(guard_native_review_tool_authority(&store, &missing, epoch).is_err());
                        // An active Architect seat is not sufficient once its native mandate is revoked.
                        let tx = store.db.unchecked_transaction().unwrap();
                        assert_eq!(tx.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1", [&ticket.id]).unwrap(), 1);
                        assert!(guard_native_review_tool_authority(&store, &admission, epoch).is_err());
                        tx.rollback().unwrap();
                        guard_native_review_tool_authority(&store, &admission, epoch).unwrap();
                        store.message(&sid, "assistant", &format!("Council score: {score}/10")).unwrap();
                    }
                    architect::completed_state(&state, &sid, Some(&admission), true, false, &mut |_| {});
                    callbacks += 1;
                    let fence = superagent::effects::lock_dispatch(&path).unwrap();
                    let store = state.store.lock().unwrap();
                    if callbacks == 1 {
                        assert!(!finalize_native_root_locked(&store, &native, &fence, commit).unwrap());
                        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state, "waiting_review");
                    }
                }
                assert_eq!(callbacks, 2);
                let fence = superagent::effects::lock_dispatch(&path).unwrap();
                let store = state.store.lock().unwrap();
                let before = |db: &Store| db.db.query_row::<i64,_,_>("SELECT COUNT(*) FROM sa_council_finalizations WHERE ticket_id=?1", [&ticket.id], |row| row.get(0)).unwrap();
                let reviewed = architect::load(&store, &native).unwrap().unwrap();
                assert_eq!(architect::verified_council_pass(&store, &reviewed), should_pass);
                if !should_pass {
                    assert_eq!(prepare_human_accept_guarded(&store, &ticket.id, ticket.revision, commit).unwrap(), native);
                }
                let current = request_for_ticket(&store, &ticket.id).unwrap().unwrap();
                // The review itself is genuine; unresolved effects remain
                // independently authoritative even after all reviewers settle.
                for effect_state in ["pending", "uncertain"] {
                    store.db.execute(
                        "INSERT INTO sa_effect_receipts(ticket_id,effect_key,payload_sha256,state,created_at,updated_at)
                         VALUES(?1,?2,?3,?4,?5,?5)",
                        params![&ticket.id, format!("review-fixture-{effect_state}"), "a".repeat(64), effect_state, storage::now()],
                    ).unwrap();
                    if should_pass {
                        assert!(matches!(persist_finalization(&store, &current, &reviewed, "passed", None, &fence, commit).unwrap(), Finalization::InvalidEvidence));
                    } else {
                        assert_eq!(prepare_human_accept_guarded(&store, &ticket.id, ticket.revision, commit).unwrap_err(),
                            "Council acceptance requires settled native effects and file-write receipts.");
                    }
                    assert_eq!(before(&store), 0);
                    assert_eq!(request_for_ticket(&store, &ticket.id).unwrap().unwrap(), current);
                    let unchanged = superagent::get_ticket(&store, &ticket.id).unwrap();
                    assert_eq!((unchanged.state.as_str(), unchanged.revision), ("waiting_review", ticket.revision));
                    // Only the disposable fixture models a verified effect
                    // readback; production never infers this from a verdict.
                    store.db.execute("UPDATE sa_effect_receipts SET state='applied' WHERE ticket_id=?1 AND effect_key=?2",
                        params![&ticket.id, format!("review-fixture-{effect_state}")]).unwrap();
                }
                if !should_pass {
                    assert_eq!(prepare_human_accept_guarded(&store, &ticket.id, ticket.revision, commit).unwrap(), native);
                }
                if should_pass {
                    // The actual controlled native callbacks above must have
                    // emitted one correlated terminal receipt for each seat.
                    assert!(architect::verified_council_task_evidence(&store, &reviewed).is_some());
                    let count: i64 = store.db.query_row(
                        "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_review_receipt'",
                        [&native], |row| row.get(0),
                    ).unwrap();
                    assert_eq!(count, 2);
                    let (key, content, worker_id): (String, String, String) = store.db.query_row(
                        "SELECT key,content,worker_id FROM architect_requests
                         WHERE parent_session_id=?1 AND kind='council_review_receipt' ORDER BY key LIMIT 1",
                        [&native], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    ).unwrap();
                    let duplicate_key = format!("test-duplicate-{key}");
                    for fault in ["missing", "wrong-cycle", "wrong-artifact", "wrong-revision", "duplicate"] {
                        if fault == "missing" {
                            assert_eq!(store.db.execute(
                                "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                                params![&native, &key],
                            ).unwrap(), 1);
                        } else if fault == "duplicate" {
                            assert_eq!(store.db.execute(
                                "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                                 VALUES(?1,?2,'council_review_receipt',?3,?4)",
                                params![&native, &duplicate_key, &content, &worker_id],
                            ).unwrap(), 1);
                        } else {
                            let mut changed: serde_json::Value = serde_json::from_str(&content).unwrap();
                            match fault {
                                "wrong-cycle" => changed["cycleId"] = serde_json::json!("foreign-review-cycle"),
                                "wrong-artifact" => changed["artifactDigest"] = serde_json::json!("0".repeat(64)),
                                "wrong-revision" => {
                                    let revision = changed["terminalRevision"].as_u64().unwrap();
                                    changed["terminalRevision"] = serde_json::json!(revision.checked_add(1).unwrap());
                                }
                                _ => unreachable!(),
                            }
                            assert_eq!(store.db.execute(
                                "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
                                params![&native, &key, changed.to_string()],
                            ).unwrap(), 1);
                        }
                        // The score and binding still pass; only the durable
                        // seat receipt is wrong. The real finalization gate
                        // must reject without changing Ticket/request/mandate.
                        assert!(architect::verified_council_pass(&store, &reviewed), "{fault}");
                        let unchanged = superagent::get_ticket(&store, &ticket.id).unwrap();
                        assert!(current_binding_valid(&store, &current, &unchanged, &reviewed).unwrap(), "{fault}");
                        assert!(workspace_binding_current(&store, &current), "{fault}");
                        assert!(matches!(persist_finalization(&store, &current, &reviewed, "passed", None, &fence, commit).unwrap(), Finalization::InvalidEvidence), "{fault}");
                        assert_eq!(before(&store), 0, "{fault}");
                        assert_eq!(request_for_ticket(&store, &ticket.id).unwrap().unwrap(), current);
                        let unchanged = superagent::get_ticket(&store, &ticket.id).unwrap();
                        assert_eq!((unchanged.state.as_str(), unchanged.revision), ("waiting_review", ticket.revision));
                        assert!(!superagent::mandate(&store, &ticket.id).unwrap().revoked);
                        // Restore the exact genuine receipt for the next
                        // independent fault and the final positive control.
                        if fault == "missing" {
                            assert_eq!(store.db.execute(
                                "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                                 VALUES(?1,?2,'council_review_receipt',?3,?4)",
                                params![&native, &key, &content, &worker_id],
                            ).unwrap(), 1);
                        } else if fault == "duplicate" {
                            assert_eq!(store.db.execute(
                                "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                                params![&native, &duplicate_key],
                            ).unwrap(), 1);
                        } else {
                            assert_eq!(store.db.execute(
                                "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
                                params![&native, &key, &content],
                            ).unwrap(), 1);
                        }
                        assert!(architect::verified_council_task_evidence(&store, &reviewed).is_some());
                    }
                }
                assert_eq!(finalize_native_root_locked(&store, &native, &fence, commit).unwrap(), should_pass);
                assert_eq!(before(&store), i64::from(should_pass));
                assert_eq!(finalize_native_root_locked(&store, &native, &fence, commit).unwrap(), should_pass);
                assert_eq!(before(&store), i64::from(should_pass));
                let saved = superagent::get_ticket(&store, &ticket.id).unwrap();
                if should_pass {
                    assert!(matches!(saved.state.as_str(), "completed" | "waiting_approval"));
                } else {
                    assert_eq!(saved.state, "waiting_review");
                    let root = architect::load(&store, &native).unwrap().unwrap();
                    assert!(architect::superagent_council_human_acceptance_ready(&store, &root));
                }
                drop(store);
                drop(fence);
                drop(state);
                let _ = remove_workspace_snapshot_for_database(&path, &frozen.id);
                fs::remove_dir_all(root_path).unwrap();
            }
        }).await;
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
    fn correlated_current_native_pass_returns_one_receipt_and_opaque_evidence_read() {
        let mut store=fixture();
        let (saved, session, first) = approved_native_task(&mut store, "positive");
        assert!(first.native_pass_verified, "native observation: {first:?}");
        assert!(first.ticket_artifact_bound);
        assert!(first.review_started_after_binding);
        assert!(first.native_approved);
        assert_eq!(first.approval_receipt.as_ref().unwrap().verdict,"approved");
        assert_eq!(first.approval_receipt.as_ref().unwrap().ticket_id,saved.id);
        assert_eq!(first.evidence_refs.len(), 1);
        assert!(first.evidence_refs[0].starts_with("native-council-evidence:v1:"));
        assert_eq!(first.evidence_refs, first.approval_receipt.as_ref().unwrap().evidence_refs);
        assert!(serde_json::to_value(&first).unwrap().get("authorizedEvidence").is_none(),
            "the observation must carry only an opaque reference, never the evidence body");

        let task_client = test_task_client(&store, &saved.id, None);
        let request_id = first.approval_receipt.as_ref().unwrap().request_id.clone();
        let evidence = read_task_evidence(&store, &task_client, &request_id, &first.evidence_refs[0]).unwrap();
        assert!(evidence["cycleId"].is_string());

        let replay=request_task_review(&store,&task_client).unwrap().unwrap();
        assert_eq!(replay.approval_receipt,first.approval_receipt,"the correlated terminal receipt is immutable across replay");
        assert_eq!(replay.evidence_refs,first.evidence_refs);
        assert_eq!(store.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_task_request'",[&session],|row|row.get(0),
        ).unwrap(),1);
        assert_eq!(store.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_task_receipt'",[&session],|row|row.get(0),
        ).unwrap(),1);

        store.db.execute("UPDATE sa_tickets SET revision=revision+1 WHERE id=?1",[&saved.id]).unwrap();
        let revised=superagent::get_ticket(&store,&saved.id).unwrap();
        let denied=inspect(&store,&revised).unwrap().unwrap();
        assert!(!denied.ticket_artifact_bound);
        assert!(!denied.native_approved);
        assert!(denied.evidence_refs.is_empty());
        assert!(read_task_evidence(&store, &task_client, &request_id, &first.evidence_refs[0]).is_err());
    }

    #[test]
    fn native_task_request_replay_with_changed_caller_or_content_is_denied() {
        let mut store=fixture();
        let (_,session)=settled(&mut store,"request-replay");
        persist_task_record(&store,&session,"native-request-key","council_task_request","exact-request","superagent-ticket:a").unwrap();
        persist_task_record(&store,&session,"native-request-key","council_task_request","exact-request","superagent-ticket:a").unwrap();
        assert!(persist_task_record(&store,&session,"native-request-key","council_task_request","changed-request","superagent-ticket:a").unwrap_err().contains("council_task_replay_mismatch"));
        assert!(persist_task_record(&store,&session,"native-request-key","council_task_request","exact-request","superagent-ticket:b").unwrap_err().contains("council_task_replay_mismatch"));
    }

    #[test]
    fn task_evidence_read_rejects_wrong_caller_task_assignment_digest_policy_and_foreign_refs() {
        let mut store = fixture();
        let (ticket, _, observation) = approved_native_task(&mut store, "evidence-owner");
        let receipt = observation.approval_receipt.as_ref().unwrap();
        let evidence_ref = &observation.evidence_refs[0];
        let task_client = test_task_client(&store, &ticket.id, None);
        let foreign_client = test_task_client(&store, &ticket.id, Some("foreign-task-client"));
        assert!(read_task_evidence_for_client(
            &store, &foreign_client, &receipt.request_id, evidence_ref,
        ).unwrap_err().contains("caller"));

        let (foreign_ticket, _, foreign_observation) = approved_native_task(&mut store, "evidence-foreign");
        assert!(read_task_evidence(
            &store,
            &task_client,
            &receipt.request_id,
            &foreign_observation.evidence_refs[0],
        ).unwrap_err().contains("authorize"));
        let foreign_task_client = test_task_client(&store, &foreign_ticket.id, None);
        assert!(read_task_evidence(
            &store, &foreign_task_client, &receipt.request_id, evidence_ref,
        ).is_err());

        for (field, forged_value) in [
            ("callerId", "superagent-ticket:forged"),
            ("taskId", "foreign-task"),
            ("assignmentId", "foreign-assignment"),
            ("artifactSha256", "0000000000000000000000000000000000000000000000000000000000000000"),
            ("policyFingerprint", "1111111111111111111111111111111111111111111111111111111111111111"),
        ] {
            let mut isolated = fixture();
            let (bound_ticket, session, bound_observation) = approved_native_task(&mut isolated, &format!("tamper-{field}"));
            let bound_receipt = bound_observation.approval_receipt.as_ref().unwrap();
            let bound_client = test_task_client(&isolated, &bound_ticket.id, None);
            isolated.db.execute(
                "UPDATE architect_requests
                 SET content=json_set(content,?3,?4)
                 WHERE parent_session_id=?1 AND key=?2 AND kind='council_task_request'",
                params![session, bound_receipt.request_id, format!("$.{field}"), forged_value],
            ).unwrap();
            assert!(read_task_evidence(
                &isolated,
                &bound_client,
                &bound_receipt.request_id,
                &bound_observation.evidence_refs[0],
            ).is_err(), "forged request field {field} must be denied");
        }

        let request_id = receipt.request_id.clone();
        let duplicate = serde_json::to_string(receipt).unwrap();
        let session_id = receipt.task_id.clone();
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'duplicate-terminal-receipt','council_task_receipt',?2,?3)",
            params![session_id, duplicate, receipt.caller_id],
        ).unwrap();
        assert!(read_task_evidence(
            &store, &task_client, &request_id, evidence_ref,
        ).unwrap_err().contains("duplicate"));
    }

    #[test]
    fn task_request_and_terminal_receipt_replay_stably_after_database_restart() {
        let (mut store, path) = fixture_with_path();
        let (ticket, session, first) = approved_native_task(&mut store, "restart");
        let receipt = first.approval_receipt.clone().unwrap();
        let evidence_ref = first.evidence_refs[0].clone();
        let task_client = test_task_client(&store, &ticket.id, None);
        drop(store);

        let reopened = Store::open(&path).unwrap();
        let replay = request_task_review(&reopened, &task_client).unwrap().unwrap();
        assert_eq!(replay.approval_receipt, Some(receipt.clone()));
        assert_eq!(replay.evidence_refs, vec![evidence_ref.clone()]);
        assert!(read_task_evidence(&reopened, &task_client, &receipt.request_id, &evidence_ref)
            .unwrap()["cycleId"].is_string());
        assert_eq!(reopened.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_task_request'",
            [&session], |row| row.get(0),
        ).unwrap(), 1);
        assert_eq!(reopened.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_task_receipt'",
            [&session], |row| row.get(0),
        ).unwrap(), 1);
    }

    #[test]
    fn task_request_only_observes_the_existing_council_and_reads_deny_after_revocation() {
        let mut store = fixture();
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Read-only issued task client".into(),
            coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        superagent::change_enabled(&store, &config.id, config.policy_revision, true).unwrap();
        let (admitted, launched) = superagent::admit(
            &mut store, &config.id, "Read-only Council request", "read-only-request", false,
        ).unwrap();
        assert!(launched);
        let capability = superagent::issue_task_client_capability(&store, &admitted).unwrap();
        let session = superagent::assignment_session(&store, &admitted.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        assert!(superagent::on_run_finished(&store, &session, true, "Read-only task artifact").unwrap());
        let ticket = superagent::get_ticket(&store, &admitted.id).unwrap();
        let task_client = superagent::authorize_task_client_capability(
            &store, &ticket.id, &capability,
        ).unwrap();
        attach_correlated_passing_reviews(&store, &session);
        let team_before: String = store.db.query_row(
            "SELECT content FROM architect_teams WHERE session_id=?1", [&session], |row| row.get(0),
        ).unwrap();
        let workers_before = architect::load(&store, &session).unwrap().unwrap().workers.len();
        let assignment_count_before = store.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1", [&ticket.id], |row| row.get(0),
        ).unwrap();
        let request = request_task_review(&store, &task_client).unwrap().unwrap();
        let receipt = request.approval_receipt.unwrap();
        assert!(read_task_evidence(
            &store, &task_client, &receipt.request_id, &request.evidence_refs[0],
        ).is_ok());
        let team_after: String = store.db.query_row(
            "SELECT content FROM architect_teams WHERE session_id=?1", [&session], |row| row.get(0),
        ).unwrap();
        assert_eq!(team_after, team_before, "task review request/read must not mutate the Council team");
        assert_eq!(architect::load(&store, &session).unwrap().unwrap().workers.len(), workers_before,
            "task review request must not dispatch a second Council or remediation worker");
        assert_eq!(store.db.query_row::<i64,_,_>(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1", [&ticket.id], |row| row.get(0),
        ).unwrap(), assignment_count_before);
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state, "waiting_approval");

        store.db.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1", [&ticket.id]).unwrap();
        assert!(read_task_evidence(
            &store, &task_client, &receipt.request_id, &request.evidence_refs[0],
        ).unwrap_err().contains("stale or revoked"));
    }

    #[test]
    fn command_boundary_denies_foreign_or_forged_capabilities_before_council_access() {
        let mut store = fixture();
        let config = superagent::create_configuration(&store, NewOrchestration {
            name: "Command boundary capability binding".into(),
            coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        superagent::change_enabled(&store, &config.id, config.policy_revision, true).unwrap();

        let (first, first_launched) = superagent::admit(
            &mut store, &config.id, "First task", "boundary-first", false,
        ).unwrap();
        assert!(first_launched);
        let first_capability = superagent::issue_task_client_capability(&store, &first).unwrap();
        let first_session = superagent::assignment_session(&store, &first.id).unwrap().unwrap();
        assert!(superagent::on_run_finished(
            &store, &first_session, true, "First task evidence",
        ).unwrap());
        let (second, second_launched) = superagent::admit(
            &mut store, &config.id, "Second task", "boundary-second", false,
        ).unwrap();
        assert!(second_launched);
        let second_capability = superagent::issue_task_client_capability(&store, &second).unwrap();
        assert_ne!(first_capability, second_capability);

        let foreign_request_error = crate::superagent_council_task_request_for_client(
            &store, &first.id, &second_capability,
        ).expect_err("foreign capability must fail at the command boundary");
        assert!(foreign_request_error.contains("task_client_denied"));
        let forged_request_error = crate::superagent_council_task_request_for_client(
            &store, &first.id, "callerId=superagent-ticket:forged",
        ).expect_err("callerId text must not authenticate a request");
        assert!(forged_request_error.contains("task_client_denied"));

        let foreign_read_error = crate::superagent_council_evidence_read_for_client(
            &store,
            &first.id,
            &second_capability,
            "native-council-request:foreign",
            "native-council-evidence:v1:foreign",
        ).expect_err("foreign capability must fail before evidence lookup");
        assert!(foreign_read_error.contains("task_client_denied"));
        assert_eq!(store.db.query_row::<i64, _, _>(
            "SELECT COUNT(*) FROM architect_requests WHERE kind='council_task_request'",
            [], |row| row.get(0),
        ).unwrap(), 0, "denied requests must not create task-client records");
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

    fn save_test_team(store: &Store, team: &architect::TeamSnapshot) {
        store.db.execute(
            "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)
             ON CONFLICT(session_id) DO UPDATE SET content=excluded.content",
            params![team.session_id, serde_json::to_string(team).unwrap()],
        ).unwrap();
    }

    fn test_council_record(store: &Store, session: &str, key: &str, kind: &str, value: Value) {
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,?2,?3,?4,'fixture')",
            params![session, key, kind, value.to_string()],
        ).unwrap();
    }

    fn test_review_receipt(team: &architect::TeamSnapshot, worker: &architect::Worker) -> Value {
        let binding = worker.reviewer_binding.as_ref().unwrap();
        let policy = serde_json::to_vec(&(
            &binding.snapshot.tool_policy, &binding.reviewer_bot_id,
            &binding.snapshot.bot_context, &binding.snapshot.skills,
            &binding.composition_mode, &binding.delivery_id, &binding.parent_council,
        )).unwrap();
        json!({
            "schemaVersion":1,
            "requestId":format!("native-council-request:{}:{}:1",binding.council_cycle_id,worker.id),
            "cycleId":binding.council_cycle_id,"taskId":team.session_id,"assignmentId":worker.id,
            "policyFingerprint":sha256(&policy),"artifactDigest":sha256(binding.artifact_revision.as_bytes()),
            "verdict":"passed","findingsRefs":[],"evidenceRefs":[],
            "terminalRevision":worker.result_revision,
            "idempotencyKey":format!("native-council-terminal:{}:{}:1",binding.council_cycle_id,worker.id)
        })
    }

    fn test_criterion_outcome(
        team: &architect::TeamSnapshot, worker: &architect::Worker,
        root_cycle: &str, artifact_revision: &str, parent_seat: Option<&str>,
    ) -> Value {
        let cycle = format!("{}:{}", team.session_id, team.council_since);
        json!({
            "schemaVersion":1,"rootCycleId":root_cycle,"taskId":team.session_id,
            "taskCycleId":cycle,"childCycleId":parent_seat.map(|_| cycle.as_str()),
            "round":1,"seatId":worker.id,"parentSeatId":parent_seat,"attempt":1,
            "artifactRevision":artifact_revision,
            "outcome":{"criterionId":"coverage","score":9.5,"verifiedEvidenceRefs":[]}
        })
    }

    /// Persist the same authority, composed quota, child ownership and
    /// terminal contracts consumed by the real native gate, without launching a CLI.
    fn completed_composed_task(store: &mut Store, mode: &str) -> (superagent::Ticket, String) {
        let (ticket, session) = completed_native_task(store, mode);
        attach_correlated_passing_reviews(store, &session);
        let mut team = architect::load(store, &session).unwrap().unwrap();
        let template = team.workers[0].clone();
        team.workers.clear();
        store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1
             AND kind IN ('reviewer_authority','council_review_receipt')", [&session],
        ).unwrap();
        let nested = json!({
            "template":"validated_default","childCriteriaSource":"architect","childReviewerCount":2,
            "target":9.0,"maxRounds":2,"escalation":"always","userForced":false
        });
        let sources: Vec<(&str, &str)> = match mode {
            "M3" => vec![("direct-bot", "direct")],
            "M5" => vec![("nested-bot", "nested")],
            "M7" => vec![("direct-bot", "direct"), ("nested-bot", "nested")],
            _ => panic!("unsupported composed fixture"),
        };
        let roster = sources.iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>();
        for (id, _) in &sources {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',1,1)", [id],
            ).unwrap();
        }
        let selected = sources.iter().map(|(id, source)| {
            let mut value = json!({"botId":id,"mode":source,"required":true});
            if *source == "nested" { value["nested"] = nested.clone(); }
            value
        }).collect::<Vec<_>>();
        let composition = json!({
            "schemaVersion":1,"automatic":{"enabled":true,"count":1},"selected":selected,
            "criteriaSource":"architect","criteria":[{
                "id":"coverage","lens":"coverage","description":"Review the frozen artifact.",
                "required":true,"target":9.0,"evidenceRequired":false,"source":"architect"
            }],"strategy":"parallel",
            "limits":{"maxDepth":2,"maxRootSeats":8,"maxConcurrentLeaves":8,
                      "maxLeafReviewsPerRound":32,"timeoutMs":3600000,"maxEstimatedCostMicros":null}
        });
        let config = team.config.council.as_mut().unwrap();
        config.reviewers = 1;
        config.reviewer_bot_ids = roster.clone();
        config.composition = Some(serde_json::from_value(composition.clone()).unwrap());
        config.validate_composition().unwrap();
        save_test_team(store, &team);
        let client = test_task_client(store, &ticket.id, None);
        bind_finished(store, &ticket.id, &client.assignment_id, &session).unwrap();
        let bound_at: i64 = store.db.query_row(
            "SELECT bound_at FROM sa_council_targets WHERE ticket_id=?1", [&ticket.id], |row| row.get(0),
        ).unwrap();
        let cycle = format!("{}:{}", session, team.council_since);
        for index in 0..=sources.len() {
            let mut worker = template.clone();
            worker.id = format!("composed-{index}");
            worker.session_id = store.create_session("project", "codex", "default", "ask").unwrap().id;
            worker.created_at = bound_at + index as i64 + 1;
            worker.updated_at = worker.created_at + 1;
            worker.result_revision = 20 + index as u64;
            let seat = worker.council.as_mut().unwrap();
            seat.lens = format!("lens-{index}");
            seat.score = Some(9.5);
            seat.started_at = worker.created_at;
            let mut binding = architect::reviewer_security::ReviewerBinding::native(
                &team, &worker.id, worker.created_at, &worker.provider, &worker.model,
                worker.council.as_ref().unwrap(),
            );
            binding.composition_mode = Some("direct".into());
            if index > 0 {
                let (bot_id, source) = sources[index - 1];
                binding.reviewer_bot_id = Some(bot_id.into());
                binding.composition_mode = Some(source.into());
                binding.roster_bot_ids = roster.clone();
                binding.snapshot.bot_context = Some(architect::reviewer_security::ReviewerBotContext::from_bot(
                    &bots::get(store, bot_id).unwrap(),
                ));
            }
            architect::reviewer_security::record_native_authority(store, &session, &binding).unwrap();
            worker.reviewer_binding = Some(binding.clone());
            if binding.composition_mode.as_deref() == Some("nested") {
                let mut child = team.clone();
                child.session_id = worker.session_id.clone();
                child.council_since = bound_at + 10;
                child.workers.clear();
                let mut child_composition = composition.clone();
                child_composition["automatic"]["count"] = json!(2);
                child_composition["selected"] = json!([]);
                let child_config = child.config.council.as_mut().unwrap();
                child_config.reviewers = 2;
                child_config.reviewer_bot_ids.clear();
                child_config.composition = Some(serde_json::from_value(child_composition).unwrap());
                let child_cycle = format!("{}:{}", child.session_id, child.council_since);
                for leaf_index in 0..2 {
                    let mut leaf = template.clone();
                    leaf.id = format!("leaf-{leaf_index}");
                    leaf.session_id = store.create_session("project", "codex", "default", "ask").unwrap().id;
                    leaf.created_at = child.council_since + leaf_index + 1;
                    leaf.council.as_mut().unwrap().started_at = leaf.created_at;
                    leaf.council.as_mut().unwrap().lens = format!("leaf-lens-{leaf_index}");
                    leaf.council.as_mut().unwrap().score = Some(9.5);
                    let mut leaf_binding = architect::reviewer_security::ReviewerBinding::native(
                        &child, &leaf.id, leaf.created_at, &leaf.provider, &leaf.model,
                        leaf.council.as_ref().unwrap(),
                    );
                    leaf_binding.parent_council = Some(architect::reviewer_security::ReviewerParentBinding {
                        session_id: session.clone(), council_cycle_id: cycle.clone(),
                        artifact_revision: binding.artifact_revision.clone(), seat_id: worker.id.clone(), depth: 1,
                    });
                    architect::reviewer_security::record_native_authority(store, &child.session_id, &leaf_binding).unwrap();
                    leaf.reviewer_binding = Some(leaf_binding);
                    store.message(&leaf.session_id, "assistant", "Council score: 9.5/10").unwrap();
                    // Each child review is part of the root's persisted usage ledger.
                    // A fabricated passing child receipt without these records cannot
                    // establish a verified native child Council terminal.
                    let unknown = json!({"status":"unknown"});
                    test_council_record(store, &session, &format!("child-usage-{leaf_index}"),
                        "council_usage_record", json!({
                            "id":format!("native-council-usage:{child_cycle}:{}:{}", leaf.id, leaf.attempt),
                            "rootCycleId":cycle,"childCycleId":child_cycle,
                            "attemptId":format!("{}:{}", leaf.id, leaf.attempt),
                            "reviewerId":leaf.profile_id,"roundId":format!("{child_cycle}:1"),
                            "seatId":leaf.id,"scope":"child","phase":"review","strategy":"parallel",
                            "queueWaitMs":unknown,"elapsedMs":unknown,"retries":unknown,
                            "escalations":unknown,"inputTokens":unknown,"outputTokens":unknown,
                            "requestCount":unknown,"terminalStatus":"passed",
                            "budgetConsumption":{"concurrentLeaves":unknown,"leafReviews":unknown,
                                "estimatedCostMicros":unknown}
                        }));
                    test_council_record(store, &session, &format!("leaf-receipt-{leaf_index}"),
                        "council_review_receipt", test_review_receipt(&child, &leaf));
                    test_council_record(store, &session, &format!("child-outcome-{leaf_index}"),
                        "council_criterion_outcome", test_criterion_outcome(
                            &child, &leaf, &cycle, &binding.artifact_revision, Some(&worker.id),
                        ));
                    test_council_record(store, &child.session_id, &format!("leaf-outcome-{leaf_index}"),
                        "council_criterion_outcome", test_criterion_outcome(
                            &child, &leaf, &child_cycle,
                            &leaf.reviewer_binding.as_ref().unwrap().artifact_revision, None,
                        ));
                    child.workers.push(leaf);
                }
                save_test_team(store, &child);
                store.db.execute("INSERT INTO architect_workers VALUES(?1,?2,?3)",
                    params![session, worker.id, child.session_id]).unwrap();
                test_council_record(store, &session, &format!("native-council-child:{cycle}:{}",worker.id),
                    "council_child_link", json!({
                        "schemaVersion":1,"rootSessionId":session,"rootWorkerId":worker.id,
                        "rootCouncilCycleId":cycle,"rootRound":1,"rootArtifactRevision":binding.artifact_revision,
                        "rootDispatchRevision":team.dispatch_revision,"rootChangedAt":0,
                        "childSessionId":child.session_id,"childCouncilCycleId":child_cycle,
                        "deliveryId":null,"depth":1,"timeoutAt":storage::now()+3600000,
                        "maxConcurrentLeaves":8,"maxLeafReviewsPerRound":32,"maxEstimatedCostMicros":null,
                        "nested":nested,"binding":binding,"createdAt":worker.created_at
                    }));
                let child_snapshot = serde_json::to_vec(&(
                    &child.session_id, child.council_since, child.dispatch_revision,
                    child.changed_at, &child.config.council, &child.workers,
                )).unwrap();
                let root_review = test_review_receipt(&team, &worker);
                test_council_record(store, &session, "child-receipt", "council_child_receipt", json!({
                    "rootCycleId":cycle,"parentSeatId":worker.id,"childCycleId":child_cycle,
                    "botId":binding.reviewer_bot_id,"artifactRevision":binding.artifact_revision,
                    "policyFingerprint":root_review["policyFingerprint"],"status":"passed","minScore":9.5,
                    "leafScoreRefs":["leaf-0:1","leaf-1:1"],"findingsRefs":[],"evidenceRefs":[],
                    "snapshotFingerprint":sha256(&child_snapshot)
                }));
            } else {
                // Native-composed authority checks the latest scored reply of
                // every direct root reviewer, including automatic reviewers.
                store.message(&worker.session_id, "assistant", "Council score: 9.5/10").unwrap();
                test_council_record(store, &session, &format!("root-receipt-{index}"),
                    "council_review_receipt", test_review_receipt(&team, &worker));
                test_council_record(store, &session, &format!("root-outcome-{index}"),
                    "council_criterion_outcome", test_criterion_outcome(
                        &team, &worker, &cycle, &binding.artifact_revision, None,
                    ));
            }
            team.workers.push(worker);
        }
        for worker in team.workers.iter().filter(|worker|
            worker.reviewer_binding.as_ref().is_some_and(|binding|
                binding.composition_mode.as_deref() != Some("nested")))
        {
            let unknown = json!({"status":"unknown"});
            let reviewer_id = worker.reviewer_binding.as_ref().unwrap()
                .reviewer_bot_id.clone().unwrap_or_else(|| worker.profile_id.clone());
            test_council_record(store, &session, &format!("root-usage-{}", worker.id),
                "council_usage_record", json!({
                    "id":format!("native-council-usage:{cycle}:{}:{}", worker.id, worker.attempt),
                    "rootCycleId":cycle,"attemptId":format!("{}:{}", worker.id, worker.attempt),
                    "reviewerId":reviewer_id,"roundId":format!("{cycle}:1"),
                    "seatId":worker.id,"scope":"root","phase":"review","strategy":"parallel",
                    "queueWaitMs":unknown,"elapsedMs":unknown,"retries":unknown,"escalations":unknown,
                    "inputTokens":unknown,"outputTokens":unknown,"requestCount":unknown,
                    "terminalStatus":"passed",
                    "budgetConsumption":{"concurrentLeaves":unknown,"leafReviews":unknown,
                        "estimatedCostMicros":unknown}
                }));
        }
        save_test_team(store, &team);
        (ticket, session)
    }

    #[test]
    fn composed_m3_m5_m7_issue_one_receipt_authorize_evidence_and_replay_after_restart() {
        for mode in ["M3", "M5", "M7"] {
            let (mut store, path) = fixture_with_path();
            let (ticket, session) = completed_composed_task(&mut store, mode);
            let team = architect::load(&store, &session).unwrap().unwrap();
            let config = team.config.council.as_ref().unwrap();
            let frozen_required = config.reviewers + config.reviewer_bot_ids.len();
            let round_seats = team.workers.iter().filter(|worker| {
                worker.council.as_ref().is_some_and(|seat| seat.round == 1)
            }).collect::<Vec<_>>();
            assert!(round_seats.iter().all(|worker| worker.reviewer_binding.as_ref()
                .is_some_and(|binding| binding.required_reviewers == Some(frozen_required))),
                "{mode}: every binding must retain the frozen composed quota");
            if mode == "M7" {
                assert_eq!(frozen_required, 3);
                for worker in round_seats.iter().filter(|worker| worker.reviewer_binding.as_ref()
                    .is_some_and(|binding| binding.reviewer_bot_id.is_some())) {
                    worker.reviewer_binding.as_ref().unwrap().validate(&team, worker).unwrap();
                }
            }
            let client = test_task_client(&store, &ticket.id, None);
            let first = request_task_review(&store, &client).unwrap().unwrap();
            assert!(first.native_pass_verified, "{mode}: {first:?}");
            assert!(first.review_started_after_binding, "{mode}: frozen allocation must include automatic seats");
            assert!(first.native_approved, "{mode}: {first:?}");
            let receipt = first.approval_receipt.clone().unwrap();
            assert_eq!(receipt.verdict, "approved");
            assert_eq!(receipt.evidence_refs.len(), 1);
            let reference = &receipt.evidence_refs[0];
            assert!(reference.starts_with("native-council-evidence:v1:"));
            assert!(serde_json::to_value(&first).unwrap().get("authorizedEvidence").is_none());
            let evidence = read_task_evidence(&store, &client, &receipt.request_id, reference).unwrap();
            assert_eq!(evidence["childReceipts"].as_array().unwrap().len(), usize::from(mode != "M3"));
            let foreign = test_task_client(&store, &ticket.id, Some("foreign-caller"));
            assert!(read_task_evidence(&store, &foreign, &receipt.request_id, reference).is_err());
            assert!(request_task_review(&store, &foreign).unwrap_err().contains("replay_mismatch"));
            assert!(read_task_evidence(&store, &client, &receipt.request_id, "native-council-evidence:v1:foreign").is_err());
            assert_eq!(request_task_review(&store, &client).unwrap().unwrap().approval_receipt, Some(receipt.clone()));
            drop(store);
            let reopened = Store::open(&path).unwrap();
            assert_eq!(request_task_review(&reopened, &client).unwrap().unwrap().approval_receipt, Some(receipt.clone()));
            assert_eq!(read_task_evidence(&reopened, &client, &receipt.request_id, reference).unwrap(), evidence);
            for kind in ["council_task_request", "council_task_receipt"] {
                assert_eq!(reopened.db.query_row::<i64,_,_>(
                    "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind=?2",
                    params![session, kind], |row| row.get(0),
                ).unwrap(), 1, "{mode}: {kind} is persisted exactly once");
            }
            reopened.db.execute("UPDATE sa_mandates SET revoked=1 WHERE ticket_id=?1", [&ticket.id]).unwrap();
            assert!(read_task_evidence(&reopened, &client, &receipt.request_id, reference).is_err());
        }
    }

    #[test]
    fn composed_receipts_do_not_authorize_missing_foreign_stale_or_nonpassing_seats() {
        for mode in ["M3", "M5", "M7"] {
            for fault in ["missing_automatic", "stale_start", "accepted", "missing_receipt", "foreign_child", "stale_child_start"] {
                if mode == "M3" && matches!(fault, "foreign_child" | "stale_child_start") { continue; }
                let mut store = fixture();
                let (ticket, session) = completed_composed_task(&mut store, mode);
                let mut team = architect::load(&store, &session).unwrap().unwrap();
                match fault {
                    "missing_automatic" => { team.workers.remove(0); }
                    "stale_start" => { team.workers[0].council.as_mut().unwrap().started_at = 1; }
                    "accepted" => { team.council_status.as_mut().unwrap().state = "accepted".into(); }
                    "missing_receipt" => {
                        store.db.execute("DELETE FROM architect_requests WHERE parent_session_id=?1 AND key='root-receipt-0'", [&session]).unwrap();
                    }
                    "foreign_child" => {
                        store.db.execute("UPDATE architect_requests SET content=json_set(content,'$.rootCycleId','foreign:1')
                            WHERE parent_session_id=?1 AND kind='council_child_receipt'", [&session]).unwrap();
                    }
                    "stale_child_start" => {
                        let parent = team.workers.iter().find(|worker| {
                            worker.reviewer_binding.as_ref().unwrap().composition_mode.as_deref() == Some("nested")
                        }).unwrap();
                        let mut child = architect::load(&store, &parent.session_id).unwrap().unwrap();
                        child.workers[0].council.as_mut().unwrap().started_at = 1;
                        save_test_team(&store, &child);
                        let snapshot = serde_json::to_vec(&(
                            &child.session_id, child.council_since, child.dispatch_revision,
                            child.changed_at, &child.config.council, &child.workers,
                        )).unwrap();
                        store.db.execute("UPDATE architect_requests SET content=json_set(content,'$.snapshotFingerprint',?2)
                            WHERE parent_session_id=?1 AND kind='council_child_receipt'",
                            params![session, sha256(&snapshot)]).unwrap();
                        assert!(architect::verified_council_pass(&store, &team),
                            "{mode}: native pass alone does not prove child review started after task binding");
                    }
                    _ => unreachable!(),
                }
                save_test_team(&store, &team);
                let client = test_task_client(&store, &ticket.id, None);
                let observation = request_task_review(&store, &client).unwrap().unwrap();
                assert!(!observation.native_approved, "{mode}/{fault}: {observation:?}");
                assert!(observation.evidence_refs.is_empty());
                assert!(!observation.approval_receipt.unwrap().approved);
            }
        }
    }

    #[test]
    fn legacy_m2_selected_roster_still_authorizes_receipt_evidence_and_replay() {
        let mut store = fixture();
        let (ticket, session) = completed_native_task(&mut store, "legacy-selected");
        let mut team = architect::load(&store, &session).unwrap().unwrap();
        let roster = vec!["legacy-a".to_string(), "legacy-b".to_string()];
        let config = team.config.council.as_mut().unwrap();
        config.reviewer_bot_ids = roster.clone();
        config.reviewers = 0;
        assert!(config.composition.is_none());
        save_test_team(&store, &team);
        let client = test_task_client(&store, &ticket.id, None);
        bind_finished(&store, &ticket.id, &client.assignment_id, &session).unwrap();
        attach_correlated_passing_reviews(&store, &session);
        team = architect::load(&store, &session).unwrap().unwrap();
        store.db.execute("DELETE FROM architect_requests WHERE parent_session_id=?1
            AND kind IN ('reviewer_authority','council_review_receipt')", [&session]).unwrap();
        for (index, bot_id) in roster.iter().enumerate() {
            store.db.execute("INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                VALUES(?1,?1,'project','codex','default','plan',1,1)", [bot_id]).unwrap();
            let worker = &mut team.workers[index];
            let binding = worker.reviewer_binding.as_mut().unwrap();
            binding.reviewer_bot_id = Some(bot_id.clone());
            binding.roster_bot_ids = roster.clone();
            binding.required_reviewers = Some(roster.len());
            binding.snapshot.bot_context = Some(architect::reviewer_security::ReviewerBotContext::from_bot(
                &bots::get(&store, bot_id).unwrap(),
            ));
            architect::reviewer_security::record_native_authority(&store, &session, binding).unwrap();
        }
        for worker in &team.workers {
            test_council_record(&store, &session, &format!("legacy-receipt-{}", worker.id),
                "council_review_receipt", test_review_receipt(&team, worker));
        }
        save_test_team(&store, &team);
        let first = request_task_review(&store, &client).unwrap().unwrap();
        assert!(first.native_approved, "{first:?}");
        let receipt = first.approval_receipt.clone().unwrap();
        assert!(read_task_evidence(&store, &client, &receipt.request_id, &first.evidence_refs[0]).is_ok());
        assert_eq!(request_task_review(&store, &client).unwrap().unwrap().approval_receipt, Some(receipt));
    }

}
