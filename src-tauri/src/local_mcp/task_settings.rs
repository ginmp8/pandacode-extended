//! Typed task settings for the desktop's local MCP service.
//!
//! This module owns the native session-record fields. The service routes
//! worktrees, Token Saver, Team, and Council changes through their existing
//! owners instead of rewriting those owners' state here.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

type Result<T> = std::result::Result<T, String>;

const PROVIDERS: &[&str] = &[
    "claude",
    "codex",
    "kimi",
    "opencode",
    "glm",
    "antigravity",
    "grok",
    "mimo",
    "pi",
    "deepseek",
    "commandcode",
    "cline",
    "kilo",
    "omp",
    "github-copilot",
    "muse",
    "devin",
    "zcode",
    "hermes",
];

const MODES: &[&str] = &["ask", "auto", "review", "plan"];

const ATTACHMENTS_UNSUPPORTED: &str = "Attachments are per-turn context. The local MCP submit_turn contract has no attachment transport, so no task settings were changed.";
const TOKEN_SAVER_UNSUPPORTED: &str = "Token Saver settings are stored in per-thread webview localStorage, not native task storage; the local MCP service has no native persistence seam for them.";
const TEAM_UNSUPPORTED: &str = "Team changes must go through architect setup and its scheduler transition; task_settings cannot safely rewrite architect_teams directly.";
const COUNCIL_UNSUPPORTED: &str = "Council changes must go through the native Council state transition and scheduler; task_settings cannot safely rewrite an architect snapshot directly.";

fn configure_schema() -> Value {
    json!({
        "type":"object",
        "properties":{
            "task_id":{"type":"string","minLength":1,"maxLength":128},
            "provider":{"type":"string","enum":PROVIDERS,"maxLength":40},
            "model":{"type":"string","minLength":1,"maxLength":200},
            "reasoning_effort":{"type":["string","null"],"minLength":1,"maxLength":64},
            "mode":{"type":"string","enum":MODES},
            "project_id":{"type":"string","minLength":1,"maxLength":128},
            "worktree":{
                "type":"object",
                "properties":{
                    "action":{"type":"string","enum":["attach"]},
                    "branch":{"type":"string","minLength":1,"maxLength":120},
                    "base":{"type":"string","maxLength":120},
                    "existing":{"type":"boolean"}
                },
                "required":["action","branch"],
                "additionalProperties":false
            },
            "token_saver":{
                "type":"object",
                "properties":{
                    "packs":{"type":"array","maxItems":4,"uniqueItems":true,"items":{"type":"string","enum":["caveman","lean-code","quiet-tools","rtk"]}},
                    "level":{"type":"string","enum":["lite","full","ultra"]}
                },
                "additionalProperties":false
            },
            "team":{
                "anyOf":[
                    {"type":"null"},
                    {"type":"object","properties":{
                        "enabled":{"type":"boolean"},
                        "profile_id":{"type":"string","minLength":1,"maxLength":128}
                    },"additionalProperties":false}
                ]
            },
            "council":{
                "anyOf":[
                    {"type":"null"},
                    {"type":"object","properties":{
                        "target":{"type":"number","minimum":1,"maximum":10},
                        "max_rounds":{"type":"integer","minimum":1,"maximum":100},
                        "reviewers":{"type":"integer","minimum":0,"maximum":8}
                    },"additionalProperties":false}
                ]
            }
        },
        "required":["task_id"],
        "additionalProperties":false
    })
}

fn get_schema() -> Value {
    json!({
        "type":"object",
        "properties":{"task_id":{"type":"string","minLength":1,"maxLength":128}},
        "required":["task_id"],
        "additionalProperties":false
    })
}

