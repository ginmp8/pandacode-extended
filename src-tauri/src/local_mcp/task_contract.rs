//! Typed settings wire schemas and validation without native runtime dependencies.
use serde_json::{json, Map, Value};

type Result<T> = std::result::Result<T, String>;

pub(super) const MAX_PENDING_DECISIONS: usize = 64;
pub(super) const MAX_DECISION_OFFSET: usize = 10_000;

pub(super) const PROVIDERS: &[&str] = &[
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

pub(super) const MODES: &[&str] = &["ask", "auto", "review", "plan", "full"];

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
                    "base":{"type":"string","minLength":1,"maxLength":120},
                    "existing":{"type":"boolean"},
                    "idempotency_key":{"type":"string","minLength":1,"maxLength":128}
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
                        "profile_id":{"type":"string","minLength":1,"maxLength":128},
                        "setup":{"type":"object","properties":{
                            "coordinator":{"type":"object","properties":{"provider":{"type":"string","enum":PROVIDERS},"model":{"type":"string","minLength":1,"maxLength":200},"reasoning_effort":{"type":["string","null"],"minLength":1,"maxLength":64}},"required":["provider","model"],"additionalProperties":false},
                            "workers":{"type":"array","minItems":1,"maxItems":8,"items":{"type":"object","properties":{"id":{"type":"string","minLength":1,"maxLength":80},"name":{"type":"string","minLength":1,"maxLength":80},"provider":{"type":"string","enum":PROVIDERS},"model":{"type":"string","minLength":1,"maxLength":200},"reasoning_effort":{"type":["string","null"],"minLength":1,"maxLength":64}},"required":["id","name","provider","model"],"additionalProperties":false}},
                            "max_parallel":{"type":"integer","minimum":1,"maximum":8},
                            "max_assignments":{"type":"integer","minimum":1,"maximum":64}
                        },"required":["coordinator","workers","max_parallel","max_assignments"],"additionalProperties":false}
                    },"additionalProperties":false}
                ]
            },
            "council":{
                "anyOf":[
                    {"type":"null"},
                    {"type":"object","properties":{
                        "target":{"type":"number","minimum":1,"maximum":10},
                        "max_rounds":{"type":"integer","minimum":1,"maximum":100},
                        "reviewers":{"type":"integer","minimum":0,"maximum":8},
                        "reviewer_bot_ids":{"type":"array","maxItems":8,"uniqueItems":true,"items":{"type":"string","minLength":1,"maxLength":128}}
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

fn worker_action_schema(cancel: bool) -> Value {
    let mut properties = json!({
        "task_id":{"type":"string","minLength":1,"maxLength":128},
        "generation":{"type":"integer","minimum":0,"maximum":9007199254740991u64},
        "idempotency_key":{"type":"string","minLength":1,"maxLength":128}
    });
    let mut required = vec!["task_id","generation","idempotency_key"];
    if cancel {
        properties["worker_id"] = json!({"type":"string","minLength":1,"maxLength":128});
        properties["reason"] = json!({"type":"string","minLength":1,"maxLength":1024});
        required.extend(["worker_id","reason"]);
    } else {
        for (key,max) in [("assignment_key",80),("profile_id",80),("name",80),("prompt",8192)] {
            properties[key] = json!({"type":"string","minLength":1,"maxLength":max});
        }
        properties["files"] = json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string","minLength":1,"maxLength":512}});
        properties["depends_on"] = json!({"type":"array","maxItems":64,"uniqueItems":true,"items":{"type":"string","minLength":1,"maxLength":128}});
        properties["read_only"] = json!({"type":"boolean"});
        required.extend(["assignment_key","profile_id","name","prompt","files"]);
    }
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

pub(crate) fn tool_catalog() -> Vec<Value> {
    vec![
        json!({
            "name":"configure_task",
            "description":"Configure one group at a time on an idle pending task owned by this client: native harness/model/effort/mode/project fields, attach its checkout to a worktree, apply per-thread Token Saver settings, select a saved Team profile or explicit coordinator/worker setup, or change Council settings. Use list_team_profiles to discover saved profile IDs. These changes use their native owners and do not start the task. Attachments are per-turn and unsupported here.",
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
            "description":"Read saved requested and effective harness, model, effort, permission, worktree, Token Saver, Team, coordinator and Council settings. Distinguish queued coordinator selection from current native configuration; use get_task_executions for launch evidence.",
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
        json!({"name":"add_task_worker","description":"Queue an additional native worker on an owned active Team generation using an explicit configured worker profile and file scopes. Retries replay its committed assignment receipt.","inputSchema":worker_action_schema(false),"outputSchema":{"type":"object","additionalProperties":true}}),
        json!({"name":"cancel_task_worker","description":"Cancel one queued or running worker in an owned active Team generation using its native ID; protects Council seats and does not cancel unrelated workers.","inputSchema":worker_action_schema(true),"outputSchema":{"type":"object","additionalProperties":true}}),
    ]
}

fn schema_for(name: &str) -> Option<Value> {
    match name {
        "configure_task" => Some(configure_schema()),
        "get_task_settings" => Some(get_schema()),
        "add_task_worker" => Some(worker_action_schema(false)),
        "cancel_task_worker" => Some(worker_action_schema(true)),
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
        if let Some(worktree) = object.get("worktree") {
            if object.len() != 2 {
                return Err("Configure worktree attachment separately from other settings.".into());
            }
            let existing = worktree["existing"].as_bool().unwrap_or(false);
            let base = worktree["base"].as_str();
            if (existing && base.is_some()) || (!existing && base.is_none_or(|value| value.trim().is_empty())) {
                return Err("Choose an existing branch without a base, or specify an explicit base for a new worktree.".into());
            }
        }
        if let Some(team) = object.get("team").and_then(Value::as_object) {
            if team.contains_key("setup") && team.contains_key("profile_id")
                || team.get("enabled").and_then(Value::as_bool) == Some(false) && team.len() > 1 {
                return Err("Choose one enabled team setup or saved profile.".into());
            }
            if let Some(setup) = team.get("setup") {
                if setup["max_parallel"].as_u64() > setup["max_assignments"].as_u64() {
                    return Err("max_parallel cannot exceed max_assignments.".into());
                }
                let mut ids = std::collections::HashSet::new();
                if setup["workers"].as_array().unwrap().iter().any(|worker|
                    !ids.insert(worker["id"].as_str().unwrap())) {
                    return Err("Worker profile IDs must be unique.".into());
                }
            }
        }
        if let Some(ids) = object.get("council").and_then(|v| v.get("reviewer_bot_ids")).and_then(Value::as_array) {
            if ids.len() == 1 {
                return Err("Select zero or at least two reviewer bots.".into());
            }
        }
        if let Some(value) = object.get("token_saver") {
            if value.as_object().is_some_and(Map::is_empty) {
                return Err("token_saver must include packs or level.".into());
            }
        }
    }
    Ok(())
}

pub(super) fn validate_value(schema: &Value, value: &Value, path: &str) -> Result<()> {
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
            if text.chars().any(|ch| ch.is_control() && !(path == "arguments.prompt" && matches!(ch, '\n' | '\r' | '\t')))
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
