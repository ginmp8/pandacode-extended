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

/// Refuse a permission mode the actual provider cannot execute as requested.
pub(crate) fn validate_mcp_provider_mode(provider: &str, mode: &str) -> Result<()> {
    if !crate::storage::valid_permission_mode(mode) {
        return Err("invalid_arguments: mode is not a supported native permission mode.".into());
    }
    validate_full_access_provider(provider, mode)?;
    crate::providers::review_supported(provider, mode).map_err(|_| {
        "invalid_arguments: review mode is only supported by Claude Code, GLM and MiMo; this provider uses a different native approval contract.".to_owned()
    })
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
    if !cancel { validate_mcp_provider_mode(&provider, &mode)?; }
    Ok(())
}

/// Resume only a local root owned by this still-paired client. A durable
/// receipt does not replace current project, Team and Full Access grants.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn authorize_resume_team(db: &Connection, client: &str, task: &str) -> Result<()> {
    authorize(db, client, "submitTurn", None, false)?;
    let owned: Option<(String, String, String)> = db.query_row(
        "SELECT s.project_id,s.mode,s.provider FROM sessions s
         JOIN local_mcp_tasks t ON t.session_id=s.id
         WHERE s.id=?1 AND t.client_id=?2 AND t.project_id=s.project_id
           AND s.remote_device IS NULL AND s.cloud IS NULL AND s.archived=0 AND s.draft=0",
        params![task,client], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
    ).optional().map_err(|e|e.to_string())?;
    let (project,mode,provider) = owned.ok_or("task_not_owned: Team recovery requires a client-owned local root task.")?;
    authorize(db, client, "submitTurn", Some(&project), mode == "full")?;
    authorize(db, client, "teams", Some(&project), mode == "full")?;
    validate_mcp_provider_mode(&provider, &mode)?;
    Ok(())
}

/// Admission for live steering. The current paired owner, project, native run
/// and grants must still match; a previous receipt or prompt cannot authorize
/// an instruction to a replacement run, another task, or a worker session.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn authorize_steer(db: &Connection, client: &str, task: &str, run: &str) -> Result<()> {
    authorize(db,client,"submitTurn",None,false)?;
    let owned: Option<(String,String,String)> = db.query_row(
        "SELECT s.project_id,s.mode,s.provider FROM sessions s
         JOIN local_mcp_tasks t ON t.session_id=s.id
         WHERE s.id=?1 AND t.client_id=?2 AND t.project_id=s.project_id
           AND s.remote_device IS NULL AND s.cloud IS NULL AND s.archived=0 AND s.draft=0",
        params![task,client], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
    ).optional().map_err(|e|e.to_string())?;
    let (project,mode,provider) = owned.ok_or("task_not_owned: steering requires a client-owned local root task.")?;
    authorize(db,client,"submitTurn",Some(&project),mode=="full")?;
    validate_mcp_provider_mode(&provider,&mode)?;
    let team: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM architect_teams WHERE session_id=?1)",[task],|row|row.get(0))
        .map_err(|e|e.to_string())?;
    if team { authorize(db,client,"teams",Some(&project),mode=="full")?; }
    let active: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_mcp_runs r JOIN sessions s ON s.id=r.session_id
         WHERE r.run_id=?1 AND r.task_id=?2 AND r.session_id=?2 AND r.worker_id IS NULL
           AND r.dispatched_at IS NOT NULL AND r.outcome IS NULL AND s.status='running' AND s.stop_requested=0)",
        params![run,task], |row|row.get(0)
    ).map_err(|e|e.to_string())?;
    if !active {return Err("task_not_running: the exact native execution is no longer steerable.".into());}
    Ok(())
}

#[cfg(test)]
mod steer_tests {
    use super::*;
    use crate::storage::Store;

    #[test]
    fn steering_is_bound_to_client_full_grant_and_live_root_run() {
        let mut store=Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client,_) = super::super::pairing::store::issue_pending(&mut store.db,"Owner",1).unwrap();
        let (other,_) = super::super::pairing::store::issue_pending(&mut store.db,"Other",2).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        for id in [&client,&other] {
            store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[id]).unwrap();
            store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'submitTurns')",[id]).unwrap();
        }
        let task=store.create_session("p","codex","model","full").unwrap();
        store.db.execute("UPDATE sessions SET draft=0,status='running' WHERE id=?1",[&task.id]).unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
        store.db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,saver_context_bytes,saver_context_present,prepared_at,dispatched_at)
            VALUES('run',?1,?1,1,'codex','model','full',0,0,1,2)",[&task.id]).unwrap();
        assert!(authorize_steer(&store.db,&client,&task.id,"run").is_err());
        store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'fullAccess')",[&client]).unwrap();
        assert!(authorize_steer(&store.db,&client,&task.id,"run").is_ok());
        assert!(authorize_steer(&store.db,&client,&task.id,"old-run").is_err());
        assert!(authorize_steer(&store.db,&other,&task.id,"run").is_err());
        store.db.execute("UPDATE sessions SET status='waiting' WHERE id=?1",[&task.id]).unwrap();
        assert!(authorize_steer(&store.db,&client,&task.id,"run").is_err());
        store.db.execute("UPDATE sessions SET status='running' WHERE id=?1",[&task.id]).unwrap();
        store.db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1",[&client]).unwrap();
        assert!(authorize_steer(&store.db,&client,&task.id,"run").is_err());
    }
}
