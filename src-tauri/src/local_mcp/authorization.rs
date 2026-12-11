//! Shared authorization for desktop MCP operations and task settings.
//! Recheck the current pairing and durable grant before accessing a project.

use rusqlite::{params, Connection, OptionalExtension};

type Result<T> = std::result::Result<T, String>;

pub(super) fn require_active_pairing(db: &Connection, client_id: &str) -> Result<()> {
    if !super::pairing::store::is_active(db, client_id)
        .map_err(|_| "Local MCP pairing state unavailable.")?
    {
        return Err("client_not_granted: an active owner pairing is required.".into());
    }
    Ok(())
}

pub(super) fn authorize(
    db: &Connection,
    client_id: &str,
    capability: &str,
    project_id: Option<&str>,
    require_full: bool,
) -> Result<()> {
    require_active_pairing(db, client_id)?;
    let grant = db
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
        let full_granted: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_mcp_client_capabilities WHERE client_id=?1 AND capability='fullAccess')",
            [client_id],
            |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        if !full_granted {
            return Err("full_access_denied: the owner must explicitly grant Full Access to this paired client.".into());
        }
    }
    if requested == "manageProjects" && project_id.is_none() && !grant.1 {
        return Err("app_scope_required: review and save this client's grant to enable app-wide project management.".into());
    }
    let allowed: bool = if capability == "read" {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_mcp_client_capabilities WHERE client_id=?1 AND capability<>'fullAccess')",
            [client_id],
            |row| row.get(0),
        )
    } else {
        db.query_row(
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
        if !grant.1 {
            let allowed: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM local_mcp_client_projects WHERE client_id=?1 AND project_id=?2)",
                params![client_id, project_id],
                |row| row.get(0),
            ).map_err(|error| error.to_string())?;
            if !allowed {
                return Err("project_not_granted: this client is not granted access to the requested project.".into());
            }
        }
    }
    Ok(())
}

// Only advertise native Full Access combinations whose harness launch path
// implements the mode explicitly. Other providers remain available in their
// supported approval modes; a future provider adapter must prove its semantics.
pub(crate) fn validate_full_access_provider(provider: &str, mode: &str) -> Result<()> {
    if mode == "full" && !matches!(provider, "codex" | "claude" | "glm" | "mimo") {
        return Err("full_access_denied: this harness has no verified native Full Access mapping for local MCP.".into());
    }
    Ok(())
}

/// External worker writes share native Team admission and never inherit a lead's
/// authority solely because the client supplied a worker or task ID.
pub(crate) fn authorize_team_action(db: &Connection, client_id: &str, task_id: &str, cancel: bool) -> Result<()> {
    let capability = if cancel { "cancelTask" } else { "submitTurn" };
    authorize(db, client_id, capability, None, false)?;
    let owned: Option<(String, String, String)> = db.query_row(
        "SELECT s.project_id,s.mode,s.provider FROM sessions s JOIN local_mcp_tasks t ON t.session_id=s.id
         WHERE s.id=?1 AND t.client_id=?2", params![task_id,client_id],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ).optional().map_err(|error| error.to_string())?;
    let (project, mode, provider) = owned.ok_or("task_not_owned: worker operations require a task owned by this client.")?;
    let full = !cancel && mode == "full";
    authorize(db, client_id, capability, Some(&project), full)?;
    authorize(db, client_id, "teams", Some(&project), full)?;
    if !cancel { validate_full_access_provider(&provider, &mode)?; }
    Ok(())
}
