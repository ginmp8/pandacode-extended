//! Issue #179: strict, versioned, redacted, read-only SuperAgent timeline.
//!
//! Export streams allowlisted primitive columns through a fixed-cap retention
//! structure. It never loads every assignment/audit row into memory, never
//! materializes unknown audit kind text, and never reads/returns objectives,
//! results, audit detail text, bot/session identities, or effect payloads.
//! Timestamps are relative and assignments get document-local attempt labels.
//! Audit attribution is emitted only where the source confirms an exact
//! Assignment binding (`native_dispatch_claimed` detail equality).
//!
//! Import validates a bounded raw v1 envelope as a whole. Unknown event kinds
//! are normalized into a count rather than rejected, preserved, or echoed.
//! Nothing in this module mutates storage or contacts a provider.

use super::require_main_window;
use crate::storage::Store;
use crate::{AppState, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use tauri::State;

pub const REDACTED_TIMELINE_ROOT: &str = "pandacode.superagent.redacted-timeline";
pub const REDACTED_TIMELINE_VERSION: u32 = 1;
pub const REDACTED_TIMELINE_EVENT_CAP: usize = 200;
pub const REDACTED_TIMELINE_MAX_BYTES: usize = 64 * 1024;
pub const MAX_SAFE_JS_INTEGER: u64 = 9_007_199_254_740_991;
const MAX_SAFE_JS_INTEGER_I64: i64 = MAX_SAFE_JS_INTEGER as i64;
const MAX_EVENT_KIND_BYTES: usize = 128;

const TICKET_ACTIVE_STATES: &[&str] = &[
    "queued",
    "running",
    "waiting_approval",
    "waiting_review",
    "blocked",
];
const TICKET_TERMINAL_STATES: &[&str] = &[
    "completed",
    "failed",
    "stopped",
    "interrupted",
    "inconclusive",
];
const ASSIGNMENT_TERMINAL_STATES: &[&str] =
    &["finished", "failed", "stopped", "interrupted"];
const KNOWN_AUDIT_KIND_SQL: &str = "'admitted','manual_retry','native_dispatch_claimed','native_worker_mode','work_item_plan_approved','work_item_plan_reserved'";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureCoverage {
    Exact,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OmissionKind {
    Known,
    Unknown,
}

/// Omission coverage is either an explicit count of events omitted by this
/// export, or `unknown` when legacy/absent metadata cannot prove completeness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OmissionCoverage {
    pub kind: OmissionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    Ticket,
    Assignment,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimelineScope {
    pub kind: ScopeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineEventKind {
    TicketCreated,
    TicketState,
    TicketTerminal,
    AssignmentCreated,
    AssignmentState,
    AssignmentTerminal,
    AuditAdmitted,
    AuditManualRetry,
    AuditNativeDispatchClaimed,
    AuditNativeWorkerMode,
    AuditWorkItemPlanApproved,
    AuditWorkItemPlanReserved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEvent {
    pub relative_ms: i64,
    pub kind: TimelineEventKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_correlation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedactedTimeline {
    pub root: String,
    pub version: u32,
    pub scope: TimelineScope,
    pub capture_coverage: CaptureCoverage,
    pub omissions: OmissionCoverage,
    pub unknown_audit_event_count: u64,
    pub events: Vec<TimelineEvent>,
}

impl RedactedTimeline {
    pub fn to_json(&self) -> Result<String> {
        validate_redacted_timeline(self)?;
        let encoded = serde_json::to_string(self).map_err(|_| "Invalid redacted timeline JSON.".to_string())?;
        if encoded.len() > REDACTED_TIMELINE_MAX_BYTES {
            return Err("Redacted timeline JSON exceeds the size limit.".into());
        }
        Ok(encoded)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawRedactedTimeline {
    root: String,
    version: u32,
    scope: TimelineScope,
    capture_coverage: CaptureCoverage,
    omissions: OmissionCoverage,
    unknown_audit_event_count: u64,
    events: Vec<RawTimelineEvent>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawTimelineEvent {
    relative_ms: i64,
    kind: String,
    attempt: Option<i64>,
    local_correlation: Option<String>,
    state: Option<String>,
}

fn local_correlation(attempt: i64) -> String {
    format!("attempt:{attempt}")
}

fn ticket_state_is_terminal(state: &str) -> bool {
    TICKET_TERMINAL_STATES.contains(&state)
}

fn assignment_state_is_terminal(state: &str) -> bool {
    ASSIGNMENT_TERMINAL_STATES.contains(&state)
}

fn is_known_state(state: &str) -> bool {
    TICKET_ACTIVE_STATES.contains(&state)
        || TICKET_TERMINAL_STATES.contains(&state)
        || ASSIGNMENT_TERMINAL_STATES.contains(&state)
}

fn audit_event_kind(kind: &str) -> Option<TimelineEventKind> {
    match kind {
        "admitted" => Some(TimelineEventKind::AuditAdmitted),
        "manual_retry" => Some(TimelineEventKind::AuditManualRetry),
        "native_dispatch_claimed" => Some(TimelineEventKind::AuditNativeDispatchClaimed),
        "native_worker_mode" => Some(TimelineEventKind::AuditNativeWorkerMode),
        "work_item_plan_approved" => Some(TimelineEventKind::AuditWorkItemPlanApproved),
        "work_item_plan_reserved" => Some(TimelineEventKind::AuditWorkItemPlanReserved),
        _ => None,
    }
}

fn parse_wire_event_kind(kind: &str) -> Option<TimelineEventKind> {
    match kind {
        "ticket_created" => Some(TimelineEventKind::TicketCreated),
        "ticket_state" => Some(TimelineEventKind::TicketState),
        "ticket_terminal" => Some(TimelineEventKind::TicketTerminal),
        "assignment_created" => Some(TimelineEventKind::AssignmentCreated),
        "assignment_state" => Some(TimelineEventKind::AssignmentState),
        "assignment_terminal" => Some(TimelineEventKind::AssignmentTerminal),
        "audit_admitted" => Some(TimelineEventKind::AuditAdmitted),
        "audit_manual_retry" => Some(TimelineEventKind::AuditManualRetry),
        "audit_native_dispatch_claimed" => Some(TimelineEventKind::AuditNativeDispatchClaimed),
        "audit_native_worker_mode" => Some(TimelineEventKind::AuditNativeWorkerMode),
        "audit_work_item_plan_approved" => Some(TimelineEventKind::AuditWorkItemPlanApproved),
        "audit_work_item_plan_reserved" => Some(TimelineEventKind::AuditWorkItemPlanReserved),
        _ => None,
    }
}

#[derive(Debug)]
struct TicketRow {
    state: String,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug)]
struct AssignmentRow {
    state: String,
    attempt: i64,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug)]
struct Candidate {
    at: i64,
    rank: u8,
    tie: i64,
    kind: TimelineEventKind,
    attempt: Option<i64>,
    state: Option<String>,
    terminal: bool,
}

impl Candidate {
    fn key(&self) -> (i64, u8, i64) {
        (self.at, self.rank, self.tie)
    }
}

impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Candidate {}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

fn make_candidate(
    at: i64,
    rank: u8,
    tie: i64,
    kind: TimelineEventKind,
    attempt: Option<i64>,
    state: Option<String>,
    terminal: bool,
) -> Candidate {
    Candidate {
        at,
        rank,
        tie,
        kind,
        attempt,
        state,
        terminal,
    }
}

/// Fixed-cap retention: one reserved scope terminal plus at most `cap`
/// terminal candidates and `cap` non-terminal candidates (O(cap) memory).
struct Retention {
    cap: usize,
    reserved: Option<Candidate>,
    terminals: BinaryHeap<Reverse<Candidate>>,
    nonterminals: BinaryHeap<Reverse<Candidate>>,
    total_known: u64,
}

impl Retention {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            reserved: None,
            terminals: BinaryHeap::new(),
            nonterminals: BinaryHeap::new(),
            total_known: 0,
        }
    }

    fn add(&mut self, candidate: Candidate, reserve: bool) -> Result<()> {
        self.total_known = self
            .total_known
            .checked_add(1)
            .ok_or_else(|| "Redacted timeline count overflow.".to_string())?;
        if reserve {
            if self.reserved.is_some() {
                return Err("Redacted timeline scope terminal is ambiguous.".into());
            }
            self.reserved = Some(candidate);
            return Ok(());
        }
        let heap = if candidate.terminal {
            &mut self.terminals
        } else {
            &mut self.nonterminals
        };
        heap.push(Reverse(candidate));
        if heap.len() > self.cap {
            heap.pop();
        }
        Ok(())
    }

    fn finish(self) -> Result<(Vec<Candidate>, u64)> {
        let Retention {
            cap,
            reserved,
            terminals,
            nonterminals,
            total_known,
        } = self;
        let reserved_count = usize::from(reserved.is_some());
        let slots = cap
            .checked_sub(reserved_count)
            .ok_or_else(|| "Redacted timeline capacity is invalid.".to_string())?;
        let mut selected = Vec::with_capacity(cap);
        if let Some(reserved) = reserved {
            selected.push(reserved);
        }

        let mut terminal_candidates: Vec<Candidate> = terminals
            .into_vec()
            .into_iter()
            .map(|Reverse(candidate)| candidate)
            .collect();
        terminal_candidates.sort();
        if terminal_candidates.len() > slots {
            terminal_candidates.drain(0..terminal_candidates.len() - slots);
        }
        let kept_terminals = terminal_candidates.len();
        selected.extend(terminal_candidates);

        let remaining = slots - kept_terminals;
        let mut nonterminal_candidates: Vec<Candidate> = nonterminals
            .into_vec()
            .into_iter()
            .map(|Reverse(candidate)| candidate)
            .collect();
        nonterminal_candidates.sort();
        if nonterminal_candidates.len() > remaining {
            nonterminal_candidates.drain(0..nonterminal_candidates.len() - remaining);
        }
        selected.extend(nonterminal_candidates);
        selected.sort();

        if selected.len() > cap {
            return Err("Redacted timeline exceeds the event cap.".into());
        }
        let kept = u64::try_from(selected.len())
            .map_err(|_| "Redacted timeline count overflow.".to_string())?;
        let omitted = total_known
            .checked_sub(kept)
            .ok_or_else(|| "Redacted timeline count underflow.".to_string())?;
        Ok((selected, omitted))
    }
}

fn read_ticket(conn: &Connection, ticket_id: &str) -> Result<TicketRow> {
    conn.query_row(
        "SELECT state,created_at,updated_at FROM sa_tickets WHERE id=?1",
        [ticket_id],
        |row| {
            Ok(TicketRow {
                state: row.get(0)?,
                created_at: row.get(1)?,
                updated_at: row.get(2)?,
            })
        },
    )
    .optional()
    .map_err(|error| error.to_string())?
    .ok_or_else(|| "Ticket not found.".to_string())
}

fn read_assignment(
    conn: &Connection,
    ticket_id: &str,
    assignment_id: &str,
) -> Result<AssignmentRow> {
    conn.query_row(
        "SELECT state,attempt,created_at,updated_at
         FROM sa_assignments WHERE ticket_id=?1 AND id=?2",
        params![ticket_id, assignment_id],
        map_assignment_row,
    )
    .optional()
    .map_err(|error| error.to_string())?
    .ok_or_else(|| "Assignment not found for Ticket.".to_string())
}

fn map_assignment_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssignmentRow> {
    Ok(AssignmentRow {
        state: row.get(0)?,
        attempt: row.get(1)?,
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
    })
}

fn add_assignment_candidates(
    retention: &mut Retention,
    assignment: &AssignmentRow,
    reserve_terminal: bool,
) -> Result<()> {
    retention.add(
        make_candidate(
            assignment.created_at,
            2,
            assignment.attempt,
            TimelineEventKind::AssignmentCreated,
            Some(assignment.attempt),
            None,
            false,
        ),
        false,
    )?;
    let terminal = assignment_state_is_terminal(&assignment.state);
    retention.add(
        make_candidate(
            assignment.updated_at,
            3,
            assignment.attempt,
            if terminal {
                TimelineEventKind::AssignmentTerminal
            } else {
                TimelineEventKind::AssignmentState
            },
            Some(assignment.attempt),
            Some(assignment.state.clone()),
            terminal,
        ),
        reserve_terminal && terminal,
    )
}

fn stream_ticket_assignments(
    conn: &Connection,
    ticket_id: &str,
    retention: &mut Retention,
) -> Result<()> {
    let mut stmt = conn
        .prepare(
            "SELECT state,attempt,created_at,updated_at
             FROM sa_assignments WHERE ticket_id=?1
             ORDER BY attempt ASC",
        )
        .map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([ticket_id], map_assignment_row)
        .map_err(|error| error.to_string())?;
    for row in rows {
        let assignment = row.map_err(|error| error.to_string())?;
        add_assignment_candidates(retention, &assignment, false)?;
    }
    Ok(())
}

fn count_unknown_ticket_audit(conn: &Connection, ticket_id: &str) -> Result<u64> {
    let sql = format!(
        "SELECT COUNT(*) FROM sa_audit
         WHERE ticket_id=?1 AND kind NOT IN ({KNOWN_AUDIT_KIND_SQL})"
    );
    let count: i64 = conn
        .query_row(&sql, [ticket_id], |row| row.get(0))
        .map_err(|error| error.to_string())?;
    u64::try_from(count).map_err(|_| "Invalid audit event count.".to_string())
}

/// Streams known audit rows only; unknown kinds are aggregated in SQL and
/// never materialized as strings. `detail` is touched only inside an exact
/// equality predicate binding `native_dispatch_claimed` to an Assignment ID.
fn stream_ticket_audit(
    conn: &Connection,
    ticket_id: &str,
    retention: &mut Retention,
) -> Result<()> {
    let sql = format!(
        "SELECT audit.kind,audit.at,audit.id,
                (SELECT assignment.attempt
                 FROM sa_assignments assignment
                 WHERE assignment.ticket_id=audit.ticket_id
                   AND audit.kind='native_dispatch_claimed'
                   AND audit.detail=assignment.id
                 LIMIT 1)
         FROM sa_audit audit
         WHERE audit.ticket_id=?1 AND audit.kind IN ({KNOWN_AUDIT_KIND_SQL})"
    );
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([ticket_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    for row in rows {
        let (raw_kind, at, id, bound_attempt) = row.map_err(|error| error.to_string())?;
        let Some(kind) = audit_event_kind(&raw_kind) else {
            continue;
        };
        let attempt = if kind == TimelineEventKind::AuditNativeDispatchClaimed {
            bound_attempt
        } else {
            None
        };
        retention.add(
            make_candidate(at, 4, id, kind, attempt, None, false),
            false,
        )?;
    }
    Ok(())
}

/// Assignment scope includes only audit rows that the source confirms are
/// bound to that precise Assignment (exact detail==id equality, never time).
fn stream_assignment_audit(
    conn: &Connection,
    ticket_id: &str,
    assignment_id: &str,
    assignment: &AssignmentRow,
    retention: &mut Retention,
) -> Result<()> {
    let mut stmt = conn
        .prepare(
            "SELECT audit.kind,audit.at,audit.id
             FROM sa_audit audit
             JOIN sa_assignments selected
               ON selected.ticket_id=audit.ticket_id AND selected.id=?2
             WHERE audit.ticket_id=?1
               AND audit.kind='native_dispatch_claimed'
               AND audit.detail=selected.id",
        )
        .map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(params![ticket_id, assignment_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    for row in rows {
        let (raw_kind, at, id) = row.map_err(|error| error.to_string())?;
        let Some(kind) = audit_event_kind(&raw_kind) else {
            continue;
        };
        let attempt = (kind == TimelineEventKind::AuditNativeDispatchClaimed)
            .then_some(assignment.attempt);
        retention.add(
            make_candidate(at, 4, id, kind, attempt, None, false),
            false,
        )?;
    }
    Ok(())
}

fn export_timeline(
    conn: &Connection,
    ticket_id: &str,
    assignment_id: Option<&str>,
) -> Result<RedactedTimeline> {
    if ticket_id.is_empty() {
        return Err("Ticket not found.".into());
    }
    if assignment_id.is_some_and(str::is_empty) {
        return Err("Assignment not found for Ticket.".into());
    }
    let ticket = read_ticket(conn, ticket_id)?;
    let mut retention = Retention::new(REDACTED_TIMELINE_EVENT_CAP);
    let (scope, unknown_audit_event_count) = if let Some(assignment_id) = assignment_id {
        let assignment = read_assignment(conn, ticket_id, assignment_id)?;
        add_assignment_candidates(&mut retention, &assignment, true)?;
        stream_assignment_audit(
            conn,
            ticket_id,
            assignment_id,
            &assignment,
            &mut retention,
        )?;
        (
            TimelineScope {
                kind: ScopeKind::Assignment,
                attempt: Some(assignment.attempt),
            },
            0u64,
        )
    } else {
        retention.add(
            make_candidate(
                ticket.created_at,
                0,
                0,
                TimelineEventKind::TicketCreated,
                None,
                None,
                false,
            ),
            false,
        )?;
        let ticket_terminal = ticket_state_is_terminal(&ticket.state);
        retention.add(
            make_candidate(
                ticket.updated_at,
                1,
                0,
                if ticket_terminal {
                    TimelineEventKind::TicketTerminal
                } else {
                    TimelineEventKind::TicketState
                },
                None,
                Some(ticket.state),
                ticket_terminal,
            ),
            ticket_terminal,
        )?;
        stream_ticket_assignments(conn, ticket_id, &mut retention)?;
        let unknown = count_unknown_ticket_audit(conn, ticket_id)?;
        stream_ticket_audit(conn, ticket_id, &mut retention)?;
        (
            TimelineScope {
                kind: ScopeKind::Ticket,
                attempt: None,
            },
            unknown,
        )
    };

    let (selected, omitted) = retention.finish()?;
    let origin = selected.first().map(|candidate| candidate.at).unwrap_or(0);
    let mut events = Vec::with_capacity(selected.len());
    for candidate in selected {
        let relative_ms = candidate
            .at
            .checked_sub(origin)
            .filter(|value| *value >= 0)
            .ok_or_else(|| "Redacted timeline relative time is invalid.".to_string())?;
        events.push(TimelineEvent {
            relative_ms,
            kind: candidate.kind,
            attempt: candidate.attempt,
            local_correlation: candidate.attempt.map(local_correlation),
            state: candidate.state,
        });
    }

    // The current schema has no metadata that proves exact capture coverage
    // for an existing Ticket's audit stream. Never claim `exact`; report
    // UNKNOWN. A cap-induced omission is still an exact count of events this
    // export deliberately dropped.
    let capture_coverage = CaptureCoverage::Unknown;
    let omissions = if omitted > 0 {
        OmissionCoverage {
            kind: OmissionKind::Known,
            count: Some(omitted),
        }
    } else {
        OmissionCoverage {
            kind: OmissionKind::Unknown,
            count: None,
        }
    };

    let timeline = RedactedTimeline {
        root: REDACTED_TIMELINE_ROOT.to_owned(),
        version: REDACTED_TIMELINE_VERSION,
        scope,
        capture_coverage,
        omissions,
        unknown_audit_event_count,
        events,
    };
    validate_redacted_timeline(&timeline)?;
    Ok(timeline)
}

/// Export an exact Ticket (or exact Ticket+Assignment) timeline without
/// mutating the Store or calling a provider. The single read transaction keeps
/// the Ticket, Assignment and audit rows on one consistent snapshot.
pub fn export_redacted_timeline(
    store: &Store,
    ticket_id: &str,
    assignment_id: Option<&str>,
) -> Result<RedactedTimeline> {
    let transaction = store
        .db
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;
    let timeline = export_timeline(&transaction, ticket_id, assignment_id)?;
    // Dropping the transaction rolls back the read-only snapshot; no write or
    // commit is ever issued.
    drop(transaction);
    Ok(timeline)
}

pub fn export_redacted_timeline_json(
    store: &Store,
    ticket_id: &str,
    assignment_id: Option<&str>,
) -> Result<String> {
    export_redacted_timeline(store, ticket_id, assignment_id)?.to_json()
}

fn normalize_raw_timeline(raw: RawRedactedTimeline) -> Result<RedactedTimeline> {
    if raw.root != REDACTED_TIMELINE_ROOT {
        return Err("Unsupported redacted timeline root.".into());
    }
    if raw.version != REDACTED_TIMELINE_VERSION {
        return Err("Unsupported redacted timeline version.".into());
    }
    if raw.events.len() > REDACTED_TIMELINE_EVENT_CAP {
        return Err("Redacted timeline exceeds the event cap.".into());
    }
    validate_scope(&raw.scope)?;
    validate_omissions(raw.capture_coverage, &raw.omissions)?;

    let mut events = Vec::with_capacity(raw.events.len());
    let mut previous_relative_ms: Option<i64> = None;
    let mut imported_unknown_events = 0u64;
    for raw_event in &raw.events {
        validate_relative_ms(raw_event.relative_ms)?;
        if let Some(previous) = previous_relative_ms {
            if raw_event.relative_ms < previous {
                return Err("Timeline events are not in nondecreasing relative order.".into());
            }
        }
        previous_relative_ms = Some(raw_event.relative_ms);

        if let Some(kind) = parse_wire_event_kind(&raw_event.kind) {
            let event = TimelineEvent {
                relative_ms: raw_event.relative_ms,
                kind,
                attempt: raw_event.attempt,
                local_correlation: raw_event.local_correlation.clone(),
                state: raw_event.state.clone(),
            };
            validate_event(&event, &raw.scope)?;
            events.push(event);
        } else {
            validate_unknown_raw_event(raw_event, &raw.scope)?;
            imported_unknown_events = imported_unknown_events
                .checked_add(1)
                .ok_or_else(|| "Redacted timeline count overflow.".to_string())?;
        }
    }

    let unknown_audit_event_count = raw
        .unknown_audit_event_count
        .checked_add(imported_unknown_events)
        .ok_or_else(|| "Redacted timeline count overflow.".to_string())?;
    if unknown_audit_event_count > MAX_SAFE_JS_INTEGER {
        return Err("Unknown audit event count exceeds the safe JavaScript integer range.".into());
    }
    let mut capture_coverage = raw.capture_coverage;
    let mut omissions = raw.omissions;
    if unknown_audit_event_count > 0 {
        // Unknown kinds mean capture completeness cannot be claimed as exact.
        if capture_coverage == CaptureCoverage::Exact {
            capture_coverage = CaptureCoverage::Unknown;
        }
        // A zero-omission claim based on exact capture is no longer honest
        // once unknown events were normalized out. Keep a positive known cap
        // omission count; otherwise report unknown omissions.
        if omissions.kind == OmissionKind::Known && omissions.count == Some(0) {
            omissions = OmissionCoverage {
                kind: OmissionKind::Unknown,
                count: None,
            };
        }
    }

    let timeline = RedactedTimeline {
        root: REDACTED_TIMELINE_ROOT.to_owned(),
        version: REDACTED_TIMELINE_VERSION,
        scope: raw.scope,
        capture_coverage,
        omissions,
        unknown_audit_event_count,
        events,
    };
    validate_redacted_timeline(&timeline)?;
    Ok(timeline)
}

fn validate_relative_ms(relative_ms: i64) -> Result<()> {
    if relative_ms < 0 {
        return Err("Event relative time must not be negative.".into());
    }
    if relative_ms > MAX_SAFE_JS_INTEGER_I64 {
        return Err("Event relative time exceeds the safe JavaScript integer range.".into());
    }
    Ok(())
}

/// Range errors are static diagnostics that never contain input text. Check
/// them before normalization so import reports an unsafe numeric value rather
/// than collapsing it into the generic malformed-document error.
fn validate_raw_numeric_bounds(raw: &RawRedactedTimeline) -> Result<()> {
    if raw.unknown_audit_event_count > MAX_SAFE_JS_INTEGER {
        return Err("Unknown audit event count exceeds the safe JavaScript integer range.".into());
    }
    if raw.omissions.count.is_some_and(|count| count > MAX_SAFE_JS_INTEGER) {
        return Err("Omission count exceeds the safe JavaScript integer range.".into());
    }
    if raw.scope.attempt.is_some_and(|attempt| attempt > MAX_SAFE_JS_INTEGER_I64) {
        return Err("Assignment attempt exceeds the safe JavaScript integer range.".into());
    }
    for event in &raw.events {
        if event.relative_ms > MAX_SAFE_JS_INTEGER_I64 {
            return Err("Event relative time exceeds the safe JavaScript integer range.".into());
        }
        if event.attempt.is_some_and(|attempt| attempt > MAX_SAFE_JS_INTEGER_I64) {
            return Err("Event attempt exceeds the safe JavaScript integer range.".into());
        }
    }
    Ok(())
}

pub fn import_redacted_timeline(json: &str) -> Result<RedactedTimeline> {
    if json.len() > REDACTED_TIMELINE_MAX_BYTES {
        return Err("Redacted timeline JSON exceeds the size limit.".into());
    }
    let raw: RawRedactedTimeline = serde_json::from_str(json)
        .map_err(|_| "Invalid redacted timeline JSON.".to_string())?;
    if raw.root != REDACTED_TIMELINE_ROOT {
        return Err("Unsupported redacted timeline root.".into());
    }
    if raw.version != REDACTED_TIMELINE_VERSION {
        return Err("Unsupported redacted timeline version.".into());
    }
    validate_raw_numeric_bounds(&raw)?;
    normalize_raw_timeline(raw).map_err(|error| {
        if is_public_range_diagnostic(&error) {
            error
        } else {
            "Invalid redacted timeline JSON.".to_string()
        }
    })
}

fn is_public_range_diagnostic(error: &str) -> bool {
    matches!(
        error,
        "Event relative time exceeds the safe JavaScript integer range."
            | "Event attempt exceeds the safe JavaScript integer range."
            | "Assignment attempt exceeds the safe JavaScript integer range."
            | "Unknown audit event count exceeds the safe JavaScript integer range."
            | "Omission count exceeds the safe JavaScript integer range."
    )
}

pub fn import_redacted_timeline_bytes(bytes: &[u8]) -> Result<RedactedTimeline> {
    if bytes.len() > REDACTED_TIMELINE_MAX_BYTES {
        return Err("Redacted timeline JSON exceeds the size limit.".into());
    }
    let json = std::str::from_utf8(bytes)
        .map_err(|_| "Invalid redacted timeline encoding.".to_string())?;
    import_redacted_timeline(json)
}

#[tauri::command]
pub async fn superagent_timeline_export(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    ticket_id: String,
    assignment_id: Option<String>,
) -> Result<String> {
    require_main_window(&window)?;
    let store = state.store.lock().map_err(|error| error.to_string())?;
    export_redacted_timeline_json(&store, &ticket_id, assignment_id.as_deref())
}

#[tauri::command]
pub async fn superagent_timeline_import(
    window: tauri::WebviewWindow,
    json: String,
) -> Result<String> {
    require_main_window(&window)?;
    import_redacted_timeline(&json)?.to_json()
}

fn validate_scope(scope: &TimelineScope) -> Result<()> {
    match scope.kind {
        ScopeKind::Ticket => {
            if scope.attempt.is_some() {
                return Err("Ticket scope must not include an assignment attempt.".into());
            }
        }
        ScopeKind::Assignment => match scope.attempt {
            Some(attempt) if attempt > MAX_SAFE_JS_INTEGER_I64 => {
                return Err("Assignment attempt exceeds the safe JavaScript integer range.".into());
            }
            Some(attempt) if attempt > 0 => {}
            _ => return Err("Assignment scope requires a positive attempt.".into()),
        },
    }
    Ok(())
}

fn validate_omissions(
    capture: CaptureCoverage,
    omissions: &OmissionCoverage,
) -> Result<()> {
    match omissions.kind {
        OmissionKind::Known => match omissions.count {
            None => return Err("Known omission coverage requires a count.".into()),
            Some(count) if count > MAX_SAFE_JS_INTEGER => {
                return Err("Omission count exceeds the safe JavaScript integer range.".into());
            }
            Some(_) => {}
        },
        OmissionKind::Unknown => {
            if omissions.count.is_some() {
                return Err("Unknown omission coverage must not include a count.".into());
            }
        }
    }
    if capture == CaptureCoverage::Exact && omissions.kind == OmissionKind::Unknown {
        return Err("Exact capture coverage requires known omission coverage.".into());
    }
    Ok(())
}

fn validate_correlation_parts(
    attempt: Option<i64>,
    correlation: Option<&str>,
) -> Result<()> {
    match (attempt, correlation) {
        (None, None) => Ok(()),
        (Some(attempt), Some(correlation)) => {
            if attempt <= 0 {
                return Err("Event attempt must be positive.".into());
            }
            if attempt > MAX_SAFE_JS_INTEGER_I64 {
                return Err("Event attempt exceeds the safe JavaScript integer range.".into());
            }
            if correlation != local_correlation(attempt) {
                return Err("Event local correlation does not match its attempt.".into());
            }
            Ok(())
        }
        _ => Err("Event attempt and local correlation must be present together.".into()),
    }
}

fn validate_event(event: &TimelineEvent, scope: &TimelineScope) -> Result<()> {
    validate_relative_ms(event.relative_ms)?;
    validate_correlation_parts(event.attempt, event.local_correlation.as_deref())?;

    match event.kind {
        TimelineEventKind::TicketCreated => {
            if event.attempt.is_some() || event.local_correlation.is_some() || event.state.is_some() {
                return Err("Ticket creation event contains invalid fields.".into());
            }
        }
        TimelineEventKind::TicketState => {
            if event.attempt.is_some()
                || event.local_correlation.is_some()
                || !event
                    .state
                    .as_deref()
                    .is_some_and(|state| TICKET_ACTIVE_STATES.contains(&state))
            {
                return Err("Ticket state event is invalid.".into());
            }
        }
        TimelineEventKind::TicketTerminal => {
            if event.attempt.is_some()
                || event.local_correlation.is_some()
                || !event
                    .state
                    .as_deref()
                    .is_some_and(|state| TICKET_TERMINAL_STATES.contains(&state))
            {
                return Err("Terminal Ticket event is invalid.".into());
            }
        }
        TimelineEventKind::AssignmentCreated => {
            if event.attempt.is_none() || event.local_correlation.is_none() || event.state.is_some() {
                return Err("Assignment creation event is invalid.".into());
            }
        }
        TimelineEventKind::AssignmentState => {
            if event.attempt.is_none()
                || event.local_correlation.is_none()
                || event.state.as_deref() != Some("running")
            {
                return Err("Assignment state event is invalid.".into());
            }
        }
        TimelineEventKind::AssignmentTerminal => {
            if event.attempt.is_none()
                || event.local_correlation.is_none()
                || !event
                    .state
                    .as_deref()
                    .is_some_and(|state| ASSIGNMENT_TERMINAL_STATES.contains(&state))
            {
                return Err("Terminal Assignment event is invalid.".into());
            }
        }
        TimelineEventKind::AuditAdmitted
        | TimelineEventKind::AuditManualRetry
        | TimelineEventKind::AuditNativeWorkerMode
        | TimelineEventKind::AuditWorkItemPlanApproved
        | TimelineEventKind::AuditWorkItemPlanReserved => {
            if event.attempt.is_some()
                || event.local_correlation.is_some()
                || event.state.is_some()
            {
                return Err("Unbound audit event contains invalid attribution fields.".into());
            }
        }
        TimelineEventKind::AuditNativeDispatchClaimed => {
            if event.state.is_some() {
                return Err("Native dispatch audit event contains invalid state.".into());
            }
        }
    }

    if scope.kind == ScopeKind::Assignment && event.attempt != scope.attempt {
        return Err("Event is outside the selected Assignment scope.".into());
    }
    Ok(())
}

fn validate_unknown_raw_event(raw: &RawTimelineEvent, scope: &TimelineScope) -> Result<()> {
    if raw.kind.is_empty()
        || raw.kind.len() > MAX_EVENT_KIND_BYTES
        || raw.kind.chars().any(char::is_control)
    {
        return Err("Unknown event kind is malformed.".into());
    }
    validate_correlation_parts(raw.attempt, raw.local_correlation.as_deref())?;
    if let Some(state) = raw.state.as_deref() {
        if !is_known_state(state) {
            return Err("Unknown event state is malformed.".into());
        }
    }
    if scope.kind == ScopeKind::Assignment && raw.attempt != scope.attempt {
        return Err("Event is outside the selected Assignment scope.".into());
    }
    Ok(())
}

fn validate_redacted_timeline(timeline: &RedactedTimeline) -> Result<()> {
    if timeline.root != REDACTED_TIMELINE_ROOT {
        return Err("Unsupported redacted timeline root.".into());
    }
    if timeline.version != REDACTED_TIMELINE_VERSION {
        return Err("Unsupported redacted timeline version.".into());
    }
    if timeline.events.len() > REDACTED_TIMELINE_EVENT_CAP {
        return Err("Redacted timeline exceeds the event cap.".into());
    }
    if timeline.unknown_audit_event_count > MAX_SAFE_JS_INTEGER {
        return Err("Unknown audit event count exceeds the safe JavaScript integer range.".into());
    }
    validate_scope(&timeline.scope)?;
    validate_omissions(timeline.capture_coverage, &timeline.omissions)?;
    if timeline.capture_coverage == CaptureCoverage::Exact
        && timeline.unknown_audit_event_count > 0
    {
        return Err("Exact capture coverage cannot contain unknown events.".into());
    }

    let mut previous_relative_ms: Option<i64> = None;
    for event in &timeline.events {
        if let Some(previous) = previous_relative_ms {
            if event.relative_ms < previous {
                return Err("Timeline events are not in nondecreasing relative order.".into());
            }
        }
        previous_relative_ms = Some(event.relative_ms);
        validate_event(event, &timeline.scope)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;

    struct TicketFixture<'a> {
        id: &'a str,
        state: &'a str,
        objective: &'a str,
        created: i64,
        updated: i64,
    }

    struct AssignmentFixture<'a> {
        id: &'a str,
        ticket: &'a str,
        bot: &'a str,
        session: &'a str,
        state: &'a str,
        attempt: i64,
        result: &'a str,
        created: i64,
        updated: i64,
    }

    struct AuditFixture<'a> {
        ticket: &'a str,
        kind: &'a str,
        detail: &'a str,
        at: i64,
    }

    #[derive(Debug, PartialEq, Eq)]
    struct StoreSnapshot {
        tickets: Vec<String>,
        assignments: Vec<String>,
        audits: Vec<String>,
    }

    fn test_store() -> Store {
        let db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "foreign_keys", "ON").unwrap();
        db.execute_batch(crate::superagent::SCHEMA).unwrap();
        db.execute(
            "INSERT INTO sa_orchestrations(
                id,name,coordinator_bot_id,worker_bot_id,project_id,
                enabled,policy_revision,created_at,updated_at)
             VALUES('test-orchestration','Test Orchestration','test-router','test-worker',
                'test-project',0,1,0,0)",
            [],
        )
        .unwrap();
        Store::from_test_connection(db)
    }

    fn insert_ticket(store: &Store, fixture: &TicketFixture<'_>) {
        store
            .db
            .execute(
                "INSERT INTO sa_tickets(
                    id,orchestration_id,request_key,objective,actor,source,
                    project_id,worker_bot_id,policy_revision,state,created_at,updated_at)
                 VALUES(?1,'test-orchestration',?1,?2,'test-actor','manual',
                    'test-project','test-worker',1,?3,?4,?5)",
                params![
                    fixture.id,
                    fixture.objective,
                    fixture.state,
                    fixture.created,
                    fixture.updated
                ],
            )
            .unwrap();
    }

    fn insert_assignment(store: &Store, fixture: &AssignmentFixture<'_>) {
        store
            .db
            .execute(
                "INSERT INTO sa_assignments(
                    id,ticket_id,bot_id,session_id,state,attempt,result,created_at,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    fixture.id,
                    fixture.ticket,
                    fixture.bot,
                    fixture.session,
                    fixture.state,
                    fixture.attempt,
                    fixture.result,
                    fixture.created,
                    fixture.updated
                ],
            )
            .unwrap();
    }

    fn insert_audit(store: &Store, fixture: &AuditFixture<'_>) {
        store
            .db
            .execute(
                "INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,?2,?3,?4)",
                params![fixture.ticket, fixture.kind, fixture.detail, fixture.at],
            )
            .unwrap();
    }

    fn store_snapshot(store: &Store) -> StoreSnapshot {
        let tickets = {
            let mut stmt = store
                .db
                .prepare("SELECT id,objective,state,created_at,updated_at FROM sa_tickets ORDER BY id")
                .unwrap();
            stmt.query_map([], |row| {
                Ok(format!(
                    "{}|{}|{}|{}|{}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
        };
        let assignments = {
            let mut stmt = store
                .db
                .prepare(
                    "SELECT id,ticket_id,bot_id,session_id,state,attempt,result,created_at,updated_at
                     FROM sa_assignments ORDER BY id",
                )
                .unwrap();
            stmt.query_map([], |row| {
                Ok(format!(
                    "{}|{}|{}|{}|{}|{}|{}|{}|{}",
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
        };
        let audits = {
            let mut stmt = store
                .db
                .prepare("SELECT id,ticket_id,kind,detail,at FROM sa_audit ORDER BY id")
                .unwrap();
            stmt.query_map([], |row| {
                Ok(format!(
                    "{}|{}|{}|{}|{}",
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
        };
        StoreSnapshot {
            tickets,
            assignments,
            audits,
        }
    }

    fn seed_two_attempts(store: &Store) {
        insert_ticket(
            store,
            &TicketFixture {
                id: "ticket-secret-id",
                state: "failed",
                objective: "OBJECTIVE_SECRET_TEXT",
                created: 1_700_000_000_000,
                updated: 1_700_000_009_000,
            },
        );
        insert_assignment(
            store,
            &AssignmentFixture {
                id: "assignment-secret-1",
                ticket: "ticket-secret-id",
                bot: "bot-secret-1",
                session: "session-secret-1",
                state: "finished",
                attempt: 1,
                result: "RESULT_SECRET_ONE",
                created: 1_700_000_000_500,
                updated: 1_700_000_002_000,
            },
        );
        insert_assignment(
            store,
            &AssignmentFixture {
                id: "assignment-secret-2",
                ticket: "ticket-secret-id",
                bot: "bot-secret-2",
                session: "session-secret-2",
                state: "failed",
                attempt: 2,
                result: "RESULT_SECRET_TWO",
                created: 1_700_000_003_000,
                updated: 1_700_000_004_500,
            },
        );
        insert_audit(
            store,
            &AuditFixture {
                ticket: "ticket-secret-id",
                kind: "admitted",
                detail: "DETAIL_SECRET_ADMISSION",
                at: 1_700_000_000_100,
            },
        );
        insert_audit(
            store,
            &AuditFixture {
                ticket: "ticket-secret-id",
                kind: "native_dispatch_claimed",
                detail: "assignment-secret-1",
                at: 1_700_000_000_600,
            },
        );
        insert_audit(
            store,
            &AuditFixture {
                ticket: "ticket-secret-id",
                kind: "native_dispatch_claimed",
                detail: "assignment-secret-2",
                at: 1_700_000_003_100,
            },
        );
        insert_audit(
            store,
            &AuditFixture {
                ticket: "ticket-secret-id",
                kind: "native_dispatch_claimed",
                detail: "DETAIL_SECRET_UNBOUND",
                at: 1_700_000_000_700,
            },
        );
    }

    #[test]
    fn export_two_attempts_redacts_and_uses_relative_local_correlation() {
        let store = test_store();
        seed_two_attempts(&store);
        let timeline = export_redacted_timeline(&store, "ticket-secret-id", None).unwrap();
        let json = timeline.to_json().unwrap();

        assert_eq!(timeline.root, REDACTED_TIMELINE_ROOT);
        assert_eq!(timeline.version, REDACTED_TIMELINE_VERSION);
        assert_eq!(timeline.scope.kind, ScopeKind::Ticket);
        assert_eq!(timeline.capture_coverage, CaptureCoverage::Unknown);
        assert_eq!(timeline.omissions.kind, OmissionKind::Unknown);

        for forbidden in [
            "OBJECTIVE_SECRET_TEXT",
            "RESULT_SECRET_ONE",
            "RESULT_SECRET_TWO",
            "DETAIL_SECRET_ADMISSION",
            "DETAIL_SECRET_UNBOUND",
            "ticket-secret-id",
            "assignment-secret-1",
            "assignment-secret-2",
            "bot-secret-1",
            "bot-secret-2",
            "session-secret-1",
            "session-secret-2",
            "1700000000000",
            "1700000009000",
        ] {
            assert!(!json.contains(forbidden), "leaked {forbidden}: {json}");
        }
        assert!(timeline.events.iter().all(|event| event.relative_ms >= 0));
        assert!(timeline.events.first().is_some_and(|event| event.relative_ms == 0));

        let attempts: Vec<i64> = timeline
            .events
            .iter()
            .filter_map(|event| event.attempt)
            .collect();
        assert!(attempts.contains(&1));
        assert!(attempts.contains(&2));
        let correlations: Vec<&str> = timeline
            .events
            .iter()
            .filter_map(|event| event.local_correlation.as_deref())
            .collect();
        assert!(correlations.contains(&"attempt:1"));
        assert!(correlations.contains(&"attempt:2"));

        let dispatch_events: Vec<&TimelineEvent> = timeline
            .events
            .iter()
            .filter(|event| event.kind == TimelineEventKind::AuditNativeDispatchClaimed)
            .collect();
        assert_eq!(dispatch_events.len(), 3);
        assert_eq!(
            dispatch_events
                .iter()
                .filter(|event| event.attempt == Some(1))
                .count(),
            1
        );
        assert_eq!(
            dispatch_events
                .iter()
                .filter(|event| event.attempt == Some(2))
                .count(),
            1
        );
        assert_eq!(
            dispatch_events
                .iter()
                .filter(|event| event.attempt.is_none() && event.local_correlation.is_none())
                .count(),
            1
        );

        let admitted = timeline
            .events
            .iter()
            .find(|event| event.kind == TimelineEventKind::AuditAdmitted)
            .unwrap();
        assert!(admitted.attempt.is_none());
        assert!(admitted.local_correlation.is_none());

        let terminal_assignments: Vec<&TimelineEvent> = timeline
            .events
            .iter()
            .filter(|event| event.kind == TimelineEventKind::AssignmentTerminal)
            .collect();
        assert_eq!(terminal_assignments.len(), 2);
    }

    #[test]
    fn exact_scoping_separates_ticket_and_assignment_exports() {
        let store = test_store();
        seed_two_attempts(&store);
        insert_ticket(
            &store,
            &TicketFixture {
                id: "ticket-other",
                state: "completed",
                objective: "OTHER_OBJECTIVE_SECRET",
                created: 1_700_000_000_000,
                updated: 1_700_000_001_000,
            },
        );
        insert_assignment(
            &store,
            &AssignmentFixture {
                id: "assignment-other",
                ticket: "ticket-other",
                bot: "bot-other",
                session: "session-other",
                state: "finished",
                attempt: 1,
                result: "OTHER_RESULT_SECRET",
                created: 1_700_000_000_200,
                updated: 1_700_000_000_900,
            },
        );
        insert_audit(
            &store,
            &AuditFixture {
                ticket: "ticket-other",
                kind: "native_dispatch_claimed",
                detail: "assignment-other",
                at: 1_700_000_000_300,
            },
        );

        let ticket_scope = export_redacted_timeline(&store, "ticket-secret-id", None).unwrap();
        assert!(ticket_scope.events.iter().any(|event| event.attempt == Some(1)));
        assert!(ticket_scope.events.iter().any(|event| event.attempt == Some(2)));
        assert!(!ticket_scope.events.iter().any(|event| event.attempt == Some(3)));
        let ticket_json = ticket_scope.to_json().unwrap();
        assert!(!ticket_json.contains("OTHER_OBJECTIVE_SECRET"));
        assert!(!ticket_json.contains("assignment-other"));

        let attempt_two =
            export_redacted_timeline(&store, "ticket-secret-id", Some("assignment-secret-2"))
                .unwrap();
        assert_eq!(attempt_two.scope.kind, ScopeKind::Assignment);
        assert_eq!(attempt_two.scope.attempt, Some(2));
        assert!(!attempt_two.events.is_empty());
        assert!(attempt_two.events.iter().all(|event| event.attempt == Some(2)));
        assert!(attempt_two
            .events
            .iter()
            .all(|event| event.kind != TimelineEventKind::TicketCreated
                && event.kind != TimelineEventKind::TicketTerminal));
        assert_eq!(
            attempt_two
                .events
                .iter()
                .filter(|event| event.kind == TimelineEventKind::AuditNativeDispatchClaimed)
                .count(),
            1
        );
        assert_eq!(attempt_two.unknown_audit_event_count, 0);
        let attempt_json = attempt_two.to_json().unwrap();
        assert!(!attempt_json.contains("attempt:1"));
        assert!(!attempt_json.contains("assignment-secret-1"));

        assert!(export_redacted_timeline(&store, "ticket-other", Some("assignment-secret-1")).is_err());
        assert!(export_redacted_timeline(&store, "ticket-secret-id", Some("assignment-other")).is_err());
        assert!(export_redacted_timeline(&store, "missing-ticket", None).is_err());
    }

    #[test]
    fn cap_keeps_terminal_events_and_reports_known_omissions() {
        let store = test_store();
        insert_ticket(
            &store,
            &TicketFixture {
                id: "ticket-cap",
                state: "failed",
                objective: "OBJECTIVE_SECRET_CAP",
                created: 1_700_000_000_000,
                updated: 1_700_000_000_100,
            },
        );
        insert_assignment(
            &store,
            &AssignmentFixture {
                id: "assignment-cap",
                ticket: "ticket-cap",
                bot: "bot-secret-cap",
                session: "session-secret-cap",
                state: "failed",
                attempt: 1,
                result: "RESULT_SECRET_CAP",
                created: 1_700_000_000_000,
                updated: 1_700_000_000_050,
            },
        );
        let audit_count = REDACTED_TIMELINE_EVENT_CAP + 50;
        for index in 0..audit_count {
            insert_audit(
                &store,
                &AuditFixture {
                    ticket: "ticket-cap",
                    kind: "manual_retry",
                    detail: "DETAIL_SECRET_CAP",
                    at: 1_700_000_001_000 + i64::try_from(index).unwrap(),
                },
            );
        }

        let timeline = export_redacted_timeline(&store, "ticket-cap", None).unwrap();
        let total_known = 2 + 2 + audit_count;
        assert_eq!(timeline.events.len(), REDACTED_TIMELINE_EVENT_CAP);
        assert_eq!(timeline.omissions.kind, OmissionKind::Known);
        assert_eq!(
            timeline.omissions.count,
            Some(u64::try_from(total_known - REDACTED_TIMELINE_EVENT_CAP).unwrap())
        );
        assert!(timeline
            .events
            .iter()
            .any(|event| event.kind == TimelineEventKind::TicketTerminal));
        assert!(timeline
            .events
            .iter()
            .any(|event| event.kind == TimelineEventKind::AssignmentTerminal));
        assert!(timeline
            .events
            .windows(2)
            .all(|pair| pair[0].relative_ms <= pair[1].relative_ms));
        let json = timeline.to_json().unwrap();
        assert!(!json.contains("DETAIL_SECRET_CAP"));

        let imported = import_redacted_timeline(&json).unwrap();
        assert_eq!(imported, timeline);
    }

    #[test]
    fn unknown_audit_kinds_are_counted_but_never_serialized() {
        let store = test_store();
        insert_ticket(
            &store,
            &TicketFixture {
                id: "ticket-unknown",
                state: "running",
                objective: "OBJECTIVE_SECRET_UNKNOWN",
                created: 1_700_000_000_000,
                updated: 1_700_000_000_100,
            },
        );
        insert_audit(
            &store,
            &AuditFixture {
                ticket: "ticket-unknown",
                kind: "future_secret_kind_name",
                detail: "DETAIL_SECRET_KIND",
                at: 1_700_000_000_200,
            },
        );
        insert_audit(
            &store,
            &AuditFixture {
                ticket: "ticket-unknown",
                kind: "another_unknown_kind",
                detail: "DETAIL_SECRET_KIND_TWO",
                at: 1_700_000_000_300,
            },
        );
        insert_audit(
            &store,
            &AuditFixture {
                ticket: "ticket-unknown",
                kind: "admitted",
                detail: "DETAIL_SECRET_ADMITTED",
                at: 1_700_000_000_400,
            },
        );

        let timeline = export_redacted_timeline(&store, "ticket-unknown", None).unwrap();
        assert_eq!(timeline.unknown_audit_event_count, 2);
        assert_eq!(
            timeline
                .events
                .iter()
                .filter(|event| event.kind == TimelineEventKind::AuditAdmitted)
                .count(),
            1
        );
        let json = timeline.to_json().unwrap();
        assert!(!json.contains("future_secret_kind_name"));
        assert!(!json.contains("another_unknown_kind"));
        assert!(!json.contains("DETAIL_SECRET_KIND"));
        assert!(!json.contains("DETAIL_SECRET_ADMITTED"));
    }

    #[test]
    fn unknown_capture_is_honest_and_exact_capture_requires_known_omissions() {
        let store = test_store();
        insert_ticket(
            &store,
            &TicketFixture {
                id: "ticket-capture",
                state: "running",
                objective: "OBJECTIVE_SECRET_CAPTURE",
                created: 1_700_000_000_000,
                updated: 1_700_000_000_500,
            },
        );
        let timeline = export_redacted_timeline(&store, "ticket-capture", None).unwrap();
        assert_eq!(timeline.capture_coverage, CaptureCoverage::Unknown);
        assert_eq!(timeline.omissions.kind, OmissionKind::Unknown);
        assert_eq!(timeline.omissions.count, None);

        let mut exact = timeline.clone();
        exact.capture_coverage = CaptureCoverage::Exact;
        exact.omissions = OmissionCoverage {
            kind: OmissionKind::Known,
            count: Some(0),
        };
        assert!(exact.to_json().is_ok());

        exact.omissions = OmissionCoverage {
            kind: OmissionKind::Unknown,
            count: None,
        };
        assert!(exact.to_json().is_err());
    }

    #[test]
    fn strict_import_rejects_invalid_documents_without_partial_acceptance() {
        let store = test_store();
        seed_two_attempts(&store);
        let timeline = export_redacted_timeline(&store, "ticket-secret-id", None).unwrap();
        let json = timeline.to_json().unwrap();
        assert_eq!(import_redacted_timeline(&json).unwrap(), timeline);
        assert_eq!(
            import_redacted_timeline_bytes(json.as_bytes()).unwrap(),
            timeline
        );

        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        let mut wrong_root = value.clone();
        wrong_root["root"] = serde_json::json!("wrong.root");
        assert_eq!(
            import_redacted_timeline(&wrong_root.to_string()).unwrap_err(),
            "Unsupported redacted timeline root."
        );

        let mut wrong_version = value.clone();
        wrong_version["version"] = serde_json::json!(2);
        assert_eq!(
            import_redacted_timeline(&wrong_version.to_string()).unwrap_err(),
            "Unsupported redacted timeline version."
        );

        let mut unknown_field = value.clone();
        unknown_field["unknownField"] = serde_json::json!(true);
        assert!(import_redacted_timeline(&unknown_field.to_string()).is_err());

        let mut nested_unknown = value.clone();
        nested_unknown["events"][0]["unknownField"] = serde_json::json!(true);
        assert!(import_redacted_timeline(&nested_unknown.to_string()).is_err());

        let mut invalid_kind_type = value.clone();
        invalid_kind_type["events"][0]["kind"] = serde_json::json!(17);
        assert!(import_redacted_timeline(&invalid_kind_type.to_string()).is_err());

        let mut invalid_coverage = value.clone();
        invalid_coverage["captureCoverage"] = serde_json::json!("guessed");
        assert!(import_redacted_timeline(&invalid_coverage.to_string()).is_err());

        let mut invalid_omission_kind = value.clone();
        invalid_omission_kind["omissions"]["kind"] = serde_json::json!("maybe");
        assert!(import_redacted_timeline(&invalid_omission_kind.to_string()).is_err());

        let mut invalid_omission_count = value.clone();
        invalid_omission_count["omissions"] = serde_json::json!({"kind":"known"});
        assert!(import_redacted_timeline(&invalid_omission_count.to_string()).is_err());

        let mut unordered = value.clone();
        let events = unordered["events"].as_array_mut().unwrap();
        let original = events.clone();
        let first_distinct = original
            .iter()
            .position(|event| event["relativeMs"] != original[0]["relativeMs"])
            .unwrap();
        events.swap(0, first_distinct);
        assert!(import_redacted_timeline(&unordered.to_string()).is_err());

        let mut negative_time = value.clone();
        negative_time["events"][0]["relativeMs"] = serde_json::json!(-1);
        assert!(import_redacted_timeline(&negative_time.to_string()).is_err());

        let mut too_many = value.clone();
        let first_event = too_many["events"][0].clone();
        let array = too_many["events"].as_array_mut().unwrap();
        while array.len() <= REDACTED_TIMELINE_EVENT_CAP {
            array.push(first_event.clone());
        }
        assert!(import_redacted_timeline(&too_many.to_string()).is_err());

        let oversized = format!("{}{}", json, " ".repeat(REDACTED_TIMELINE_MAX_BYTES));
        assert!(import_redacted_timeline(&oversized).is_err());
        assert!(import_redacted_timeline_bytes(&[0xff, 0xfe, 0xfd]).is_err());

        // Any invalid event rejects the whole import, not just that event.
        let mut last_invalid = value.clone();
        let last = last_invalid["events"].as_array_mut().unwrap().last_mut().unwrap();
        last["relativeMs"] = serde_json::json!(-5);
        assert!(import_redacted_timeline(&last_invalid.to_string()).is_err());
    }

    #[test]
    fn export_and_import_have_no_storage_or_provider_effects() {
        let store = test_store();
        seed_two_attempts(&store);
        let before = store_snapshot(&store);
        let changes_before = store.db.total_changes();

        let json = export_redacted_timeline_json(&store, "ticket-secret-id", None).unwrap();
        let imported = import_redacted_timeline(&json).unwrap();
        assert_eq!(imported.root, REDACTED_TIMELINE_ROOT);

        assert_eq!(store.db.total_changes(), changes_before);
        assert_eq!(store_snapshot(&store), before);
    }

    #[test]
    fn cap_keeps_selected_terminals_above_cap_terminal_candidates_and_same_timestamps() {
        let store = test_store();
        let base = 1_700_000_000_000;
        insert_ticket(
            &store,
            &TicketFixture {
                id: "ticket-many",
                state: "failed",
                objective: "OBJECTIVE_SECRET_MANY",
                created: base,
                updated: base,
            },
        );
        let attempt_count = i64::try_from(REDACTED_TIMELINE_EVENT_CAP).unwrap() + 5;
        for attempt in 1..=attempt_count {
            let id = format!("assignment-{attempt}");
            let session = format!("session-{attempt}");
            insert_assignment(
                &store,
                &AssignmentFixture {
                    id: &id,
                    ticket: "ticket-many",
                    bot: "bot-secret-many",
                    session: &session,
                    state: "failed",
                    attempt,
                    result: "RESULT_SECRET_MANY",
                    created: base,
                    updated: base,
                },
            );
        }

        let timeline = export_redacted_timeline(&store, "ticket-many", None).unwrap();
        let total_known = 2usize + 2 * usize::try_from(attempt_count).unwrap();
        let cap = REDACTED_TIMELINE_EVENT_CAP;
        assert_eq!(timeline.events.len(), cap);
        assert_eq!(timeline.omissions.kind, OmissionKind::Known);
        assert_eq!(
            timeline.omissions.count,
            Some(u64::try_from(total_known - cap).unwrap())
        );
        assert!(timeline
            .events
            .iter()
            .any(|event| event.kind == TimelineEventKind::TicketTerminal));
        assert_eq!(
            timeline
                .events
                .iter()
                .filter(|event| event.kind == TimelineEventKind::AssignmentTerminal)
                .count(),
            cap - 1
        );
        assert!(timeline
            .events
            .iter()
            .any(|event| event.attempt == Some(attempt_count)));
        assert!(!timeline.events.iter().any(|event| event.attempt == Some(1)));
        assert!(timeline
            .events
            .windows(2)
            .all(|pair| pair[0].relative_ms <= pair[1].relative_ms));

        let selected =
            export_redacted_timeline(&store, "ticket-many", Some("assignment-1")).unwrap();
        assert_eq!(selected.scope.kind, ScopeKind::Assignment);
        assert_eq!(selected.scope.attempt, Some(1));
        assert_eq!(selected.events.len(), 2);
        assert!(selected.events.iter().all(|event| event.attempt == Some(1)));
        assert!(selected
            .events
            .iter()
            .any(|event| event.kind == TimelineEventKind::AssignmentTerminal));
        assert_eq!(selected.omissions.kind, OmissionKind::Unknown);
    }

    #[test]
    fn unknown_import_event_kinds_are_counted_normalized_and_order_bounded() {
        let store = test_store();
        seed_two_attempts(&store);
        let timeline = export_redacted_timeline(&store, "ticket-secret-id", None).unwrap();

        let mut exact = timeline.clone();
        exact.capture_coverage = CaptureCoverage::Exact;
        exact.omissions = OmissionCoverage {
            kind: OmissionKind::Known,
            count: Some(0),
        };
        let exact_json = exact.to_json().unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&exact_json).unwrap();
        let secret_kind = "secret_unknown_kind_SHOULD_NOT_LEAK";
        value["events"][0]["kind"] = serde_json::json!(secret_kind);

        let imported = import_redacted_timeline(&value.to_string()).unwrap();
        assert_eq!(
            imported.unknown_audit_event_count,
            timeline.unknown_audit_event_count + 1
        );
        assert_eq!(imported.capture_coverage, CaptureCoverage::Unknown);
        assert_eq!(imported.omissions.kind, OmissionKind::Unknown);
        assert_eq!(imported.omissions.count, None);
        assert_eq!(imported.events.len(), timeline.events.len() - 1);
        let serialized = imported.to_json().unwrap();
        assert!(!serialized.contains(secret_kind));

        // A positive known cap omission count remains known while capture
        // coverage becomes unknown after normalization.
        let mut capped = timeline.clone();
        capped.capture_coverage = CaptureCoverage::Exact;
        capped.omissions = OmissionCoverage {
            kind: OmissionKind::Known,
            count: Some(7),
        };
        let capped_json = capped.to_json().unwrap();
        let mut capped_value: serde_json::Value = serde_json::from_str(&capped_json).unwrap();
        capped_value["events"][0]["kind"] = serde_json::json!("future_kind_counted");
        let capped_imported = import_redacted_timeline(&capped_value.to_string()).unwrap();
        assert_eq!(capped_imported.capture_coverage, CaptureCoverage::Unknown);
        assert_eq!(capped_imported.omissions.kind, OmissionKind::Known);
        assert_eq!(capped_imported.omissions.count, Some(7));

        // Unknown events participate in global ordering validation.
        let mut unordered_unknown = value.clone();
        unordered_unknown["events"][0]["relativeMs"] = serde_json::json!(999_999);
        assert!(import_redacted_timeline(&unordered_unknown.to_string()).is_err());

        // Unknown events participate in the raw bounded envelope count.
        let mut too_many_unknown = value.clone();
        let unknown_event = serde_json::json!({
            "relativeMs": 0,
            "kind": "future_secret_kind"
        });
        let array = too_many_unknown["events"].as_array_mut().unwrap();
        while array.len() <= REDACTED_TIMELINE_EVENT_CAP {
            array.push(unknown_event.clone());
        }
        assert!(import_redacted_timeline(&too_many_unknown.to_string()).is_err());

        // Count addition is checked, never truncated or wrapped.
        let mut overflow = value.clone();
        overflow["unknownAuditEventCount"] = serde_json::json!(u64::MAX);
        assert!(import_redacted_timeline(&overflow.to_string()).is_err());
    }

    #[test]
    fn import_errors_are_generic_and_never_echo_untrusted_input() {
        let store = test_store();
        seed_two_attempts(&store);
        let timeline = export_redacted_timeline(&store, "ticket-secret-id", None).unwrap();
        let json = timeline.to_json().unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let secret = "SECRET_UNTRUSTED_VALUE_123456";

        let mut extra_key = value.clone();
        extra_key[secret] = serde_json::json!(secret);
        let error = import_redacted_timeline(&extra_key.to_string()).unwrap_err();
        assert!(!error.contains(secret));
        assert_eq!(error, "Invalid redacted timeline JSON.");

        let mut extra_nested_key = value.clone();
        extra_nested_key["events"][0][secret] = serde_json::json!(secret);
        let error = import_redacted_timeline(&extra_nested_key.to_string()).unwrap_err();
        assert!(!error.contains(secret));
        assert_eq!(error, "Invalid redacted timeline JSON.");

        let mut wrong_root = value.clone();
        wrong_root["root"] = serde_json::json!(secret);
        let error = import_redacted_timeline(&wrong_root.to_string()).unwrap_err();
        assert!(!error.contains(secret));
        assert_eq!(error, "Unsupported redacted timeline root.");

        let mut invalid_coverage = value.clone();
        invalid_coverage["captureCoverage"] = serde_json::json!(secret);
        let error = import_redacted_timeline(&invalid_coverage.to_string()).unwrap_err();
        assert!(!error.contains(secret));

        let long_secret_kind = format!("secret_{}", "x".repeat(MAX_EVENT_KIND_BYTES));
        let mut invalid_kind = value.clone();
        invalid_kind["events"][0]["kind"] = serde_json::json!(long_secret_kind);
        let error = import_redacted_timeline(&invalid_kind.to_string()).unwrap_err();
        assert!(!error.contains("secret_"));
        assert_eq!(error, "Invalid redacted timeline JSON.");

        let malformed = format!("{{\"root\":\"{secret}\"");
        let error = import_redacted_timeline(&malformed).unwrap_err();
        assert!(!error.contains(secret));
        assert_eq!(error, "Invalid redacted timeline JSON.");
    }

    #[test]
    fn safe_js_integer_bounds_are_enforced_for_export_validate_import() {
        let store = test_store();
        seed_two_attempts(&store);
        let timeline = export_redacted_timeline(&store, "ticket-secret-id", None).unwrap();

        let mut too_large_time = timeline.clone();
        too_large_time.events[0].relative_ms = MAX_SAFE_JS_INTEGER_I64 + 1;
        assert_eq!(
            too_large_time.to_json().unwrap_err(),
            "Event relative time exceeds the safe JavaScript integer range."
        );

        let mut too_large_event_attempt = timeline.clone();
        let attempt_event = too_large_event_attempt
            .events
            .iter_mut()
            .find(|event| event.attempt.is_some())
            .unwrap();
        attempt_event.attempt = Some(MAX_SAFE_JS_INTEGER_I64 + 1);
        assert_eq!(
            too_large_event_attempt.to_json().unwrap_err(),
            "Event attempt exceeds the safe JavaScript integer range."
        );

        let mut too_large_scope_attempt = timeline.clone();
        too_large_scope_attempt.scope = TimelineScope {
            kind: ScopeKind::Assignment,
            attempt: Some(MAX_SAFE_JS_INTEGER_I64 + 1),
        };
        assert_eq!(
            too_large_scope_attempt.to_json().unwrap_err(),
            "Assignment attempt exceeds the safe JavaScript integer range."
        );

        let mut too_large_unknown = timeline.clone();
        too_large_unknown.unknown_audit_event_count = MAX_SAFE_JS_INTEGER + 1;
        assert_eq!(
            too_large_unknown.to_json().unwrap_err(),
            "Unknown audit event count exceeds the safe JavaScript integer range."
        );

        let mut too_large_omissions = timeline.clone();
        too_large_omissions.omissions = OmissionCoverage {
            kind: OmissionKind::Known,
            count: Some(MAX_SAFE_JS_INTEGER + 1),
        };
        assert_eq!(
            too_large_omissions.to_json().unwrap_err(),
            "Omission count exceeds the safe JavaScript integer range."
        );

        let json = timeline.to_json().unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();

        let mut bad_time = value.clone();
        bad_time["events"][0]["relativeMs"] = serde_json::json!(MAX_SAFE_JS_INTEGER_I64 + 1);
        assert_eq!(
            import_redacted_timeline(&bad_time.to_string()).unwrap_err(),
            "Event relative time exceeds the safe JavaScript integer range."
        );

        let attempt_index = value["events"]
            .as_array()
            .unwrap()
            .iter()
            .position(|event| event.get("attempt").is_some())
            .unwrap();
        let mut bad_event_attempt = value.clone();
        bad_event_attempt["events"][attempt_index]["attempt"] =
            serde_json::json!(MAX_SAFE_JS_INTEGER_I64 + 1);
        assert_eq!(
            import_redacted_timeline(&bad_event_attempt.to_string()).unwrap_err(),
            "Event attempt exceeds the safe JavaScript integer range."
        );

        let mut bad_scope_attempt = value.clone();
        bad_scope_attempt["scope"] = serde_json::json!({
            "kind": "assignment",
            "attempt": MAX_SAFE_JS_INTEGER_I64 + 1
        });
        assert_eq!(
            import_redacted_timeline(&bad_scope_attempt.to_string()).unwrap_err(),
            "Assignment attempt exceeds the safe JavaScript integer range."
        );

        let mut bad_unknown = value.clone();
        bad_unknown["unknownAuditEventCount"] = serde_json::json!(MAX_SAFE_JS_INTEGER + 1);
        assert_eq!(
            import_redacted_timeline(&bad_unknown.to_string()).unwrap_err(),
            "Unknown audit event count exceeds the safe JavaScript integer range."
        );

        let mut bad_omissions = value.clone();
        bad_omissions["omissions"] = serde_json::json!({
            "kind": "known",
            "count": MAX_SAFE_JS_INTEGER + 1
        });
        assert_eq!(
            import_redacted_timeline(&bad_omissions.to_string()).unwrap_err(),
            "Omission count exceeds the safe JavaScript integer range."
        );

        // Export validation enforces the same range for database-derived values.
        let range_store = test_store();
        insert_ticket(
            &range_store,
            &TicketFixture {
                id: "ticket-range",
                state: "completed",
                objective: "OBJECTIVE_SECRET_RANGE",
                created: 0,
                updated: MAX_SAFE_JS_INTEGER_I64 + 1,
            },
        );
        assert_eq!(
            export_redacted_timeline(&range_store, "ticket-range", None).unwrap_err(),
            "Event relative time exceeds the safe JavaScript integer range."
        );

        insert_ticket(
            &range_store,
            &TicketFixture {
                id: "ticket-range-attempt",
                state: "completed",
                objective: "OBJECTIVE_SECRET_RANGE_TWO",
                created: 0,
                updated: 1,
            },
        );
        insert_assignment(
            &range_store,
            &AssignmentFixture {
                id: "assignment-range",
                ticket: "ticket-range-attempt",
                bot: "bot-range",
                session: "session-range",
                state: "finished",
                attempt: MAX_SAFE_JS_INTEGER_I64 + 1,
                result: "RESULT_SECRET_RANGE",
                created: 0,
                updated: 1,
            },
        );
        assert_eq!(
            export_redacted_timeline(
                &range_store,
                "ticket-range-attempt",
                Some("assignment-range")
            )
            .unwrap_err(),
            "Assignment attempt exceeds the safe JavaScript integer range."
        );
    }

    #[test]
    fn recovery_and_failure_events_stay_labeled_redacted_and_terminal_after_cap() {
        let store = test_store();
        let base = 1_700_000_000_000;
        insert_ticket(
            &store,
            &TicketFixture {
                id: "ticket-secret-recovery",
                state: "failed",
                objective: "OBJECTIVE_SECRET_RECOVERY /Users/secret/recovery",
                created: base,
                updated: base + 500,
            },
        );
        insert_assignment(
            &store,
            &AssignmentFixture {
                id: "assignment-secret-recovery-1",
                ticket: "ticket-secret-recovery",
                bot: "bot-secret-recovery",
                session: "session-secret-recovery-1",
                state: "interrupted",
                attempt: 1,
                result: "RESULT_SECRET_RECOVERY_ONE /Users/secret/one",
                created: base + 100,
                updated: base + 200,
            },
        );
        insert_assignment(
            &store,
            &AssignmentFixture {
                id: "assignment-secret-recovery-2",
                ticket: "ticket-secret-recovery",
                bot: "bot-secret-recovery",
                session: "session-secret-recovery-2",
                state: "failed",
                attempt: 2,
                result: "RESULT_SECRET_RECOVERY_TWO /Users/secret/two",
                created: base + 300,
                updated: base + 400,
            },
        );
        insert_audit(
            &store,
            &AuditFixture {
                ticket: "ticket-secret-recovery",
                kind: "native_dispatch_claimed",
                detail: "assignment-secret-recovery-1",
                at: base + 150,
            },
        );
        insert_audit(
            &store,
            &AuditFixture {
                ticket: "ticket-secret-recovery",
                kind: "native_dispatch_claimed",
                detail: "assignment-secret-recovery-2",
                at: base + 350,
            },
        );
        let audit_count = REDACTED_TIMELINE_EVENT_CAP + 20;
        for index in 0..audit_count {
            insert_audit(
                &store,
                &AuditFixture {
                    ticket: "ticket-secret-recovery",
                    kind: "manual_retry",
                    detail: "DETAIL_SECRET_RECOVERY /Users/secret/detail",
                    at: base + 1_000 + i64::try_from(index).unwrap(),
                },
            );
        }

        let timeline = export_redacted_timeline(&store, "ticket-secret-recovery", None).unwrap();
        assert_eq!(timeline.events.len(), REDACTED_TIMELINE_EVENT_CAP);
        assert_eq!(timeline.omissions.kind, OmissionKind::Known);
        assert_eq!(
            timeline.omissions.count,
            Some(u64::try_from(2 + 4 + 2 + audit_count - REDACTED_TIMELINE_EVENT_CAP).unwrap())
        );
        assert!(timeline.events.iter().any(|event| {
            event.kind == TimelineEventKind::TicketTerminal
                && event.state.as_deref() == Some("failed")
        }));
        let assignment_terminals: Vec<&TimelineEvent> = timeline
            .events
            .iter()
            .filter(|event| event.kind == TimelineEventKind::AssignmentTerminal)
            .collect();
        assert_eq!(assignment_terminals.len(), 2);
        assert!(assignment_terminals.iter().any(|event| {
            event.attempt == Some(1)
                && event.local_correlation.as_deref() == Some("attempt:1")
                && event.state.as_deref() == Some("interrupted")
        }));
        assert!(assignment_terminals.iter().any(|event| {
            event.attempt == Some(2)
                && event.local_correlation.as_deref() == Some("attempt:2")
                && event.state.as_deref() == Some("failed")
        }));
        assert!(timeline
            .events
            .windows(2)
            .all(|pair| pair[0].relative_ms <= pair[1].relative_ms));

        let json = timeline.to_json().unwrap();
        for forbidden in [
            "OBJECTIVE_SECRET_RECOVERY",
            "RESULT_SECRET_RECOVERY",
            "DETAIL_SECRET_RECOVERY",
            "/Users/secret",
            "ticket-secret-recovery",
            "assignment-secret-recovery",
            "bot-secret-recovery",
            "session-secret-recovery",
            "1700000000",
        ] {
            assert!(!json.contains(forbidden), "leaked {forbidden}: {json}");
        }
        assert_eq!(import_redacted_timeline(&json).unwrap(), timeline);

        let attempt_one = export_redacted_timeline(
            &store,
            "ticket-secret-recovery",
            Some("assignment-secret-recovery-1"),
        )
        .unwrap();
        assert_eq!(attempt_one.scope.kind, ScopeKind::Assignment);
        assert_eq!(attempt_one.scope.attempt, Some(1));
        assert!(attempt_one.events.iter().all(|event| event.attempt == Some(1)));
        assert!(attempt_one.events.iter().any(|event| {
            event.kind == TimelineEventKind::AssignmentTerminal
                && event.local_correlation.as_deref() == Some("attempt:1")
                && event.state.as_deref() == Some("interrupted")
        }));

        let attempt_two = export_redacted_timeline(
            &store,
            "ticket-secret-recovery",
            Some("assignment-secret-recovery-2"),
        )
        .unwrap();
        assert_eq!(attempt_two.scope.kind, ScopeKind::Assignment);
        assert_eq!(attempt_two.scope.attempt, Some(2));
        assert_eq!(attempt_two.unknown_audit_event_count, 0);
        assert!(attempt_two.events.iter().all(|event| event.attempt == Some(2)));
        assert!(attempt_two.events.iter().any(|event| {
            event.kind == TimelineEventKind::AssignmentTerminal
                && event.local_correlation.as_deref() == Some("attempt:2")
                && event.state.as_deref() == Some("failed")
        }));
        assert!(attempt_two
            .events
            .iter()
            .any(|event| event.kind == TimelineEventKind::AuditNativeDispatchClaimed));
        let attempt_json = attempt_two.to_json().unwrap();
        for forbidden in [
            "OBJECTIVE_SECRET_RECOVERY",
            "RESULT_SECRET_RECOVERY",
            "DETAIL_SECRET_RECOVERY",
            "/Users/secret",
            "ticket-secret-recovery",
            "assignment-secret-recovery",
            "bot-secret-recovery",
            "session-secret-recovery",
            "attempt:1",
            "1700000000",
        ] {
            assert!(!attempt_json.contains(forbidden), "leaked {forbidden}: {attempt_json}");
        }
    }

    #[test]
    fn actual_schema_constraints_accept_205_unique_sessions_and_reject_violations() {
        let store = test_store();
        let base = 1_700_000_000_000;
        insert_ticket(
            &store,
            &TicketFixture {
                id: "ticket-schema",
                state: "failed",
                objective: "OBJECTIVE_SECRET_SCHEMA",
                created: base,
                updated: base,
            },
        );
        for attempt in 1..=205i64 {
            let id = format!("assignment-schema-{attempt}");
            let session = format!("session-{attempt}");
            insert_assignment(
                &store,
                &AssignmentFixture {
                    id: &id,
                    ticket: "ticket-schema",
                    bot: "bot-schema",
                    session: &session,
                    state: "failed",
                    attempt,
                    result: "RESULT_SECRET_SCHEMA",
                    created: base,
                    updated: base + attempt,
                },
            );
        }

        let insert_violation = |id: &str, session: &str, state: &str, attempt: i64| {
            store.db.execute(
                "INSERT INTO sa_assignments(
                    id,ticket_id,bot_id,session_id,state,attempt,result,created_at,updated_at)
                 VALUES(?1,'ticket-schema','bot-schema-bad',?2,?3,?4,NULL,?5,?5)",
                params![id, session, state, attempt, base],
            )
        };
        assert!(insert_violation("bad-session", "session-1", "failed", 900).is_err());
        assert!(insert_violation("bad-attempt", "session-bad-attempt", "failed", 1).is_err());
        assert!(insert_violation("bad-state", "session-bad-state", "recovering", 901).is_err());
        assert!(insert_violation("bad-zero-attempt", "session-bad-zero", "failed", 0).is_err());

        let timeline = export_redacted_timeline(&store, "ticket-schema", None).unwrap();
        assert_eq!(timeline.events.len(), REDACTED_TIMELINE_EVENT_CAP);
        assert_eq!(timeline.omissions.kind, OmissionKind::Known);
        assert_eq!(
            timeline.omissions.count,
            Some(u64::try_from(2 + 2 * 205 - REDACTED_TIMELINE_EVENT_CAP).unwrap())
        );
        assert!(timeline
            .events
            .iter()
            .any(|event| event.kind == TimelineEventKind::TicketTerminal));
        assert!(timeline
            .events
            .iter()
            .any(|event| event.attempt == Some(205)));
        assert!(timeline
            .events
            .windows(2)
            .all(|pair| pair[0].relative_ms <= pair[1].relative_ms));
    }
}