pub(crate) fn tool_catalog() -> Vec<Value> {
    vec![
        json!({
            "name":"configure_task",
            "description":"Configure one group at a time on an idle pending task owned by this client: native harness/model/effort/mode/project fields, attach its checkout to a worktree, apply per-thread Token Saver settings, select a saved Team profile, or change Council settings. These changes use their native owners and do not start the task. Attachments are per-turn and unsupported here.",
            "inputSchema":configure_schema(),
            "outputSchema":{
                "type":"object",
                "properties":{
                    "taskId":{"type":"string"},
                    "requested":{"type":"object"},
                    "effective":{"type":"object"},
                    "blocked":{"type":"array","items":{"type":"object","properties":{"setting":{"type":"string"},"state":{"type":"string"},"reason":{"type":"string"}},"required":["setting","state","reason"],"additionalProperties":false}}
                },
                "required":["taskId","requested","effective","blocked"],
                "additionalProperties":false
            }
        }),
        json!({
            "name":"get_task_settings",
            "description":"Read requested and effective harness, model, effort, permission, worktree, Token Saver, Team and Council settings, with explicit status for unavailable options.",
            "inputSchema":get_schema(),
            "outputSchema":{
                "type":"object",
                "properties":{
                    "taskId":{"type":"string"},
                    "taskState":{"type":"object"},
                    "requested":{"type":"object"},
                    "effective":{"type":"object"},
                    "blocked":{"type":"array","items":{"type":"object","properties":{"setting":{"type":"string"},"state":{"type":"string"},"reason":{"type":"string"}},"required":["setting","state","reason"],"additionalProperties":false}}
                },
                "required":["taskId","taskState","requested","effective","blocked"],
                "additionalProperties":false
            }
        }),
    ]
}

fn schema_for(name: &str) -> Option<Value> {
    match name {
        "configure_task" => Some(configure_schema()),
        "get_task_settings" => Some(get_schema()),
        _ => None,
    }
}

pub(crate) fn validate_arguments(name: &str, args: &Value) -> Result<()> {
    let schema =
        schema_for(name).ok_or_else(|| "Unknown local MCP task-settings tool.".to_owned())?;
    validate_value(&schema, args, "arguments")?;
    if name == "configure_task" {
        let object = args.as_object().expect("object schema was validated");
        if object.keys().all(|key| key == "task_id") {
            return Err("At least one task setting must be provided.".into());
        }
        if let Some(value) = object.get("token_saver") {
            if value.as_object().is_some_and(Map::is_empty) {
                return Err("token_saver must include packs or level.".into());
            }
        }
    }
    Ok(())
}

fn validate_value(schema: &Value, value: &Value, path: &str) -> Result<()> {
    if let Some(choices) = schema.get("anyOf").and_then(Value::as_array) {
        if choices
            .iter()
            .any(|choice| validate_value(choice, value, path).is_ok())
        {
            return Ok(());
        }
        return Err(format!("{path} does not match any supported shape"));
    }

    if let Some(types) = schema.get("type") {
        let matches = if let Some(kind) = types.as_str() {
            matches_type(kind, value)
        } else {
            types.as_array().is_some_and(|types| {
                types
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|kind| matches_type(kind, value))
            })
        };
        if !matches {
            return Err(format!("{path} has the wrong type"));
        }
    }

    if let Some(choices) = schema.get("enum").and_then(Value::as_array) {
        if !choices.contains(value) {
            return Err(format!("{path} is not a supported value"));
        }
    }

    match value {
        Value::Object(object) => {
            let properties = schema
                .get("properties")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            if schema.get("additionalProperties") == Some(&Value::Bool(false))
                && object.keys().any(|key| !properties.contains_key(key))
            {
                let key = object
                    .keys()
                    .find(|key| !properties.contains_key(*key))
                    .expect("unknown key exists");
                return Err(format!("{path}.{key} is not supported"));
            }
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for key in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(key) {
                        return Err(format!("{path}.{key} is required"));
                    }
                }
            }
            for (key, nested) in object {
                if let Some(property) = properties.get(key) {
                    validate_value(property, nested, &format!("{path}.{key}"))?;
                }
            }
        }
        Value::Array(items) => {
            if schema
                .get("minItems")
                .and_then(Value::as_u64)
                .is_some_and(|minimum| (items.len() as u64) < minimum)
                || schema
                    .get("maxItems")
                    .and_then(Value::as_u64)
                    .is_some_and(|maximum| (items.len() as u64) > maximum)
            {
                return Err(format!("{path} has an unsupported item count"));
            }
            if schema.get("uniqueItems") == Some(&Value::Bool(true)) {
                let mut seen = std::collections::HashSet::new();
                for item in items {
                    let encoded = serde_json::to_string(item).map_err(|error| error.to_string())?;
                    if !seen.insert(encoded) {
                        return Err(format!("{path} must not contain duplicates"));
                    }
                }
            }
            if let Some(item_schema) = schema.get("items") {
                for (index, item) in items.iter().enumerate() {
                    validate_value(item_schema, item, &format!("{path}[{index}]"))?;
                }
            }
        }
        Value::String(text) => {
            let length = text.chars().count() as u64;
            if text.chars().any(char::is_control)
                || schema
                    .get("minLength")
                    .and_then(Value::as_u64)
                    .is_some_and(|minimum| length < minimum)
                || schema
                    .get("maxLength")
                    .and_then(Value::as_u64)
                    .is_some_and(|maximum| length > maximum)
            {
                return Err(format!("{path} is outside its allowed length"));
            }
        }
        Value::Number(number) => {
            let numeric = number
                .as_f64()
                .ok_or_else(|| format!("{path} must be a finite number"))?;
            if !numeric.is_finite()
                || schema
                    .get("minimum")
                    .and_then(Value::as_f64)
                    .is_some_and(|minimum| numeric < minimum)
                || schema
                    .get("maximum")
                    .and_then(Value::as_f64)
                    .is_some_and(|maximum| numeric > maximum)
            {
                return Err(format!("{path} is outside its allowed range"));
            }
            if schema.get("type").and_then(Value::as_str) == Some("integer")
                && number.as_i64().is_none()
                && number.as_u64().is_none()
            {
                return Err(format!("{path} must be an integer"));
            }
        }
        _ => {}
    }
    Ok(())
}

