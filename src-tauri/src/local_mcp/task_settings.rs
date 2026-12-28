//! Typed task settings for the desktop's local MCP service.
//!
//! This module owns the native session-record fields. The service routes
//! worktrees, Token Saver, Team, and Council changes through their existing
//! owners instead of rewriting those owners' state here.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use super::task_contract::{validate_arguments, MODES, PROVIDERS};
#[cfg(test)]
use super::task_contract::tool_catalog;

type Result<T> = std::result::Result<T, String>;

const ATTACHMENTS_UNSUPPORTED: &str = "Attachments are per-turn context. Use submit_turn with bounded inline image attachments; host file paths and existing capture IDs are not accepted.";
const TOKEN_SAVER_UNSUPPORTED: &str = "Token Saver settings are stored in per-thread webview localStorage, not native task storage; the local MCP service has no native persistence seam for them.";
const TEAM_UNSUPPORTED: &str = "Team changes must go through architect setup and its scheduler transition; task_settings cannot safely rewrite architect_teams directly.";
const COUNCIL_UNSUPPORTED: &str = "Council changes must go through the native Council state transition and scheduler; task_settings cannot safely rewrite an architect snapshot directly.";
const PROFILE_SNAPSHOT_DOMAIN: &[u8] = b"PandaCode local MCP Team profiles snapshot\0v1";
const PROFILE_SNAPSHOT_SCAN_BUDGET: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TaskRow {
    id: String,
    project_id: String,
    provider: String,
    model: String,
    reasoning_effort: Option<String>,
    mode: String,
    status: String,
    task_stage: String,
    archived: bool,
    draft: bool,
    worktree_path: Option<String>,
    worktree_branch: Option<String>,
    resume_id: Option<String>,
    updated_at: i64,
}

fn task(db: &Connection, task_id: &str) -> Result<TaskRow> {
    db.query_row(
        "SELECT id,project_id,provider,model,reasoning_effort,mode,status,task_stage,archived,draft,worktree_path,worktree_branch,resume_id,updated_at FROM sessions WHERE id=?1",
        [task_id],
        |row| Ok(TaskRow {
            id: row.get(0)?,
            project_id: row.get(1)?,
            provider: row.get(2)?,
            model: row.get(3)?,
            reasoning_effort: row.get(4)?,
            mode: row.get(5)?,
            status: row.get(6)?,
            task_stage: row.get(7)?,
            archived: row.get(8)?,
            draft: row.get(9)?,
            worktree_path: row.get(10)?,
            worktree_branch: row.get(11)?,
            resume_id: row.get(12)?,
            updated_at: row.get(13)?,
        }),
    )
    .optional()
    .map_err(|error| error.to_string())?
    .ok_or_else(|| "task_not_owned: this client cannot read the requested task.".into())
}

fn authorize(
    db: &Connection,
    client_id: &str,
    capability: &str,
    project_id: &str,
    require_full: bool,
) -> Result<()> {
    super::authorization::authorize(db, client_id, capability, Some(project_id), require_full)
}

