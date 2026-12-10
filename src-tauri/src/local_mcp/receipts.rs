use super::{decide_receipt, ReceiptDecision};
use crate::storage::{self, Project, Session, Store};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

type Result<T> = std::result::Result<T, String>;

pub const CAPABILITIES: [&str; 7] = [
    "read",
    "manageProjects",
    "createTasks",
    "configureTasks",
    "submitTurns",
    "cancelTasks",
    "teams",
];

#[derive(Clone, Debug, PartialEq)]
pub enum ReceiptClaim {
    New,
    Replay(Value),
    Pending,
    Conflict,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub client_id: String,
    pub identity: String,
    pub state: &'static str,
    pub project_scope: &'static str,
    pub capabilities: Vec<String>,
    pub project_ids: Vec<String>,
    pub last_seen: i64,
}

pub fn payload_hash(payload: &Value) -> Result<String> {
    let bytes = serde_json::to_vec(payload).map_err(|error| error.to_string())?;
    Ok(hex(&Sha256::digest(bytes)))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    result
}

pub(super) fn require_active_pairing(store: &Store, client_id: &str) -> Result<()> {
    if !super::pairing::store::is_active(&store.db, client_id)
        .map_err(|_| "Local MCP pairing state unavailable.")?
    {
        return Err("client_not_granted: an active owner pairing is required.".into());
    }
    Ok(())
}

pub fn clients(store: &Store) -> Result<Vec<Client>> {
    let mut statement = store.db.prepare("SELECT id,display_name,granted,global_scope,last_seen FROM local_mcp_clients ORDER BY display_name COLLATE NOCASE,id")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut result = Vec::new();
    for row in rows {
        let (client_id, display_name, granted, global_scope, last_seen) =
            row.map_err(|error| error.to_string())?;
        let capabilities = client_capabilities(store, &client_id)?;
        let project_ids = client_projects(store, &client_id)?;
        result.push(Client {
            client_id,
            identity: display_name,
            state: if granted { "granted" } else { "pending" },
            project_scope: if granted && global_scope {
                "all_projects"
            } else if granted {
                "legacy_projects"
            } else {
                "none"
            },
            capabilities,
            project_ids,
            last_seen,
        });
    }
    Ok(result)
}

pub fn registered_projects(store: &Store) -> Result<Vec<Project>> {
    store.projects()
}

