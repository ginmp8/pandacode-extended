//! Team-scoped, read-only assignment activity for the persistent Orchestrations workspace.
//! Activity is not a provider completion, a Council verdict, or a tool grant.

use super::{configuration, require_main_window};
use crate::{storage::Store, AppState, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{Manager, State};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemberActivityCursor {
    pub created_at: i64,
    pub assignment_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberActivityItem {
    pub assignment_id: String,
    pub ticket_id: String,
    pub orchestration_id: String,
    pub bot_id: String,
    pub session_id: String,
    pub assignment_state: String,
    pub ticket_state: String,
    pub role: String,
    pub attempt: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub has_result: bool,
    pub chat_available: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberActivityPage {
    pub orchestration_id: String,
    pub bot_id: String,
    pub items: Vec<MemberActivityItem>,
    /// Counts cover this bot's entire matching Team history, not just the loaded page.
    /// Demand counts are distinct Ticket identities across retry attempts.
    pub assignment_count: i64,
    pub demand_count: i64,
    pub attention_demand_count: i64,
    pub attention_only: bool,
    pub has_more: bool,
    pub next_cursor: Option<MemberActivityCursor>,
}

/// Query by BOTH immutable Ticket Team and Assignment bot identity before
/// limiting. A bot reused across Teams cannot expose foreign Ticket history.
/// Missing/removed sessions remain visible as history, but never as open chats.
pub(super) fn page(
    store: &Store,
    orchestration_id: &str,
    bot_id: &str,
    before: Option<MemberActivityCursor>,
    limit: i64,
) -> Result<MemberActivityPage> {
    page_for_demand(store, orchestration_id, bot_id, before, limit, None)
}

/// Read-only native Demand filter applied before keyset pagination.
pub(super) fn page_for_demand(
    store: &Store, orchestration_id: &str, bot_id: &str,
    before: Option<MemberActivityCursor>, limit: i64, demand_id: Option<&str>,
) -> Result<MemberActivityPage> {
    page_filtered(store, orchestration_id, bot_id, before, limit, demand_id, false)
}

/// Apply the native attention-state filter before counting or paging. It
/// changes only observational history, never admission or execution authority.
fn page_filtered(
    store: &Store, orchestration_id: &str, bot_id: &str,
    before: Option<MemberActivityCursor>, limit: i64, demand_id: Option<&str>,
    attention_only: bool,
) -> Result<MemberActivityPage> {
    // Detached headless transitions use a different SQLite connection.
    // Pin ownership, totals, keyset rows and chat-link checks to one
    // read-only snapshot; the next request still sees newly committed state.
    let tx = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
    let result = page_in_snapshot(store, orchestration_id, bot_id, before, limit, demand_id, attention_only)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(result)
}

fn page_in_snapshot(
    store: &Store, orchestration_id: &str, bot_id: &str,
    before: Option<MemberActivityCursor>, limit: i64, demand_id: Option<&str>,
    attention_only: bool,
) -> Result<MemberActivityPage> {
    if !(1..=100).contains(&limit) {
        return Err("Team member activity page size must be between 1 and 100.".into());
    }
    if bot_id.trim().is_empty() || bot_id.len() > 128 || bot_id.chars().any(char::is_control) {
        return Err("A valid existing or historical bot identity is required.".into());
    }
    if let Some(cursor) = &before {
        if cursor.created_at <= 0 || cursor.assignment_id.is_empty()
            || cursor.assignment_id.len() > 128
            || !cursor.assignment_id.bytes().all(|b| b.is_ascii_alphanumeric()
                || b == b'-' || b == b'_')
        {
            return Err("Invalid Team member activity cursor.".into());
        }
    }
    configuration(store, orchestration_id)?;
    if let Some(demand_id) = demand_id {
        if demand_id.is_empty() || demand_id.len() > 128 ||
            !demand_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("Invalid Team member Demand filter.".into());
        }
        let owned: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sa_assignments a
              JOIN sa_tickets t ON t.id=a.ticket_id
              WHERE t.id=?1 AND t.orchestration_id=?2 AND a.bot_id=?3)",
            params![demand_id, orchestration_id, bot_id], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if !owned { return Err("Demand filter does not belong to this Team and bot.".into()); }
    }
    let (assignment_count, demand_count, attention_demand_count): (i64, i64, i64) =
        store.db.query_row(
            "SELECT COUNT(*), COUNT(DISTINCT t.id),
                    COUNT(DISTINCT CASE WHEN t.state IN
                        ('blocked','failed','interrupted','inconclusive')
                        THEN t.id END)
             FROM sa_assignments a JOIN sa_tickets t ON t.id=a.ticket_id
             WHERE t.orchestration_id=?1 AND a.bot_id=?2
               AND (?3 IS NULL OR t.id=?3)
               AND (?4=0 OR t.state IN ('blocked','failed','interrupted','inconclusive'))",
            params![orchestration_id, bot_id, demand_id, attention_only],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).map_err(|e| e.to_string())?;
    if let Some(cursor) = &before {
        // A syntactically valid keyset boundary is not authority to skip
        // arbitrary history. Tie it to the exact Team, bot and immutable
        // assignment identity, including after a process restart.
        let owned: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sa_assignments a
             JOIN sa_tickets t ON t.id=a.ticket_id
             WHERE t.orchestration_id=?1 AND a.bot_id=?2
               AND a.id=?3 AND a.created_at=?4
               AND (?5 IS NULL OR t.id=?5))",
            params![orchestration_id, bot_id, &cursor.assignment_id, cursor.created_at, demand_id],
            |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if !owned {
            return Err("Team member activity cursor does not belong to this Team and bot.".into());
        }
    }
    let cursor_at = before.as_ref().map(|cursor| cursor.created_at);
    let cursor_id = before.as_ref().map(|cursor| cursor.assignment_id.as_str());
    let mut stmt = store.db.prepare(
        "SELECT a.id,t.id,t.orchestration_id,a.bot_id,a.session_id,
                a.state,t.state,a.attempt,a.created_at,a.updated_at,
                length(trim(COALESCE(a.result,'')))>0,
                CASE WHEN (a.attempt=1 AND EXISTS(
                  SELECT 1 FROM sa_audit initial
                  WHERE initial.ticket_id=t.id AND initial.kind='admitted'
                    AND initial.detail='manual readonly coordinator reserved'
                )) OR (a.attempt=2 AND EXISTS(
                  SELECT 1 FROM sa_audit retry
                  WHERE retry.ticket_id=t.id AND retry.kind='coordinator_retry_admitted'
                    AND retry.detail=a.id
                )) THEN 'coordinator' ELSE 'worker' END
         FROM sa_assignments a JOIN sa_tickets t ON t.id=a.ticket_id
         WHERE t.orchestration_id=?1 AND a.bot_id=?2
           AND (?3 IS NULL OR t.id=?3)
           AND (?4 IS NULL OR a.created_at<?4 OR
                (a.created_at=?4 AND a.id<?5))
           AND (?7=0 OR t.state IN ('blocked','failed','interrupted','inconclusive'))
         ORDER BY a.created_at DESC,a.id DESC LIMIT ?6"
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(
        params![orchestration_id, bot_id, demand_id, cursor_at, cursor_id, limit + 1, attention_only],
        |row| Ok(MemberActivityItem {
            assignment_id: row.get(0)?,
            ticket_id: row.get(1)?,
            orchestration_id: row.get(2)?,
            bot_id: row.get(3)?,
            session_id: row.get(4)?,
            assignment_state: row.get(5)?,
            ticket_state: row.get(6)?,
            attempt: row.get(7)?,
            created_at: row.get(8)?,
            updated_at: row.get(9)?,
            has_result: row.get::<_, i64>(10)? != 0,
            chat_available: false,
            role: row.get(11)?,
        }),
    ).map_err(|e| e.to_string())?;
    let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    let has_more = items.len() > limit as usize;
    items.truncate(limit as usize);
    // Reuse the exact native Ticket/attempt/thread identity check applied at
    // provider admission. A session merely linked to this bot is not enough
    // to offer historical chat navigation.
    for item in &mut items {
        item.chat_available = assignment_chat_scope_current(
            store, &item.session_id, &item.ticket_id, &item.bot_id,
        )?;
    }
    let next_cursor = if has_more {
        items.last().map(|item| MemberActivityCursor {
            created_at: item.created_at,
            assignment_id: item.assignment_id.clone(),
        })
    } else {
        None
    };
    Ok(MemberActivityPage {
        orchestration_id: orchestration_id.into(),
        bot_id: bot_id.into(),
        items,
        assignment_count,
        demand_count,
        attention_demand_count,
        attention_only,
        has_more,
        next_cursor,
    })
}


/// Historical navigation is not execution authority. Nevertheless, the surviving
/// thread must still belong to the original admitted project. A Coordinator may
/// have a separate checkout; do not substitute the Worker's Ticket project.
fn assignment_chat_scope_current(
    store: &Store, session_id: &str, ticket_id: &str, bot_id: &str,
) -> Result<bool> {
    if !super::assignment_thread_current(store, session_id, ticket_id)? {
        return Ok(false);
    }
    let project: String = store.db.query_row(
        "SELECT project_id FROM sessions WHERE id=?1", [session_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if let Some(profile) = super::roster::ticket_profile(store, ticket_id)? {
        return Ok(profile.members.iter().any(|member|
            member.bot_id == bot_id && matches!(member.role.as_str(), "worker" | "coordinator")
                && member.project_id == project));
    }
    // Legacy same-project Tickets have no per-member snapshot. Their
    // immutable Ticket project is the only available original scope.
    let ticket_project: String = store.db.query_row(
        "SELECT project_id FROM sa_tickets WHERE id=?1", [ticket_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    Ok(project == ticket_project)
}

/// A provider log may be reported for a native Assignment only while its
/// original thread, frozen provider and exclusively owned harness IDs agree.
/// Unknown is deliberately distinct from an ordinary, non-SuperAgent session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AssignmentUsageScope {
    Ordinary,
    Unknown,
    Bound {
        assignment_id: String,
        ticket_id: String,
        agent: crate::usage_ledger::Agent,
        links: Vec<String>,
    },
}

pub(crate) fn assignment_usage_scope(
    store: &Store, session_id: &str,
) -> Result<AssignmentUsageScope> {
    use crate::usage_ledger::Agent;
    type AssignmentUsageRow = (String, String, String, Option<String>, Option<String>);
    let assignment: Option<AssignmentUsageRow> = store.db.query_row(
        "SELECT a.id,a.ticket_id,a.bot_id,s.provider,s.project_id
         FROM sa_assignments a LEFT JOIN sessions s ON s.id=a.session_id
         WHERE a.session_id=?1",
        [session_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((assignment_id, ticket_id, bot_id, provider, project)) = assignment else {
        return Ok(AssignmentUsageScope::Ordinary);
    };
    if !super::assignment_thread_current(store, session_id, &ticket_id)? {
        return Ok(AssignmentUsageScope::Unknown);
    }
    let Some(profile) = super::roster::ticket_profile(store, &ticket_id)? else {
        return Ok(AssignmentUsageScope::Unknown);
    };
    let Some(member) = profile.members.iter().find(|member| member.bot_id == bot_id) else {
        return Ok(AssignmentUsageScope::Unknown);
    };
    if provider.as_deref() != Some(member.provider.as_str())
        || project.as_deref() != Some(member.project_id.as_str())
        || !matches!(member.role.as_str(), "worker" | "coordinator")
    {
        return Ok(AssignmentUsageScope::Unknown);
    }
    let agent = match member.provider.as_str() {
        "claude" => Agent::Claude,
        "codex" => Agent::Codex,
        _ => return Ok(AssignmentUsageScope::Unknown),
    };
    let links = store.usage_links(session_id)?;
    if links.is_empty() {
        return Ok(AssignmentUsageScope::Unknown);
    }
    for link in &links {
        // A short suffix or differently formatted UUID is not sufficient log
        // identity. Both supported native harnesses use canonical UUIDs.
        if !uuid::Uuid::parse_str(link).is_ok_and(|id| id.to_string() == *link) {
            return Ok(AssignmentUsageScope::Unknown);
        }
        // Ordinary usage supports imported/forked resume IDs without a
        // durable link. A native Assignment must have the recorded link, as
        // required by the prepared provider admission boundary.
        let owned: bool = store.db.query_row(
            "SELECT EXISTS(
               SELECT 1 FROM task_usage_links
               WHERE session_id=?1 AND harness_id=?2
             ) AND NOT EXISTS(
               SELECT 1 FROM task_usage_links
               WHERE session_id<>?1 AND lower(harness_id)=lower(?2)
             ) AND NOT EXISTS(
               SELECT 1 FROM sessions
               WHERE id<>?1 AND lower(resume_id)=lower(?2)
             )",
            params![session_id, link], |r| r.get(0),
        ).map_err(|e| e.to_string())?;
        if !owned {
            return Ok(AssignmentUsageScope::Unknown);
        }
    }
    Ok(AssignmentUsageScope::Bound { assignment_id, ticket_id, agent, links })
}

// Bound work while holding the native Store lock. Fetch one sentinel row
// above this limit so a large history never masquerades as complete usage.
const MAX_USAGE_ASSIGNMENTS: usize = 1000;

#[derive(Debug, PartialEq, Eq)]
struct DemandUsageSnapshot {
    revision: i64,
    assignments: Vec<(String, String, AssignmentUsageScope)>,
}

fn demand_usage_snapshot(
    store: &Store, orchestration_id: &str, ticket_id: &str,
) -> Result<DemandUsageSnapshot> {
    demand_usage_snapshot_scoped(store, orchestration_id, ticket_id, None)
}

fn demand_usage_snapshot_scoped(
    store: &Store, orchestration_id: &str, ticket_id: &str, assignment_id: Option<&str>,
) -> Result<DemandUsageSnapshot> {
    if assignment_id.is_some_and(|id| id.is_empty() || id.len() > 128
        || !id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))) {
        return Err("Invalid native Assignment ID.".into());
    }
    // Bind the full set of attempts, or exactly one selected historical attempt,
    // not just the paginated inspector or
    // the mutable Team roster. Read one SQLite snapshot across all checks.
    let tx = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
    let revision = tx.query_row(
        "SELECT revision FROM sa_tickets WHERE id=?1 AND orchestration_id=?2",
        params![ticket_id, orchestration_id], |r| r.get::<_, i64>(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("Demand does not belong to this Team.")?;
    let attempts = {
        let mut stmt = tx.prepare(
            "SELECT id,session_id FROM sa_assignments WHERE ticket_id=?1
               AND (?3 IS NULL OR id=?3)
             ORDER BY id LIMIT ?2",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![ticket_id, MAX_USAGE_ASSIGNMENTS as i64 + 1, assignment_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }).map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    if assignment_id.is_some() && attempts.len() != 1 {
        return Err("Assignment does not belong to this Demand.".into());
    }
    if attempts.len() > MAX_USAGE_ASSIGNMENTS {
        return Err("Demand usage exceeds the 1000-assignment scan limit; totals unavailable.".into());
    }
    let mut assignments = Vec::with_capacity(attempts.len());
    for (id, session_id) in attempts {
        let scope = assignment_usage_scope(store, &session_id)?;
        match &scope {
            AssignmentUsageScope::Bound { assignment_id, ticket_id: owner, .. }
                if assignment_id == &id && owner == ticket_id => {}
            AssignmentUsageScope::Unknown => {}
            _ => return Err("Native Demand assignment identity changed; refresh usage.".into()),
        }
        assignments.push((id, session_id, scope));
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(DemandUsageSnapshot { revision, assignments })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DemandUsage {
    orchestration_id: String,
    ticket_id: String,
    ticket_revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    assignment_id: Option<String>,
    assignment_count: usize,
    observed_assignment_count: usize,
    usage: Option<crate::usage_ledger::TaskUsage>,
}

/// Observed local log tokens, not a billing receipt or proof of task completion.
#[tauri::command]
pub(crate) async fn superagent_demand_usage(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    orchestration_id: String,
    ticket_id: String,
    assignment_id: Option<String>,
) -> Result<DemandUsage> {
    use tauri::Manager;
    require_main_window(&window)?;
    let snapshot = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        demand_usage_snapshot_scoped(&store, &orchestration_id, &ticket_id, assignment_id.as_deref())?
    };
    let links = snapshot.assignments.iter().filter_map(|(_, _, scope)| {
        match scope {
            AssignmentUsageScope::Bound { agent, links, .. } => Some((*agent, links.clone())),
            _ => None,
        }
    }).collect::<Vec<_>>();
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let (usage, observed_assignment_count) =
        crate::usage_ledger::demand_task_usage(dir, links).await?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    if demand_usage_snapshot_scoped(&store, &orchestration_id, &ticket_id, assignment_id.as_deref())? != snapshot {
        return Err("Native Demand usage identity changed during scan; refresh usage.".into());
    }
    Ok(DemandUsage {
        orchestration_id, ticket_id, ticket_revision: snapshot.revision, assignment_id,
        assignment_count: snapshot.assignments.len(),
        observed_assignment_count,
        usage: usage.last_used.map(|_| usage),
    })
}

#[derive(Debug, PartialEq, Eq)]
struct TeamUsageSnapshot {
    policy_revision: i64,
    demand_count: usize,
    demands: Vec<(String, i64)>,
    assignments: Vec<(String, String, AssignmentUsageScope)>,
}

fn team_usage_snapshot(store: &Store, orchestration_id: &str) -> Result<TeamUsageSnapshot> {
    let tx = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
    let policy_revision = tx.query_row(
        "SELECT policy_revision FROM sa_orchestrations WHERE id=?1",
        [orchestration_id], |r| r.get::<_, i64>(0),
    ).optional().map_err(|e| e.to_string())?
        .ok_or("Team does not exist.")?;
    // Count all native Demands, including those that never acquired an
    // Assignment. Only Demands with attempts can contribute log identities.
    let demand_count = tx.query_row(
        "SELECT COUNT(*) FROM sa_tickets WHERE orchestration_id=?1",
        [orchestration_id], |r| r.get::<_, i64>(0),
    ).map_err(|e| e.to_string())?;
    let demand_count = usize::try_from(demand_count)
        .map_err(|_| "Team Demand count exceeds the supported range.")?;
    let demands = {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT t.id,t.revision FROM sa_assignments a
             JOIN sa_tickets t ON t.id=a.ticket_id
             WHERE t.orchestration_id=?1 ORDER BY t.id LIMIT ?2",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![orchestration_id, MAX_USAGE_ASSIGNMENTS as i64 + 1], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        }).map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    let attempts = {
        let mut stmt = tx.prepare(
            "SELECT a.id,a.session_id,a.ticket_id FROM sa_assignments a
             JOIN sa_tickets t ON t.id=a.ticket_id
             WHERE t.orchestration_id=?1 ORDER BY a.id LIMIT ?2",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![orchestration_id, MAX_USAGE_ASSIGNMENTS as i64 + 1], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        }).map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    if attempts.len() > MAX_USAGE_ASSIGNMENTS {
        return Err("Team usage exceeds the 1000-assignment scan limit; totals unavailable.".into());
    }
    let mut assignments = Vec::with_capacity(attempts.len());
    for (id, session_id, ticket_id) in attempts {
        let scope = assignment_usage_scope(store, &session_id)?;
        match &scope {
            AssignmentUsageScope::Bound { assignment_id, ticket_id: owner, .. }
                if assignment_id == &id && owner == &ticket_id => {}
            AssignmentUsageScope::Unknown => {}
            _ => return Err("Native Team assignment identity changed; refresh usage.".into()),
        }
        assignments.push((id, session_id, scope));
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(TeamUsageSnapshot { policy_revision, demand_count, demands, assignments })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamUsage {
    orchestration_id: String,
    policy_revision: i64,
    demand_count: usize,
    assignment_count: usize,
    observed_assignment_count: usize,
    usage: Option<crate::usage_ledger::TaskUsage>,
}

/// Bounded historical observation across native Team Tickets, including archived work.
/// Unknown logs are not zero usage, and observed tokens are not billing receipts.
#[tauri::command]
pub(crate) async fn superagent_team_usage(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    orchestration_id: String,
) -> Result<TeamUsage> {
    use tauri::Manager;
    require_main_window(&window)?;
    let snapshot = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        team_usage_snapshot(&store, &orchestration_id)?
    };
    let links = snapshot.assignments.iter().filter_map(|(_, _, scope)| {
        match scope {
            AssignmentUsageScope::Bound { agent, links, .. } => Some((*agent, links.clone())),
            _ => None,
        }
    }).collect::<Vec<_>>();
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    // Scan once across the full set, so matching files are never summed twice.
    let (usage, observed_assignment_count) =
        crate::usage_ledger::demand_task_usage(dir, links).await?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    if team_usage_snapshot(&store, &orchestration_id)? != snapshot {
        return Err("Native Team usage identity changed during scan; refresh usage.".into());
    }
    Ok(TeamUsage {
        orchestration_id, policy_revision: snapshot.policy_revision,
        demand_count: snapshot.demand_count, assignment_count: snapshot.assignments.len(),
        observed_assignment_count, usage: usage.last_used.map(|_| usage),
    })
}

/// Local operator inspection uses the same native snapshots and response
/// contract as the workspace. Open without startup recovery, never hold a
/// SQLite transaction during filesystem IO, and recheck the full attribution
/// before returning. No shared usage-cache write or price-list request.
pub(crate) fn inspect_headless_usage(
    database: &std::path::Path, orchestration_id: &str, ticket_id: Option<&str>,
) -> Result<String> {
    inspect_headless_usage_scoped(database, orchestration_id, ticket_id, None)
}

pub(crate) fn inspect_headless_usage_scoped(
    database: &std::path::Path, orchestration_id: &str, ticket_id: Option<&str>,
    assignment_id: Option<&str>,
) -> Result<String> {
    if assignment_id.is_some() && ticket_id.is_none() {
        return Err("Assignment usage requires a specific Demand.".into());
    }
    let dir = database.parent().ok_or("Missing native app data directory.")?;
    let store = Store::open_read_only(database)?;
    let links = |assignments: &[(String, String, AssignmentUsageScope)]| {
        assignments.iter().filter_map(|(_, _, scope)| match scope {
            AssignmentUsageScope::Bound { agent, links, .. } => Some((*agent, links.clone())),
            _ => None,
        }).collect::<Vec<_>>()
    };
    if let Some(ticket_id) = ticket_id {
        let read_snapshot = || match assignment_id {
            Some(id) => demand_usage_snapshot_scoped(&store, orchestration_id, ticket_id, Some(id)),
            None => demand_usage_snapshot(&store, orchestration_id, ticket_id),
        };
        let snapshot = read_snapshot()?;
        let (usage, observed_assignment_count) = crate::usage_ledger::detached_demand_task_usage(
            dir, &links(&snapshot.assignments),
        );
        if read_snapshot()? != snapshot {
            return Err("Native Demand usage identity changed during scan; refresh usage.".into());
        }
        serde_json::to_string(&DemandUsage {
            orchestration_id: orchestration_id.into(), ticket_id: ticket_id.into(),
            ticket_revision: snapshot.revision, assignment_id: assignment_id.map(str::to_owned),
            assignment_count: snapshot.assignments.len(),
            observed_assignment_count, usage: usage.last_used.map(|_| usage),
        }).map_err(|e| e.to_string())
    } else {
        let snapshot = team_usage_snapshot(&store, orchestration_id)?;
        let (usage, observed_assignment_count) = crate::usage_ledger::detached_demand_task_usage(
            dir, &links(&snapshot.assignments),
        );
        if team_usage_snapshot(&store, orchestration_id)? != snapshot {
            return Err("Native Team usage identity changed during scan; refresh usage.".into());
        }
        serde_json::to_string(&TeamUsage {
            orchestration_id: orchestration_id.into(), policy_revision: snapshot.policy_revision,
            demand_count: snapshot.demand_count, assignment_count: snapshot.assignments.len(),
            observed_assignment_count, usage: usage.last_used.map(|_| usage),
        }).map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignmentChatLink {
    pub orchestration_id: String,
    pub ticket_id: String,
    pub assignment_id: String,
    pub bot_id: String,
    pub session_id: String,
}

/// Resolve the actual native thread immediately before opening a Team chat.
/// Historical activity and a valid session ID alone cannot authorize
/// navigation to an unrelated bot conversation.
fn assignment_chat_link(
    store: &Store,
    orchestration_id: &str,
    ticket_id: &str,
    assignment_id: &str,
    bot_id: &str,
) -> Result<AssignmentChatLink> {
    // The desktop mutex cannot exclude detached SQLite writers. Bind the
    // Team, Assignment and surviving thread checks to one read snapshot.
    let tx = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
    let link = assignment_chat_link_in_snapshot(
        store, orchestration_id, ticket_id, assignment_id, bot_id,
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(link)
}

fn assignment_chat_link_in_snapshot(
    store: &Store,
    orchestration_id: &str,
    ticket_id: &str,
    assignment_id: &str,
    bot_id: &str,
) -> Result<AssignmentChatLink> {
    configuration(store, orchestration_id)?;
    let session_id: Option<String> = store.db.query_row(
        "SELECT a.session_id FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id
         WHERE a.id=?1 AND a.ticket_id=?2 AND a.bot_id=?3
           AND t.orchestration_id=?4",
        params![assignment_id, ticket_id, bot_id, orchestration_id],
        |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let session_id = session_id.ok_or(
        "Native Team Demand/Assignment identity changed; refresh activity.",
    )?;
    if !assignment_chat_scope_current(store, &session_id, ticket_id, bot_id)? {
        return Err(
            "Native assignment chat thread is missing or no longer task-bound; refresh activity."
                .into(),
        );
    }
    Ok(AssignmentChatLink {
        orchestration_id: orchestration_id.to_owned(),
        ticket_id: ticket_id.to_owned(),
        assignment_id: assignment_id.to_owned(),
        bot_id: bot_id.to_owned(),
        session_id,
    })
}

#[tauri::command]
pub async fn superagent_member_assignment_chat_link(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    orchestration_id: String,
    ticket_id: String,
    assignment_id: String,
    bot_id: String,
) -> Result<AssignmentChatLink> {
    require_main_window(&window)?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    assignment_chat_link(
        &store, &orchestration_id, &ticket_id, &assignment_id, &bot_id,
    )
}

#[tauri::command]
pub async fn superagent_member_activity_page(
    window: tauri::WebviewWindow,
    orchestration_id: String,
    bot_id: String,
    before: Option<MemberActivityCursor>,
    limit: Option<i64>,
    demand_id: Option<String>,
    attention_only: Option<bool>,
) -> Result<MemberActivityPage> {
    require_main_window(&window)?;
    let state = window.state::<AppState>();
    let store = state.store.lock().map_err(|e| e.to_string())?;
    page_filtered(&store, &orchestration_id, &bot_id, before,
        limit.unwrap_or(25), demand_id.as_deref(), attention_only.unwrap_or(false))
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage;
    use crate::superagent::{self, NewOrchestration};

    #[test]
    fn activity_cursor_serializes_and_rejects_cross_team_or_forged_boundaries() {
        let path = std::env::temp_dir()
            .join(format!("sa-member-activity-{}.db", storage::id()));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('p','Disposable','/tmp/sa-member-activity')",
            [],
        ).unwrap();
        for id in ["coordinator", "worker", "other-coordinator", "other-worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'p','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let team = superagent::create_configuration(&store, NewOrchestration {
            name: "Activity Team".into(),
            coordinator_bot_id: "coordinator".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        let other = superagent::create_configuration(&store, NewOrchestration {
            name: "Other Team".into(),
            coordinator_bot_id: "other-coordinator".into(),
            worker_bot_id: "other-worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations
             SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&team.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit(
            &mut store, &team.id, "Private authorized work", "activity-cursor", false,
        ).unwrap();
        assert!(launched);
        let activity = page(&store, &team.id, "worker", None, 25).unwrap();
        assert_eq!(activity.items.len(), 1);
        let selected = page_for_demand(
            &store, &team.id, "worker", None, 25, Some(&ticket.id),
        ).unwrap();
        assert_eq!(selected.assignment_count, 1);
        assert_eq!(selected.demand_count, 1);
        assert_eq!(selected.items[0].ticket_id, ticket.id);
        assert!(page_for_demand(&store, &other.id, "other-worker", None, 25,
            Some(&ticket.id)).is_err(), "Cross-Team Demand filter must fail closed");
        assert!(page_for_demand(&store, &team.id, "coordinator", None, 25,
            Some(&ticket.id)).is_err(), "Another bot may not borrow Demand activity");
        assert!(page_for_demand(&store, &team.id, "worker", None, 25,
            Some("invalid/foreign")).is_err(), "Malformed filter must fail closed");
        assert_eq!(activity.assignment_count, 1);
        assert_eq!(activity.demand_count, 1);
        assert_eq!(activity.attention_demand_count, 0);
        let no_attention = page_filtered(&store, &team.id, "worker", None, 1, None, true).unwrap();
        assert!(no_attention.attention_only);
        assert!(no_attention.items.is_empty());
        assert_eq!(no_attention.assignment_count, 0);
        assert_eq!(no_attention.demand_count, 0);
        assert_eq!(no_attention.attention_demand_count, 0);
        assert!(!no_attention.has_more);
        assert!(no_attention.next_cursor.is_none());
        assert_eq!(page(&store, &other.id, "other-worker", None, 25)
            .unwrap().assignment_count, 0, "Team totals must not borrow another Team's assignments");
        assert_eq!(activity.items[0].ticket_id, ticket.id);
        let item = &activity.items[0];
        let cursor = MemberActivityCursor {
            created_at: item.created_at,
            assignment_id: item.assignment_id.clone(),
        };
        let value = serde_json::to_value(&cursor).unwrap();
        assert_eq!(value["createdAt"], item.created_at);
        assert_eq!(value["assignmentId"], item.assignment_id);
        let roundtrip: MemberActivityCursor = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip.created_at, cursor.created_at);
        assert_eq!(roundtrip.assignment_id, cursor.assignment_id);
        assert!(page(&store, &team.id, "worker", Some(cursor.clone()), 25)
            .unwrap().items.is_empty());
        assert!(page_for_demand(
            &store, &team.id, "worker", Some(cursor.clone()), 25, Some(&ticket.id),
        ).unwrap().items.is_empty(), "Filtered cursor must preserve Demand scope");
        assert!(page(&store, &team.id, "coordinator", Some(cursor.clone()), 25)
            .is_err(), "A different bot cannot borrow a real assignment cursor");
        assert!(page(&store, &other.id, "other-worker", Some(cursor.clone()), 25)
            .is_err(), "A different Team cannot borrow a real assignment cursor");
        assert!(page(&store, &team.id, "worker", Some(MemberActivityCursor {
            created_at: cursor.created_at,
            assignment_id: "forged-assignment".into(),
        }), 25).is_err(), "A well-formed fabricated cursor cannot skip native history");
        store.db.execute(
            "UPDATE sa_tickets SET state='blocked' WHERE id=?1", [&ticket.id],
        ).unwrap();
        let updated = page(&store, &team.id, "worker", None, 25).unwrap();
        assert_eq!(updated.assignment_count, 1);
        assert_eq!(updated.demand_count, 1);
        assert_eq!(updated.attention_demand_count, 1,
            "Attention reflects native Ticket state, not presence of a provider result");
        let attention = page_filtered(&store, &team.id, "worker", None, 1, Some(&ticket.id), true).unwrap();
        assert!(attention.attention_only);
        assert_eq!(attention.assignment_count, 1);
        assert_eq!(attention.demand_count, 1);
        assert_eq!(attention.attention_demand_count, 1);
        assert_eq!(attention.items[0].ticket_state, "blocked");
        assert_eq!(attention.items[0].ticket_id, ticket.id);
        let next_attention = page_filtered(&store, &team.id, "worker", Some(cursor.clone()), 1, Some(&ticket.id), true).unwrap();
        assert!(next_attention.items.is_empty());
        assert_eq!(next_attention.assignment_count, 1);
        assert!(page_filtered(&store, &other.id, "other-worker", None, 1, Some(&ticket.id), true).is_err());
        assert!(page_filtered(&store, &team.id, "coordinator", Some(cursor.clone()), 1, None, true).is_err());
        // A detached process may change the Ticket while the desktop or
        // headless inspector is reading it. The page must not combine a
        // previous attention total with a newly settled row or chat link.
        let reader = Store::open_read_only(&store.path).unwrap();
        let snapshot = reader.db.unchecked_transaction().unwrap();
        let prior_state: String = snapshot.query_row(
            "SELECT state FROM sa_tickets WHERE id=?1", [&ticket.id], |row| row.get(0),
        ).unwrap();
        assert_eq!(prior_state, "blocked");
        store.db.execute(
            "UPDATE sa_tickets SET state='queued' WHERE id=?1", [&ticket.id],
        ).unwrap();
        let pinned = page_in_snapshot(
            &reader, &team.id, "worker", None, 25, Some(&ticket.id), false,
        ).unwrap();
        assert_eq!(pinned.attention_demand_count, 1);
        assert_eq!(pinned.items[0].ticket_state, "blocked");
        snapshot.commit().unwrap();
        let fresh = page_for_demand(
            &reader, &team.id, "worker", None, 25, Some(&ticket.id),
        ).unwrap();
        assert_eq!(fresh.attention_demand_count, 0);
        assert_eq!(fresh.items[0].ticket_state, "queued");
        let resolved = page_filtered(&reader, &team.id, "worker", None, 1, Some(&ticket.id), true).unwrap();
        assert!(resolved.items.is_empty());
        assert_eq!(resolved.assignment_count, 0);
        assert_eq!(resolved.attention_demand_count, 0);
        assert!(reader.db.is_autocommit(), "Activity inspection must release its read snapshot");
        assert!(page_for_demand(
            &reader, &other.id, "other-worker", None, 25, Some(&ticket.id),
        ).is_err());
        assert!(reader.db.is_autocommit(), "Rejected reads must release their snapshot");
        drop(reader);
        store.db.execute(
            "UPDATE sa_tickets SET state='blocked' WHERE id=?1", [&ticket.id],
        ).unwrap();
        let stored_path = store.path.clone();
        drop(store);
        let reopened = Store::open(&stored_path).unwrap();
        let audit_before: i64 = reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit", [], |row| row.get(0),
        ).unwrap();
        let headless: serde_json::Value = serde_json::from_str(
            &superagent::list_headless_team_member_activity(
                &stored_path, &team.id, "worker", None, None, None,
            ).unwrap(),
        ).unwrap();
        assert_eq!(headless["pageLimit"], 100);
        assert_eq!(headless["observationalOnly"], true);
        assert_eq!(headless["recoveryPerformed"], false);
        assert_eq!(headless["providerDispatched"], false);
        assert_eq!(headless["items"][0]["ticketId"], ticket.id);
        assert!(!headless.to_string().contains("Private authorized work"));
        assert_eq!(headless["assignmentCount"], 1);
        assert_eq!(headless["demandCount"], 1);
        assert_eq!(headless["attentionDemandCount"], 1);
        let filtered: serde_json::Value = serde_json::from_str(
            &superagent::list_headless_team_member_activity(
                &stored_path, &team.id, "worker", None, None, Some(&ticket.id),
            ).unwrap(),
        ).unwrap();
        assert_eq!(filtered["demandId"], ticket.id);
        assert_eq!(filtered["items"], headless["items"]);
        assert_eq!(filtered["assignmentCount"], 1);
        let filtered_next: serde_json::Value = serde_json::from_str(
            &superagent::list_headless_team_member_activity(
                &stored_path, &team.id, "worker", Some(cursor.created_at),
                Some(&cursor.assignment_id), Some(&ticket.id),
            ).unwrap(),
        ).unwrap();
        assert!(filtered_next["items"].as_array().unwrap().is_empty());
        assert_eq!(filtered_next["assignmentCount"], 1);
        assert!(superagent::list_headless_team_member_activity(
            &stored_path, &other.id, "other-worker", None, None, Some(&ticket.id),
        ).is_err());
        assert!(superagent::list_headless_team_member_activity(
            &stored_path, &team.id, "coordinator", None, None, Some(&ticket.id),
        ).is_err());
        assert!(superagent::list_headless_team_member_activity(
            &stored_path, &team.id, "worker", None, None, Some("unknown-ticket"),
        ).is_err());
        let next: serde_json::Value = serde_json::from_str(
            &superagent::list_headless_team_member_activity(
                &stored_path, &team.id, "worker",
                Some(cursor.created_at), Some(&cursor.assignment_id), None,
            ).unwrap(),
        ).unwrap();
        assert!(next["items"].as_array().unwrap().is_empty());
        assert!(superagent::list_headless_team_member_activity(
            &stored_path, &other.id, "other-worker",
            Some(cursor.created_at), Some(&cursor.assignment_id), None,
        ).is_err());
        assert!(superagent::list_headless_team_member_activity(
            &stored_path, &team.id, "worker", Some(cursor.created_at), None, None,
        ).is_err());
        let audit_after: i64 = reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit", [], |row| row.get(0),
        ).unwrap();
        assert_eq!(audit_before, audit_after, "headless reads cannot append audit");
        let history = page(&reopened, &team.id, "worker", Some(cursor.clone()), 25)
            .unwrap();
        assert!(history.items.is_empty());
        assert_eq!(history.assignment_count, 1,
            "Counts must cover all native history even after the final cursor");
        assert_eq!(history.demand_count, 1);
        assert_eq!(history.attention_demand_count, 1,
            "Native attention totals must survive reopening SQLite");
        let reopened_attention = page_filtered(&reopened, &team.id, "worker", None, 1, None, true).unwrap();
        assert!(reopened_attention.attention_only);
        assert_eq!(reopened_attention.items[0].ticket_id, ticket.id);
        assert_eq!(reopened_attention.attention_demand_count, 1);
        assert!(page(&reopened, &other.id, "other-worker", Some(cursor), 25)
            .is_err(), "Isolation must survive SQLite reopening");
    }

    #[test]
    fn coordinator_history_uses_its_own_admitted_project_not_worker_project() {
        let path = std::env::temp_dir()
            .join(format!("sa-coordinator-chat-scope-{}.db", storage::id()));
        let mut store = Store::open(&path).unwrap();
        for project in ["lead-project", "worker-project"] {
            store.db.execute(
                "INSERT INTO projects(id,name,path) VALUES(?1,?1,?2)",
                params![project, format!("/tmp/sa-coordinator-chat-{project}")],
            ).unwrap();
        }
        for (bot, project) in [("lead", "lead-project"), ("worker", "worker-project")] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                params![bot, project, storage::now()],
            ).unwrap();
        }
        let team = superagent::create_configuration(&store, NewOrchestration {
            name: "Separate coordinator checkout".into(),
            coordinator_bot_id: "lead".into(), worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&team.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit_role(
            &mut store, &team.id, "Plan authorized work", "separate-coordinator-chat", false, true,
        ).unwrap();
        assert!(launched);
        let activity = page(&store, &team.id, "lead", None, 25).unwrap();
        let item = &activity.items[0];
        assert_eq!(item.role, "coordinator");
        assert!(item.chat_available, "A distinct admitted Coordinator checkout is valid");
        assert!(assignment_chat_link(
            &store, &team.id, &ticket.id, &item.assignment_id, "lead",
        ).is_ok());
        store.db.execute("UPDATE sessions SET project_id='worker-project' WHERE id=?1",
            [&item.session_id]).unwrap();
        assert!(!page(&store, &team.id, "lead", None, 25).unwrap().items[0].chat_available);
        assert!(assignment_chat_link(
            &store, &team.id, &ticket.id, &item.assignment_id, "lead",
        ).is_err(), "The Ticket's Worker project cannot replace its Coordinator's project");
    }

    #[test]
    fn assignment_chat_navigation_rechecks_original_thread_and_surviving_session() {
        let path = std::env::temp_dir()
            .join(format!("sa-chat-link-{}.db", storage::id()));
        let mut store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('chat-project','Disposable','/tmp/sa-chat-link')",
            [],
        ).unwrap();
        for bot in ["chat-lead", "chat-worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'chat-project','codex','default','plan',?2,?2)",
                params![bot, storage::now()],
            ).unwrap();
        }
        let create = |name: &str, store: &Store| {
            superagent::create_configuration(store, NewOrchestration {
                name: name.into(),
                coordinator_bot_id: "chat-lead".into(),
                worker_bot_id: "chat-worker".into(),
            }).unwrap()
        };
        let team = create("Chat Team", &store);
        let foreign = create("Other Chat Team", &store);
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1
             WHERE id=?1", [&team.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit(
            &mut store, &team.id, "Task-private chat", "chat-link", false,
        ).unwrap();
        assert!(launched);
        let activity = page(&store, &team.id, "chat-worker", None, 25).unwrap();
        let item = &activity.items[0];
        assert!(item.chat_available, "The original native thread is navigable");
        let link = assignment_chat_link(
            &store, &team.id, &ticket.id, &item.assignment_id, "chat-worker",
        ).unwrap();
        assert_eq!(link.session_id, item.session_id);
        assert_eq!(link.ticket_id, ticket.id);
        assert!(assignment_chat_link(
            &store, &foreign.id, &ticket.id, &item.assignment_id, "chat-worker",
        ).is_err(), "A shared bot cannot cross Team boundaries");
        assert!(assignment_chat_link(
            &store, &team.id, &ticket.id, &item.assignment_id, "chat-lead",
        ).is_err());
        assert!(assignment_chat_link(
            &store, &team.id, "wrong-ticket", &item.assignment_id, "chat-worker",
        ).is_err());
        let assignment_id = item.assignment_id.clone();
        let session_id = item.session_id.clone();
        // Detached inspection must not start recovery or interpret unobserved
        // native sessions as free work. Cross-Team access fails before log IO.
        let before = superagent::get_ticket(&store, &ticket.id).unwrap();
        let usage: serde_json::Value = serde_json::from_str(
            &inspect_headless_usage(&path, &team.id, Some(&ticket.id)).unwrap(),
        ).unwrap();
        assert_eq!(usage["ticketId"], ticket.id);
        assert_eq!(usage["ticketRevision"], before.revision);
        assert_eq!(usage["assignmentCount"], 1);
        assert_eq!(usage["observedAssignmentCount"], 0);
        assert!(usage["usage"].is_null());
        let team_usage: serde_json::Value = serde_json::from_str(
            &inspect_headless_usage(&path, &team.id, None).unwrap(),
        ).unwrap();
        assert_eq!(team_usage["demandCount"], 1);
        assert_eq!(team_usage["assignmentCount"], 1);
        assert_eq!(team_usage["observedAssignmentCount"], 0);
        assert!(team_usage["usage"].is_null());
        assert!(inspect_headless_usage(&path, &foreign.id, Some(&ticket.id)).is_err());
        assert!(inspect_headless_usage(&path, "missing-team", None).is_err());
        let attempt_usage: serde_json::Value = serde_json::from_str(
            &inspect_headless_usage_scoped(&path, &team.id, Some(&ticket.id), Some(&assignment_id)).unwrap(),
        ).unwrap();
        assert_eq!(attempt_usage["assignmentId"], assignment_id);
        assert_eq!(attempt_usage["ticketRevision"], before.revision);
        assert_eq!(attempt_usage["assignmentCount"], 1);
        assert_eq!(attempt_usage["observedAssignmentCount"], 0);
        assert!(attempt_usage["usage"].is_null(), "Missing native logs are unknown, not free work");
        assert!(inspect_headless_usage_scoped(&path, &foreign.id, Some(&ticket.id), Some(&assignment_id)).is_err());
        assert!(inspect_headless_usage_scoped(&path, &team.id, Some(&ticket.id), Some("wrong-attempt")).is_err());
        assert!(inspect_headless_usage_scoped(&path, &team.id, None, Some(&assignment_id)).is_err());
        let after = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(after.revision, before.revision);
        assert_eq!(after.state, before.state);
        let harness_id = "aaaa1111-b222-4c33-8d44-555566667777";
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(),
            AssignmentUsageScope::Unknown, "No provider logs are not zero usage");
        store.db.execute(
            "UPDATE sessions SET resume_id=?2 WHERE id=?1",
            params![&session_id, harness_id],
        ).unwrap();
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(),
            AssignmentUsageScope::Unknown, "An unrecorded resume ID cannot attribute logs");
        store.resume(&session_id, harness_id).unwrap();
        let expected_scope = AssignmentUsageScope::Bound {
            assignment_id: assignment_id.clone(),
            ticket_id: ticket.id.clone(),
            agent: crate::usage_ledger::Agent::Codex,
            links: vec![harness_id.into()],
        };
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(), expected_scope);
        let usage_snapshot = demand_usage_snapshot(&store, &team.id, &ticket.id).unwrap();
        assert_eq!(usage_snapshot.assignments.len(), 1);
        assert_eq!(usage_snapshot.assignments[0].2, expected_scope);
        let team_snapshot = team_usage_snapshot(&store, &team.id).unwrap();
        assert_eq!(team_snapshot.demands, vec![(ticket.id.clone(), usage_snapshot.revision)]);
        assert_eq!(team_snapshot.assignments, usage_snapshot.assignments);
        let foreign_snapshot = team_usage_snapshot(&store, &foreign.id).unwrap();
        assert!(foreign_snapshot.demands.is_empty());
        assert!(foreign_snapshot.assignments.is_empty(), "Shared bot does not expose foreign Team logs");
        assert!(team_usage_snapshot(&store, "missing-team").is_err());
        assert!(demand_usage_snapshot(&store, &foreign.id, &ticket.id).is_err(),
            "A shared bot cannot expose another Team's usage");
        store.db.execute(
            "INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at,resume_id)
             VALUES('ordinary-usage','chat-project','Ordinary','codex','default','plan','idle',0,0,?1)",
            [harness_id.to_uppercase()],
        ).unwrap();
        assert_eq!(assignment_usage_scope(&store, "ordinary-usage").unwrap(),
            AssignmentUsageScope::Ordinary);
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(),
            AssignmentUsageScope::Unknown, "A shared current resume ID is ambiguous");
        let ambiguous = demand_usage_snapshot(&store, &team.id, &ticket.id).unwrap();
        assert_ne!(usage_snapshot, ambiguous, "In-flight usage scan must become stale");
        assert_eq!(ambiguous.assignments[0].2, AssignmentUsageScope::Unknown);
        let ambiguous_team = team_usage_snapshot(&store, &team.id).unwrap();
        assert_ne!(team_snapshot, ambiguous_team);
        assert_eq!(ambiguous_team.assignments[0].2, AssignmentUsageScope::Unknown);
        store.db.execute(
            "UPDATE sessions SET resume_id=NULL WHERE id='ordinary-usage'", [],
        ).unwrap();
        store.db.execute(
            "INSERT INTO task_usage_links(session_id,harness_id,created_at)
             VALUES('ordinary-usage',?1,0)", [harness_id],
        ).unwrap();
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(),
            AssignmentUsageScope::Unknown, "A shared historical ID is ambiguous");
        store.db.execute("DELETE FROM sessions WHERE id='ordinary-usage'", []).unwrap();
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(), expected_scope);
        store.db.execute("UPDATE sessions SET provider='claude' WHERE id=?1", [&session_id]).unwrap();
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(),
            AssignmentUsageScope::Unknown, "Mutable provider cannot replace the frozen one");
        store.db.execute("UPDATE sessions SET provider='codex' WHERE id=?1", [&session_id]).unwrap();
        // The original thread can survive an unrelated project reassignment.
        // Neither chat navigation nor attribution may follow that new scope.
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('foreign-project','Foreign','/tmp/sa-chat-foreign')",
            [],
        ).unwrap();
        store.db.execute("UPDATE sessions SET project_id='foreign-project' WHERE id=?1",
            [&session_id]).unwrap();
        assert!(superagent::assignment_thread_current(&store, &session_id, &ticket.id).unwrap());
        let moved = page(&store, &team.id, "chat-worker", None, 25).unwrap();
        assert_eq!(moved.assignment_count, 1, "History must remain visible");
        assert!(!moved.items[0].chat_available, "A moved session is not a navigable task chat");
        assert!(assignment_chat_link(
            &store, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).is_err());
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(),
            AssignmentUsageScope::Unknown, "A foreign project cannot supply task usage");
        assert_ne!(demand_usage_snapshot(&store, &team.id, &ticket.id).unwrap(), usage_snapshot);
        assert_ne!(team_usage_snapshot(&store, &team.id).unwrap(), team_snapshot);
        store.db.execute("UPDATE sessions SET project_id='chat-project' WHERE id=?1",
            [&session_id]).unwrap();
        assert!(page(&store, &team.id, "chat-worker", None, 25).unwrap().items[0].chat_available);
        assert!(assignment_chat_link(
            &store, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).is_ok());
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(), expected_scope);
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, before.revision);
        // A separate host can remap a thread while navigation evidence is
        // being read. The pinned read sees one coherent identity; the next
        // fresh native request must deny the remapped thread.
        let reader = Store::open_read_only(&store.path).unwrap();
        let snapshot = reader.db.unchecked_transaction().unwrap();
        let pinned_session: String = snapshot.query_row(
            "SELECT session_id FROM sa_assignments WHERE id=?1",
            [&assignment_id], |row| row.get(0),
        ).unwrap();
        assert_eq!(pinned_session, session_id);
        store.db.execute(
            "UPDATE bot_threads SET external_id='unrelated-ticket' WHERE session_id=?1",
            [&session_id],
        ).unwrap();
        let pinned = assignment_chat_link_in_snapshot(
            &reader, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).unwrap();
        assert_eq!(pinned.session_id, session_id);
        snapshot.commit().unwrap();
        assert!(assignment_chat_link(
            &reader, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).is_err(), "Fresh navigation must reject a detached remap");
        assert!(reader.db.is_autocommit(), "Rejected navigation releases its snapshot");
        drop(reader);
        assert_eq!(assignment_usage_scope(&store, &session_id).unwrap(),
            AssignmentUsageScope::Unknown, "A remapped native thread cannot report usage");
        assert!(!page(&store, &team.id, "chat-worker", None, 25).unwrap()
            .items[0].chat_available);
        assert!(assignment_chat_link(
            &store, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).is_err(), "A remapped thread cannot open another conversation");
        store.db.execute(
            "UPDATE bot_threads SET external_id=?2 WHERE session_id=?1",
            params![&session_id, format!("{}:attempt:1", ticket.id)],
        ).unwrap();
        assert!(assignment_chat_link(
            &store, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).is_err(), "A fabricated retry alias is not native authority");
        store.db.execute(
            "UPDATE bot_threads SET external_id=?2 WHERE session_id=?1",
            params![&session_id, &ticket.id],
        ).unwrap();
        assert!(assignment_chat_link(
            &store, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).is_ok());
        drop(store);
        let reopened = Store::open(&path).unwrap();
        assert!(assignment_chat_link(
            &reopened, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).is_ok(), "Historical native identity survives restart");
        assert_eq!(assignment_usage_scope(&reopened, &session_id).unwrap(), expected_scope);
        let recovered_usage = demand_usage_snapshot(&reopened, &team.id, &ticket.id).unwrap();
        assert_eq!(recovered_usage.assignments, usage_snapshot.assignments,
            "Attribution identity survives reopening the database");
        assert_eq!(recovered_usage.revision, usage_snapshot.revision + 1,
            "Restart recovery interrupts the running Ticket and advances its revision");
        assert_ne!(recovered_usage, usage_snapshot,
            "A usage snapshot captured before restart must not remain current");
        let recovered_team = team_usage_snapshot(&reopened, &team.id).unwrap();
        assert_eq!(recovered_team.assignments, team_snapshot.assignments);
        assert_ne!(recovered_team, team_snapshot, "Restart invalidates a prior Team scan");
        // Historical Demands without attempts consume no log scan capacity.
        for index in 0..101 {
            reopened.db.execute(
                "INSERT INTO sa_tickets
                 (id,orchestration_id,request_key,objective,actor,source,project_id,
                  worker_bot_id,policy_revision,state,created_at,updated_at)
                 SELECT ?1,orchestration_id,?1,'Historical unassigned work',actor,source,project_id,
                        worker_bot_id,policy_revision,'blocked',created_at,updated_at
                 FROM sa_tickets WHERE id=?2",
                params![format!("historical-usage-{index}"), &ticket.id],
            ).unwrap();
        }
        let large_team = team_usage_snapshot(&reopened, &team.id).unwrap();
        assert_eq!(large_team.demand_count, 102);
        assert_eq!(large_team.demands, recovered_team.demands);
        assert_eq!(large_team.assignments, recovered_team.assignments);
        assert_ne!(large_team, recovered_team, "Total Demand count must invalidate stale observations");
        assert_eq!(team_usage_snapshot(&reopened, &foreign.id).unwrap().demand_count, 0);
        // Historical attempts whose local sessions have been removed still
        // contribute to the denominator, never to known observed usage.
        for attempt in 2..=101 {
            reopened.db.execute(
                "INSERT INTO sa_assignments
                 (id,ticket_id,bot_id,session_id,state,attempt,created_at,updated_at)
                 VALUES(?1,?2,'chat-worker',?3,'finished',?4,0,0)",
                params![format!("historical-attempt-{attempt}"), &ticket.id,
                    format!("removed-session-{attempt}"), attempt],
            ).unwrap();
        }
        let expanded = demand_usage_snapshot(&reopened, &team.id, &ticket.id).unwrap();
        assert_eq!(expanded.assignments.len(), 101);
        assert_eq!(expanded.assignments.iter().filter(|(_, _, scope)|
            matches!(scope, AssignmentUsageScope::Unknown)).count(), 100);
        let expanded_team = team_usage_snapshot(&reopened, &team.id).unwrap();
        assert_eq!(expanded_team.assignments, expanded.assignments);
        assert_ne!(expanded_team, large_team, "New historical attempts invalidate stale totals");
        assert!(team_usage_snapshot(&reopened, &foreign.id).unwrap().assignments.is_empty());
        reopened.db.execute(
            "WITH RECURSIVE seq(n) AS (
                VALUES(102) UNION ALL SELECT n+1 FROM seq WHERE n<1001
             )
             INSERT INTO sa_assignments
             (id,ticket_id,bot_id,session_id,state,attempt,created_at,updated_at)
             SELECT 'bounded-attempt-'||n,?1,'chat-worker','bounded-session-'||n,
                    'finished',n,0,0 FROM seq",
            [&ticket.id],
        ).unwrap();
        assert!(demand_usage_snapshot(&reopened, &team.id, &ticket.id).is_err());
        let scoped = demand_usage_snapshot_scoped(&reopened, &team.id, &ticket.id, Some(&assignment_id)).unwrap();
        assert_eq!(scoped.assignments.len(), 1, "Large Demand history does not block an exact attempt");
        assert_eq!(scoped.assignments[0].0, assignment_id);
        assert_eq!(scoped.assignments[0].2, expected_scope);
        let removed = demand_usage_snapshot_scoped(&reopened, &team.id, &ticket.id, Some("historical-attempt-2")).unwrap();
        assert_eq!(removed.assignments[0].2, AssignmentUsageScope::Unknown);
        assert!(team_usage_snapshot(&reopened, &team.id).is_err(),
            "Oversized history must not be presented as complete usage");
        let audit_before: i64 = reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit", [], |row| row.get(0),
        ).unwrap();
        reopened.db.execute("DELETE FROM sessions WHERE id=?1", [&session_id]).unwrap();
        assert!(assignment_chat_link(
            &reopened, &team.id, &ticket.id, &assignment_id, "chat-worker",
        ).is_err(), "A removed session is not a navigable historical chat");
        assert_eq!(assignment_usage_scope(&reopened, &session_id).unwrap(),
            AssignmentUsageScope::Unknown);
        assert!(!page(&reopened, &team.id, "chat-worker", None, 25).unwrap()
            .items[0].chat_available);
        let audit_after: i64 = reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit", [], |row| row.get(0),
        ).unwrap();
        assert_eq!(audit_before, audit_after, "Chat inspection is read-only");
    }
}