fn owns_task(db: &Connection, client_id: &str, task_id: &str) -> Result<()> {
    let owner: Option<String> = db
        .query_row(
            "SELECT client_id FROM local_mcp_tasks WHERE session_id=?1",
            [task_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    if owner.as_deref() != Some(client_id) {
        return Err("task_not_owned: this client may configure only tasks it created.".into());
    }
    Ok(())
}

pub(crate) fn execute(db: &Connection, client_id: &str, name: &str, args: &Value) -> Result<Value> {
    validate_arguments(name, args)?;
    match name {
        "get_task_settings" => get_task_settings(db, client_id, args),
        "configure_task" => configure_task(db, client_id, args, None),
        _ => Err(
            "unsupported_tool: this local MCP task-settings operation is not implemented.".into(),
        ),
    }
}

/// Return only the saved model/profile metadata needed to choose a Team.
pub(crate) fn profile_page(store: &crate::storage::Store, client_id: &str, args: &Value) -> Result<Value> {
    super::protocol::validate_arguments("list_team_profiles", args)?;
    let project_id = args["project_id"].as_str().expect("schema requires project_id");
    authorize(&store.db, client_id, "read", project_id, false)?;
    authorize(&store.db, client_id, "teams", project_id, false)?;
    store.project(project_id)?;
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(4) as usize;
    let library = crate::architect::profiles::read(store)?;
    let mut profiles = library.profiles.iter().collect::<Vec<_>>();
    profiles.sort_by(|left, right| left.id.cmp(&right.id));
    let snapshot = args.get("snapshot").and_then(Value::as_bool).unwrap_or(false)
        || args.get("snapshot_revision").is_some();
    let revision = if snapshot {
        if profiles.len() > PROFILE_SNAPSHOT_SCAN_BUDGET {
            return Err(format!("snapshot_scan_limit: Saved Team profile snapshot exceeds the {PROFILE_SNAPSHOT_SCAN_BUDGET}-profile scan limit; narrow the library before retrying."));
        }
        let mut hasher = Sha256::new();
        hasher.update(PROFILE_SNAPSHOT_DOMAIN);
        hash_snapshot_field(&mut hasher, project_id.as_bytes());
        hash_snapshot_field(&mut hasher, client_id.as_bytes());
        hasher.update((profiles.len() as u64).to_be_bytes());
        for profile in &profiles {
            let visible = profile_projection(profile, library.active_profile_id.as_deref());
            let bytes = serde_json::to_vec(&visible).map_err(|error| error.to_string())?;
            hash_snapshot_field(&mut hasher, &bytes);
        }
        let revision = format!("{:x}", hasher.finalize());
        if args.get("snapshot_revision").is_some_and(|value| value.as_str()!=Some(revision.as_str())) {
            return Err("stale_snapshot: Saved Team profile view changed; list_team_profiles again.".into());
        }
        Some(revision)
    } else { None };
    let total = profiles.len();
    let items = profiles.iter().skip(offset).take(limit)
        .map(|profile| profile_projection(profile, library.active_profile_id.as_deref()))
        .collect::<Vec<_>>();
    let next_offset = (offset+items.len()<total).then_some(offset+items.len());
    let mut response = json!({"projectId":project_id,"items":items,
        "nextOffset":next_offset,
        "evidence":"Saved profiles only; native admission validates the selected setup."});
    if let Some(revision) = revision { response["snapshotRevision"] = json!(revision); }
    Ok(response)
}

fn hash_snapshot_field(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn profile_projection(profile: &crate::architect::profiles::TeamProfile, active_profile_id: Option<&str>) -> Value {
    let setup = &profile.setup;
    let workers = setup.config.workers.iter().take(8).map(|worker| json!({
        "id":worker.id,"name":worker.name,"provider":worker.provider,"model":worker.model,
        "reasoningEffort":worker.reasoning_effort
    })).collect::<Vec<_>>();
    json!({
        "profileId":profile.id,"name":profile.name,
        "activeProfile":active_profile_id == Some(profile.id.as_str()),
        "coordinator":{"provider":setup.architect.provider,"model":setup.architect.model,
            "reasoningEffort":setup.architect.reasoning_effort},
        "workers":workers,"workerCount":setup.config.workers.len(),
        "workerProfilesTruncated":setup.config.workers.len()>8,
        "maxParallel":setup.config.max_parallel,"maxAssignments":setup.config.max_assignments,
        "councilConfigured":setup.config.council.is_some(),
        "configurationState":"saved_configuration","updatedAt":profile.updated_at
    })
}

fn get_task_settings(db: &Connection, client_id: &str, args: &Value) -> Result<Value> {
    let task_id = args["task_id"].as_str().expect("schema requires task_id");
    let current = task(db, task_id)?;
    authorize(
        db,
        client_id,
        "read",
        &current.project_id,
        false,
    )?;

    let team_content: Option<String> = db
        .query_row(
            "SELECT content FROM architect_teams WHERE session_id=?1",
            [task_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let team_state = team_content
        .as_deref()
        .and_then(|content| serde_json::from_str::<Value>(content).ok())
        .filter(|state| state.get("config").is_some_and(Value::is_object)
            && state.get("status").is_some_and(Value::is_string));
    let has_team = team_content.is_some();
    let team_access_error = if has_team {
        authorize(
            db,
            client_id,
            "teams",
            &current.project_id,
            false,
        )
        .err()
    } else {
        None
    };
    let teams_allowed = has_team && team_access_error.is_none();

    let mut requested = core_settings(&current);
    let mut effective = core_settings(&current);
    let mut blocked = vec![
        json!({"setting":"attachments","state":"inapplicable","reason":ATTACHMENTS_UNSUPPORTED}),
        json!({"setting":"token_saver","state":"unavailable","reason":TOKEN_SAVER_UNSUPPORTED}),
    ];
    if current.mode == "full" {
        if let Err(reason) = authorize(db, client_id, "submitTurn", &current.project_id, true)
            .and_then(|_| super::authorization::validate_full_access_provider(&current.provider, &current.mode))
        {
            blocked.push(json!({"setting":"mode","state":"full_access_denied","reason":reason}));
        }
    }

    let worktree = json!({
        "path":current.worktree_path,
        "branch":current.worktree_branch
    });
    effective["worktree"] = worktree.clone();
    effective["attachments"] = json!({"state":"inapplicable","scope":"turn","inlineImages":"submit_turn","maxImages":4,"maxCombinedDataBytes":40960});
    effective["tokenSaver"] = json!({"state":"unavailable","source":"webview_local_storage"});

    if has_team && !teams_allowed {
        let reason = team_access_error
            .as_deref()
            .unwrap_or("Grant the teams capability and project to read this task's architect/Council settings.");
        blocked.push(json!({"setting":"team","state":"capability_required","reason":reason}));
        blocked.push(json!({"setting":"council","state":"capability_required","reason":reason}));
        requested["team"] = json!({"state":"unavailable"});
        requested["council"] = json!({"state":"unavailable"});
        effective["team"] = json!({"state":"unavailable"});
        effective["council"] = json!({"state":"unavailable"});
        requested["coordinator"] = json!({"state":"unavailable"});
        effective["coordinator"] = json!({"state":"unavailable"});
    } else if has_team && team_state.is_none() {
        blocked.push(json!({"setting":"team","state":"unavailable","reason":"Saved Team settings are unreadable."}));
        for setting in ["team","council","coordinator"] {
            requested[setting] = json!({"state":"unavailable"});
            effective[setting] = json!({"state":"unavailable"});
        }
    } else {
        let pending_setup = team_state.as_ref().and_then(|state| state.get("pendingSetup"))
            .filter(|setup| !setup.is_null());
        let requested_config = match pending_setup {
            Some(setup) => setup.get("config").filter(|config| config.is_object()),
            None => team_state.as_ref().and_then(|state| state.get("config")),
        };
        if pending_setup.is_some() && requested_config.is_none() {
            blocked.push(json!({"setting":"team","state":"unavailable","reason":"Queued Team configuration is unreadable."}));
        }
        let effective_config = team_state.as_ref().and_then(|state| state.get("config"));
        let team_status = team_state.as_ref().and_then(|state| state.get("status"));
        requested["team"] = requested_config.cloned().unwrap_or(Value::Null);
        effective["team"] = match (team_status, effective_config) {
            (Some(status), Some(config)) => json!({"status":status,"config":config}),
            _ => Value::Null,
        };
        requested["council"] = requested_config
            .and_then(|config| config.get("council"))
            .cloned()
            .unwrap_or(Value::Null);
        effective["council"] = effective_config
            .and_then(|config| config.get("council"))
            .cloned()
            .unwrap_or(Value::Null);
        if has_team {
            let coordinator = json!({"provider":current.provider,"model":current.model,
                "reasoningEffort":current.reasoning_effort,"source":"native_session_record",
                "state":"saved_configuration","launchEvidence":"get_task_executions"});
            effective["coordinator"] = coordinator.clone();
            requested["coordinator"] = match pending_setup {
                Some(setup) => match setup.get("architect").cloned().and_then(|value|
                    serde_json::from_value::<crate::architect::profiles::ModelSelection>(value).ok()) {
                    Some(selection) => json!({"provider":selection.provider,"model":selection.model,
                        "reasoningEffort":selection.reasoning_effort,"source":"pending_team_setup",
                        "state":"saved_configuration","launchEvidence":"get_task_executions"}),
                    None => {
                        blocked.push(json!({"setting":"coordinator","state":"unavailable","reason":"Queued coordinator selection is unreadable."}));
                        json!({"state":"unavailable"})
                    }
                },
                None => coordinator,
            };
        } else {
            requested["coordinator"] = json!({"state":"not_configured"});
            effective["coordinator"] = json!({"state":"not_configured"});
            effective["team"] = json!({"state":"not_configured"});
            effective["council"] = json!({"state":"not_configured"});
        }
    }

    Ok(json!({
        "taskId":current.id,
        "taskState":{"status":current.status,"stage":current.task_stage,"archived":current.archived,"draft":current.draft},
        "requested":requested,
        "effective":effective,
        "blocked":blocked
    }))
}

fn core_settings(task: &TaskRow) -> Value {
    json!({
        "provider":task.provider,
        "model":task.model,
        "reasoningEffort":task.reasoning_effort,
        "mode":task.mode,
        "projectId":task.project_id,
        "source":"native_session_record"
    })
}

/// Core selection contract shared by new tasks and native settings changes.
pub(super) fn validate_native_selection(provider: &str, model: &str, mode: &str, effort: Option<&str>) -> Result<()> {
    if !PROVIDERS.contains(&provider) {
        return Err("invalid_arguments: provider is not supported by the native task model.".into());
    }
    if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
        return Err("invalid_arguments: model must be a nonempty native model ID under 200 bytes without control characters.".into());
    }
    if !MODES.contains(&mode) {
        return Err("invalid_arguments: mode is not a supported native permission mode.".into());
    }
    super::authorization::validate_mcp_provider_mode(provider, mode)?;
    crate::providers::validate_reasoning_effort(provider, effort).map_err(|error| {
        format!("invalid_arguments: reasoning_effort is unavailable for {provider}: {error}.")
    })
}

/// Immutable readback used to detect any concurrent configuration change while
/// native model metadata is discovered outside the Store lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CoreSelection {
    current: TaskRow,
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) reasoning_effort: Option<String>,
    mode: String,
    project_id: String,
}

pub(super) fn prepare_core_selection(db: &Connection, client_id: &str, args: &Value) -> Result<CoreSelection> {
    validate_arguments("configure_task", args)?;
    let task_id = args["task_id"].as_str().expect("schema requires task_id");
    let current = task(db, task_id)?;
    owns_task(db, client_id, task_id)?;

    let provider = args
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or(&current.provider);
    let model = args
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(&current.model);
    let mode = args
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or(&current.mode);
    let project_id = args
        .get("project_id")
        .and_then(Value::as_str)
        .unwrap_or(&current.project_id);
    let provider_changed = provider != current.provider;
    let model_changed = model != current.model;
    let project_changed = project_id != current.project_id;

    let requested_effort = args.get("reasoning_effort");
    let reasoning_effort = if let Some(value) = requested_effort {
        value.as_str().map(str::to_owned)
    } else if provider_changed || model_changed {
        None
    } else {
        current.reasoning_effort.clone()
    };
    validate_native_selection(provider, model, mode, reasoning_effort.as_deref())?;

    authorize(
        db,
        client_id,
        "configureTasks",
        &current.project_id,
        mode == "full",
    )?;
    if project_changed {
        authorize(db, client_id, "configureTasks", project_id, mode == "full")?;
        if current.worktree_path.is_some() {
            return Err("task_not_pending: a worktree task stays in its original project; create a new pending task for another project.".into());
        }
    }

    if !matches!(current.status.as_str(), "idle")
        || current.task_stage != "pending"
        || current.archived
        || current.draft
        || current.resume_id.is_some()
        || has_messages(db, task_id)?
    {
        return Err("task_not_pending: configure_task requires an idle, non-draft pending task with no conversation history.".into());
    }

    if args.get("team").is_some() || args.get("council").is_some() {
        authorize(db, client_id, "teams", &current.project_id, mode == "full")?;
    }

    let unsupported = unsupported_changes(args);
    if !unsupported.is_empty() {
        return Err(format!(
            "unsupported_tool: no task settings were changed; {}",
            unsupported.join(" ")
        ));
    }

    if (provider_changed || model_changed || reasoning_effort != current.reasoning_effort) && has_team_snapshot(db, task_id)? {
        return Err("unsupported_tool: this task has architect team settings; changing its provider, model or reasoning must use the native architect setup path so its team roster stays consistent.".into());
    }
    if mode != current.mode && mode == "full" && has_team_snapshot(db, task_id)? {
        authorize(db, client_id, "teams", &current.project_id, mode == "full")?;
        if project_changed {
            authorize(db, client_id, "teams", project_id, mode == "full")?;
        }
        validate_team_mode_change(db, task_id, mode)?;
    }


    let provider = provider.to_owned();
    let model = model.to_owned();
    let mode = mode.to_owned();
    let project_id = project_id.to_owned();
    Ok(CoreSelection { current, provider, model, reasoning_effort, mode, project_id })
}

/// Native picker parity: custom IDs are valid for most harnesses; default is
/// a harness alias, not a verified model. A known model's advertised effort
/// is checked explicitly. A failed discovery never invents a model launch.
pub(super) fn validate_catalog_selection(
    selection: &CoreSelection,
    catalog: Result<Vec<crate::providers::ModelInfo>>,
) -> Result<Value> {
    catalog_selection_evidence(&selection.provider, &selection.model, selection.reasoning_effort.as_deref(), catalog)
}

fn catalog_selection_evidence(
    provider: &str, model: &str, effort: Option<&str>,
    catalog: Result<Vec<crate::providers::ModelInfo>>,
) -> Result<Value> {
    let strict = requires_advertised_model(provider, model);
    let state = if model=="default" {
        "harness_default_unverified"
    } else {
        match catalog {
            Err(_) if strict => return Err("model_catalog_unavailable: this harness requires an advertised model ID.".into()),
            Err(_) => "catalog_unavailable",
            Ok(catalog) => match catalog.iter().find(|item| item.id==model) {
                None if strict => return Err(format!("invalid_arguments: model {model} is not advertised by {provider}.")),
                None => "custom_unverified",
                Some(item) if provider=="opencode" && item.description=="Saved OpenCode model" => "catalog_unavailable",
                Some(item) => {
                    if effort.is_some_and(|id| !item.reasoning_efforts.iter().any(|option| option.id==id)) {
                        return Err(format!("invalid_arguments: reasoning effort is not advertised for {provider}/{model}."));
                    }
                    "advertised"
                }
            }
        }
    };
    Ok(json!({"state":state,"provider":provider,"model":model,"reasoningEffort":effort,
        "evidence":"saved_configuration_only","launchEvidence":"get_task_executions"}))
}

pub(super) fn requires_advertised_model(provider: &str, model: &str) -> bool {
    model != "default" && matches!(provider, "github-copilot" | "devin")
}

/// Creation only needs catalog I/O for providers that disallow custom IDs.
pub(super) fn validate_created_model(
    provider: &str, model: &str, catalog: Result<Vec<crate::providers::ModelInfo>>,
) -> Result<()> {
    if requires_advertised_model(provider, model) {
        catalog_selection_evidence(provider, model, None, catalog)?;
    }
    Ok(())
}

pub(super) fn apply_core_selection(
    db:&Connection, client_id:&str, args:&Value, expected:&CoreSelection, evidence:Value,
) -> Result<Value> {
    let mut result=configure_task(db,client_id,args,Some(expected))?;
    result["modelSelection"]=evidence;
    Ok(result)
}

fn configure_task(db: &Connection, client_id: &str, args: &Value, expected: Option<&CoreSelection>) -> Result<Value> {
    let task_id = args["task_id"].as_str().expect("schema requires task_id");
    let transaction = db.unchecked_transaction().map_err(|error| error.to_string())?;
    let db = &transaction;
    let selected=prepare_core_selection(db,client_id,args)?;
    if expected.is_some_and(|original| original!=&selected) {
        return Err("configuration_changed: task settings changed during model discovery; read settings and retry.".into());
    }
    let CoreSelection{current,provider,model,reasoning_effort,mode,project_id}=selected;
    let project_changed=project_id!=current.project_id;
    let has_core_change = ["provider", "model", "reasoning_effort", "mode", "project_id"]
        .iter()
        .any(|field| args.get(*field).is_some());
    let changed = if has_core_change {
        db.execute(
            "UPDATE sessions SET provider=?2,model=?3,reasoning_effort=?4,mode=?5,project_id=?6,
               resume_id=CASE WHEN provider<>?2 THEN NULL ELSE resume_id END,
               goal_state=CASE WHEN provider<>?2 THEN NULL ELSE goal_state END,
               codex_settings=CASE WHEN provider<>?2 THEN NULL ELSE codex_settings END,
               context_used_tokens=CASE WHEN provider<>?2 OR model<>?3 THEN NULL ELSE context_used_tokens END,
               context_window=CASE WHEN provider<>?2 OR model<>?3 THEN NULL ELSE context_window END,
               updated_at=?7
             WHERE id=?1 AND status='idle' AND task_stage='pending' AND archived=0 AND draft=0
               AND resume_id IS NULL AND NOT EXISTS(SELECT 1 FROM messages WHERE session_id=?1)
               AND (worktree_path IS NULL OR project_id=?6)",
            params![task_id, provider, model, reasoning_effort, mode, project_id, crate::storage::now()],
        )
            .map_err(|error| error.to_string())?
    } else {
        1
    };
    if changed == 0 {
        return Err("task_not_pending: configure_task requires an idle, non-draft pending task with no conversation history; worktree tasks stay in their original project.".into());
    }
    if project_changed {
        db.execute(
            "UPDATE local_mcp_tasks SET project_id=?2 WHERE session_id=?1 AND client_id=?3",
            params![task_id, project_id, client_id],
        )
        .map_err(|error| error.to_string())?;
    }

    let effective_task = task(db, task_id)?;
    let mut requested = Map::new();
    requested.insert("taskId".into(), json!(task_id));
    for (argument, output) in [
        ("provider", "provider"),
        ("model", "model"),
        ("reasoning_effort", "reasoningEffort"),
        ("mode", "mode"),
        ("project_id", "projectId"),
    ] {
        if let Some(value) = args.get(argument) {
            requested.insert(output.into(), value.clone());
        }
    }
    let result = json!({
        "taskId":task_id,
        "requested":Value::Object(requested),
        "effective":core_settings(&effective_task),
        "blocked":[]
    });
    transaction.commit().map_err(|error| error.to_string())?;
    Ok(result)
}

fn unsupported_changes(args: &Value) -> Vec<String> {
    let mut changes = Vec::new();
    if args.get("worktree").is_some() {
        changes.push("worktree: use the native worktree attach action".into());
    }
    if args.get("attachments").is_some() {
        changes.push(format!("attachments: {ATTACHMENTS_UNSUPPORTED}"));
    }
    if args.get("token_saver").is_some() {
        changes.push(format!("token_saver: {TOKEN_SAVER_UNSUPPORTED}"));
    }
    if args.get("team").is_some() {
        changes.push(format!("team: {TEAM_UNSUPPORTED}"));
    }
    if args.get("council").is_some() {
        changes.push(format!("council: {COUNCIL_UNSUPPORTED}"));
    }
    changes
}

fn has_messages(db: &Connection, task_id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1)",
        [task_id],
        |row| row.get(0),
    )
    .map_err(|error| error.to_string())
}