pub fn projects_for_client(store: &Store, client_id: &str) -> Result<Vec<Project>> {
    let global_scope: bool = store
        .db
        .query_row(
            "SELECT global_scope FROM local_mcp_clients WHERE id=?1 AND granted=1",
            [client_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?
        .unwrap_or(false);
    if global_scope {
        return store.projects();
    }
    let mut projects = Vec::new();
    for project_id in client_projects(store, client_id)? {
        if let Ok(project) = store.project(&project_id) {
            projects.push(project);
        }
    }
    Ok(projects)
}

fn client_capabilities(store: &Store, client_id: &str) -> Result<Vec<String>> {
    let mut statement = store.db.prepare("SELECT capability FROM local_mcp_client_capabilities WHERE client_id=?1 ORDER BY capability")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([client_id], |row| row.get(0))
        .map_err(|error| error.to_string())?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

fn client_projects(store: &Store, client_id: &str) -> Result<Vec<String>> {
    let mut statement = store.db.prepare("SELECT project_id FROM local_mcp_client_projects WHERE client_id=?1 ORDER BY project_id")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([client_id], |row| row.get(0))
        .map_err(|error| error.to_string())?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub fn grant_client(
    store: &Store,
    client_id: &str,
    capabilities: &[String],
    _project_ids: &[String],
) -> Result<()> {
    require_active_pairing(store, client_id)?;
    if !_project_ids.is_empty() {
        return Err("This preview does not support changing project-scoped grants.".into());
    }
    let mut unique_capabilities = capabilities.to_vec();
    unique_capabilities.sort();
    unique_capabilities.dedup();
    if unique_capabilities
        .iter()
        .any(|capability| !CAPABILITIES.contains(&capability.as_str()))
    {
        return Err("The grant contains an unsupported capability.".into());
    }
    let transaction = store
        .db
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",
            [client_id],
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "DELETE FROM local_mcp_client_capabilities WHERE client_id=?1",
            [client_id],
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "DELETE FROM local_mcp_client_projects WHERE client_id=?1",
            [client_id],
        )
        .map_err(|error| error.to_string())?;
    for capability in unique_capabilities {
        transaction
            .execute(
                "INSERT INTO local_mcp_client_capabilities(client_id,capability) VALUES(?1,?2)",
                params![client_id, capability],
            )
            .map_err(|error| error.to_string())?;
    }
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(())
}

pub fn revoke_client(store: &Store, client_id: &str) -> Result<()> {
    let mut transaction = store
        .db
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;
    super::pairing::store::revoke(&mut transaction, client_id)
        .map_err(|error| error.to_string())?;
    let changed = transaction.execute(
        "UPDATE local_mcp_clients SET granted=0,global_scope=0 WHERE id=?1",
        [client_id],
    ).map_err(|error| error.to_string())?;
    if changed == 0 {
        return Err("The local MCP client was not found.".into());
    }
    transaction
        .execute(
            "DELETE FROM local_mcp_client_capabilities WHERE client_id=?1",
            [client_id],
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "DELETE FROM local_mcp_client_projects WHERE client_id=?1",
            [client_id],
        )
        .map_err(|error| error.to_string())?;
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(())
}

pub fn authorize(
    store: &Store,
    client_id: &str,
    capability: &str,
    project_id: Option<&str>,
    require_full: bool,
) -> Result<()> {
    require_active_pairing(store, client_id)?;
    let grant = store
        .db
        .query_row(
            "SELECT granted,global_scope FROM local_mcp_clients WHERE id=?1",
            [client_id],
            |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
        )
        .optional()
        .map_err(|error| error.to_string())?
        .unwrap_or((false, false));
    if !grant.0 {
        return Err(
            "client_not_granted: this Windows host client needs an owner grant in PandaCode."
                .into(),
        );
    }
    let requested = match capability {
        "createTask" => "createTasks",
        "submitTurn" => "submitTurns",
        "cancelTask" => "cancelTasks",
        "createProject" | "registerProject" => "manageProjects",
        other => other,
    };
    if require_full {
        return Err("full_access_denied: Full Access tasks are not available through local MCP; choose a native approval mode.".into());
    }
    if requested == "manageProjects" && project_id.is_none() && !grant.1 {
        return Err("app_scope_required: review and save this client's grant to enable app-wide project management.".into());
    }
    let allowed: bool = if capability == "read" {
        store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_mcp_client_capabilities WHERE client_id=?1 AND capability<>'fullAccess')",
            [client_id],
            |row| row.get(0),
        )
    } else {
        store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_mcp_client_capabilities WHERE client_id=?1 AND capability=?2)",
            params![client_id, requested],
            |row| row.get(0),
        )
    }
    .map_err(|error| error.to_string())?;
    if !allowed {
        return Err(format!(
            "capability_required: grant {capability} to this Windows host client."
        ));
    }
    if let Some(project_id) = project_id {
        store.project(project_id)?;
        if !grant.1 {
            let allowed: bool = store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM local_mcp_client_projects WHERE client_id=?1 AND project_id=?2)",
                params![client_id, project_id],
                |row| row.get(0),
            ).map_err(|error| error.to_string())?;
            if !allowed {
                return Err("project_not_granted: this legacy grant is limited to its saved project scope; review and save an app-wide grant to widen access.".into());
            }
        }
    }
    Ok(())
}

