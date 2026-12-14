//! Trusted, task-bound native Council admission. This does not dispatch reviewers
//! or create an alternative score/approval engine. Channel delivery admission
//! owns the transaction; only the existing Council may decide a verdict.
use super::{council, CouncilConfig};
use crate::{storage::{self, Store}, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS extended_council_task_requests(
      request_id TEXT PRIMARY KEY,
      delivery_id TEXT NOT NULL UNIQUE REFERENCES extended_channel_council_deliveries(delivery_id) ON DELETE CASCADE,
      session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
      context_json TEXT NOT NULL CHECK(json_valid(context_json)),
      created_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS extended_council_task_requests_session ON extended_council_task_requests(session_id,created_at);
";

/// Schema v45: receipts are written only by the winning native channel settlement.
pub(crate) const RECEIPT_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS extended_council_task_receipts(
      request_id TEXT PRIMARY KEY REFERENCES extended_council_task_requests(request_id) ON DELETE CASCADE,
      delivery_id TEXT NOT NULL UNIQUE REFERENCES extended_channel_council_deliveries(delivery_id) ON DELETE CASCADE,
      session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
      receipt_json TEXT NOT NULL CHECK(json_valid(receipt_json)),
      created_at INTEGER NOT NULL
    );
";

/// Schema v46: remember that a delivery was admitted through the native
/// request boundary independently of the request/receipt rows themselves.
/// Only surviving v44/v45 requests can be backfilled; older unmarked
/// deliveries retain their historical native verdict gate.
pub(crate) const REQUEST_REQUIRED_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS extended_council_task_request_required(
      delivery_id TEXT PRIMARY KEY REFERENCES extended_channel_council_deliveries(delivery_id) ON DELETE CASCADE
    );
    INSERT OR IGNORE INTO extended_council_task_request_required(delivery_id)
      SELECT delivery_id FROM extended_council_task_requests;
    CREATE TRIGGER IF NOT EXISTS extended_council_task_request_required_insert
      AFTER INSERT ON extended_council_task_requests
      BEGIN
        INSERT OR IGNORE INTO extended_council_task_request_required(delivery_id) VALUES(NEW.delivery_id);
      END;
";

/// Schema v47: bind the durable opt-in marker to the underlying delivery,
/// not its optional Council metadata. The marker must survive loss of the
/// Council link, request, receipt or isolated thread while that delivery exists.
pub(crate) const REQUEST_REQUIRED_DELIVERY_SCHEMA: &str = "
    DROP TRIGGER extended_council_task_request_required_insert;
    CREATE TABLE extended_council_task_request_required_v47(
      delivery_id TEXT PRIMARY KEY REFERENCES bot_shared_channel_deliveries(id) ON DELETE CASCADE
    );
    INSERT INTO extended_council_task_request_required_v47(delivery_id)
      SELECT delivery_id FROM extended_council_task_request_required;
    DROP TABLE extended_council_task_request_required;
    ALTER TABLE extended_council_task_request_required_v47 RENAME TO extended_council_task_request_required;
    CREATE TRIGGER extended_council_task_request_required_insert
      AFTER INSERT ON extended_council_task_requests
      BEGIN
        INSERT OR IGNORE INTO extended_council_task_request_required(delivery_id) VALUES(NEW.delivery_id);
      END;
";

pub(crate) fn channel_request_required(store: &Store, delivery_id: &str) -> Result<bool> {
    store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM extended_council_task_request_required WHERE delivery_id=?1)
            OR EXISTS(SELECT 1 FROM extended_council_task_requests WHERE delivery_id=?1)",
        [delivery_id], |row| row.get(0),
    ).map_err(|e| e.to_string())
}

/// Immutable per-delivery scope. The digest covers the admitted *objective*;
/// it is not a verified source-code SHA or an approval token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CouncilTaskReviewRequest {
    pub schema_version: u32,
    pub request_id: String,
    pub delivery_id: String,
    pub session_id: String,
    pub channel_id: String,
    pub source_message_id: String,
    pub executor_bot_id: String,
    pub delivery_cycle_id: String,
    pub objective_sha256: String,
    pub policy_sha256: String,
    /// V2 freezes the local workspace for native file criteria. Requests
    /// without file criteria retain the original serialized form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_sha256: Option<String>,
}

/// Read-only current-cycle projection from the *existing* native Council.
/// It is not a durable terminal receipt or permission to publish an effect.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CouncilTaskInspection {
    pub request: CouncilTaskReviewRequest,
    pub native: council::CouncilInspection,
}