fn has_team_snapshot(db: &Connection, task_id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM architect_teams WHERE session_id=?1)",
        [task_id],
        |row| row.get(0),
    )
    .map_err(|error| error.to_string())
}

/// A root permission change must be realizable for the existing Team, including
/// a queued native setup and already-created worker sessions. This does not
/// grant any worker a new permission; final dispatch still checks the root.
fn validate_team_mode_change(db: &Connection, task_id: &str, mode: &str) -> Result<()> {
    use super::authorization::validate_mcp_provider_mode;
    let raw: String = db.query_row("SELECT content FROM architect_teams WHERE session_id=?1",[task_id],|r|r.get(0))
        .map_err(|error|error.to_string())?;
    let saved: Value = serde_json::from_str(&raw)
        .map_err(|_|"invalid_arguments: saved Team configuration is unreadable.")?;
    let config: crate::architect::TeamConfig = serde_json::from_value(saved["config"].clone())
        .map_err(|_|"invalid_arguments: saved Team configuration is unreadable.")?;
    for worker in &config.workers {
        validate_mcp_provider_mode(&worker.provider, mode)?;
    }
    if let Some(pending) = saved.get("pendingSetup").filter(|value| !value.is_null()) {
        let setup: crate::architect::profiles::TeamSetup = serde_json::from_value(pending.clone())
            .map_err(|_|"invalid_arguments: pending Team setup is unreadable.")?;
        validate_mcp_provider_mode(&setup.architect.provider, mode)?;
        for worker in &setup.config.workers {
            validate_mcp_provider_mode(&worker.provider, mode)?;
        }
    }
    let mut statement = db.prepare("WITH RECURSIVE lineage(session_id) AS (
        SELECT ?1 UNION SELECT workers.session_id FROM architect_workers workers
        JOIN lineage ON workers.parent_session_id=lineage.session_id
    ) SELECT sessions.provider FROM lineage JOIN sessions ON sessions.id=lineage.session_id WHERE sessions.id<>?1")
        .map_err(|error|error.to_string())?;
    for provider in statement.query_map([task_id],|r|r.get::<_,String>(0)).map_err(|error|error.to_string())? {
        validate_mcp_provider_mode(&provider.map_err(|error|error.to_string())?, mode)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_selection_validation_rejects_unsupported_modes_and_model_ids() {
        assert!(validate_native_selection("claude","custom","review",None).is_ok());
        assert!(validate_native_selection("codex","default","review",None).unwrap_err().starts_with("invalid_arguments:"));
        assert!(validate_native_selection("codex","gpt-6-luna","full",Some("max")).is_ok());
        assert!(validate_native_selection("kimi","default","full",None).unwrap_err().starts_with("full_access_denied:"));
        assert!(validate_native_selection("codex","default","unknown",None).is_err());
        assert!(validate_native_selection("invalid","default","ask",None).is_err());
        assert!(validate_native_selection("codex","bad\nmodel","ask",None).is_err());
        assert!(validate_native_selection("codex","","ask",None).is_err());
        assert!(validate_native_selection("codex",&"é".repeat(101),"ask",None).is_err());
    }

    #[test]
    fn changing_pending_team_to_full_checks_all_current_and_pending_selections() {
        let mut store=crate::storage::Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client,_)=super::super::pairing::store::issue_pending(&mut store.db,"Fixture",1).unwrap();
        let db=&store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[&client]).unwrap();
        for capability in ["configureTasks","fullAccess"] {
            db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,?2)",params![client,capability]).unwrap();
        }
        let task=store.create_session("p","codex","default","ask").unwrap();
        db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
        let config=json!({"workers":[{"id":"worker","name":"Worker","provider":"kimi","model":"default","reasoningEffort":null}],
            "maxParallel":1,"maxRounds":1,"maxAssignments":2,"workspace":"shared","summaryLimit":0});
        let mut saved=json!({"status":"paused","config":config});
        db.execute("INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",params![task.id,saved.to_string()]).unwrap();
        let args=json!({"task_id":task.id,"mode":"full"});
        let update = |saved:&Value| db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",params![task.id,saved.to_string()]).unwrap();
        assert!(execute(db,&client,"configure_task",&args).unwrap_err().starts_with("capability_required:"));
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'teams')",[&client]).unwrap();
        assert!(execute(db,&client,"configure_task",&args).unwrap_err().starts_with("full_access_denied:"));
        saved["config"]["workers"][0]["provider"]=json!("codex");update(&saved);
        saved["pendingSetup"]=json!({"architect":{"provider":"kimi","model":"default","reasoningEffort":null},"config":saved["config"].clone()});update(&saved);
        assert!(execute(db,&client,"configure_task",&args).unwrap_err().starts_with("full_access_denied:"));
        saved["pendingSetup"]["architect"]["provider"]=json!("claude");
        saved["pendingSetup"]["config"]["workers"][0]["provider"]=json!("kimi");update(&saved);
        assert!(execute(db,&client,"configure_task",&args).unwrap_err().starts_with("full_access_denied:"));
        saved["pendingSetup"]["config"]["workers"][0]["provider"]=json!("codex");update(&saved);
        let actual=store.create_session("p","kimi","default","ask").unwrap();
        db.execute("INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'existing',?2)",params![task.id,actual.id]).unwrap();
        assert!(execute(db,&client,"configure_task",&args).unwrap_err().starts_with("full_access_denied:"));
        assert_eq!(store.session(&task.id).unwrap().mode,"ask");
        db.execute("UPDATE sessions SET provider='codex' WHERE id=?1",[&actual.id]).unwrap();
        let result=execute(db,&client,"configure_task",&args).unwrap();
        assert_eq!(result["effective"]["mode"],"full");
        assert_eq!(store.session(&actual.id).unwrap().mode,"ask"); // final admission synchronizes; no implicit worker grant.
    }

    #[test]
    fn removed_or_legacy_pairings_cannot_use_stored_task_settings_grants() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE local_mcp_clients (
                id TEXT PRIMARY KEY, display_name TEXT NOT NULL, granted INTEGER NOT NULL,
                global_scope INTEGER NOT NULL, first_seen INTEGER NOT NULL, last_seen INTEGER NOT NULL
             );
             CREATE TABLE local_mcp_client_capabilities (client_id TEXT, capability TEXT);
             CREATE TABLE local_mcp_client_projects (client_id TEXT, project_id TEXT);
             INSERT INTO local_mcp_clients VALUES ('legacy-adapter', 'Legacy', 1, 1, 0, 0);
             INSERT INTO local_mcp_client_capabilities VALUES ('legacy-adapter', 'configureTasks');",
        )
        .unwrap();
        let migration = db.transaction().unwrap();
        super::super::pairing::store::install_schema(&migration).unwrap();
        migration.commit().unwrap();

        assert!(authorize(&db, "legacy-adapter", "configureTasks", "project-a", false)
            .is_err_and(|error| error.starts_with("client_not_granted:")));
        let (paired, _) =
            super::super::pairing::store::issue_pending(&mut db, "Fixture", 1).unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1 WHERE id=?1", [&paired]).unwrap();
        db.execute(
            "INSERT INTO local_mcp_client_capabilities VALUES (?1, 'configureTasks')",
            [&paired],
        ).unwrap();
        db.execute("INSERT INTO local_mcp_client_projects VALUES (?1, 'project-a')", [&paired])
            .unwrap();

        assert!(authorize(&db, &paired, "configureTasks", "project-a", false).is_ok());
        assert!(authorize(&db, &paired, "configureTasks", "project-b", false)
            .is_err_and(|error| error.starts_with("project_not_granted:")));
        assert!(authorize(&db, &paired, "configureTasks", "project-a", true)
            .is_err_and(|error| error.starts_with("full_access_denied:")));

        // A replaced or revoked verifier cannot borrow an otherwise intact grant.
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1", [&paired])
            .unwrap();
        assert!(authorize(&db, &paired, "configureTasks", "project-a", false)
            .is_err_and(|error| error.starts_with("client_not_granted:")));
    }

    #[test]
    fn saved_profile_discovery_is_scoped_bounded_and_omits_private_guidance() {
        let mut store = crate::storage::Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) = super::super::pairing::store::issue_pending(&mut store.db, "Fixture", 1).unwrap();
        let db = &store.db;
        db.execute_batch("INSERT INTO projects(id,name,path) VALUES ('a','A','fixture-a'),('b','B','fixture-b');").unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1 WHERE id=?1", [&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES (?1,'read')", [&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_projects VALUES (?1,'a')", [&client]).unwrap();
        let args=json!({"project_id":"a","limit":1});
        assert!(profile_page(&store,&client,&args).is_err(),"read alone cannot inspect Team profiles");
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES (?1,'teams')", [&client]).unwrap();
        let profile=|id: &str| json!({"id":id,"name":id,"updatedAt":1,"setup":{
            "architect":{"provider":"codex","model":"fixture-model","reasoningEffort":"max"},
            "config":{"workers":[{"id":"worker","name":"Worker","provider":"codex","model":"fixture-worker","reasoningEffort":"max"}],
                "maxParallel":2,"maxAssignments":5,"maxRounds":0,"workspace":"shared","summaryLimit":0,
                "leadGuidance":"do-not-expose-private-guidance"}
        }});
        let library=json!({"enabled":true,"activeProfileId":"b","lastSetup":null,
            "leadGuidance":"do-not-expose-global-guidance","profiles":[profile("b"),profile("a")]});
        db.execute("UPDATE architect_library SET content=?1 WHERE id=1", [library.to_string()]).unwrap();
        let first=profile_page(&store,&client,&args).unwrap();
        assert_eq!(first["items"][0]["profileId"],"a");
        assert_eq!(first["items"][0]["coordinator"]["reasoningEffort"],"max");
        assert_eq!(first["items"][0]["workers"][0]["model"],"fixture-worker");
        assert_eq!(first["nextOffset"],1);
        assert!(!first.to_string().contains("do-not-expose"));
        let second=profile_page(&store,&client,&json!({"project_id":"a","offset":1,"limit":1})).unwrap();
        assert_eq!(second["items"][0]["profileId"],"b");
        assert_eq!(second["items"][0]["activeProfile"],true);
        assert!(second["nextOffset"].is_null());
        assert!(profile_page(&store,&client,&json!({"project_id":"b"})).unwrap_err().starts_with("project_not_granted:"));
        assert!(profile_page(&store,&client,&json!({"project_id":"a","limit":5})).is_err());
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1", [&client]).unwrap();
        assert!(profile_page(&store,&client,&args).unwrap_err().starts_with("client_not_granted:"));
    }

    #[test]
    fn profile_snapshot_is_opt_in_view_bound_and_fails_stale_before_items() {
        let mut store = crate::storage::Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) = super::super::pairing::store::issue_pending(&mut store.db, "Fixture", 1).unwrap();
        let db = &store.db;
        db.execute_batch("INSERT INTO projects(id,name,path) VALUES ('a','A','fixture-a'),('b','B','fixture-b');").unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1 WHERE id=?1", [&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES (?1,'read'),(?1,'teams')", [&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_projects VALUES (?1,'a')", [&client]).unwrap();
        let profile=|id: &str, name: &str, guidance: &str| json!({"id":id,"name":name,"updatedAt":1,"setup":{
            "architect":{"provider":"codex","model":"model","reasoningEffort":"high"},
            "config":{"workers":[],"maxParallel":2,"maxAssignments":5,"maxRounds":0,"workspace":"shared","summaryLimit":0,"leadGuidance":guidance}
        }});
        let save=|profiles: Value, hidden: &str| {
            let library=json!({"enabled":true,"activeProfileId":null,"lastSetup":null,"leadGuidance":hidden,"profiles":profiles});
            db.execute("UPDATE architect_library SET content=?1 WHERE id=1", [library.to_string()]).unwrap();
        };
        save(json!([profile("a","Alpha","private a"),profile("c","Charlie","private c")]), "private one");
        let first=profile_page(&store,&client,&json!({"project_id":"a","limit":1,"snapshot":true})).unwrap();
        let revision=first["snapshotRevision"].as_str().unwrap().to_string();
        assert_eq!(first["items"].as_array().unwrap().len(),1);
        assert_eq!(first["nextOffset"],1);
        assert!(!first.to_string().contains("private"));
        let second=profile_page(&store,&client,&json!({"project_id":"a","offset":1,"limit":1,"snapshot_revision":revision})).unwrap();
        assert_eq!(second["items"][0]["profileId"],"c");
        assert_eq!(second["snapshotRevision"],revision);

        for changed in [
            json!([profile("a","Alpha","private a"),profile("b","Bravo","private b"),profile("c","Charlie","private c")]),
            json!([profile("a","Alpha","private a")]),
            json!([profile("a","Renamed","private a"),profile("c","Charlie","private c")]),
        ] {
            save(changed,"private two");
            let stale=profile_page(&store,&client,&json!({"project_id":"a","offset":1,"snapshot_revision":revision})).unwrap_err();
            assert!(stale.starts_with("stale_snapshot:"));
            assert!(!stale.contains("Bravo"));
        }
        // Revisions identify the visible content, not a mutation epoch. Restore
        // that content first, then vary only hidden metadata independently.
        save(json!([profile("a","Alpha","private a"),profile("c","Charlie","private c")]), "private one");
        let restored=profile_page(&store,&client,&json!({"project_id":"a","offset":1,"snapshot":true})).unwrap();
        assert_eq!(restored["snapshotRevision"],revision);
        save(json!([profile("a","Alpha","changed hidden profile guidance"),profile("c","Charlie","private c")]), "changed hidden metadata");
        let hidden_changed=profile_page(&store,&client,&json!({"project_id":"a","offset":1,"snapshot_revision":revision})).unwrap();
        assert_eq!(hidden_changed["snapshotRevision"],revision);
        assert_eq!(hidden_changed["items"],restored["items"]);
        assert!(profile_page(&store,&client,&json!({"project_id":"b","offset":1,"snapshot_revision":revision})).unwrap_err().starts_with("project_not_granted:"));
        assert!(profile_page(&store,&client,&json!({"project_id":"a","snapshot_revision":"bad"})).is_err());
        assert!(profile_page(&store,&client,&json!({"project_id":"a","snapshot":true,"snapshot_revision":"0"})).is_err());

        let legacy=profile_page(&store,&client,&json!({"project_id":"a","limit":1})).unwrap();
        assert_eq!(legacy.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>(),
            ["evidence","items","nextOffset","projectId"].into_iter().map(str::to_string).collect());
        let too_many=(0..=PROFILE_SNAPSHOT_SCAN_BUDGET)
            .map(|index| profile(&format!("p{index:03}"),"Profile","private"))
            .collect::<Vec<_>>();
        save(json!(too_many), "private");
        let bounded=profile_page(&store,&client,&json!({"project_id":"a","snapshot":true})).unwrap_err();
        assert!(bounded.starts_with("snapshot_scan_limit:"));
        let legacy_over_scan_budget=profile_page(&store,&client,&json!({"project_id":"a","limit":1})).unwrap();
        assert_eq!(legacy_over_scan_budget["items"].as_array().unwrap().len(),1);
        assert_eq!(legacy_over_scan_budget["nextOffset"],1);
        assert!(legacy_over_scan_budget.get("snapshotRevision").is_none());
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1", [&client]).unwrap();
        assert!(profile_page(&store,&client,&json!({"project_id":"a","offset":1,"snapshot_revision":revision})).unwrap_err().starts_with("client_not_granted:"));
    }

    #[test]
    fn settings_distinguish_pending_coordinator_and_native_configuration() {
        let mut store = crate::storage::Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) = super::super::pairing::store::issue_pending(&mut store.db, "Fixture", 1).unwrap();
        let db = &store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES ('a','A','fixture-a')", []).unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1 WHERE id=?1", [&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES (?1,'read')", [&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_projects VALUES (?1,'a')", [&client]).unwrap();
        let task=store.create_session("a","codex","current-model","ask").unwrap();
        let saved=json!({"status":"running","config":{"workers":[{"id":"old"}]},
            "pendingSetup":{"architect":{"provider":"codex","model":"next-model","reasoningEffort":"max"},
                "config":{"workers":[{"id":"next"}]}}});
        db.execute("INSERT INTO architect_teams(session_id,content) VALUES (?1,?2)",
            params![task.id,saved.to_string()]).unwrap();
        let args=json!({"task_id":task.id});
        let denied=execute(db,&client,"get_task_settings",&args).unwrap();
        assert_eq!(denied["effective"]["coordinator"]["state"],"unavailable");
        assert!(!denied.to_string().contains("next-model"));
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES (?1,'teams')", [&client]).unwrap();
        let settings=execute(db,&client,"get_task_settings",&args).unwrap();
        assert_eq!(settings["requested"]["coordinator"]["model"],"next-model");
        assert_eq!(settings["requested"]["coordinator"]["reasoningEffort"],"max");
        assert_eq!(settings["effective"]["coordinator"]["model"],"current-model");
        assert_eq!(settings["effective"]["coordinator"]["state"],"saved_configuration");
        assert_eq!(settings["effective"]["coordinator"]["launchEvidence"],"get_task_executions");
        assert_eq!(settings["requested"]["team"]["workers"][0]["id"],"next");
        assert_eq!(settings["effective"]["team"]["config"]["workers"][0]["id"],"old");
        db.execute("UPDATE architect_teams SET content='null' WHERE session_id=?1", [&task.id]).unwrap();
        let unreadable=execute(db,&client,"get_task_settings",&args).unwrap();
        assert_eq!(unreadable["effective"]["coordinator"]["state"],"unavailable");
    }

    #[test]
    fn paired_task_settings_roundtrip_preserves_scope_and_pending_state() {
        let mut store = crate::storage::Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) =
            super::super::pairing::store::issue_pending(&mut store.db, "Fixture", 1).unwrap();
        let db = &store.db;
        db.execute_batch(
            "INSERT INTO projects(id,name,path) VALUES
                 ('a','Project A','fixture-a'), ('b','Project B','fixture-b');",
        )
        .unwrap();
        let task = store.create_session("a", "codex", "before", "plan").unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1 WHERE id=?1", [&client])
            .unwrap();
        db.execute(
            "INSERT INTO local_mcp_client_capabilities VALUES (?1,'configureTasks')",
            [&client],
        )
        .unwrap();
        db.execute(
            "INSERT INTO local_mcp_client_projects VALUES (?1,'a')",
            [&client],
        )
        .unwrap();
        db.execute(
            "INSERT INTO local_mcp_tasks VALUES (?1,?2,'a',0)",
            params![task.id, client],
        )
        .unwrap();
        let changed = execute(
            db, &client, "configure_task", &json!({"task_id":task.id,"model":"after"}),
        )
        .unwrap();
        assert_eq!(changed["effective"]["model"], "after");
        let full_denied = execute(
            db, &client, "configure_task", &json!({"task_id":task.id,"mode":"full"}),
        ).unwrap_err();
        assert!(full_denied.starts_with("full_access_denied:"));
        assert_eq!(store.session(&task.id).unwrap().mode, "plan");
        db.execute(
            "INSERT INTO local_mcp_client_capabilities VALUES (?1,'fullAccess')",
            [&client],
        ).unwrap();
        let full = execute(
            db, &client, "configure_task", &json!({"task_id":task.id,"mode":"full"}),
        ).unwrap();
        assert_eq!(full["effective"]["mode"], "full");
        assert_eq!(store.session(&task.id).unwrap().mode, "full");
        let unsupported = execute(
            db, &client, "configure_task", &json!({"task_id":task.id,"provider":"kimi"}),
        ).unwrap_err();
        assert!(unsupported.starts_with("full_access_denied:"));
        assert_eq!(store.session(&task.id).unwrap().provider, "codex");
        let outside_scope = execute(
            db, &client, "configure_task",
            &json!({"task_id":task.id,"project_id":"b","model":"do-not-write"}),
        )
        .unwrap_err();
        assert!(outside_scope.starts_with("project_not_granted:"), "{outside_scope}");
        let current = execute(
            db, &client, "get_task_settings", &json!({"task_id":task.id}),
        )
        .unwrap();
        assert_eq!(current["effective"]["projectId"], "a");
        assert_eq!(current["effective"]["model"], "after");
        assert_eq!(current["taskState"]["stage"], "pending");
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1", [&client])
            .unwrap();
        let after_revoke = execute(
            db, &client, "get_task_settings", &json!({"task_id":task.id}),
        )
        .unwrap_err();
        assert!(after_revoke.starts_with("client_not_granted:"), "{after_revoke}");
    }

    #[test]
    fn core_model_catalog_validation_and_stale_discovery_do_not_mutate_settings() {
        let mut store=crate::storage::Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client,_)=super::super::pairing::store::issue_pending(&mut store.db,"Fixture",1).unwrap();
        let db=&store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'configureTasks')",[&client]).unwrap();
        let session=store.create_session("p","codex","before","ask").unwrap();
        db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![session.id,client]).unwrap();
        let advertised=crate::providers::ModelInfo {
            id:"catalog-model".into(),name:"Fixture".into(),description:"".into(),
            reasoning_efforts:vec![crate::providers::ReasoningEffortInfo{id:"max".into(),name:"Max".into(),description:"".into()}],
            default_reasoning_effort:Some("max".into()),context_window:None,
        };
        for provider in ["github-copilot","devin"] {
            assert!(requires_advertised_model(provider,"catalog-model"));
            assert!(validate_created_model(provider,"catalog-model",Ok(vec![advertised.clone()])).is_ok());
            assert!(validate_created_model(provider,"unknown",Ok(vec![advertised.clone()])).is_err());
            assert!(validate_created_model(provider,"catalog-model",Err("unavailable".into())).is_err());
            assert!(!requires_advertised_model(provider,"default"));
            assert!(validate_created_model(provider,"default",Err("unavailable".into())).is_ok());
        }
        assert!(!requires_advertised_model("codex","custom-model"));
        assert!(validate_created_model("codex","custom-model",Err("unavailable".into())).is_ok());
        let args=json!({"task_id":session.id,"model":"catalog-model","reasoning_effort":"max"});
        let selected=prepare_core_selection(db,&client,&args).unwrap();
        let evidence=validate_catalog_selection(&selected,Ok(vec![advertised.clone()])).unwrap();
        assert_eq!(evidence["state"],"advertised");
        assert_eq!(evidence["evidence"],"saved_configuration_only");
        let invalid=json!({"task_id":session.id,"model":"catalog-model","reasoning_effort":"low"});
        let rejected=prepare_core_selection(db,&client,&invalid).unwrap();
        assert!(validate_catalog_selection(&rejected,Ok(vec![advertised.clone()])).is_err());
        assert_eq!(store.session(&session.id).unwrap().model,"before");
        db.execute("UPDATE sessions SET model='concurrent' WHERE id=?1",[&session.id]).unwrap();
        assert!(apply_core_selection(db,&client,&args,&selected,evidence).unwrap_err().starts_with("configuration_changed:"));
        assert_eq!(store.session(&session.id).unwrap().model,"concurrent");
        let selected=prepare_core_selection(db,&client,&args).unwrap();
        let evidence=validate_catalog_selection(&selected,Ok(vec![advertised])).unwrap();
        let applied=apply_core_selection(db,&client,&args,&selected,evidence).unwrap();
        assert_eq!(applied["effective"]["model"],"catalog-model");
        assert_eq!(applied["effective"]["reasoningEffort"],"max");
        assert_eq!(applied["modelSelection"]["state"],"advertised");
        let custom=json!({"task_id":session.id,"model":"custom-id"});
        let custom=prepare_core_selection(db,&client,&custom).unwrap();
        assert_eq!(validate_catalog_selection(&custom,Ok(vec![])).unwrap()["state"],"custom_unverified");
        assert_eq!(validate_catalog_selection(&custom,Err("private provider error".into())).unwrap()["state"],"catalog_unavailable");
        let strict=json!({"task_id":session.id,"provider":"github-copilot","model":"unknown"});
        let strict=prepare_core_selection(db,&client,&strict).unwrap();
        assert!(validate_catalog_selection(&strict,Ok(vec![])).is_err());
        assert!(validate_catalog_selection(&strict,Err("private provider error".into())).is_err());
        let default=json!({"task_id":session.id,"provider":"github-copilot","model":"default"});
        let default=prepare_core_selection(db,&client,&default).unwrap();
        assert_eq!(validate_catalog_selection(&default,Err("unavailable".into())).unwrap()["state"],"harness_default_unverified");
        db.execute("INSERT INTO architect_teams(session_id,content) VALUES(?1,'null')",[&session.id]).unwrap();
        let effort=json!({"task_id":session.id,"reasoning_effort":"low"});
        assert!(prepare_core_selection(db,&client,&effort).unwrap_err().starts_with("unsupported_tool:"));
        db.execute("DELETE FROM architect_teams WHERE session_id=?1",[&session.id]).unwrap();
        let selected=prepare_core_selection(db,&client,&effort).unwrap();
        let evidence=validate_catalog_selection(&selected,Ok(vec![])).unwrap();
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1",[&client]).unwrap();
        assert!(apply_core_selection(db,&client,&effort,&selected,evidence).unwrap_err().starts_with("client_not_granted:"));
        assert_eq!(store.session(&session.id).unwrap().reasoning_effort.as_deref(),Some("max"));
    }

    #[test]
    fn task_settings_catalog_is_strict_and_exposes_both_tools() {
        let catalog = tool_catalog();
        assert_eq!(catalog.len(), 4);
        assert_eq!(catalog[0]["name"], "configure_task");
        assert_eq!(catalog[1]["name"], "get_task_settings");
        assert_eq!(catalog[2]["name"], "add_task_worker");
        assert_eq!(catalog[3]["name"], "cancel_task_worker");
        assert_eq!(catalog[0]["inputSchema"]["additionalProperties"], false);
        assert_eq!(catalog[1]["inputSchema"]["additionalProperties"], false);
        assert_eq!(
            catalog[0]["inputSchema"]["properties"]["token_saver"]["properties"]["level"]["enum"],
            json!(["lite", "full", "ultra"])
        );
    }

    #[test]
    fn configure_arguments_reject_unknown_or_mistyped_values() {
        assert!(validate_arguments(
            "configure_task",
            &json!({"task_id":"task","model":"m","extra":true})
        )
        .is_err());
        assert!(
            validate_arguments("configure_task", &json!({"task_id":"task","mode":42})).is_err()
        );
        assert!(validate_arguments(
            "configure_task",
            &json!({"task_id":"task","attachments":[{"kind":"image","path":"x","data":"secret"}]})
        )
        .is_err());
        assert!(validate_arguments("configure_task", &json!({"task_id":"task"})).is_err());
    }

    #[test]
    fn configure_arguments_keep_native_options_typed() {
        assert!(validate_arguments("configure_task", &json!({"task_id":"task","provider":"codex","model":"gpt-6","reasoning_effort":"high","mode":"plan","project_id":"project"})).is_ok());
        assert!(validate_arguments(
            "configure_task",
            &json!({"task_id":"task","council":{"target":9.0,"max_rounds":10,"reviewers":2}})
        )
        .is_ok());
        assert!(validate_arguments("configure_task", &json!({"task_id":"task","token_saver":{"packs":["caveman","quiet-tools"],"level":"ultra"}})).is_ok());
        assert!(validate_arguments(
            "get_task_settings",
            &json!({"task_id":"task","verbose":true})
        )
        .is_err());
    }
}