pub fn authorize_project_task(
    store: &Store,
    client_id: &str,
    task_id: &str,
    capability: &str,
    require_full: bool,
) -> Result<Session> {
    authorize(store, client_id, capability, None, require_full)?;
    let task = store.session(task_id)?;
    let full_mode_write = task.mode == "full"
        && matches!(capability, "configureTasks" | "submitTurn");
    authorize(
        store,
        client_id,
        capability,
        Some(&task.project_id),
        require_full || full_mode_write,
    )?;
    if matches!(capability, "configureTasks" | "submitTurn" | "cancelTask") {
        let owner: Option<String> = store
            .db
            .query_row(
                "SELECT client_id FROM local_mcp_tasks WHERE session_id=?1",
                [task_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        if owner.as_deref() != Some(client_id) {
            return Err("task_not_owned: this client may only operate tasks it created.".into());
        }
    }
    Ok(task)
}

pub fn authorize_task_start(store: &Store, session_id: &str, capability: &str) -> Result<()> {
    let origin: Option<(String, String, String)> = store.db.query_row(
        "WITH RECURSIVE lineage(session_id) AS (
            SELECT ?1 UNION
            SELECT workers.parent_session_id FROM architect_workers workers JOIN lineage ON workers.session_id=lineage.session_id
         )
         SELECT tasks.client_id,root.project_id,root.mode
         FROM lineage JOIN local_mcp_tasks tasks ON tasks.session_id=lineage.session_id
         JOIN sessions root ON root.id=tasks.session_id LIMIT 1",
        [session_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|error| error.to_string())?;
    let Some((client_id, project_id, mode)) = origin else {
        return Ok(());
    };
    if !crate::feature_controls::get().local_mcp_enabled {
        return Err("service_disabled: local MCP was switched off before this task could start.".into());
    }
    authorize(
        store,
        &client_id,
        capability,
        Some(&project_id),
        mode == "full",
    )
}

fn local_mcp_root(store: &Store, session_id: &str) -> Result<Option<String>> {
    store
        .db
        .query_row(
            "WITH RECURSIVE lineage(session_id) AS (
                SELECT ?1 UNION
                SELECT workers.parent_session_id FROM architect_workers workers JOIN lineage ON workers.session_id=lineage.session_id
             )
             SELECT tasks.session_id FROM lineage JOIN local_mcp_tasks tasks ON tasks.session_id=lineage.session_id LIMIT 1",
            [session_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())
}

fn workspace_key(store: &Store, session_id: &str) -> Result<String> {
    let task = store.session(session_id)?;
    let path = store.workspace_root(&task.project_id, Some(session_id))?;
    Ok(path.to_string_lossy().replace('/', "\\").to_lowercase())
}

/// Keep every run, including native runs started after an MCP run, out of an
/// MCP task's live checkout. MCP roots are also globally bounded to four runs.
pub fn guard_workspace_admission(
    store: &Store,
    session_id: &str,
    running_sessions: &[String],
) -> Result<()> {
    let current_root = local_mcp_root(store, session_id)?;
    let current_workspace = workspace_key(store, current_root.as_deref().unwrap_or(session_id))?;
    let active_mcp = live_task_ids_all(store)?;
    let mut active_roots = HashSet::new();
    for active_id in active_mcp.iter().chain(running_sessions) {
        if let Some(root) = local_mcp_root(store, active_id)? {
            active_roots.insert(root);
        }
    }
    let current_is_live = current_root
        .as_deref()
        .is_some_and(|root| active_roots.contains(root));
    let projected_mcp_count = active_roots.len() + if current_is_live { 0 } else { 1 };
    if current_root.is_some() && projected_mcp_count > 4 {
        return Err("work_limit: at most four local MCP tasks may run at once; wait for one to finish.".into());
    }

    let mut checked = HashSet::new();
    for active_id in active_mcp.iter().chain(running_sessions) {
        if active_id == session_id || !checked.insert(active_id.as_str()) {
            continue;
        }
        let active_root = local_mcp_root(store, active_id)?;
        if current_root.is_none() && active_root.is_none() {
            continue;
        }
        if current_root.is_some() && current_root == active_root {
            continue;
        }
        let active_workspace = workspace_key(store, active_root.as_deref().unwrap_or(active_id))?;
        if current_workspace == active_workspace {
            return Err("workspace_busy: another task is active in this checkout; wait for it to finish or attach the pending task to a native worktree.".into());
        }
    }
    Ok(())
}

pub fn authorize_task_configuration(
    store: &Store,
    session_id: &str,
    project_id: &str,
    mode: &str,
) -> Result<()> {
    let client_id: Option<String> = store
        .db
        .query_row(
            "SELECT client_id FROM local_mcp_tasks WHERE session_id=?1",
            [session_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    if let Some(client_id) = client_id {
        authorize(
            store,
            &client_id,
            "configureTasks",
            Some(project_id),
            mode == "full",
        )?;
    }
    Ok(())
}

pub fn task_for_client(
    store: &Store,
    client_id: &str,
    task_id: &str,
    capability: &str,
) -> Result<Session> {
    authorize_project_task(store, client_id, task_id, capability, false)
}

pub fn claim(
    store: &Store,
    client_id: &str,
    operation: &str,
    key: &str,
    payload_hash: &str,
) -> Result<ReceiptClaim> {
    let transaction = store
        .db
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;
    let claim = claim_in(&transaction, client_id, operation, key, payload_hash)?;
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(claim)
}

pub fn claim_in(
    transaction: &Transaction<'_>,
    client_id: &str,
    operation: &str,
    key: &str,
    payload_hash: &str,
) -> Result<ReceiptClaim> {
    let row: Option<(String, String, Option<String>)> = transaction.query_row(
        "SELECT payload_hash,state,result FROM local_mcp_receipts WHERE client_id=?1 AND operation=?2 AND receipt_key=?3",
        params![client_id, operation, key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|error| error.to_string())?;
    match decide_receipt(
        payload_hash,
        row.as_ref()
            .map(|(hash, state, result)| (hash.as_str(), state.as_str(), result.as_deref())),
    )? {
        ReceiptDecision::Replay(result) => return Ok(ReceiptClaim::Replay(result)),
        ReceiptDecision::Pending => return Ok(ReceiptClaim::Pending),
        ReceiptDecision::Conflict => return Ok(ReceiptClaim::Conflict),
        ReceiptDecision::Claim => {}
    }
    let now = storage::now();
    transaction.execute("INSERT INTO local_mcp_receipts(client_id,operation,receipt_key,payload_hash,state,result,created_at,updated_at) VALUES(?1,?2,?3,?4,'pending',NULL,?5,?5)", params![client_id, operation, key, payload_hash, now]).map_err(|error| error.to_string())?;
    Ok(ReceiptClaim::New)
}

pub fn complete(
    store: &Store,
    client_id: &str,
    operation: &str,
    key: &str,
    result: &Value,
) -> Result<()> {
    let transaction = store
        .db
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;
    complete_in(&transaction, client_id, operation, key, result)?;
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(())
}

pub fn abandon(
    store: &Store,
    client_id: &str,
    operation: &str,
    key: &str,
    payload_hash: &str,
) -> Result<()> {
    store.db.execute("DELETE FROM local_mcp_receipts WHERE client_id=?1 AND operation=?2 AND receipt_key=?3 AND payload_hash=?4 AND state='pending'", params![client_id, operation, key, payload_hash])
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn complete_in(
    transaction: &Transaction<'_>,
    client_id: &str,
    operation: &str,
    key: &str,
    result: &Value,
) -> Result<()> {
    let result = serde_json::to_string(result).map_err(|error| error.to_string())?;
    let changed = transaction.execute("UPDATE local_mcp_receipts SET state='complete',result=?4,updated_at=?5 WHERE client_id=?1 AND operation=?2 AND receipt_key=?3 AND state='pending'", params![client_id, operation, key, result, storage::now()]).map_err(|error| error.to_string())?;
    if changed != 1 {
        return Err("The durable receipt could not be completed.".into());
    }
    Ok(())
}

pub fn live_task_ids(store: &Store, client_id: &str) -> Result<Vec<String>> {
    let mut statement = store.db.prepare("SELECT sessions.id FROM local_mcp_tasks tasks JOIN sessions ON sessions.id=tasks.session_id WHERE tasks.client_id=?1 AND sessions.status IN ('running','waiting') ORDER BY sessions.id")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([client_id], |row| row.get(0))
        .map_err(|error| error.to_string())?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub fn live_task_ids_all(store: &Store) -> Result<Vec<String>> {
    let mut statement = store.db.prepare("SELECT sessions.id FROM local_mcp_tasks tasks JOIN sessions ON sessions.id=tasks.session_id WHERE sessions.status IN ('running','waiting') ORDER BY sessions.id")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| row.get(0))
        .map_err(|error| error.to_string())?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}