struct ChannelScope {
    session_id: String,
    channel_id: String,
    source_message_id: String,
    executor_bot_id: String,
    delivery_cycle_id: String,
    objective: String,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// Every request, projection and receipt must retain the original local bot
// thread owner, not just a matching delivery ID and cached Council policy.
fn channel_scope(store: &Store, delivery_id: &str) -> Result<ChannelScope> {
    store.db.query_row(
        "SELECT d.session_id,d.channel_id,d.message_id,d.bot_id,c.cycle_id,c.objective
         FROM bot_shared_channel_deliveries d
         JOIN bot_shared_channel_messages m ON m.id=d.message_id AND m.channel_id=d.channel_id
         JOIN extended_channel_council_deliveries c ON c.delivery_id=d.id
           AND c.channel_id=d.channel_id
           AND c.source_message_id=d.message_id
           AND c.executor_bot_id=d.bot_id
         JOIN bot_threads t ON t.session_id=d.session_id AND t.bot_id=d.bot_id
           AND t.channel_id='desktop' AND t.external_id='channel-council:' || d.id
         JOIN sessions s ON s.id=d.session_id
           AND s.remote_device IS NULL AND s.remote_session IS NULL AND s.cloud IS NULL
         WHERE d.id=?1
           AND NOT EXISTS (SELECT 1 FROM machine_threads m
                           WHERE m.session_id=s.id OR m.parent_session_id=s.id)",
        [delivery_id],
        |row| Ok(ChannelScope {
            session_id: row.get(0)?, channel_id: row.get(1)?,
            source_message_id: row.get(2)?, executor_bot_id: row.get(3)?,
            delivery_cycle_id: row.get(4)?, objective: row.get(5)?,
        }),
    ).optional().map_err(|e| e.to_string())?
        .ok_or_else(|| "council_task_denied: linked channel delivery not found.".to_owned())
}

fn frozen_config(store: &Store, session_id: &str) -> Result<(CouncilConfig, bool, i64)> {
    if super::parent_of(store, session_id)?.is_some() {
        return Err("council_task_denied: a reviewer worker cannot own a root request.".into());
    }
    let team = super::load(store, session_id)?
        .ok_or("council_task_denied: native Council task was not configured.")?;
    let config = team.config.council
        .ok_or("council_task_denied: task Council is disabled.")?;
    Ok((config, team.council_since == 0 && team.workers.is_empty(), team.council_since))
}

fn channel_workspace_pin(store: &Store, session_id: &str) -> Result<(std::path::PathBuf, String)> {
    let session = store.session(session_id)?;
    let workspace = store.workspace_root(&session.project_id, Some(session_id))
        .map_err(|_| "council_task_stale: Channel review workspace is unavailable.".to_string())?;
    let scope = serde_json::to_vec(&(
        &session.project_id, &session.worktree_path, &session.worktree_branch, &workspace,
    )).map_err(|e| e.to_string())?;
    Ok((workspace, digest(&scope)))
}

fn request_for(store: &Store, scope: &ChannelScope, delivery_id: &str, config: &CouncilConfig, request_id: String) -> Result<CouncilTaskReviewRequest> {
    // The task-local configuration is not itself evidence of the original
    // Channel opt-in. Admission, replay, inspection and settlement must agree
    // with the originating message policy even for historical deliveries.
    if !crate::bots::shared_channels::channel_council_policy_matches(store, &scope.source_message_id, config)? {
        return Err("council_task_stale: original Channel opt-in differs from the native Council policy.".into());
    }
    let policy = serde_json::to_vec(config).map_err(|e| e.to_string())?;
    let workspace_sha256 = if config.criteria.iter().any(|criterion|
        criterion.native_evidence.as_ref().is_some_and(|check| matches!(check.kind.as_str(),
            "reviewed_file_sha256" | "reviewed_file_text_contains" | "reviewed_file_json_valid" | "reviewed_file_toml_valid")))
    {
        Some(channel_workspace_pin(store, &scope.session_id)?.1)
    } else { None };
    Ok(CouncilTaskReviewRequest {
        schema_version: if workspace_sha256.is_some() { 2 } else { 1 },
        request_id,
        delivery_id: delivery_id.to_owned(),
        session_id: scope.session_id.clone(),
        channel_id: scope.channel_id.clone(),
        source_message_id: scope.source_message_id.clone(),
        executor_bot_id: scope.executor_bot_id.clone(),
        delivery_cycle_id: scope.delivery_cycle_id.clone(),
        objective_sha256: digest(scope.objective.as_bytes()),
        policy_sha256: digest(&policy),
        workspace_sha256,
    })
}

/// Idempotent admission after channel + native team rows exist in the SAME
/// transaction. No permissions, reviewers or approvals are created here.
pub(crate) fn admit_channel(store: &Store, delivery_id: &str) -> Result<CouncilTaskReviewRequest> {
    let scope = channel_scope(store, delivery_id)?;
    let (config, fresh, _) = frozen_config(store, &scope.session_id)?;
    let existing: Option<(String, String, String)> = store.db.query_row(
        "SELECT request_id,session_id,context_json FROM extended_council_task_requests WHERE delivery_id=?1",
        [delivery_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|e| e.to_string())?;
    let candidate = request_for(store, &scope, delivery_id, &config, storage::id())?;
    if let Some((issued_id, issued_session, raw)) = existing {
        let previous: CouncilTaskReviewRequest = serde_json::from_str(&raw)
            .map_err(|_| "council_task_denied: stored request is invalid.")?;
        // Idempotent admission must also authenticate the indexed ownership,
        // not just a matching JSON copy of the original request.
        let same = issued_id == previous.request_id && issued_session == scope.session_id
            && previous == CouncilTaskReviewRequest { request_id: issued_id, ..candidate };
        if !same {
            return Err("council_task_conflict: this delivery was already admitted with different authority or evidence.".into());
        }
        return validated_channel_request(store, &previous.request_id, delivery_id, &scope.session_id);
    }
    // Even an unstarted team cannot mint a replacement identity after its
    // original admission was lost. The independent v46 marker survives loss.
    if channel_request_required(store, delivery_id)? {
        return Err("council_task_denied: admitted native request is missing.".into());
    }
    if !fresh {
        return Err("council_task_denied: a review cannot be admitted after its native cycle started.".into());
    }
    let body = serde_json::to_string(&candidate).map_err(|e| e.to_string())?;
    store.db.execute(
        "INSERT INTO extended_council_task_requests(request_id,delivery_id,session_id,context_json,created_at)
         VALUES(?1,?2,?3,?4,?5)",
        params![candidate.request_id,delivery_id,scope.session_id,body,storage::now()],
    ).map_err(|e| e.to_string())?;
    Ok(candidate)
}

/// Recheck the frozen native delivery identity without constructing an entire
/// Council inspector. Compact Channel rows use this same authority boundary.
fn validated_channel_request(
    store: &Store, request_id: &str, delivery_id: &str, session_id: &str,
) -> Result<CouncilTaskReviewRequest> {
    let raw: String = store.db.query_row(
        "SELECT context_json FROM extended_council_task_requests
         WHERE request_id=?1 AND delivery_id=?2 AND session_id=?3",
        params![request_id,delivery_id,session_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("council_task_denied: request, delivery or task do not match.")?;
    let recorded: CouncilTaskReviewRequest = serde_json::from_str(&raw)
        .map_err(|_| "council_task_denied: stored request is invalid.")?;
    if recorded.request_id != request_id || recorded.delivery_id != delivery_id || recorded.session_id != session_id {
        return Err("council_task_denied: request identity is inconsistent.".into());
    }
    let scope = channel_scope(store, delivery_id)?;
    let (config, fresh, cycle_since) = frozen_config(store, session_id)?;
    // The original request also owns one native Council generation. A later
    // root cycle must not expose its reviewers or terminal proof through an old
    // Channel delivery, even if objective and policy still match.
    let frozen_revision: String = store.db.query_row(
        "SELECT artifact_revision FROM extended_channel_council_deliveries
         WHERE delivery_id=?1 AND channel_id=?2 AND source_message_id=?3 AND executor_bot_id=?4",
        params![delivery_id, &scope.channel_id, &scope.source_message_id, &scope.executor_bot_id],
        |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("council_task_denied: frozen Channel review cycle is missing.")?;
    let matches_cycle = if cycle_since == 0 {
        fresh && frozen_revision == "0"
    } else {
        cycle_since > 0 && frozen_revision == format!("cycle:{cycle_since}")
    };
    if !matches_cycle {
        return Err("council_task_stale: Channel delivery is bound to another native Council cycle.".into());
    }
    let current = request_for(store, &scope, delivery_id, &config, recorded.request_id.clone())?;
    if current != recorded {
        return Err("council_task_stale: source, objective, cycle or policy has changed.".into());
    }
    Ok(recorded)
}

/// Read-only and fail-closed. A stale, missing or malformed native request
/// cannot expose task-private reviewer data through a Channel summary.
pub(crate) fn channel_request_is_current(store: &Store, delivery_id: &str, session_id: &str) -> bool {
    let issued: Option<String> = match store.db.query_row(
        "SELECT request_id FROM extended_council_task_requests
         WHERE delivery_id=?1 AND session_id=?2",
        params![delivery_id,session_id], |row| row.get(0),
    ).optional() {
        Ok(issued) => issued,
        Err(_) => return false,
    };
    issued.as_deref().is_some_and(|request_id| {
        validated_channel_request(store, request_id, delivery_id, session_id).is_ok()
    })
}

/// Before starting or issuing a native child reviewer, revalidate the durable
/// request and require the delivery to still be active. An ordinary direct task
/// or a historical unmarked Channel delivery keeps its existing admission path.
/// Find a modern delivery by any surviving native owner link: changing its
/// mutable session pointer must not make the originally admitted task ordinary.
pub(super) fn require_active_channel_request(store: &Store, session_id: &str) -> Result<()> {
    let mut query = store.db.prepare(
        "SELECT d.id,d.status FROM bot_shared_channel_deliveries d
         WHERE (d.session_id=?1
              OR EXISTS(SELECT 1 FROM extended_council_task_requests r WHERE r.delivery_id=d.id AND r.session_id=?1)
              OR EXISTS(SELECT 1 FROM bot_threads t WHERE t.session_id=?1 AND t.channel_id='desktop'
                        AND t.external_id='channel-council:' || d.id))
         AND (EXISTS(SELECT 1 FROM extended_council_task_request_required r WHERE r.delivery_id=d.id)
              OR EXISTS(SELECT 1 FROM extended_council_task_requests r WHERE r.delivery_id=d.id))
         LIMIT 2",
    ).map_err(|e| e.to_string())?;
    let rows = query.query_map([session_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }).map_err(|e| e.to_string())?;
    let deliveries = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?;
    match deliveries.as_slice() {
        [] => {
            // The request tables are keyed by delivery. Recovery can remove
            // those rows while the isolated native Channel thread survives.
            // A zero-row lookup is therefore not proof of ordinary ownership.
            let isolated: bool = store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_threads WHERE session_id=?1 AND external_id LIKE 'channel-council:%')",
                [session_id], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            if !isolated { return Ok(()) }
            // A genuine pre-request Channel retains its original delivery and
            // message policy. Reuse that native authority check rather than
            // granting ordinary Start/Resume to a detached Channel task.
            let (config, _, _) = frozen_config(store, session_id)?;
            crate::bots::shared_channels::validate_delivery_council(store, session_id, &config)
        },
        [(delivery_id, status)]
            if matches!(status.as_str(), "queued" | "in_progress")
                && channel_request_is_current(store, delivery_id, session_id) =>
        {
            // Frozen request identity alone does not prove that its original
            // Channel, executor and reviewer roster are still eligible.
            let (config, _, _) = frozen_config(store, session_id)?;
            crate::bots::shared_channels::validate_delivery_council(store, session_id, &config)
        }
        _ => Err("council_task_stale: active Channel review request is missing, changed or ambiguous.".into()),
    }
}

/// Resolve a modern Channel file check only inside its frozen native request.
pub(super) fn channel_file_workspace(store: &Store, session_id: &str) -> Result<Option<std::path::PathBuf>> {
    let thread: Option<String> = store.db.query_row(
        "SELECT external_id FROM bot_threads WHERE session_id=?1 AND channel_id='desktop'
         AND external_id LIKE 'channel-council:%'",
        [session_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let Some(thread) = thread else {
        let required: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_shared_channel_deliveries d
             JOIN extended_council_task_request_required r ON r.delivery_id=d.id
             WHERE d.session_id=?1)",
            [session_id], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if required { return Err("council_task_denied: Channel thread ownership is missing.".into()); }
        return Ok(None);
    };
    let delivery_id = thread.strip_prefix("channel-council:")
        .ok_or("council_task_denied: Channel thread identity is invalid.")?;
    let scope = channel_scope(store, delivery_id)?;
    if scope.session_id != session_id {
        return Err("council_task_denied: Channel workspace owner does not match.".into());
    }
    // A historical delivery with no native request keeps its original explicit
    // worktree boundary; it cannot acquire project-folder authority here.
    if !channel_request_required(store, delivery_id)? { return Ok(None); }
    let request_id: String = store.db.query_row(
        "SELECT request_id FROM extended_council_task_requests WHERE delivery_id=?1 AND session_id=?2",
        params![delivery_id, session_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("council_task_denied: admitted native request is missing.")?;
    let request = validated_channel_request(store, &request_id, delivery_id, session_id)?;
    let (workspace, pin) = channel_workspace_pin(store, session_id)?;
    if request.workspace_sha256.as_deref() != Some(pin.as_str()) {
        return Err("council_task_stale: Channel review workspace changed.".into());
    }
    Ok(Some(workspace))
}

/// Native-only scoped read; callers must know this request's exact delivery
/// and session, which are revalidated against persisted ownership and pins.
pub(crate) fn inspect_channel(store: &Store, request_id: &str, delivery_id: &str, session_id: &str) -> Result<CouncilTaskInspection> {
    native_task_snapshot(store, || {
        let recorded = validated_channel_request(store, request_id, delivery_id, session_id)?;
        let native = super::council_inspection_state(store, session_id)?
            .ok_or("council_task_denied: native task inspection is unavailable.")?;
        Ok(CouncilTaskInspection { request: recorded, native })
    })
}


/// Native terminal receipt for one winning, approved Channel delivery.
/// This is correlated evidence, not a bearer token or a substitute for the
/// live native authorization check performed on every read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CouncilTaskTerminalReceipt {
    pub schema_version: u32,
    pub request_id: String,
    pub delivery_id: String,
    pub session_id: String,
    pub root_cycle_id: String,
    pub team_revision: u64,
    /// "passed" or "accepted_by_user"; user acceptance never invents a score.
    pub outcome: String,
    pub lowest_verified_score: Option<f64>,
    /// Digest of the trusted request and current native verdict references,
    /// not a signature, source-code hash, external execution proof or grant.
    pub evidence_sha256: String,
}

/// Host-owned callback identity, persisted in the same native team snapshot
/// as its settled score. No report text is retained in this pin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NativeM2ReportPin {
    cycle_started_at: i64,
    round: usize,
    attempt: usize,
    session_id: String,
    message_id: i64,
    report_sha256: String,
}

pub(super) fn native_m2_report_pin(
    store: &Store, cycle_started_at: i64, worker: &super::Worker, require_complete: bool,
) -> Result<NativeM2ReportPin> {
    let seat = worker.council.as_ref()
        .ok_or("council_task_stale: native M2 reviewer seat disappeared.")?;
    if worker.created_at < cycle_started_at || worker.abandoned || !worker.read_only
        || worker.status != "completed" || seat.score.is_none()
        || !council::scored_report_is_current_for_boundary(store, &worker.session_id, seat, require_complete)
    {
        return Err("council_task_stale: native M2 reviewer report is not current.".into());
    }
    let (message_id, report): (i64, String) = store.db.query_row(
        "SELECT id,content FROM messages WHERE session_id=?1 AND role='assistant'
         AND id>(SELECT COALESCE(MAX(id),0) FROM messages WHERE session_id=?1
                  AND (role IN ('user','coordination') OR (?2 AND role='tool')))
         ORDER BY id DESC LIMIT 1",
        params![worker.session_id, require_complete],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).map_err(|e| e.to_string())?;
    Ok(NativeM2ReportPin {
        cycle_started_at, round: seat.round, attempt: worker.attempt,
        session_id: worker.session_id.clone(), message_id, report_sha256: digest(report.as_bytes()),
    })
}

/// Original automatic M1/S1 keeps its compatibility gate. Opt-in automatic
/// strategies, like M2/M3, require immutable callback reports in every scored wave.
pub(super) fn flat_terminal_report_pins_required(
    mode: &str, strategy: council::CouncilExecutionStrategy,
) -> bool {
    matches!(mode, "m2" | "m3")
        || (mode == "m1" && strategy != council::CouncilExecutionStrategy::Parallel)
}

/// Task-bound parallel automatic review uses the native callback boundary even
/// though ordinary M1/S1 chat retains its legacy completion behavior.
pub(super) fn task_bound_parallel_automatic(store: &Store, team: &super::TeamSnapshot) -> bool {
    if !team.config.council.as_ref().is_some_and(|config|
        config.mode() == "m1" && config.strategy == council::CouncilExecutionStrategy::Parallel)
        || team.council_since <= 0
    { return false; }
    let cycle = format!("{}:{}", team.session_id, team.council_since);
    store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_native_task'
               AND CASE WHEN json_valid(content) THEN (
                   json_type(content,'$.request.cycleId') IS NOT 'text'
                   OR json_extract(content,'$.request.cycleId')=''
                   OR json_extract(content,'$.request.cycleId')=?2
               ) ELSE 1 END)
         OR EXISTS(SELECT 1 FROM bot_shared_channel_deliveries d
             WHERE (d.session_id=?1
                 OR EXISTS(SELECT 1 FROM extended_council_task_requests r
                           WHERE r.delivery_id=d.id AND r.session_id=?1)
                 OR EXISTS(SELECT 1 FROM bot_threads t WHERE t.session_id=?1 AND t.channel_id='desktop'
                           AND t.external_id='channel-council:' || d.id))
               AND (EXISTS(SELECT 1 FROM extended_council_task_request_required r WHERE r.delivery_id=d.id)
                 OR EXISTS(SELECT 1 FROM extended_council_task_requests r WHERE r.delivery_id=d.id)))",
        params![&team.session_id, cycle], |row| row.get(0),
    ).unwrap_or(true)
}

/// The scalar verdict alone cannot distinguish two different native flat reports
/// with the same score. Bind exact terminal review waves to the receipt,
/// including message identity and full report bytes. Never expose report text.
/// Historical scalar-only receipts in these modes cannot prove original reports;
/// they remain stored but must not authorize a new effect.
fn terminal_evidence_digest(
    store: &Store, native: &council::CouncilInspection, evidence: &[u8],
) -> Result<String> {
    let mode = native.mode;
    if !matches!(mode, "m1" | "m2" | "m3") || !native.verified_pass {
        return Ok(digest(evidence));
    }
    let team = super::load(store, &native.session_id)?
        .ok_or("council_task_stale: native flat Council team disappeared.")?;
    let config = team.config.council.as_ref()
        .ok_or("council_task_stale: native flat Council policy disappeared.")?;
    if team.council_since != native.cycle_started_at
        || team.revision != native.team_revision || config.mode() != mode
        || config.strategy != native.strategy
    {
        return Err("council_task_stale: native flat Council cycle changed.".into());
    }
    let pins = native_flat_terminal_report_pins(store, &team, native.status.round)?;
    let namespace = match mode {
        "m1" if native.strategy == council::CouncilExecutionStrategy::Parallel => "native-m1-task-parallel-terminal-reports-v1",
        "m1" => "native-m1-opt-in-terminal-reports-v1",
        "m2" => "native-m2-terminal-reports-v1",
        "m3" => "native-m3-terminal-reports-v1",
        _ => return Err("council_task_stale: unsupported flat Council report binding.".into()),
    };
    let bound = serde_json::to_vec(&(namespace, digest(evidence), pins))
        .map_err(|e| e.to_string())?;
    Ok(digest(&bound))
}

/// Validate the same callback identities before a Channel claims its terminal
/// transition. Missing or substituted reports must be a denied verdict, not
/// an error during receipt insertion that aborts unrelated restart recovery.
pub(crate) fn native_channel_terminal_reports_current(store: &Store, team: &super::TeamSnapshot) -> bool {
    let Some(config) = team.config.council.as_ref() else { return false };
    if !flat_terminal_report_pins_required(config.mode(), config.strategy)
        && !task_bound_parallel_automatic(store, team) { return true; }
    team.council_status.as_ref().is_some_and(|status|
        native_flat_terminal_report_pins(store, team, status.round).is_ok())
}

type NativeTerminalReportIdentity = (usize, String, String, i64, String);

fn native_flat_terminal_report_pins(
    store: &Store, team: &super::TeamSnapshot, terminal_round: usize,
) -> Result<Vec<NativeTerminalReportIdentity>> {
    let config = team.config.council.as_ref()
        .ok_or("council_task_stale: native flat Council policy disappeared.")?;
    let rounds = super::native_reviewer_authority_rounds(config.strategy, terminal_round);
    let mut pins = Vec::new();
    for worker in &team.workers {
        let Some(seat) = worker.council.as_ref() else { continue };
        if worker.created_at < team.council_since || worker.abandoned
            || seat.score.is_none() || !rounds.contains(&seat.round)
        {
            continue;
        }
        let current = native_m2_report_pin(
            store, team.council_since, worker, config.requires_bounded_report(),
        )?;
        if team.native_m2_report_pins.get(&worker.id) != Some(&current) {
            return Err("council_task_stale: original native flat Council callback report identity is missing or changed.".into());
        }
        pins.push((seat.round, worker.id.clone(), worker.session_id.clone(),
            current.message_id, current.report_sha256));
    }
    // Automatic M1 can legitimately admit more than its minimum quorum.
    // Its native gate already verifies wave completeness and lens coverage.
    // Do not force the selected-bot exact count onto automatic reviewers.
    let incomplete = if config.mode() == "m1" {
        pins.iter().filter(|pin| pin.0 == terminal_round).count() < config.needed()
    } else {
        pins.len() != rounds.len() * config.needed()
    };
    if incomplete {
        return Err("council_task_stale: native flat Council reviewer proof is incomplete.".into());
    }
    pins.sort_unstable();
    Ok(pins)
}

fn current_terminal(
    store: &Store, request_id: &str, delivery_id: &str, session_id: &str,
) -> Result<CouncilTaskTerminalReceipt> {
    let inspected = inspect_channel(store, request_id, delivery_id, session_id)?;
    if !crate::bots::shared_channels::council_terminal_verdict_allowed(store, delivery_id)? {
        return Err("council_task_denied: the original native callback is not authorized.".into());
    }
    let native = &inspected.native;
    if native.status.stale {
        return Err("council_task_stale: the native Council revision changed.".into());
    }
    let (outcome, lowest) = match native.status.state.as_str() {
        "passed" if native.verified_pass => {
            let proof = native.verified_completion.as_ref()
                .ok_or("council_task_denied: missing independently verified completion.")?;
            ("passed", Some(proof.lowest))
        }
        // The callback gate independently verifies an attributed, revision-bound
        // local-user acceptance. It must not be converted to a passing score.
        "accepted" => ("accepted_by_user", None),
        _ => return Err("council_task_denied: no approved terminal Council verdict.".into()),
    };
    let root_cycle_id = format!("{}:{}", session_id, native.cycle_started_at);
    if native.verified_completion.as_ref().is_some_and(|proof|
        proof.session_id != session_id || proof.cycle_id != root_cycle_id
            || proof.team_revision != native.team_revision)
    {
        return Err("council_task_stale: verified completion has different root ownership.".into());
    }
    let evidence = serde_json::to_vec(&(
        &inspected.request, &root_cycle_id, native.team_revision,
        native.status.round, outcome, lowest,
    )).map_err(|e| e.to_string())?;
    Ok(CouncilTaskTerminalReceipt {
        schema_version: 1,
        request_id: request_id.to_owned(),
        delivery_id: delivery_id.to_owned(),
        session_id: session_id.to_owned(),
        root_cycle_id,
        team_revision: native.team_revision,
        outcome: outcome.to_owned(),
        lowest_verified_score: lowest,
        evidence_sha256: terminal_evidence_digest(store, native, &evidence)?,
    })
}

/// Called inside the existing winning channel settlement transaction, after
/// its status is "completed" but before its single final reply can be stored.
/// A legacy pre-v44 delivery has no native request and keeps the old gate.
pub(crate) fn record_terminal_channel(
    store: &Store, delivery_id: &str, session_id: &str,
) -> Result<Option<CouncilTaskTerminalReceipt>> {
    // An existing request with mismatched ownership must fail validation,
    // not be mistaken for a legacy absence.
    let issued: Option<String> = store.db.query_row(
        "SELECT request_id FROM extended_council_task_requests WHERE delivery_id=?1",
        [delivery_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let Some(request_id) = issued else {
        if channel_request_required(store, delivery_id)? {
            return Err("council_task_denied: admitted native request is missing.".into());
        }
        return Ok(None);
    };
    let expected = current_terminal(store, &request_id, delivery_id, session_id)?;
    let raw = serde_json::to_string(&expected).map_err(|e| e.to_string())?;
    store.db.execute(
        "INSERT OR IGNORE INTO extended_council_task_receipts
         (request_id,delivery_id,session_id,receipt_json,created_at)
         VALUES(?1,?2,?3,?4,?5)",
        params![request_id,delivery_id,session_id,raw,storage::now()],
    ).map_err(|e| e.to_string())?;
    read_terminal_channel(store, &request_id, delivery_id, session_id).map(Some)
}

/// Task-scoped read-only terminal receipt. Revalidates live native authority;
/// a stale request or altered proof cannot become an approval by replay.
pub(crate) fn read_terminal_channel(
    store: &Store, request_id: &str, delivery_id: &str, session_id: &str,
) -> Result<CouncilTaskTerminalReceipt> {
    native_task_snapshot(store, || read_terminal_channel_in_snapshot(
        store, request_id, delivery_id, session_id,
    ))
}

fn read_terminal_channel_in_snapshot(
    store: &Store, request_id: &str, delivery_id: &str, session_id: &str,
) -> Result<CouncilTaskTerminalReceipt> {
    let raw: String = store.db.query_row(
        "SELECT receipt_json FROM extended_council_task_receipts
         WHERE request_id=?1 AND delivery_id=?2 AND session_id=?3",
        params![request_id,delivery_id,session_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("council_task_denied: no terminal receipt for this authorized delivery.")?;
    let stored: CouncilTaskTerminalReceipt = serde_json::from_str(&raw)
        .map_err(|_| "council_task_denied: stored receipt is invalid.")?;
    let current = current_terminal(store, request_id, delivery_id, session_id)?;
    if stored != current {
        return Err("council_task_stale: terminal receipt no longer matches native evidence.".into());
    }
    Ok(stored)
}


/// A non-Channel native caller may bind only its own existing root task. The
/// artifact digest is caller-supplied correlation, NOT proof that files were
/// checked. No reviewer, tool grant, Council approval or callback is created.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeTaskCouncilRequest {
    pub schema_version: u32,
    pub request_id: String,
    pub session_id: String,
    pub project_id: String,
    pub assignment_key: String,
    pub cycle_id: String,
    pub artifact_sha256: String,
    pub objective_sha256: String,
    pub policy_sha256: String,
    pub task_scope_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeTaskCouncilReceipt {
    pub schema_version: u32,
    pub request_id: String,
    pub session_id: String,
    pub cycle_id: String,
    pub team_revision: u64,
    pub outcome: String,
    pub lowest_verified_score: f64,
    pub evidence_sha256: String,
    /// Explicit native task correlation for new receipts. Legacy v1 receipts
    /// deserialize without these fields and remain verifiable as historical proof.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub assignment_key: String,
    /// Caller-supplied artifact correlation, not a host-verified source digest.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artifact_sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub policy_sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub task_scope_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_round: Option<usize>,
}

/// Compare one immutable receipt with the same live native proof. V1 lacks the
/// explicit correlation fields but already hashes the exact request and proof;
/// a replay may not use V1 to bypass a changed cycle, revision or policy.
fn native_receipt_matches(stored: &NativeTaskCouncilReceipt, expected: &NativeTaskCouncilReceipt) -> bool {
    if stored.schema_version == 2 {
        return stored == expected;
    }
    if stored.schema_version != 1 {
        return false;
    }
    let mut legacy = expected.clone();
    legacy.schema_version = 1;
    legacy.project_id.clear();
    legacy.assignment_key.clear();
    legacy.artifact_sha256.clear();
    legacy.policy_sha256.clear();
    legacy.task_scope_sha256.clear();
    legacy.reviewed_round = None;
    stored == &legacy
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTaskCouncilInspection {
    pub request: NativeTaskCouncilRequest,
    pub native: council::CouncilInspection,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host_checks: Vec<NativeTaskHostCheckReceipt>,
    /// Explicit inspection only: historical observations compared with one
    /// current bounded source sample. This does not grant criterion approval.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host_check_matches: Vec<NativeTaskHostCheckMatch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeTaskHostCheckMatchState {
    LegacyManifestOnly,
    CurrentSnapshotUnavailable,
    DeclaringCheckChanged,
    SourceSnapshotChanged,
    MatchesCurrentBoundedSnapshot,
}

/// Review checkpoint correlation is independent of the bounded filesystem match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeTaskHostCheckReviewState {
    LegacyUnpinned,
    ReviewStateChanged,
    MatchesCurrentReviewState,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTaskHostCheckMatch {
    pub observation_id: String,
    pub state: NativeTaskHostCheckMatchState,
    pub review_state: NativeTaskHostCheckReviewState,
}

/// A native host's completed manifest-declared check, correlated to an
/// admitted Council task. V2 requires a bounded source snapshot; legacy V1
/// manifest-only observations remain visible as historical, weaker evidence.
/// The artifact SHA is a caller-supplied correlation, NOT a host-verified
/// complete source tree or a Council approval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeTaskHostCheckReceipt {
    pub schema_version: u32,
    pub observation_id: String,
    pub request_id: String,
    pub session_id: String,
    pub cycle_id: String,
    pub policy_sha256: String,
    pub task_scope_sha256: String,
    pub artifact_correlation_sha256: String,
    pub check_name: String,
    pub manifest_sha256: String,
    /// A bounded source/config snapshot measured by the native host on both
    /// sides of execution. Not a verified full-tree or approved artifact SHA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_snapshot_sha256: Option<String>,
    /// Native review state captured before the host process started (v3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_team_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_round: Option<usize>,
    /// Digest of the persisted root and current-cycle child review snapshots (v4).
    /// Not a filesystem digest, a verified finding, or an approval token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_snapshot_sha256: Option<String>,
    pub observed_at: i64,
    pub check_passed: bool,
    pub output_truncated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NativeTaskRecord {
    request: NativeTaskCouncilRequest,
    receipt: Option<NativeTaskCouncilReceipt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    host_checks: Vec<NativeTaskHostCheckReceipt>,
}

fn native_task_key(assignment_key: &str) -> Result<String> {
    if !super::valid_id(assignment_key) {
        return Err("council_task_denied: assignment key must be a stable 1-80 byte identifier.".into());
    }
    Ok(format!("native-council-task:{assignment_key}"))
}

fn native_task_candidate(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: String,
) -> Result<NativeTaskCouncilRequest> {
    native_task_key(assignment_key)?;
    if artifact_sha256.len() != 64 ||
        !artifact_sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("council_task_denied: artifact digest must be 64 lowercase hex characters.".into());
    }
    // A local checkout and task digest do not authorize a foreign execution.
    // Check persisted markers independently: a remote mirror may have no
    // device marker, and an incoming machine thread is a distinct owner.
    let foreign_execution: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1
             AND (remote_session IS NOT NULL OR cloud IS NOT NULL))
         OR EXISTS(SELECT 1 FROM machine_threads WHERE session_id=?1)",
        [session_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if foreign_execution {
        return Err("council_task_denied: native task has a foreign execution context.".into());
    }
    let session = store.session(session_id)?;
    if session.project_id != project_id || session.remote_device.is_some() {
        return Err("council_task_denied: native task owner or project does not match.".into());
    }
    // Reject missing or non-root Council cycles before examining any Channel
    // routing state. An idle configured team is not an admitted review task.
    let team = super::load(store, session_id)?
        .ok_or("council_task_denied: native Architect task does not exist.")?;
    if super::parent_of(store, session_id)?.is_some() ||
        team.council_since <= 0 || team.objective.trim().is_empty()
    {
        return Err("council_task_denied: an active root Council cycle is required.".into());
    }
    // A detached child or retired reviewer is still task-owned. Reuse the
    // same durable ownership check as native host command admission; a missing
    // scheduler row cannot turn a Council reviewer into an independent root.
    crate::checks::eligible_turn_check_project(store, session_id)
        .map_err(|_| "council_task_denied: task-owned or retired reviewers cannot admit native root tasks.")?;
    // Any Channel-owned task has a different per-message authority boundary,
    // even when the original channel delivery did not opt into Council.
    // An isolated Channel thread also retains its authority boundary when
    // recovery removes the delivery row. It must never become a native root.
    let channel_bound: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_shared_channel_deliveries WHERE session_id=?1)
         OR EXISTS(SELECT 1 FROM bot_threads WHERE session_id=?1 AND external_id LIKE 'channel-council:%')",
        [session_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if channel_bound {
        return Err("council_task_denied: Channel reviews require channel-scoped admission.".into());
    }
    let config = team.config.council
        .ok_or("council_task_denied: native Council is disabled.")?;
    // Revalidate the persisted task policy at this trusted admission/read
    // boundary. A malformed or downgraded Council policy must not mint a
    // reusable task request even if the original root cycle is still active.
    config.validate().map_err(|reason|
        format!("council_task_denied: invalid native Council policy: {reason}"))?;
    // V3 additionally freezes the resolved local checkout. A project can be
    // relinked under the same ID (and without a session worktree). Neither a
    // caller digest nor a V1/V2 scope pin proves which checkout was reviewed.
    // Older requests therefore remain stale rather than silently inheriting
    // authority over the current folder.
    let workspace = store.workspace_root(project_id, Some(session_id))
        .map_err(|_| "council_task_stale: native task checkout is unavailable.".to_string())?;
    let scope = serde_json::to_vec(&(
        &session.project_id, &session.worktree_path, &session.worktree_branch,
        &session.provider, &session.model, &session.reasoning_effort,
        &session.mode, &workspace,
    )).map_err(|e| e.to_string())?;
    Ok(NativeTaskCouncilRequest {
        schema_version: 3, request_id, session_id: session_id.to_owned(),
        project_id: project_id.to_owned(), assignment_key: assignment_key.to_owned(),
        cycle_id: format!("{}:{}", session_id, team.council_since),
        artifact_sha256: artifact_sha256.to_owned(),
        objective_sha256: digest(team.objective.as_bytes()),
        policy_sha256: digest(&serde_json::to_vec(&config).map_err(|e| e.to_string())?),
        task_scope_sha256: digest(&scope),
    })
}

fn native_task_record(
    store: &Store, session_id: &str, assignment_key: &str,
) -> Result<(String, NativeTaskRecord)> {
    let key = native_task_key(assignment_key)?;
    let raw: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1
         AND key=?2 AND kind='council_native_task' AND worker_id=?1",
        params![session_id, key], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("council_task_denied: this native task request was not admitted.")?;
    let record = serde_json::from_str(&raw)
        .map_err(|_| "council_task_denied: native task request record is invalid.")?;
    Ok((raw, record))
}

/// A root cycle has exactly one native task owner. Apply this at every
/// reusable read/replay boundary, not only at terminal settlement: an old
/// conflicting row must not expose a verified pass or append host evidence.
/// Rows with missing or malformed cycle pins cannot safely be classified as history.
fn validate_unique_native_task_cycle(store: &Store, request: &NativeTaskCouncilRequest) -> Result<()> {
    let related_requests: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_native_task'
           AND CASE WHEN json_valid(content) THEN (
                    json_type(content,'$.request.cycleId') IS NOT 'text'
                    OR json_extract(content,'$.request.cycleId')=''
                    OR json_extract(content,'$.request.cycleId')=?2
                ) ELSE 1 END",
        params![&request.session_id, &request.cycle_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if related_requests != 1 {
        return Err("council_task_conflict: root Council cycle has multiple or invalid task assignments.".into());
    }
    Ok(())
}

/// After an atomic admission loses to another writer, return the winning
/// request only when every immutable task pin still matches. The winning
/// request ID is persisted by the other writer and must never be regenerated.
pub(super) fn resolve_native_admission_collision(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str,
) -> Result<NativeTaskCouncilRequest> {
    let (_, existing) = native_task_record(store, session_id, assignment_key)
        .map_err(|_| "council_task_conflict: no matching native task admission winner.".to_string())?;
    let current = native_task_candidate(
        store, session_id, project_id, assignment_key, artifact_sha256,
        existing.request.request_id.clone(),
    )?;
    if existing.request != current {
        return Err("council_task_conflict: native task admission winner has different task, cycle, policy or artifact.".into());
    }
    validate_unique_native_task_cycle(store, &existing.request)?;
    Ok(existing.request)
}

// Prospective admission is a compare-and-insert against the exact persisted
// team observed before preflight. A different SQLite connection can advance
// the cycle, dispatch root reviewers, settle the session or change its owner.
// Keep the child pin, current reservation roster and assignment uniqueness
// checks in the same statement so stale preflight cannot mint new native
// task authority. Historical reservations do not count as current seats.
pub(super) const NATIVE_TASK_ADMISSION_SQL: &str = "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
         SELECT ?1,?2,'council_native_task',?3,?1
         WHERE NOT EXISTS (
             SELECT 1 FROM architect_requests
              WHERE parent_session_id=?1 AND kind='council_native_task'
                AND CASE WHEN json_valid(content) THEN (
                    json_type(content,'$.request.cycleId') IS NOT 'text'
                    OR json_extract(content,'$.request.cycleId')=''
                    OR json_extract(content,'$.request.cycleId')=?4
                ) ELSE 1 END
         )
         AND NOT EXISTS (
             SELECT 1 FROM architect_requests WHERE parent_session_id=?1 AND key=?5
         )
         AND EXISTS (SELECT 1 FROM architect_teams WHERE session_id=?1 AND content=?6)
         AND (
             SELECT COUNT(*) FROM architect_requests AS child
             WHERE child.parent_session_id=?1
               AND substr(child.key,1,length('native-council-child:' || json_extract(?6,'$.councilSince') || ':'))
                   = 'native-council-child:' || json_extract(?6,'$.councilSince') || ':'
         ) = COALESCE(json_array_length(?6,'$.config.council.nestedBotReviewers'),0)
         AND NOT EXISTS (
             SELECT 1 FROM json_each(?6,'$.config.council.nestedBotReviewers') AS selected
             WHERE NOT EXISTS (
                 SELECT 1 FROM architect_requests AS child
                 WHERE child.parent_session_id=?1 AND child.kind='council_child'
                   AND child.key='native-council-child:' || json_extract(?6,'$.councilSince') || ':' || json_extract(selected.value,'$.botId')
                   AND (SELECT COUNT(*) FROM architect_requests AS claim
                        WHERE claim.parent_session_id=?1 AND claim.kind='council_child'
                          AND claim.worker_id=child.worker_id)=1
             )
         )
         AND EXISTS (
             SELECT 1 FROM sessions WHERE id=?1 AND project_id=?7
               AND remote_device IS NULL AND remote_session IS NULL AND cloud IS NULL
               AND archived=0 AND stop_requested=0 AND task_stage<>'completed'
               AND status NOT IN ('interrupted','error','completed','stopped','paused')
         )
         AND NOT EXISTS (SELECT 1 FROM machine_threads WHERE session_id=?1)
         AND NOT EXISTS (SELECT 1 FROM architect_workers WHERE session_id=?1)
         AND NOT EXISTS (
             SELECT 1 FROM architect_requests
             WHERE kind='council_child' AND worker_id=?1
         )
         AND NOT EXISTS (
             SELECT 1 FROM architect_requests
             WHERE parent_session_id=?1 AND key='native-council-revoked-leaf'
               AND kind='council_revoked_leaf' AND worker_id=?1
         )
         AND NOT EXISTS (
             SELECT 1 FROM architect_requests AS grant_row
             WHERE (grant_row.kind='reviewer_authority' OR grant_row.key GLOB 'native-reviewer-authority:*')
               AND CASE WHEN json_valid(grant_row.content) THEN
                     json_type(grant_row.content,'$.nativeSessionId')='text'
                     AND json_extract(grant_row.content,'$.nativeSessionId')=?1
                   ELSE 0 END
         )
         AND NOT EXISTS (
             SELECT 1 FROM architect_teams AS team,
                  json_each(CASE WHEN json_valid(team.content) THEN team.content ELSE '{}' END, '$.workers') AS worker
             WHERE json_extract(worker.value, '$.sessionId')=?1
         )
         AND NOT EXISTS (SELECT 1 FROM bot_shared_channel_deliveries WHERE session_id=?1)
         AND NOT EXISTS (SELECT 1 FROM bot_threads WHERE session_id=?1 AND external_id LIKE 'channel-council:%')
         AND EXISTS (SELECT 1 FROM sessions AS s JOIN projects AS p ON p.id=s.project_id
                     WHERE s.id=?1 AND json_array(s.project_id,s.worktree_path,s.worktree_branch,s.provider,s.model,s.reasoning_effort,s.mode,p.path)=?8)";

/// Keep multi-table native authority verification and any receipt/admission
/// write on one SQLite snapshot. In WAL mode a competing commit after our
/// first read makes a write upgrade fail rather than persist stale proof.
/// A caller already inside a transaction owns its commit/rollback boundary.
/// This is database consistency, not an attestation of filesystem bytes.
pub(crate) fn native_task_snapshot<T>(store: &Store, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    if !store.db.is_autocommit() {
        return operation();
    }
    let transaction = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
    let result = operation()?;
    transaction.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

/// Existing architect_requests provides task-scoped, cascade-deleted storage.
/// This is a native-only operation; it does not launch or grant reviewers.
pub(crate) fn admit_native_task(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str,
) -> Result<NativeTaskCouncilRequest> {
    native_task_snapshot(store, || admit_native_task_in_snapshot(
        store, session_id, project_id, assignment_key, artifact_sha256,
    ))
}

fn admit_native_task_in_snapshot(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str,
) -> Result<NativeTaskCouncilRequest> {
    let key = native_task_key(assignment_key)?;
    let scope_before = native_task_scope_snapshot(store, session_id)?;
    let team_before: String = store.db.query_row(
        "SELECT content FROM architect_teams WHERE session_id=?1",
        [session_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("council_task_denied: native Architect task does not exist.")?;
    let candidate = native_task_candidate(
        store, session_id, project_id, assignment_key, artifact_sha256, storage::id(),
    )?;
    let existing: Option<String> = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2
         AND kind='council_native_task' AND worker_id=?1",
        params![session_id, key], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    if let Some(raw) = existing {
        let saved: NativeTaskRecord = serde_json::from_str(&raw)
            .map_err(|_| "council_task_conflict: existing native task record is invalid.")?;
        let matching = NativeTaskCouncilRequest {
            request_id: saved.request.request_id.clone(), ..candidate
        };
        if saved.request != matching {
            return Err("council_task_conflict: an assignment cannot be rebound to another Council cycle, objective, policy or artifact.".into());
        }
        validate_unique_native_task_cycle(store, &saved.request)?;
        return Ok(saved.request);
    }
    let team = super::load(store, session_id)?
        .ok_or("council_task_denied: root team disappeared.")?;
    // Admission is prospective: a completed, paused or merely configured
    // Council must not gain a new task/artefact binding from an old pass.
    // Existing identical requests remain idempotently inspectable/settleable.
    // A user-accepted Council cycle is terminal even if its TeamSnapshot still
    // says running. An existing request above stays idempotently inspectable.
    if team.council_accepted == Some(team.council_since) {
        return Err("council_task_denied: user-accepted Council cannot admit a new native task.".into());
    }
    if team.status != "running" {
        return Err("council_task_denied: new requests require an active root Council execution.".into());
    }
    // The team snapshot can remain "running" after the session is stopped,
    // archived or completed. Do not mint new task authority from stale state.
    // Identical requests above remain idempotently readable after settlement.
    let session = store.session(session_id)?;
    if !super::root_session_allows_council_proof(store, &team)
        || session.task_stage == "completed" || session.status == "completed"
    {
        return Err("council_task_denied: new requests require a live root session.".into());
    }
    if team.workers.iter().any(|worker|
        worker.created_at >= team.council_since && worker.council.is_some())
    {
        return Err("council_task_denied: admission after reviewer dispatch is not allowed.".into());
    }
    // Child-only M4 can dispatch and score leaves without any root worker.
    // The native child artifact pin is written at admission, not reservation.
    // Deny a new binding once it exists, regardless of the row's claimed kind.
    let child_artifact_key = super::child_council::root_artifact_revision_key(&team);
    let child_started: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM architect_requests WHERE parent_session_id=?1 AND key=?2)",
        params![session_id, &child_artifact_key], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if child_started {
        return Err("council_task_denied: admission after reviewer dispatch is not allowed.".into());
    }
    // A missing pin must not let an already-started child inherit a new task.
    super::child_council::require_unstarted_child_review(store, &team)?;
    let body = serde_json::to_string(&NativeTaskRecord {
        request: candidate.clone(), receipt: None, host_checks: Vec::new(),
    }).map_err(|e| e.to_string())?;
    // One immutable reviewed artifact and assignment per root Council cycle.
    // An older request for a different cycle remains historical, but a second
    // assignment in the current cycle must not inherit the same native verdict.
    // The SQL predicate makes this guard atomic across SQLite connections.
    let inserted = store.db.execute(
        NATIVE_TASK_ADMISSION_SQL,
        params![session_id, key, body, &candidate.cycle_id, &child_artifact_key,
            &team_before, project_id, scope_before],
    ).map_err(|e| format!("council_task_conflict: {e}"))?;
    if inserted != 1 {
        // SELECT and INSERT are not one transaction across independently
        // opened SQLite connections. A concurrent identical caller may have
        // won the reservation; a different assignment must still fail closed.
        return resolve_native_admission_collision(
            store, session_id, project_id, assignment_key, artifact_sha256,
        ).map_err(|_| "council_task_conflict: one root Council cycle cannot authorize multiple task assignments or artifacts, or the root changed during admission.".to_owned());
    }
    Ok(candidate)
}

/// The caller must present its task, project, assignment, artifact and request ID.
/// A request ID alone is never a capability or an approval token.
pub(crate) fn inspect_native_task(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
) -> Result<NativeTaskCouncilInspection> {
    native_task_snapshot(store, || inspect_native_task_in_snapshot(
        store, session_id, project_id, assignment_key, artifact_sha256, request_id,
    ))
}

fn inspect_native_task_in_snapshot(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
) -> Result<NativeTaskCouncilInspection> {
    let (_, record) = native_task_record(store, session_id, assignment_key)?;
    if record.request.request_id != request_id {
        return Err("council_task_denied: native request identity mismatch.".into());
    }
    let current = native_task_candidate(
        store, session_id, project_id, assignment_key, artifact_sha256, request_id.to_owned(),
    )?;
    if record.request != current {
        return Err("council_task_stale: native task, cycle, objective, policy or artifact changed.".into());
    }
    validate_unique_native_task_cycle(store, &current)?;
    let native = super::council_inspection_state(store, session_id)?
        .ok_or("council_task_denied: native Council inspection is unavailable.")?;
    if format!("{}:{}", session_id, native.cycle_started_at) != current.cycle_id {
        return Err("council_task_stale: native Council cycle changed.".into());
    }
    // Native host observations are immutable executions, not reusable votes.
    // A corrupt/restored record must not multiply one execution into many
    // apparent checks or bypass the same 16-observation admission ceiling.
    if record.host_checks.len() > 16 {
        return Err("council_task_denied: native host check ledger exceeds its bounded capacity.".into());
    }
    let mut seen_observations = std::collections::HashSet::new();
    for check in &record.host_checks {
        if !native_host_check_is_current(check, &current)
            || !seen_observations.insert(check.observation_id.as_str())
        {
            return Err("council_task_stale: stored native host check has invalid or replayed provenance.".into());
        }
    }
    Ok(NativeTaskCouncilInspection {
        request: current, native, host_checks: record.host_checks, host_check_matches: Vec::new(),
    })
}

/// Explicit consumer inspection can distinguish durable historical execution
/// from a check whose declaring manifest and bounded source still match.
/// The ordinary admission, replay and terminal paths do not repeat this scan.
/// No command, reviewer authorization, score or verdict is created here.
pub(crate) fn inspect_native_task_with_current_host_checks(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
) -> Result<NativeTaskCouncilInspection> {
    // Read the inspector and its review snapshot in the same transaction.
    // The bounded filesystem scan remains outside that transaction; repeat
    // the native read afterwards to reject a changed review during inspection.
    let inspect_with_digest = || native_task_snapshot(store, || {
        let inspected = inspect_native_task(
            store, session_id, project_id, assignment_key, artifact_sha256, request_id,
        )?;
        let review_digest = if inspected.host_checks.iter().any(|receipt| receipt.schema_version == 4) {
            Some(native_host_review_digest(
                &native_receipt_team_snapshot(store, session_id)?,
                &native_host_review_dependencies_snapshot(store, session_id, &inspected.request.cycle_id)?,
            )?)
        } else {
            None
        };
        Ok((inspected, review_digest))
    });
    let (mut inspected, review_digest) = inspect_with_digest()?;
    let current = if inspected.host_checks.iter().any(|receipt| matches!(receipt.schema_version, 2..=4)) {
        let workspace = store.workspace_root(project_id, Some(session_id))?;
        let authorized = native_task_candidate(
            store, session_id, project_id, assignment_key, artifact_sha256, request_id.to_owned(),
        )?;
        if authorized != inspected.request {
            return Err("council_task_stale: native task changed before host evidence inspection.".into());
        }
        crate::checks::validate_native_check_workspace(store, session_id, project_id, &workspace)?;
        let identity = crate::checks::current_native_check_identity(&workspace);
        crate::checks::validate_native_check_workspace(store, session_id, project_id, &workspace)?;
        let (after, after_digest) = inspect_with_digest()?;
        if after.request != inspected.request
            || after.host_checks != inspected.host_checks
            || after_digest != review_digest
            || after.native.team_revision != inspected.native.team_revision
            || after.native.status.round != inspected.native.status.round
        {
            return Err("council_task_stale: native task changed during host evidence inspection.".into());
        }
        inspected = after;
        identity
    } else {
        None
    };
    inspected.host_check_matches = inspected.host_checks.iter().map(|receipt| {
        use NativeTaskHostCheckMatchState as MatchState;
        let state = if receipt.schema_version == 1 {
            MatchState::LegacyManifestOnly
        } else if let Some(identity) = current.as_ref() {
            if receipt.check_name != identity.name || receipt.manifest_sha256 != identity.manifest_sha256 {
                MatchState::DeclaringCheckChanged
            } else if receipt.source_snapshot_sha256.as_deref() != Some(identity.source_snapshot_sha256.as_str()) {
                MatchState::SourceSnapshotChanged
            } else {
                MatchState::MatchesCurrentBoundedSnapshot
            }
        } else {
            MatchState::CurrentSnapshotUnavailable
        };
        let review_state = native_host_check_review_state(
            receipt, inspected.native.team_revision, inspected.native.status.round,
            review_digest.as_deref(),
        );
        NativeTaskHostCheckMatch { observation_id: receipt.observation_id.clone(), state, review_state }
    }).collect();
    Ok(inspected)
}


fn native_host_check_review_state(
    receipt: &NativeTaskHostCheckReceipt, revision: u64, round: usize,
    current_digest: Option<&str>,
) -> NativeTaskHostCheckReviewState {
    use NativeTaskHostCheckReviewState as ReviewState;
    // V3 pinned only the root revision and round. A child can change without
    // either moving; do not upgrade old observations to full snapshot matches.
    if receipt.schema_version != 4 {
        ReviewState::LegacyUnpinned
    } else if receipt.review_team_revision == Some(revision)
        && receipt.review_round == Some(round)
        && current_digest.is_some()
        && receipt.review_snapshot_sha256.as_deref() == current_digest
    {
        ReviewState::MatchesCurrentReviewState
    } else {
        ReviewState::ReviewStateChanged
    }
}

fn native_host_check_is_current(
    receipt: &NativeTaskHostCheckReceipt, request: &NativeTaskCouncilRequest,
) -> bool {
    matches!(receipt.schema_version, 1..=4)
        && (if receipt.schema_version >= 3 {
            receipt.review_team_revision.is_some() && receipt.review_round.is_some()
        } else {
            receipt.review_team_revision.is_none() && receipt.review_round.is_none()
        })
        && (if receipt.schema_version == 4 {
            receipt.review_snapshot_sha256.as_ref().is_some_and(|hash|
                hash.len() == 64 && hash.bytes().all(|b|
                    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        } else {
            receipt.review_snapshot_sha256.is_none()
        })
        && super::valid_id(&receipt.observation_id)
        && receipt.request_id == request.request_id
        && receipt.session_id == request.session_id
        && receipt.cycle_id == request.cycle_id
        && receipt.policy_sha256 == request.policy_sha256
        && receipt.task_scope_sha256 == request.task_scope_sha256
        && receipt.artifact_correlation_sha256 == request.artifact_sha256
        && matches!(receipt.check_name.as_str(), "npm test" | "cargo check")
        && receipt.manifest_sha256.len() == 64
        && receipt.manifest_sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && receipt.observed_at > 0
        && (if receipt.schema_version == 1 {
            receipt.source_snapshot_sha256.is_none()
        } else {
            receipt.source_snapshot_sha256.as_ref().is_some_and(|hash|
                hash.len() == 64 && hash.bytes().all(|b|
                    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        })
}

/// Observe an already-admitted non-Channel root task before invoking the
/// optional user-enabled host check. A later Council cycle cannot inherit
/// this binding. Legacy ordinary chats continue without a task receipt.
pub(crate) fn active_native_task_for_checks(
    store: &Store, session_id: &str,
) -> Result<Option<NativeTaskCouncilRequest>> {
    let Some(team) = super::load(store, session_id)? else { return Ok(None) };
    if team.council_since <= 0 { return Ok(None) }
    let cycle_id = format!("{}:{}", session_id, team.council_since);
    let mut stmt = store.db.prepare(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND worker_id=?1 AND kind='council_native_task'",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([session_id], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    let records = rows.collect::<rusqlite::Result<Vec<String>>>()
        .map_err(|e| e.to_string())?;
    let mut selected: Option<NativeTaskCouncilRequest> = None;
    for raw in records {
        let record: NativeTaskRecord = serde_json::from_str(&raw)
            .map_err(|_| "council_task_denied: stored native task request is invalid.")?;
        if record.request.cycle_id != cycle_id { continue }
        if selected.replace(record.request).is_some() {
            return Err("council_task_conflict: multiple tasks claim the same root Council cycle.".into());
        }
    }
    let Some(request) = selected else { return Ok(None) };
    // A previous task can be stale while the user's ordinary turn checks
    // remain enabled. Never turn stale task evidence into a new receipt, but
    // do not deny the original non-Council check merely for historical drift.
    if inspect_native_task(
        store, session_id, &request.project_id, &request.assignment_key,
        &request.artifact_sha256, &request.request_id,
    ).is_err() {
        return Ok(None);
    }
    Ok(Some(request))
}

// Receipt persistence must retain the same root authority that was observed
// before native verification. The record CAS alone cannot detect another
// connection changing the root team, ownership or assignment uniqueness.
// Match root_session_allows_council_proof at write time, including revocation
// by archive, interruption, error, pause or stop. Completed roots may settle.
pub(super) const NATIVE_TASK_RECEIPT_SQL: &str = "UPDATE architect_requests SET content=?1 WHERE parent_session_id=?2
         AND key=?3 AND kind='council_native_task' AND worker_id=?2 AND content=?4
         AND EXISTS (SELECT 1 FROM architect_teams WHERE session_id=?2 AND content=?5)
         AND (SELECT COUNT(*) FROM architect_requests
              WHERE parent_session_id=?2 AND kind='council_native_task'
                AND CASE WHEN json_valid(content) THEN (
                    json_type(content,'$.request.cycleId') IS NOT 'text'
                    OR json_extract(content,'$.request.cycleId')=''
                    OR json_extract(content,'$.request.cycleId')=?6
                ) ELSE 1 END) = 1
         AND EXISTS (SELECT 1 FROM sessions WHERE id=?2 AND project_id=?7 AND remote_device IS NULL
                     AND remote_session IS NULL AND cloud IS NULL
                     AND archived=0 AND stop_requested=0 AND status NOT IN ('interrupted','error','paused','stopped'))
         AND NOT EXISTS (SELECT 1 FROM machine_threads WHERE session_id=?2)
         AND NOT EXISTS (SELECT 1 FROM architect_workers WHERE session_id=?2)
         AND NOT EXISTS (SELECT 1 FROM architect_requests WHERE kind='council_child' AND worker_id=?2)
         AND NOT EXISTS (
             SELECT 1 FROM architect_requests
             WHERE parent_session_id=?2 AND key='native-council-revoked-leaf'
               AND kind='council_revoked_leaf' AND worker_id=?2
         )
         AND NOT EXISTS (
             SELECT 1 FROM architect_requests AS grant_row
             WHERE (grant_row.kind='reviewer_authority' OR grant_row.key GLOB 'native-reviewer-authority:*')
               AND CASE WHEN json_valid(grant_row.content) THEN
                     json_type(grant_row.content,'$.nativeSessionId')='text'
                     AND json_extract(grant_row.content,'$.nativeSessionId')=?2
                   ELSE 0 END
         )
         AND NOT EXISTS (
             SELECT 1 FROM architect_teams AS team,
                  json_each(CASE WHEN json_valid(team.content) THEN team.content ELSE '{}' END, '$.workers') AS worker
             WHERE json_extract(worker.value, '$.sessionId')=?2
         )
         AND NOT EXISTS (SELECT 1 FROM bot_shared_channel_deliveries WHERE session_id=?2)
         AND NOT EXISTS (SELECT 1 FROM bot_threads WHERE session_id=?2 AND external_id LIKE 'channel-council:%')
         AND EXISTS (SELECT 1 FROM sessions AS s JOIN projects AS p ON p.id=s.project_id
                     WHERE s.id=?2 AND json_array(s.project_id,s.worktree_path,s.worktree_branch,s.provider,s.model,s.reasoning_effort,s.mode,p.path)=?8)";

/// Pin the persisted fields used by native_task_candidate to resolve its
/// local workspace and effective session policy. The write predicate compares
/// the same projection atomically, including NULL worktree/effort fields.
/// This does not attest filesystem bytes or prevent an ABA filesystem change.
pub(super) fn native_task_scope_snapshot(store: &Store, session_id: &str) -> Result<String> {
    store.db.query_row(
        "SELECT json_array(s.project_id,s.worktree_path,s.worktree_branch,s.provider,s.model,s.reasoning_effort,s.mode,p.path)
         FROM sessions AS s JOIN projects AS p ON p.id=s.project_id WHERE s.id=?1",
        [session_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("council_task_stale: native task scope disappeared.".into())
}

fn native_receipt_team_snapshot(store: &Store, session_id: &str) -> Result<String> {
    store.db.query_row(
        "SELECT content FROM architect_teams WHERE session_id=?1",
        [session_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("council_task_stale: native root team disappeared.".into())
}

/// Child reservations, native ownership, session state, issued leaf authority,
/// child TeamSnapshots and composite receipts can change without bumping the
/// root TeamSnapshot revision. Capture the current-cycle projection in the
/// same read transaction as the root binding. Historical cycles and unrelated
/// root tasks must not invalidate the check. Older v4 observations made with
/// a narrower child projection remain readable but cannot match the expanded
/// projection for nested reviews. Pin only the presence of an unexpected
/// coordinator resume context, never its opaque provider token. Pin the bounded
/// latest reviewer report and turn boundaries as well: changing report text
/// without changing its score or team revision must invalidate a host check.
/// Coordinator history and unexpected native request counts are also admission
/// boundaries. Pin presence/count only, not the contents of unrelated history.
/// Ordinary bot ownership and forbidden leaf coordinator state are authority boundaries.
/// Pin foreign execution markers and incoming/outgoing machine ownership at
/// every reviewer level, without hashing remote session IDs or cloud payloads.
fn native_host_review_dependencies_snapshot(
    store: &Store, session_id: &str, cycle_id: &str,
) -> Result<Vec<String>> {
    let prefix = format!("{session_id}:");
    let cycle = cycle_id.strip_prefix(prefix.as_str())
        .and_then(|suffix| suffix.parse::<i64>().ok())
        .filter(|cycle| *cycle > 0)
        .ok_or("council_task_stale: invalid native host check cycle.")?;
    let pattern = format!("native-council-child*:{cycle}:*");
    let parent_pattern = format!("native-council-parent-seat:{cycle}:*");
    let mut stmt = store.db.prepare(
        "SELECT json_array(r.key,r.kind,r.worker_id,r.content,t.content,
             json_array(s.id,s.project_id,s.worktree_path,s.worktree_branch,s.provider,s.model,
                        s.reasoning_effort,s.mode,s.remote_device,s.archived,s.task_stage,s.status,
                        s.restart_interrupted,s.stop_requested,s.task_description,
                        s.resume_id IS NOT NULL,
                        s.remote_session IS NOT NULL,s.cloud IS NOT NULL,
                        EXISTS(SELECT 1 FROM machine_threads WHERE session_id=s.id OR parent_session_id=s.id),
                        EXISTS(SELECT 1 FROM bot_threads WHERE session_id=s.id),
                        EXISTS(SELECT 1 FROM bot_tasks WHERE session_id=s.id),
                        EXISTS(SELECT 1 FROM bot_shared_channel_deliveries WHERE session_id=s.id),
                        EXISTS(SELECT 1 FROM messages WHERE session_id=s.id),
                        (SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=s.id)),
             json_array(owner.parent_session_id,owner.worker_id),
             (SELECT json_group_array(entry) FROM (
                 SELECT json_array(w.worker_id,w.session_id,l.id,l.project_id,l.worktree_path,l.worktree_branch,
                                   l.provider,l.model,l.reasoning_effort,l.mode,l.remote_device,l.archived,
                                   l.task_stage,l.status,l.restart_interrupted,l.stop_requested,l.task_description,
                                   l.resume_id IS NOT NULL,
                                   l.remote_session IS NOT NULL,l.cloud IS NOT NULL,
                                   EXISTS(SELECT 1 FROM machine_threads WHERE session_id=l.id OR parent_session_id=l.id),
                                   EXISTS(SELECT 1 FROM messages WHERE session_id=w.session_id),
                                   (SELECT json_array(m.id,length(CAST(m.content AS BLOB)),substr(m.content,?4))
                                    FROM messages AS m WHERE m.session_id=w.session_id AND m.role='assistant'
                                    ORDER BY m.id DESC LIMIT 1),
                                   (SELECT MAX(id) FROM messages WHERE session_id=w.session_id AND role IN ('user','coordination')),
                                   (SELECT MAX(id) FROM messages WHERE session_id=w.session_id AND role='tool'),
                                   EXISTS(SELECT 1 FROM bot_threads WHERE session_id=w.session_id),
                                   EXISTS(SELECT 1 FROM bot_tasks WHERE session_id=w.session_id),
                                   EXISTS(SELECT 1 FROM bot_shared_channel_deliveries WHERE session_id=w.session_id),
                                   EXISTS(SELECT 1 FROM architect_workers WHERE parent_session_id=w.session_id),
                                   EXISTS(SELECT 1 FROM architect_teams WHERE session_id=w.session_id),
                                   EXISTS(SELECT 1 FROM architect_requests WHERE parent_session_id=w.session_id),
                                   EXISTS(SELECT 1 FROM architect_requests AS revoked
                                          WHERE revoked.parent_session_id=w.session_id
                                            AND revoked.key='native-council-revoked-leaf')) AS entry
                 FROM architect_workers AS w LEFT JOIN sessions AS l ON l.id=w.session_id
                 WHERE w.parent_session_id=r.worker_id ORDER BY w.worker_id,w.session_id
             )),
             (SELECT json_group_array(entry) FROM (
                 SELECT json_array(g.key,g.kind,g.worker_id,g.content) AS entry
                 FROM architect_requests AS g WHERE g.parent_session_id=r.worker_id
                   AND g.kind='reviewer_authority' ORDER BY g.key
             )))
         FROM architect_requests AS r LEFT JOIN architect_teams AS t ON t.session_id=r.worker_id
         LEFT JOIN sessions AS s ON s.id=r.worker_id
         LEFT JOIN architect_workers AS owner ON owner.session_id=r.worker_id
         WHERE r.parent_session_id=?1 AND (r.key GLOB ?2 OR r.key GLOB ?3) ORDER BY r.key",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![session_id, pattern, parent_pattern, -super::council::SCORE_TAIL_CHARS], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    let mut dependencies = rows.collect::<rusqlite::Result<Vec<String>>>()
        .map_err(|e| e.to_string())?;
    // Root direct/automatic seats also have independently issued authority
    // and scheduler/session ownership. Those rows can drift without changing
    // the root team JSON. Include current-cycle grants even before admission,
    // and retain malformed or relabelled grants for currently mapped seats.
    // Include coordinator ownership, which invalidates a direct leaf even
    // before a descendant runs. Child leaf context presence is pinned above
    // without exposing transcript contents or provider resume tokens.
    // Root proof revocation also invalidates a previously matching review
    // snapshot even when only the session lifecycle changed. Omit the marker
    // while authority is live to preserve existing valid v4 observations.
    // A receipt from an earlier projection may conservatively appear stale.
    // This private projection is hashed; no grant contents or resume tokens
    // are exposed to the inspector.
    let mut root_stmt = store.db.prepare(
        "SELECT json_array('root-authority',g.key,g.kind,g.worker_id,g.content) AS entry
         FROM architect_requests AS g WHERE g.parent_session_id=?1
           AND (g.kind='reviewer_authority' OR g.key GLOB 'native-reviewer-authority:*')
           AND (CASE WHEN json_valid(g.content) THEN
                 json_type(g.content,'$.councilCycleId') IS NOT 'text'
                 OR json_extract(g.content,'$.councilCycleId')=?2
               ELSE 1 END
               OR EXISTS(SELECT 1 FROM architect_workers AS w
                         WHERE w.parent_session_id=?1 AND w.worker_id=g.worker_id))
         UNION ALL
         SELECT json_array('root-worker',w.worker_id,w.session_id,s.id,s.project_id,
                           s.worktree_path,s.worktree_branch,s.provider,s.model,s.reasoning_effort,
                           s.mode,s.remote_device,s.archived,s.task_stage,s.status,
                           s.restart_interrupted,s.stop_requested,s.task_description,s.resume_id IS NOT NULL,
                           s.remote_session IS NOT NULL,s.cloud IS NOT NULL,
                           EXISTS(SELECT 1 FROM machine_threads WHERE session_id=s.id OR parent_session_id=s.id),
                           (SELECT json_array(m.id,length(CAST(m.content AS BLOB)),substr(m.content,?3))
                            FROM messages AS m WHERE m.session_id=w.session_id AND m.role='assistant'
                            ORDER BY m.id DESC LIMIT 1),
                           (SELECT MAX(id) FROM messages WHERE session_id=w.session_id AND role IN ('user','coordination')),
                           (SELECT MAX(id) FROM messages WHERE session_id=w.session_id AND role='tool'),
                           EXISTS(SELECT 1 FROM bot_threads WHERE session_id=w.session_id),
                           EXISTS(SELECT 1 FROM bot_tasks WHERE session_id=w.session_id),
                           EXISTS(SELECT 1 FROM bot_shared_channel_deliveries WHERE session_id=w.session_id),
                           EXISTS(SELECT 1 FROM architect_workers WHERE parent_session_id=w.session_id),
                           EXISTS(SELECT 1 FROM architect_teams WHERE session_id=w.session_id),
                           EXISTS(SELECT 1 FROM architect_requests WHERE parent_session_id=w.session_id),
                           EXISTS(SELECT 1 FROM architect_requests AS revoked
                                  WHERE revoked.parent_session_id=w.session_id
                                    AND revoked.key='native-council-revoked-leaf')) AS entry
         FROM architect_workers AS w LEFT JOIN sessions AS s ON s.id=w.session_id
         WHERE w.parent_session_id=?1
         UNION ALL
         SELECT json_array('selected-bot',selected.source,selected.bot_id,b.id,b.created_at,b.paused,
                           CASE WHEN selected.source='nested' THEN b.project_id END,
                           CASE WHEN selected.source='nested' THEN b.provider END,
                           CASE WHEN selected.source='nested' THEN b.model END,
                           CASE WHEN selected.source='nested' THEN b.reasoning_effort END,
                           EXISTS(SELECT 1 FROM bot_threads WHERE session_id=?1 AND bot_id=selected.bot_id
                                  UNION ALL SELECT 1 FROM bot_tasks WHERE session_id=?1 AND bot_id=selected.bot_id
                                  UNION ALL SELECT 1 FROM bot_shared_channel_deliveries WHERE session_id=?1 AND bot_id=selected.bot_id)) AS entry
         FROM (
             SELECT 'direct' AS source,choice.value AS bot_id
             FROM architect_teams AS team,
                  json_each(CASE WHEN json_valid(team.content) THEN team.content ELSE '{}' END,
                            '$.config.council.reviewerBotIds') AS choice
             WHERE team.session_id=?1 AND choice.type='text'
             UNION ALL
             SELECT 'nested' AS source,
                    CASE WHEN choice.type='object' THEN json_extract(choice.value,'$.botId') END AS bot_id
             FROM architect_teams AS team,
                  json_each(CASE WHEN json_valid(team.content) THEN team.content ELSE '{}' END,
                            '$.config.council.nestedBotReviewers') AS choice
             WHERE team.session_id=?1
         ) AS selected LEFT JOIN bots AS b ON b.id=selected.bot_id
         UNION ALL
         SELECT json_array('root-proof-revoked-v1') AS entry
         WHERE NOT EXISTS (
             SELECT 1 FROM sessions WHERE id=?1 AND archived=0 AND stop_requested=0
               AND status NOT IN ('interrupted','error','paused','stopped')
         )
         ORDER BY entry",
    ).map_err(|e| e.to_string())?;
    let root_rows = root_stmt.query_map(params![session_id, cycle_id, -super::council::SCORE_TAIL_CHARS], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    dependencies.extend(root_rows.collect::<rusqlite::Result<Vec<String>>>()
        .map_err(|e| e.to_string())?);
    // Child admission revalidates the selected coordinator's live profile.
    // A frozen direct reviewer deliberately does not depend on later edits.
    // Append only hashes of the nested profile projection, never its prompts.
    let mut profile_stmt = store.db.prepare(
        "SELECT json_array(b.id,b.name,b.role,b.instructions,b.goals,b.soul,
                          b.mode,b.skills,b.mcp,b.backup_models,b.fallback_mode) AS entry
         FROM architect_teams AS team,
              json_each(CASE WHEN json_valid(team.content) THEN team.content ELSE '{}' END,
                        '$.config.council.nestedBotReviewers') AS choice
         JOIN bots AS b ON b.id=CASE WHEN choice.type='object' THEN json_extract(choice.value,'$.botId') END
         WHERE team.session_id=?1 ORDER BY entry",
    ).map_err(|e| e.to_string())?;
    let profile_rows = profile_stmt.query_map([session_id], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    for profile in profile_rows {
        let profile = profile.map_err(|e| e.to_string())?;
        dependencies.push(format!("nested-bot-profile-v1:{}", digest(profile.as_bytes())));
    }
    Ok(dependencies)
}

/// Hash the same ordered root/child projection used by the launch and receipt
/// fences. Length-delimited JSON serialization avoids ambiguous concatenation.
fn native_host_review_digest(team: &str, children: &[String]) -> Result<String> {
    let bytes = serde_json::to_vec(&(team, children)).map_err(|e| e.to_string())?;
    Ok(digest(&bytes))
}

/// Capture the exact persisted native review state before executing the host
/// process. The raw snapshot stays in-process and is never returned to clients.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct NativeHostCheckBinding {
    pub(crate) request_id: String,
    pub(crate) team_revision: u64,
    pub(crate) review_round: usize,
    team_snapshot: String,
    dependency_snapshot: Vec<String>,
    workspace: std::path::PathBuf,
}

impl NativeHostCheckBinding {
    pub(crate) fn workspace(&self) -> &std::path::Path {
        &self.workspace
    }
}

pub(crate) fn prepare_native_host_check(
    store: &Store, request: &NativeTaskCouncilRequest,
) -> Result<NativeHostCheckBinding> {
    native_task_snapshot(store, || {
        let team = super::load(store, &request.session_id)?
            .ok_or("council_task_stale: native root team disappeared.")?;
        if !super::root_session_allows_council_proof(store, &team) {
            return Err("council_task_stale: native host check authority was revoked.".into());
        }
        let team_snapshot = native_receipt_team_snapshot(store, &request.session_id)?;
        let dependency_snapshot = native_host_review_dependencies_snapshot(store, &request.session_id, &request.cycle_id)?;
        let workspace = store.workspace_root(&request.project_id, Some(&request.session_id))?;
        let current = inspect_native_task(
            store, &request.session_id, &request.project_id, &request.assignment_key,
            &request.artifact_sha256, &request.request_id,
        )?;
        crate::checks::validate_native_check_workspace(
            store, &request.session_id, &request.project_id, &workspace,
        )?;
        if current.request != *request
            || native_receipt_team_snapshot(store, &request.session_id)? != team_snapshot
            || native_host_review_dependencies_snapshot(store, &request.session_id, &request.cycle_id)? != dependency_snapshot
        {
            return Err("council_task_stale: native review state changed before host check.".into());
        }
        Ok(NativeHostCheckBinding {
            request_id: request.request_id.clone(),
            team_revision: current.native.team_revision,
            review_round: current.native.status.round,
            team_snapshot,
            dependency_snapshot,
            workspace,
        })
    })
}

/// Recheck the queued task on the blocking worker immediately before launch.
/// The post-execution receipt fence still applies; this is not filesystem
/// immutability or a guarantee against changes during the process.
pub(crate) fn validate_native_host_check_launch(
    store: &Store, request: &NativeTaskCouncilRequest, binding: &NativeHostCheckBinding,
    root: &std::path::Path,
) -> Result<()> {
    let current = prepare_native_host_check(store, request)?;
    if &current != binding || root != binding.workspace() {
        return Err("council_task_stale: native review state or workspace changed before host check launch.".into());
    }
    Ok(())
}

/// Persist one *observed* host check using the pre-execution task binding.
/// Only run_turn_checks invokes this after a real process completes. Native
/// CAS and live request revalidation prevent post-run policy/cycle drift,
/// competing receipt writes or arbitrary reviewer-script execution.
pub(crate) fn record_native_host_check(
    store: &Store, request: &NativeTaskCouncilRequest, report: &crate::checks::NativeTaskCheckReport,
) -> Result<NativeTaskHostCheckReceipt> {
    crate::checks::validate_native_check_workspace(
        store, &request.session_id, &request.project_id, report.workspace(),
    )?;
    record_native_host_check_report(store, request, report.as_json(), Some(report.binding()))
}

/// Deliberately separate fixture-only entry point for adversarial ledger tests.
/// Production callers must supply an actual host-run report.
#[cfg(test)]
pub(crate) fn record_native_host_check_fixture(
    store: &Store, request: &NativeTaskCouncilRequest, report: &serde_json::Value,
) -> Result<NativeTaskHostCheckReceipt> {
    record_native_host_check_report(store, request, report, None)
}

fn record_native_host_check_report(
    store: &Store, request: &NativeTaskCouncilRequest, report: &serde_json::Value,
    binding: Option<&NativeHostCheckBinding>,
) -> Result<NativeTaskHostCheckReceipt> {
    native_task_snapshot(store, || record_native_host_check_report_in_snapshot(
        store, request, report, binding,
    ))
}

fn record_native_host_check_report_in_snapshot(
    store: &Store, request: &NativeTaskCouncilRequest, report: &serde_json::Value,
    binding: Option<&NativeHostCheckBinding>,
) -> Result<NativeTaskHostCheckReceipt> {
    let project = crate::checks::eligible_turn_check_project(store, &request.session_id)?;
    if project != request.project_id {
        return Err("council_task_stale: check owner changed projects.".into());
    }
    let scope_before = native_task_scope_snapshot(store, &request.session_id)?;
    let team_before = native_receipt_team_snapshot(store, &request.session_id)?;
    if let Some(pin) = binding {
        if pin.request_id != request.request_id || pin.team_snapshot != team_before
            || pin.dependency_snapshot != native_host_review_dependencies_snapshot(store, &request.session_id, &request.cycle_id)?
        {
            return Err("council_task_stale: native review state changed during host check.".into());
        }
    }
    let current = inspect_native_task(
        store, &request.session_id, &request.project_id, &request.assignment_key,
        &request.artifact_sha256, &request.request_id,
    )?;
    if current.request != *request {
        return Err("council_task_stale: the check was not run for this frozen Council task.".into());
    }
    if binding.is_some_and(|pin|
        pin.team_revision != current.native.team_revision || pin.review_round != current.native.status.round)
    {
        return Err("council_task_stale: native review state changed during host check.".into());
    }
    let observed = report.get("hostObservation")
        .ok_or("council_task_denied: no completed native check observation.")?;
    if observed["nativeRequestId"].as_str() != Some(request.request_id.as_str()) {
        return Err("council_task_denied: host check belongs to a different native request.".into());
    }
    let observation_id = observed["observationId"].as_str()
        .filter(|id| super::valid_id(id))
        .ok_or("council_task_denied: native execution observation identity is missing or invalid.")?;
    let check_name = observed["name"].as_str()
        .ok_or("council_task_denied: check name is missing.")?;
    let manifest_sha256 = observed["manifestSha256"].as_str()
        .ok_or("council_task_denied: checked manifest digest is missing.")?;
    let observed_at = observed["observedAt"].as_i64()
        .ok_or("council_task_denied: host check timestamp is missing.")?;
    let check_passed = observed["passed"].as_bool()
        .ok_or("council_task_denied: native check result is missing.")?;
    let output_truncated = observed["outputTruncated"].as_bool()
        .ok_or("council_task_denied: native output status is missing.")?;
    let source_snapshot_sha256 = match observed["scope"].as_str() {
        Some("bounded_source_snapshot_not_full_artifact_verification") =>
            Some(observed["sourceSnapshotSha256"].as_str()
                .ok_or("council_task_denied: missing native source snapshot.")?.to_owned()),
        _ => return Err("council_task_denied: native check scope is inconsistent.".into()),
    };
    if report["checked"] != true
        || report["ok"] != check_passed
        || observed["kind"] != "manifest_declared_check"
        || observed["provenance"] != "native_host"
    {
        return Err("council_task_denied: native check provenance is inconsistent.".into());
    }
    let receipt = NativeTaskHostCheckReceipt {
        schema_version: if binding.is_some() { 4 } else { 2 }, observation_id: observation_id.to_owned(),
        request_id: request.request_id.clone(),
        session_id: request.session_id.clone(),
        cycle_id: request.cycle_id.clone(),
        policy_sha256: request.policy_sha256.clone(),
        task_scope_sha256: request.task_scope_sha256.clone(),
        artifact_correlation_sha256: request.artifact_sha256.clone(),
        check_name: check_name.to_owned(),
        manifest_sha256: manifest_sha256.to_owned(), source_snapshot_sha256,
        review_team_revision: binding.map(|pin| pin.team_revision),
        review_round: binding.map(|pin| pin.review_round),
        review_snapshot_sha256: binding.map(|pin|
            native_host_review_digest(&pin.team_snapshot, &pin.dependency_snapshot)).transpose()?,
        observed_at, check_passed, output_truncated,
    };
    if !native_host_check_is_current(&receipt, request) {
        return Err("council_task_denied: malformed host check evidence.".into());
    }
    let (old, mut record) = native_task_record(store, &request.session_id, &request.assignment_key)?;
    if record.request != *request || record.receipt.is_some() {
        return Err("council_task_stale: task has changed or already settled.".into());
    }
    if let Some(existing) = record.host_checks.iter().find(|check|
        check.observation_id == receipt.observation_id)
    {
        return if existing == &receipt { Ok(existing.clone()) } else {
            Err("council_task_conflict: observation identity has different native execution evidence.".into())
        };
    }
    if record.host_checks.len() >= 16 {
        return Err("council_task_denied: maximum retained native checks reached.".into());
    }
    // Replays above return only an existing historical observation. A new
    // receipt must still match the actual bounded source and manifest that
    // the host observed before and after the command, not just its request ID.
    let workspace = store.workspace_root(&request.project_id, Some(&request.session_id))
        .map_err(|_| "council_task_stale: native task checkout is unavailable.".to_string())?;
    crate::checks::validate_native_check_observation(
        &workspace, &receipt.check_name, &receipt.manifest_sha256,
        receipt.source_snapshot_sha256.as_deref()
            .ok_or("council_task_denied: missing native source snapshot.")?,
    )?;
    record.host_checks.push(receipt.clone());
    let updated = serde_json::to_string(&record).map_err(|e| e.to_string())?;
    let changed = store.db.execute(
        NATIVE_TASK_RECEIPT_SQL,
        params![updated, &request.session_id, native_task_key(&request.assignment_key)?, old,
            team_before, &request.cycle_id, &request.project_id, scope_before],
    ).map_err(|e| e.to_string())?;
    if changed != 1 {
        // An identical retry may have won on another SQLite connection.
        let winner = inspect_native_task(
            store, &request.session_id, &request.project_id, &request.assignment_key,
            &request.artifact_sha256, &request.request_id,
        )?;
        if winner.host_checks.iter().any(|check| check == &receipt) {
            return Ok(receipt);
        }
        return Err("council_task_conflict: concurrent native task receipt change.".into());
    }
    Ok(receipt)
}

fn native_terminal_expected(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
) -> Result<NativeTaskCouncilReceipt> {
    let inspected = inspect_native_task(
        store, session_id, project_id, assignment_key, artifact_sha256, request_id,
    )?;
    let native = &inspected.native;
    // A user exception is never relabeled "passed"; it needs its own
    // attributed, reasoned consumer contract before it can be emitted here.
    if native.status.state != "passed" || native.status.stale || !native.verified_pass {
        return Err("council_task_denied: no independently verified root Council pass.".into());
    }
    let proof = native.verified_completion.as_ref()
        .ok_or("council_task_denied: native Council has no terminal completion.")?;
    if proof.session_id != session_id || proof.cycle_id != inspected.request.cycle_id
        || proof.team_revision != native.team_revision
    {
        return Err("council_task_stale: native completion has different ownership.".into());
    }
    let evidence = serde_json::to_vec(&(&inspected.request, proof))
        .map_err(|e| e.to_string())?;
    Ok(NativeTaskCouncilReceipt {
        schema_version: 2, request_id: request_id.to_owned(),
        session_id: session_id.to_owned(), cycle_id: proof.cycle_id.clone(),
        team_revision: proof.team_revision, outcome: "passed".into(),
        lowest_verified_score: proof.lowest,
        evidence_sha256: terminal_evidence_digest(store, native, &evidence)?,
        project_id: inspected.request.project_id.clone(),
        assignment_key: inspected.request.assignment_key.clone(),
        artifact_sha256: inspected.request.artifact_sha256.clone(),
        policy_sha256: inspected.request.policy_sha256.clone(),
        task_scope_sha256: inspected.request.task_scope_sha256.clone(),
        reviewed_round: Some(proof.round),
    })
}

/// A losing compare-and-swap may observe an identical receipt written by the
/// winning task consumer. Revalidate its current native Council proof before
/// treating that concurrent settlement as an idempotent success.
pub(super) fn resolve_native_terminal_collision(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
    expected: &NativeTaskCouncilReceipt,
) -> Result<NativeTaskCouncilReceipt> {
    let winner = read_native_terminal(
        store, session_id, project_id, assignment_key, artifact_sha256, request_id,
    ).map_err(|_| "council_task_conflict: concurrent terminal settlement has no valid matching proof.".to_string())?;
    if !native_receipt_matches(&winner, expected) {
        return Err("council_task_conflict: concurrent terminal settlement changed the native evidence.".into());
    }
    Ok(winner)
}

/// Durable one-winner terminal result, checked against the live native gate.
/// This never publishes, approves on behalf of a user or dispatches a callback.
pub(crate) fn record_native_terminal(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
) -> Result<NativeTaskCouncilReceipt> {
    native_task_snapshot(store, || record_native_terminal_in_snapshot(
        store, session_id, project_id, assignment_key, artifact_sha256, request_id,
    ))
}

fn record_native_terminal_in_snapshot(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
) -> Result<NativeTaskCouncilReceipt> {
    let scope_before = native_task_scope_snapshot(store, session_id)?;
    let team_before = native_receipt_team_snapshot(store, session_id)?;
    let expected = native_terminal_expected(
        store, session_id, project_id, assignment_key, artifact_sha256, request_id,
    )?;
    let (raw, mut record) = native_task_record(store, session_id, assignment_key)?;
    if record.request.request_id != expected.request_id
        || record.request.cycle_id != expected.cycle_id
        || record.request.policy_sha256 != expected.policy_sha256
        || record.request.task_scope_sha256 != expected.task_scope_sha256
        || record.request.artifact_sha256 != expected.artifact_sha256
    {
        return Err("council_task_stale: task binding changed before terminal persistence.".into());
    }
    if let Some(stored) = record.receipt {
        return if native_receipt_matches(&stored, &expected) { Ok(stored) } else {
            Err("council_task_stale: previous terminal receipt differs from current native proof.".into())
        };
    }
    record.receipt = Some(expected.clone());
    let updated = serde_json::to_string(&record).map_err(|e| e.to_string())?;
    let changed = store.db.execute(
        NATIVE_TASK_RECEIPT_SQL,
        params![updated, session_id, native_task_key(assignment_key)?, raw,
            team_before, &expected.cycle_id, project_id, scope_before],
    ).map_err(|e| e.to_string())?;
    if changed != 1 {
        return resolve_native_terminal_collision(
            store, session_id, project_id, assignment_key, artifact_sha256,
            request_id, &expected,
        );
    }
    Ok(expected)
}

pub(crate) fn read_native_terminal(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
) -> Result<NativeTaskCouncilReceipt> {
    native_task_snapshot(store, || read_native_terminal_in_snapshot(
        store, session_id, project_id, assignment_key, artifact_sha256, request_id,
    ))
}

fn read_native_terminal_in_snapshot(
    store: &Store, session_id: &str, project_id: &str,
    assignment_key: &str, artifact_sha256: &str, request_id: &str,
) -> Result<NativeTaskCouncilReceipt> {
    let (_, record) = native_task_record(store, session_id, assignment_key)?;
    let stored = record.receipt
        .ok_or("council_task_denied: no verified terminal receipt is stored.")?;
    let expected = native_terminal_expected(
        store, session_id, project_id, assignment_key, artifact_sha256, request_id,
    )?;
    if !native_receipt_matches(&stored, &expected) {
        return Err("council_task_stale: terminal receipt no longer matches native evidence.".into());
    }
    Ok(stored)
}


#[cfg(test)]
mod native_snapshot_tests {
    use super::*;

    fn host_check_receipt_fixture(schema_version: u32) -> (NativeTaskCouncilRequest, NativeTaskHostCheckReceipt) {
        let request = NativeTaskCouncilRequest {
            schema_version: 3, request_id: "request".into(), session_id: "session".into(),
            project_id: "project".into(), assignment_key: "assignment".into(), cycle_id: "session:42".into(),
            artifact_sha256: "a".repeat(64), objective_sha256: "b".repeat(64),
            policy_sha256: "c".repeat(64), task_scope_sha256: "d".repeat(64),
        };
        let receipt = NativeTaskHostCheckReceipt {
            schema_version, observation_id: "observation_123-A".into(),
            request_id: request.request_id.clone(), session_id: request.session_id.clone(),
            cycle_id: request.cycle_id.clone(), policy_sha256: request.policy_sha256.clone(),
            task_scope_sha256: request.task_scope_sha256.clone(), artifact_correlation_sha256: request.artifact_sha256.clone(),
            check_name: "npm test".into(), manifest_sha256: "e".repeat(64),
            source_snapshot_sha256: (schema_version >= 2).then(|| "f".repeat(64)),
            review_team_revision: (schema_version >= 3).then_some(0),
            review_round: (schema_version >= 3).then_some(0),
            review_snapshot_sha256: (schema_version == 4).then(|| "1".repeat(64)),
            observed_at: 43, check_passed: false, output_truncated: true,
        };
        (request, receipt)
    }

    #[test]
    fn native_host_check_accepts_canonical_historical_and_current_receipts() {
        for version in 1..=4 {
            let (request, mut receipt) = host_check_receipt_fixture(version);
            for id in ["a".to_owned(), "x".repeat(80), "observation_123-A".into()] {
                receipt.observation_id = id;
                assert!(native_host_check_is_current(&receipt, &request), "v{version}");
            }
            receipt.check_passed = true;
            assert!(native_host_check_is_current(&receipt, &request));
            receipt.request_id = "foreign".into();
            assert!(!native_host_check_is_current(&receipt, &request));
        }
    }

    #[test]
    fn native_host_check_rejects_noncanonical_persisted_observation_ids() {
        for version in 1..=4 {
            let (request, mut receipt) = host_check_receipt_fixture(version);
            for id in [String::new(), " observation".into(), "observation ".into(),
                "observation/other".into(), "observation\nother".into(), "x".repeat(81)] {
                receipt.observation_id = id;
                assert!(!native_host_check_is_current(&receipt, &request), "v{version}: {:?}", receipt.observation_id);
            }
        }
    }

    #[test]
    fn native_host_check_rejects_source_scope_contradicting_schema_version() {
        let (request, mut legacy) = host_check_receipt_fixture(1);
        legacy.source_snapshot_sha256 = Some("f".repeat(64));
        assert!(!native_host_check_is_current(&legacy, &request), "V1 is manifest-only");
        for version in 2..=4 {
            let (request, mut receipt) = host_check_receipt_fixture(version);
            for hash in [None, Some("f".repeat(63)), Some("F".repeat(64))] {
                receipt.source_snapshot_sha256 = hash;
                assert!(!native_host_check_is_current(&receipt, &request), "v{version}");
            }
        }
    }

    fn assert_report_drift_is_pinned(store: &Store, reviewer: &str, snapshot: &impl Fn() -> Vec<String>) {
        let empty = snapshot();
        store.db.execute_batch("SAVEPOINT report_fixture").unwrap();
        store.db.execute(
            "INSERT INTO messages(session_id,role,content,created_at)
             VALUES(?1,'assistant','Finding: A. Council score: 9/10',1)", [reviewer],
        ).unwrap();
        let reported = snapshot();
        assert_ne!(empty, reported, "a fresh report must invalidate the earlier observation");
        for sql in [
            "UPDATE messages SET content='Finding: B. Council score: 9/10' WHERE session_id=?1 AND role='assistant'",
            "DELETE FROM messages WHERE session_id=?1 AND role='assistant'",
            "INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'assistant','Finding: A. Council score: 9/10',2)",
            "INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'user','Fresh task',2)",
            "INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'coordination','Fresh assignment',2)",
            "INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'tool','New tool observation',2)",
        ] {
            store.db.execute_batch("SAVEPOINT report_drift").unwrap();
            assert_eq!(store.db.execute(sql, [reviewer]).unwrap(), 1);
            assert_ne!(reported, snapshot(), "{sql}");
            store.db.execute_batch("ROLLBACK TO report_drift; RELEASE report_drift").unwrap();
            assert_eq!(reported, snapshot());
        }
        store.db.execute_batch("ROLLBACK TO report_fixture; RELEASE report_fixture").unwrap();
        assert_eq!(empty, snapshot());
    }

    #[test]
    fn native_host_review_snapshot_tracks_root_proof_revocation() {
        let directory = std::env::temp_dir().join(format!("council-host-root-revocation-{}", storage::id()));
        std::fs::create_dir_all(&directory).unwrap();
        {
            let store = Store::open(&directory.join("state.sqlite")).unwrap();
            let project = store.add_project(&directory).unwrap();
            let root = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let foreign = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let cycle = format!("{}:42", root.id);
            let snapshot = || native_host_review_dependencies_snapshot(&store, &root.id, &cycle).unwrap();
            let marker = r#"["root-proof-revoked-v1"]"#;
            for config in [
                serde_json::json!({"reviewerBotIds":["direct"]}),
                serde_json::json!({"reviewerBotIds":["direct"],"nestedBotReviewers":[{"botId":"nested"}]}),
            ] {
                let team = serde_json::json!({"config":{"council":config}});
                store.db.execute("INSERT OR REPLACE INTO architect_teams(session_id,content) VALUES(?1,?2)",
                    rusqlite::params![root.id, team.to_string()]).unwrap();
                let baseline = snapshot();
                assert!(!baseline.iter().any(|entry| entry.as_str() == marker));
                for (status, archived, stop, revoked) in [
                    ("running", false, true, true), ("waiting", false, true, true),
                    ("completed", false, true, true), ("paused", false, false, true),
                    ("stopped", false, false, true), ("error", false, false, true),
                    ("interrupted", false, false, true), ("running", true, false, true),
                    ("completed", true, false, true), ("waiting", false, false, false),
                    ("completed", false, false, false),
                ] {
                    store.db.execute_batch("SAVEPOINT root_proof_lifecycle").unwrap();
                    store.db.execute("UPDATE sessions SET status=?2,archived=?3,stop_requested=?4 WHERE id=?1",
                        rusqlite::params![root.id, status, archived, stop]).unwrap();
                    let mut actual = snapshot();
                    assert_eq!(actual.iter().filter(|entry| entry.as_str() == marker).count(),
                        if revoked { 1 } else { 0 }, "{status}, archived={archived}, stop={stop}");
                    actual.retain(|entry| entry.as_str() != marker);
                    assert_eq!(baseline, actual, "no other dependency should change");
                    store.db.execute_batch("ROLLBACK TO root_proof_lifecycle; RELEASE root_proof_lifecycle").unwrap();
                    assert_eq!(baseline, snapshot());
                }
                store.db.execute("UPDATE sessions SET status='paused',stop_requested=1 WHERE id=?1", [&foreign.id]).unwrap();
                assert_eq!(baseline, snapshot(), "unrelated root revocation is not a dependency");
            }
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn native_host_review_snapshot_tracks_selected_bot_authority_drift() {
        let directory = std::env::temp_dir().join(format!("council-host-selected-{}", storage::id()));
        std::fs::create_dir_all(&directory).unwrap();
        {
            let store = Store::open(&directory.join("state.sqlite")).unwrap();
            let project = store.add_project(&directory).unwrap();
            let root = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let foreign = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let team = serde_json::json!({"config":{"council":{
                "reviewerBotIds":["snapshot-direct"],
                "nestedBotReviewers":[{"botId":"snapshot-nested"}]
            }}});
            store.db.execute("INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
                rusqlite::params![root.id, team.to_string()]).unwrap();
            for bot in ["snapshot-direct", "snapshot-nested", "snapshot-unrelated"] {
                store.db.execute(
                    "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                     VALUES(?1,?1,?2,'codex','default','plan',1,1)",
                    rusqlite::params![bot, project.id],
                ).unwrap();
            }
            let cycle = format!("{}:42", root.id);
            let snapshot = || native_host_review_dependencies_snapshot(&store, &root.id, &cycle).unwrap();
            let baseline = snapshot();
            for bot in ["snapshot-direct", "snapshot-nested"] {
                for sql in [
                    "UPDATE bots SET paused=1 WHERE id=?1",
                    "DELETE FROM bots WHERE id=?1",
                    "UPDATE bots SET created_at=2 WHERE id=?1",
                ] {
                    store.db.execute_batch("SAVEPOINT selected_authority").unwrap();
                    store.db.execute(sql, [bot]).unwrap();
                    assert_ne!(baseline, snapshot(), "{bot}: {sql}");
                    store.db.execute_batch("ROLLBACK TO selected_authority; RELEASE selected_authority").unwrap();
                    assert_eq!(baseline, snapshot());
                }
                store.db.execute_batch("SAVEPOINT selected_executor").unwrap();
                store.db.execute("INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,?2)",
                    rusqlite::params![root.id, bot]).unwrap();
                assert_ne!(baseline, snapshot(), "{bot}: executor association");
                store.db.execute_batch("ROLLBACK TO selected_executor; RELEASE selected_executor").unwrap();
                assert_eq!(baseline, snapshot());
            }
            for sql in [
                "UPDATE bots SET provider='claude' WHERE id='snapshot-nested'",
                "UPDATE bots SET model='other' WHERE id='snapshot-nested'",
                "UPDATE bots SET reasoning_effort='high' WHERE id='snapshot-nested'",
            ] {
                store.db.execute_batch("SAVEPOINT nested_harness").unwrap();
                store.db.execute(sql, []).unwrap();
                assert_ne!(baseline, snapshot(), "{sql}");
                store.db.execute_batch("ROLLBACK TO nested_harness; RELEASE nested_harness").unwrap();
            }
            // The same coordinator profile fields pinned by child admission
            // must also invalidate host-check review-state matches.
            for (column, value) in [
                ("name", "Edited"), ("role", "Auditor"),
                ("instructions", "private-test-marker"), ("goals", "Other goals"),
                ("soul", "Other persona"), ("mode", "full"),
                ("skills", "[\"skill-a\"]"), ("mcp", "[\"server-a\"]"),
                ("backup_models", "[{\"provider\":\"claude\",\"model\":\"other\"}]"),
                ("fallback_mode", "auto"),
            ] {
                for bot in ["snapshot-direct", "snapshot-nested", "snapshot-unrelated"] {
                    store.db.execute_batch("SAVEPOINT profile_drift").unwrap();
                    let sql = format!("UPDATE bots SET {column}=?1 WHERE id=?2");
                    assert_eq!(store.db.execute(&sql, rusqlite::params![value, bot]).unwrap(), 1);
                    let edited = snapshot();
                    if bot == "snapshot-nested" {
                        assert_ne!(baseline, edited, "{bot}: {column}");
                    } else {
                        assert_eq!(baseline, edited, "{bot}: {column}");
                    }
                    assert!(!edited.iter().any(|entry| entry.contains("private-test-marker")));
                    store.db.execute_batch("ROLLBACK TO profile_drift; RELEASE profile_drift").unwrap();
                    assert_eq!(baseline, snapshot());
                }
            }
            assert_eq!(baseline.iter().filter(|entry| entry.starts_with("nested-bot-profile-v1:")).count(), 1);
            store.db.execute("UPDATE bots SET name='Edited',provider='claude' WHERE id='snapshot-direct'", []).unwrap();
            store.db.execute("UPDATE bots SET paused=1 WHERE id='snapshot-unrelated'", []).unwrap();
            store.db.execute("INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'snapshot-direct')", [&foreign.id]).unwrap();
            assert_eq!(baseline, snapshot(), "frozen direct profile and unrelated authority must not invalidate");
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn native_host_review_snapshot_tracks_root_reviewer_authority_and_ownership() {
        let directory = std::env::temp_dir().join(format!("council-host-root-snapshot-{}", storage::id()));
        std::fs::create_dir_all(&directory).unwrap();
        {
            let store = Store::open(&directory.join("state.sqlite")).unwrap();
            let project = store.add_project(&directory).unwrap();
            let root = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let direct = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let foreign = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let cycle = format!("{}:42", root.id);
            let snapshot = || native_host_review_dependencies_snapshot(&store, &root.id, &cycle).unwrap();
            let issue = |parent: &str, seat: &str, cycle_id: &str| {
                store.db.execute(
                    "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                     VALUES(?1,?2,'reviewer_authority',?3,?4)",
                    params![parent, format!("native-reviewer-authority:{seat}"),
                        serde_json::json!({"councilCycleId": cycle_id}).to_string(), seat],
                ).unwrap();
            };
            assert!(snapshot().is_empty());
            issue(&root.id, "old-seat", &format!("{}:41", root.id));
            issue(&foreign.id, "foreign-seat", &format!("{}:42", foreign.id));
            assert!(snapshot().is_empty(), "unrelated cycles must not change a current receipt");
            issue(&root.id, "direct-seat", &cycle);
            let issued = snapshot();
            assert_eq!(issued.len(), 1, "root authority is pinned before a worker starts");
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
                 VALUES(?1,'direct-seat',?2)", params![root.id, direct.id],
            ).unwrap();
            let admitted = snapshot();
            assert_eq!(admitted.len(), 2);
            assert_ne!(issued, admitted);
            assert_report_drift_is_pinned(&store, &direct.id, &snapshot);
            let original_digest = native_host_review_digest("unchanged root team", &admitted).unwrap();
            for (sql, argument) in [
                ("UPDATE sessions SET archived=1 WHERE id=?1", direct.id.as_str()),
                ("UPDATE sessions SET mode='full' WHERE id=?1", direct.id.as_str()),
                ("UPDATE sessions SET stop_requested=1 WHERE id=?1", direct.id.as_str()),
                ("UPDATE sessions SET remote_session='foreign-mirror' WHERE id=?1", direct.id.as_str()),
                ("UPDATE sessions SET cloud='{}' WHERE id=?1", direct.id.as_str()),
                ("INSERT INTO architect_teams(session_id,content) VALUES(?1,'{}')", direct.id.as_str()),
                ("INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                  VALUES(?1,'foreign-coordinator','task','{}',?1)", direct.id.as_str()),
                ("UPDATE architect_requests SET content='{}' WHERE parent_session_id=?1 AND worker_id='direct-seat'", root.id.as_str()),
                ("UPDATE architect_requests SET kind='changed' WHERE parent_session_id=?1 AND worker_id='direct-seat'", root.id.as_str()),
                ("DELETE FROM architect_requests WHERE parent_session_id=?1 AND worker_id='direct-seat'", root.id.as_str()),
                ("DELETE FROM architect_workers WHERE parent_session_id=?1 AND worker_id='direct-seat'", root.id.as_str()),
            ] {
                store.db.execute_batch("SAVEPOINT root_authority_drift").unwrap();
                assert_eq!(store.db.execute(sql, [argument]).unwrap(), 1);
                assert_ne!(original_digest,
                    native_host_review_digest("unchanged root team", &snapshot()).unwrap(), "{sql}");
                store.db.execute_batch("ROLLBACK TO root_authority_drift; RELEASE root_authority_drift").unwrap();
                assert_eq!(admitted, snapshot());
            }
            for (parent, member) in [(&foreign.id, &direct.id), (&direct.id, &foreign.id)] {
                store.db.execute_batch("SAVEPOINT root_machine_drift").unwrap();
                store.db.execute(
                    "INSERT INTO machine_threads(parent_session_id,session_id,created_at) VALUES(?1,?2,1)",
                    params![parent, member],
                ).unwrap();
                assert_ne!(original_digest,
                    native_host_review_digest("unchanged root team", &snapshot()).unwrap());
                store.db.execute_batch("ROLLBACK TO root_machine_drift; RELEASE root_machine_drift").unwrap();
                assert_eq!(admitted, snapshot());
            }
            store.db.execute_batch("SAVEPOINT root_descendant_drift").unwrap();
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
                 VALUES(?1,'foreign-worker',?2)", params![direct.id, foreign.id],
            ).unwrap();
            assert_ne!(admitted, snapshot(), "root reviewer cannot acquire coordinator ownership");
            store.db.execute_batch("ROLLBACK TO root_descendant_drift; RELEASE root_descendant_drift").unwrap();
            assert_eq!(admitted, snapshot());
            store.db.execute("UPDATE sessions SET archived=1 WHERE id=?1", [&foreign.id]).unwrap();
            assert_eq!(admitted, snapshot());
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn native_host_review_dependencies_snapshot_tracks_independent_current_cycle_changes() {
        let directory = std::env::temp_dir().join(format!("council-host-child-snapshot-{}", storage::id()));
        std::fs::create_dir_all(&directory).unwrap();
        {
            let store = Store::open(&directory.join("state.sqlite")).unwrap();
            let project = store.add_project(&directory).unwrap();
            let root = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let child = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let foreign = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let leaf = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let cycle = format!("{}:42", root.id);
            let snapshot = || native_host_review_dependencies_snapshot(&store, &root.id, &cycle).unwrap();
            let insert = |parent: &str, key: &str, kind: &str, content: &str| {
                store.db.execute(
                    "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                     VALUES(?1,?2,?3,?4,?5)",
                    params![parent, key, kind, content, child.id],
                ).unwrap();
            };
            assert!(snapshot().is_empty());
            insert(&root.id, "native-council-child:42:a", "council_child", "{}");
            let reserved = snapshot();
            assert_eq!(reserved.len(), 1);
            store.db.execute("INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
                params![child.id, "{}"]).unwrap();
            let admitted = snapshot();
            assert_ne!(reserved, admitted);
            store.db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",
                params![child.id, "{\"revision\":2}"]).unwrap();
            assert_ne!(admitted, snapshot());
            store.db.execute("INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
                VALUES(?1,'parent-seat',?2),(?2,'leaf-seat',?3)",
                params![root.id, child.id, leaf.id]).unwrap();
            store.db.execute("INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                VALUES(?1,'leaf-authority','reviewer_authority','{}','leaf-seat')",
                [&child.id]).unwrap();
            // Disposable ownership fixtures, unattached to the child and leaf
            // until each independent drift mutation below.
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES('snapshot-bot','Snapshot bot',?1,'codex','default','plan',1,1)",
                [&project.id],
            ).unwrap();
            store.db.execute(
                "INSERT INTO bot_shared_channels(id,name,created_at,updated_at)
                 VALUES('snapshot-channel','Snapshot channel',1,1)", [],
            ).unwrap();
            store.db.execute(
                "INSERT INTO bot_shared_channel_messages(id,channel_id,kind,text,status,created_at)
                 VALUES('snapshot-message','snapshot-channel','user','Review','in_progress',1)", [],
            ).unwrap();
            assert_report_drift_is_pinned(&store, &leaf.id, &snapshot);
            let current = snapshot();
            let current_digest = native_host_review_digest("root unchanged", &current).unwrap();
            let mut observation = NativeTaskHostCheckReceipt {
                schema_version: 4, observation_id: "observation".into(), request_id: "request".into(),
                session_id: root.id.clone(), cycle_id: cycle.clone(), policy_sha256: "a".repeat(64),
                task_scope_sha256: "b".repeat(64), artifact_correlation_sha256: "c".repeat(64),
                check_name: "cargo check".into(), manifest_sha256: "d".repeat(64),
                source_snapshot_sha256: Some("e".repeat(64)),
                review_team_revision: Some(7), review_round: Some(2),
                review_snapshot_sha256: Some(current_digest.clone()),
                observed_at: 1, check_passed: true, output_truncated: false,
            };
            use NativeTaskHostCheckReviewState as ReviewState;
            let matches = |receipt: &NativeTaskHostCheckReceipt| native_host_check_review_state(
                receipt, 7, 2, Some(&native_host_review_digest("root unchanged", &snapshot()).unwrap()),
            );
            assert_eq!(matches(&observation), ReviewState::MatchesCurrentReviewState);
            // Changes outside TeamSnapshot must still invalidate the binding.
            // Roll each fixture mutation back to prove independent sensitivity.
            for (sql, sid) in [
                ("UPDATE sessions SET archived=1 WHERE id=?1", child.id.as_str()),
                ("UPDATE sessions SET stop_requested=1 WHERE id=?1", child.id.as_str()),
                ("UPDATE sessions SET resume_id='unexpected-context' WHERE id=?1", child.id.as_str()),
                ("UPDATE sessions SET remote_session='foreign-mirror' WHERE id=?1", child.id.as_str()),
                ("UPDATE sessions SET cloud='{}' WHERE id=?1", child.id.as_str()),
                ("UPDATE sessions SET remote_session='foreign-mirror' WHERE id=?1", leaf.id.as_str()),
                ("UPDATE sessions SET cloud='{}' WHERE id=?1", leaf.id.as_str()),
                ("INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
                  VALUES('snapshot-bot','direct','snapshot-thread',?1,1)", child.id.as_str()),
                ("INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
                  VALUES('snapshot-bot','direct','snapshot-thread',?1,1)", leaf.id.as_str()),
                ("INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'snapshot-bot')", child.id.as_str()),
                ("INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'snapshot-bot')", leaf.id.as_str()),
                ("INSERT INTO bot_shared_channel_deliveries
                  (id,channel_id,message_id,bot_id,session_id,status,depth,created_at,updated_at)
                  VALUES('snapshot-delivery','snapshot-channel','snapshot-message','snapshot-bot',?1,'queued',0,1,1)",
                  child.id.as_str()),
                ("INSERT INTO bot_shared_channel_deliveries
                  (id,channel_id,message_id,bot_id,session_id,status,depth,created_at,updated_at)
                  VALUES('snapshot-delivery','snapshot-channel','snapshot-message','snapshot-bot',?1,'queued',0,1,1)",
                  leaf.id.as_str()),
                ("INSERT INTO architect_teams(session_id,content) VALUES(?1,'{}')", leaf.id.as_str()),
                ("INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                  VALUES(?1,'foreign-coordinator','task','{}',?1)", leaf.id.as_str()),
                ("UPDATE architect_workers SET worker_id='other-seat' WHERE session_id=?1", child.id.as_str()),
                ("UPDATE sessions SET mode='full' WHERE id=?1", leaf.id.as_str()),
                ("UPDATE sessions SET resume_id='unexpected-context' WHERE id=?1", leaf.id.as_str()),
                ("INSERT INTO messages(session_id,role,content,created_at)
                  VALUES(?1,'assistant','Foreign prior report',1)", leaf.id.as_str()),
                ("INSERT INTO messages(session_id,role,content,created_at)
                  VALUES(?1,'handoff','Unrelated coordinator history',1)", child.id.as_str()),
                ("INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                  VALUES(?1,'foreign-coordinator-request','task','{}',?1)", child.id.as_str()),
                ("DELETE FROM architect_workers WHERE session_id=?1", leaf.id.as_str()),
                ("UPDATE architect_requests SET content='changed' WHERE parent_session_id=?1 AND key='leaf-authority'", child.id.as_str()),
                ("INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                  VALUES(?1,'native-council-revoked-leaf','council_revoked_leaf','{}',?1)", leaf.id.as_str()),
            ] {
                store.db.execute_batch("SAVEPOINT authority_drift").unwrap();
                assert_eq!(store.db.execute(sql, [sid]).unwrap(), 1);
                assert_ne!(current, snapshot(), "{sql}");
                assert_eq!(matches(&observation), ReviewState::ReviewStateChanged, "{sql}");
                store.db.execute_batch("ROLLBACK TO authority_drift; RELEASE authority_drift").unwrap();
                assert_eq!(matches(&observation), ReviewState::MatchesCurrentReviewState);
            }
            for reviewer in [&child.id, &leaf.id] {
                for (parent, member) in [(&foreign.id, reviewer), (reviewer, &foreign.id)] {
                    store.db.execute_batch("SAVEPOINT child_machine_drift").unwrap();
                    store.db.execute(
                        "INSERT INTO machine_threads(parent_session_id,session_id,created_at) VALUES(?1,?2,1)",
                        params![parent, member],
                    ).unwrap();
                    assert_eq!(matches(&observation), ReviewState::ReviewStateChanged);
                    store.db.execute_batch("ROLLBACK TO child_machine_drift; RELEASE child_machine_drift").unwrap();
                    assert_eq!(matches(&observation), ReviewState::MatchesCurrentReviewState);
                }
            }
            store.db.execute_batch("SAVEPOINT descendant_drift").unwrap();
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
                 VALUES(?1,'grandchild-seat',?2)", params![leaf.id, foreign.id],
            ).unwrap();
            assert_eq!(matches(&observation), ReviewState::ReviewStateChanged);
            store.db.execute_batch("ROLLBACK TO descendant_drift; RELEASE descendant_drift").unwrap();
            assert_eq!(matches(&observation), ReviewState::MatchesCurrentReviewState);
            // Unrelated ordinary ownership and coordinator state must not
            // invalidate the current root's host check.
            store.db.execute(
                "INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'snapshot-bot')", [&foreign.id],
            ).unwrap();
            store.db.execute(
                "INSERT INTO architect_teams(session_id,content) VALUES(?1,'{}')", [&foreign.id],
            ).unwrap();
            store.db.execute(
                "INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'handoff','Unrelated history',1)",
                [&foreign.id],
            ).unwrap();
            store.db.execute(
                "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                 VALUES(?1,'unrelated-request','task','{}',?1)", [&foreign.id],
            ).unwrap();
            assert_eq!(matches(&observation), ReviewState::MatchesCurrentReviewState);
            store.db.execute_batch("SAVEPOINT composite_drift").unwrap();
            insert(&root.id, "native-council-parent-seat:42:a", "council_parent_seat", "{}");
            assert_eq!(matches(&observation), ReviewState::ReviewStateChanged);
            store.db.execute_batch("ROLLBACK TO composite_drift; RELEASE composite_drift").unwrap();
            assert_eq!(matches(&observation), ReviewState::MatchesCurrentReviewState);
            store.db.execute("UPDATE sessions SET archived=1 WHERE id=?1", [&foreign.id]).unwrap();
            assert_eq!(matches(&observation), ReviewState::MatchesCurrentReviewState);
            insert(&root.id, "native-council-child:41:old", "council_child", "{}");
            insert(&foreign.id, "native-council-child:42:a", "council_child", "{}");
            assert_eq!(current, snapshot(), "unrelated tasks and prior cycles must not invalidate a binding");
            assert_eq!(matches(&observation), ReviewState::MatchesCurrentReviewState);
            for (key, kind) in [
                ("native-council-child-receipt:42:a", "council_child_receipt"),
                ("native-council-child-s2-receipt:42:a", "council_child_s2_receipt"),
                ("native-council-child-s3-receipt:42:a", "council_child_s3_receipt"),
            ] {
                let before = snapshot();
                insert(&root.id, key, kind, "{}");
                assert_ne!(before, snapshot(), "new child receipt must invalidate an in-flight binding");
                let before = snapshot();
                store.db.execute("UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
                    params![root.id, key, "{\"changed\":true}"]).unwrap();
                assert_ne!(before, snapshot(), "changed child receipt must invalidate an in-flight binding");
                assert_eq!(matches(&observation), ReviewState::ReviewStateChanged,
                    "a historical receipt cannot claim a current match after independent child changes");
            }
            observation.schema_version = 3;
            observation.review_snapshot_sha256 = None;
            assert_eq!(matches(&observation), ReviewState::LegacyUnpinned);
            let legacy_json = serde_json::to_string(&observation).unwrap();
            assert!(!legacy_json.contains("reviewSnapshotSha256"));
            assert_eq!(serde_json::from_str::<NativeTaskHostCheckReceipt>(&legacy_json).unwrap(), observation);
            assert!(native_host_review_dependencies_snapshot(&store, &root.id, &format!("{}:42", foreign.id)).is_err());
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn native_receipt_snapshot_rejects_concurrent_child_evidence_change() {
        let directory = std::env::temp_dir().join(format!("council-receipt-snapshot-{}", storage::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("state.sqlite");
        {
            let store = Store::open(&path).unwrap();
            let project = store.add_project(&directory).unwrap();
            let root = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let child = store.create_session(&project.id, "codex", "default", "plan").unwrap();
            let key = "native-council-task:snapshot-test";
            let child_key = "native-council-child:1:reviewer";
            let cycle = format!("{}:1", root.id);
            let raw = serde_json::json!({"request": {"cycleId": cycle}}).to_string();
            let team = "{}";
            let updated = serde_json::json!({"request": {"cycleId": cycle}, "hostChecks": []}).to_string();
            // Exercise the actual shared write predicate without manufacturing
            // a Council pass or native host observation.
            store.db.execute(
                "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
                params![root.id, team],
            ).unwrap();
            for (record_key, kind, content, owner) in [
                (key, "council_native_task", raw.as_str(), root.id.as_str()),
                (child_key, "council_child", "{\"valid\":true}", child.id.as_str()),
            ] {
                store.db.execute(
                    "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                     VALUES(?1,?2,?3,?4,?5)",
                    params![root.id, record_key, kind, content, owner],
                ).unwrap();
            }
            let other = rusqlite::Connection::open(&path).unwrap();
            let persist = || {
                let scope = native_task_scope_snapshot(&store, &root.id)?;
                store.db.execute(
                    NATIVE_TASK_RECEIPT_SQL,
                    params![updated, root.id, key, raw, team, cycle, project.id, scope],
                ).map_err(|e| e.to_string())
            };
            let read_child = || -> bool {
                store.db.query_row(
                    "SELECT json_extract(content,'$.valid') FROM architect_requests
                     WHERE parent_session_id=?1 AND key=?2",
                    params![root.id, child_key], |row| row.get(0),
                ).unwrap()
            };
            let failed = native_task_snapshot(&store, || {
                assert!(read_child());
                // Root team, task row and root authority remain unchanged.
                // Only the independently persisted child evidence changes.
                other.execute(
                    "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
                    params![root.id, child_key, "{\"valid\":false}"],
                ).unwrap();
                assert!(read_child(), "preflight must stay on its original snapshot");
                persist()
            });
            assert!(failed.is_err(), "stale child preflight must not commit a receipt");
            assert!(store.db.is_autocommit(), "failed write must release its transaction");
            assert!(!read_child(), "a fresh read must observe the competing writer");
            let stored: String = other.query_row(
                "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                params![root.id, key], |row| row.get(0),
            ).unwrap();
            assert_eq!(stored, raw);
            other.execute(
                "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
                params![root.id, child_key, "{\"valid\":true}"],
            ).unwrap();
            // A fresh valid preflight may commit; nested callers reuse the
            // caller's snapshot and cannot open a conflicting transaction.
            assert_eq!(native_task_snapshot(&store, || {
                assert!(read_child());
                native_task_snapshot(&store, persist)
            }).unwrap(), 1);
            assert!(store.db.is_autocommit());
            assert_eq!(native_task_snapshot(&store, persist).unwrap(), 0);
            let stored: String = other.query_row(
                "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                params![root.id, key], |row| row.get(0),
            ).unwrap();
            assert_eq!(stored, updated);
        }
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
