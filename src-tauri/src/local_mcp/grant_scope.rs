//! Typed project scope for grants made by the desktop owner, not MCP clients.
use super::authorization::require_active_pairing;
use rusqlite::{params, Connection};
use serde::Deserialize;

type Result<T> = std::result::Result<T, String>;

const CAPABILITIES: &[&str] = &[
    "read",
    "manageProjects",
    "createTasks",
    "configureTasks",
    "submitTurns",
    "cancelTasks",
    "teams",
    "fullAccess",
    "commitTasks",
    "pushTasks",
    "draftPullRequests",
];

#[derive(Deserialize)]
#[serde(tag = "projectScope", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum OwnerProjectScope {
    AllProjects {},
    SelectedProjects {
        #[serde(rename = "projectIds")]
        project_ids: Vec<String>,
    },
}

impl OwnerProjectScope {
    pub(super) fn removes_projects(&self, previous_global: bool, previous_ids: &[String]) -> bool {
        match self {
            Self::AllProjects {} => false,
            Self::SelectedProjects { project_ids } => {
                previous_global || previous_ids.iter().any(|id| !project_ids.contains(id))
            }
        }
    }

    fn project_ids(&self) -> Option<&[String]> {
        match self {
            Self::AllProjects {} => None,
            Self::SelectedProjects { project_ids } => Some(project_ids),
        }
    }
}

pub(super) fn replace(
    db: &Connection,
    client_id: &str,
    capabilities: &[String],
    scope: &OwnerProjectScope,
) -> Result<()> {
    let mut capabilities = capabilities.iter().map(String::as_str).collect::<Vec<_>>();
    capabilities.sort_unstable();
    capabilities.dedup();
    if capabilities.is_empty() || capabilities.iter().any(|cap| !CAPABILITIES.contains(cap)) {
        return Err("Choose at least one supported local MCP capability.".into());
    }

    let mut projects = scope
        .project_ids()
        .map(|ids| ids.iter().map(String::as_str).collect::<Vec<_>>());
    if let Some(ids) = &mut projects {
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Err("Choose at least one project for a selected-project grant.".into());
        }
        if capabilities.contains(&"manageProjects") {
            return Err("Creating or registering projects requires an explicit all-projects grant.".into());
        }
    }

    let tx = db.unchecked_transaction().map_err(|error| error.to_string())?;
    require_active_pairing(&tx, client_id)?;
    if let Some(ids) = &projects {
        for id in ids {
            let exists: bool = tx
                .query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)", [id], |row| {
                    row.get(0)
                })
                .map_err(|error| error.to_string())?;
            if !exists {
                return Err("At least one selected project is no longer registered.".into());
            }
        }
    }

    tx.execute(
        "UPDATE local_mcp_clients SET granted=1,global_scope=?2 WHERE id=?1",
        params![client_id, projects.is_none()],
    )
    .map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM local_mcp_client_capabilities WHERE client_id=?1", [client_id])
        .map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM local_mcp_client_projects WHERE client_id=?1", [client_id])
        .map_err(|error| error.to_string())?;
    for capability in capabilities {
        tx.execute(
            "INSERT INTO local_mcp_client_capabilities(client_id,capability) VALUES(?1,?2)",
            params![client_id, capability],
        )
        .map_err(|error| error.to_string())?;
    }
    for id in projects.into_iter().flatten() {
        tx.execute(
            "INSERT INTO local_mcp_client_projects(client_id,project_id) VALUES(?1,?2)",
            params![client_id, id],
        )
        .map_err(|error| error.to_string())?;
    }
    tx.commit().map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "grant_scope_tests.rs"]
mod tests;