fn matches_type(kind: &str, value: &Value) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "number" => value.is_number(),
        "null" => value.is_null(),
        _ => false,
    }
}

#[derive(Clone, Debug)]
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
}

fn task(db: &Connection, task_id: &str) -> Result<TaskRow> {
    db.query_row(
        "SELECT id,project_id,provider,model,reasoning_effort,mode,status,task_stage,archived,draft,worktree_path,worktree_branch,resume_id FROM sessions WHERE id=?1",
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
        "configure_task" => configure_task(db, client_id, args),
        _ => Err(
            "unsupported_tool: this local MCP task-settings operation is not implemented.".into(),
        ),
    }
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
        .and_then(|content| serde_json::from_str::<Value>(content).ok());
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
        blocked.push(json!({"setting":"mode","state":"full_access_denied","reason":"Full Access tasks cannot be started or configured through local MCP; choose a native approval mode."}));
    }

    let worktree = json!({
        "path":current.worktree_path,
        "branch":current.worktree_branch
    });
    effective["worktree"] = worktree.clone();
    effective["attachments"] = json!({"state":"inapplicable","scope":"turn"});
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
    } else {
        let requested_config = team_state.as_ref().and_then(|state| {
            state
                .get("pendingSetup")
                .and_then(|setup| setup.get("config"))
                .or_else(|| state.get("config"))
        });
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
        } else {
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

fn configure_task(db: &Connection, client_id: &str, args: &Value) -> Result<Value> {
    let task_id = args["task_id"].as_str().expect("schema requires task_id");
    let transaction = db
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;
    let db = &transaction;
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
    if !PROVIDERS.contains(&provider) {
        return Err(
            "invalid_arguments: provider is not supported by the native task model.".into(),
        );
    }
    if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
        return Err("invalid_arguments: model must be a nonempty native model ID under 200 bytes without control characters.".into());
    }
    if !MODES.contains(&mode) || !crate::storage::valid_permission_mode(mode) {
        return Err("invalid_arguments: mode is not a supported native permission mode.".into());
    }
    if mode == "review" && !matches!(provider, "claude" | "glm" | "mimo") {
        return Err("invalid_arguments: review mode is only supported by Claude Code, GLM and MiMo; this provider uses a different native approval contract.".into());
    }
    crate::providers::validate_reasoning_effort(provider, reasoning_effort.as_deref()).map_err(
        |error| {
            format!("invalid_arguments: reasoning_effort is unavailable for {provider}: {error}.")
        },
    )?;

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

    if (provider_changed || model_changed) && has_team_snapshot(db, task_id)? {
        return Err("unsupported_tool: this task has architect team settings; changing its provider or model must use the native architect setup path so its team roster stays consistent.".into());
    }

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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn task_settings_catalog_is_strict_and_exposes_both_tools() {
        let catalog = tool_catalog();
        assert_eq!(catalog.len(), 2);
        assert_eq!(catalog[0]["name"], "configure_task");
        assert_eq!(catalog[1]["name"], "get_task_settings");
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
