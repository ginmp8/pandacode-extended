//! Local MCP JSON-RPC protocol without native desktop or database dependencies.
use super::task_contract;
use serde_json::{json, Value};
use std::{future::Future, pin::Pin};

pub const PROTOCOL_VERSION: &str = "2025-11-25";
pub const MAX_TOOL_RESULT_BYTES: usize = 64 * 1024;
pub const MAX_TOOL_REQUEST_BYTES: usize = 64 * 1024;
const MAX_TEXT_CHARS: usize = 8 * 1024;
#[cfg(test)]
const MAX_CURSOR_CHARS: usize = 1_024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolFailure {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticatedClient {
    pub(super) id: String,
}

impl AuthenticatedClient {
    #[cfg(test)]
    pub(crate) fn from_local_transport(id: String) -> Result<Self, String> {
        let os_identity = id.strip_prefix("win:v1:").is_some_and(|digest| {
            digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        if !os_identity {
            return Err("Invalid authenticated client identity".into());
        }
        Ok(Self { id })
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

pub type ToolCall<'a> = Pin<Box<dyn Future<Output = Result<Value, ToolFailure>> + Send + 'a>>;

pub trait ToolExecutor: Send {
    fn call<'a>(
        &'a mut self,
        client: &'a AuthenticatedClient,
        name: &'a str,
        arguments: &'a Value,
    ) -> ToolCall<'a>;
}

pub struct Protocol<E> {
    client: AuthenticatedClient,
    executor: E,
}

impl<E: ToolExecutor> Protocol<E> {
    pub fn new(client: AuthenticatedClient, executor: E) -> Self {
        Self { client, executor }
    }

    pub async fn handle(&mut self, input: &str) -> Option<Value> {
        if input.len() > MAX_TOOL_REQUEST_BYTES {
            return Some(rpc_error(
                Value::Null,
                -32600,
                "Request exceeds the size limit",
            ));
        }
        let request: Value = match serde_json::from_str(input) {
            Ok(request) => request,
            Err(_) => return Some(rpc_error(Value::Null, -32700, "Parse error")),
        };
        let id = request.get("id").cloned();
        if id
            .as_ref()
            .is_some_and(|value| !value.is_string() && !value.is_i64() && !value.is_u64())
        {
            return Some(rpc_error(Value::Null, -32600, "Invalid request ID"));
        }
        if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || request.get("method").and_then(Value::as_str).is_none()
        {
            return id.map(|id| rpc_error(id, -32600, "Invalid request"));
        }
        let method = request["method"].as_str().unwrap();
        id.as_ref()?;
        let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
        let result = match method {
            "notifications/initialized" if id.is_none() => return None,
            "initialize" => Some(Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "pandacode-desktop", "version": "1"}
            }))),
            "ping" => Some(Ok(json!({}))),
            "tools/list" => Some(Ok(json!({"tools": tool_catalog()}))),
            "tools/call" => match call_params(&params) {
                Ok((name, arguments)) => Some(Ok(self.tool_call(name, arguments).await)),
                Err(message) => Some(Err((-32602, message))),
            },
            "notifications/cancelled" if id.is_none() => return None,
            _ => Some(Err((-32601, "Method not found".to_owned()))),
        };
        let id = id?;
        Some(match result.unwrap() {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err((code, message)) => rpc_error(id, code, &message),
        })
    }

    async fn tool_call(&mut self, name: &str, arguments: &Value) -> Value {
        if !tool_schema(name).is_some() {
            return tool_error("unknown_tool", "Unknown tool", false);
        }
        if let Err(message) = validate_arguments(name, arguments) {
            return tool_error("invalid_arguments", &message, false);
        }
        match self.executor.call(&self.client, name, arguments).await {
            Ok(value) => {
                let value = bounded_redacted(value);
                json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value,"isError":false})
            }
            Err(failure) => tool_error(&failure.code, &failure.message, failure.retryable),
        }
    }
}

fn call_params(params: &Value) -> Result<(&str, &Value), String> {
    if !params.is_object() {
        return Err("params must be an object".into());
    }
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or("name must be a string")?;
    let arguments = params
        .get("arguments")
        .filter(|v| v.is_object())
        .ok_or("arguments must be an object")?;
    if params
        .as_object()
        .unwrap()
        .keys()
        .any(|key| key != "name" && key != "arguments")
    {
        return Err("unknown parameter".into());
    }
    Ok((name, arguments))
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn tool_error(code: &str, message: &str, retryable: bool) -> Value {
    let result = json!({"code": clipped(code, 80), "message": redacted_text(message, MAX_TEXT_CHARS), "retryable": retryable});
    json!({"content":[{"type":"text","text":result.to_string()}],"structuredContent":result,"isError":true})
}

fn clipped(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub(super) struct ModelCatalogEffort {
    pub(super) id: String,
    pub(super) name: String,
}

pub(super) struct ModelCatalogRow {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) reasoning_efforts: Vec<ModelCatalogEffort>,
    pub(super) default_reasoning_effort: Option<String>,
    pub(super) context_window: Option<u64>,
}

pub(super) fn model_page(
    models: &[ModelCatalogRow],
    offset: usize,
    limit: usize,
    effort_usable: impl Fn(&str) -> bool,
) -> Value {
    const PAGE_BYTES: usize = 48 * 1024;
    const EFFORTS: usize = 8;
    fn preview(value: &str, maximum: usize) -> (String, bool) {
        let clean: String = value.chars().filter(|c| !c.is_control()).collect();
        let safe = redacted_text(&clean, maximum);
        let changed = safe != value;
        (safe, changed)
    }

    let end = offset.saturating_add(limit).min(models.len());
    let mut items = Vec::new();
    let mut omitted = 0usize;
    let mut consumed = offset.min(models.len());
    for model in models.iter().skip(offset).take(end.saturating_sub(offset)) {
        // Same native ID boundary as create/configure, not character-count only.
        if model.id.is_empty() || model.id.len() > 200 || model.id.chars().any(char::is_control) {
            omitted += 1;
            consumed += 1;
            continue;
        }
        let (name, name_preview) = preview(&model.name, 80);
        let default_usable = model.default_reasoning_effort.as_deref().is_none_or(&effort_usable);
        let mut efforts = Vec::new();
        let mut complete = default_usable;
        for effort in &model.reasoning_efforts {
            if !effort_usable(&effort.id) {
                complete = false;
                continue;
            }
            if efforts.len() == EFFORTS {
                complete = false;
                break;
            }
            let (effort_name, effort_preview) = preview(&effort.name, 48);
            let mut entry = json!({"id":effort.id,"name":effort_name});
            if effort_preview { entry["namePreview"] = json!(true); }
            efforts.push(entry);
        }
        let mut item = json!({"id":model.id,"name":name,"reasoningEfforts":efforts,
            "defaultReasoningEffort":default_usable.then_some(model.default_reasoning_effort.as_deref()).flatten(),"contextWindow":model.context_window});
        if name_preview { item["namePreview"] = json!(true); }
        if !complete {
            item["metadataOmitted"] = json!(true);
            item["reasoningEffortsComplete"] = json!(false);
        }
        let mut candidate = items.clone();
        candidate.push(item);
        let page = json!({"items":candidate,"nextOffset":(consumed+1<models.len()).then_some(consumed+1),"omitted":omitted});
        if serde_json::to_vec(&page).map_or(true, |bytes| bytes.len() > PAGE_BYTES) {
            // Do not skip a usable ID merely because the current page is full.
            // A single bounded item fits this budget by construction.
            if !items.is_empty() { break; }
            omitted += 1;
            consumed += 1;
            continue;
        }
        items = candidate;
        consumed += 1;
    }
    let mut page = json!({"items":items,"nextOffset":(consumed<models.len()).then_some(consumed)});
    if omitted > 0 { page["omitted"] = json!(omitted); }
    page
}


fn bounded_redacted(mut value: Value) -> Value {
    redact(&mut value);
    if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > MAX_TOOL_RESULT_BYTES) {
        return json!({"truncated":true,"reason":"output_limit"});
    }
    value
}

pub(super) fn redacted_text(text: &str, max_chars: usize) -> String {
    let mut text = clipped(text, max_chars);
    for marker in [
        "secret", "token", "credential", "password", "api_key", "apikey",
    ] {
        let lower = text.to_ascii_lowercase();
        let mut offset = 0;
        let mut copied = 0;
        let mut redacted = String::new();
        while let Some(found) = lower.get(offset..).and_then(|tail| tail.find(marker)) {
            let start = offset + found + marker.len();
            let separator = text[start..].char_indices()
                .find(|(_, character)| !character.is_ascii_whitespace());
            if let Some((separator_index, separator_char)) = separator {
                if matches!(separator_char, '=' | ':') {
                    let value_start = start + separator_index + separator_char.len_utf8();
                    let value_start = value_start + text[value_start..].len() - text[value_start..].trim_start().len();
                    let value_end = text[value_start..].find(char::is_whitespace)
                        .map_or(text.len(), |length| value_start + length);
                    redacted.push_str(&text[copied..value_start]);
                    redacted.push_str("[redacted]");
                    copied = value_end;
                    offset = value_end;
                    continue;
                }
            }
            offset = start;
        }
        if copied != 0 {
            redacted.push_str(&text[copied..]);
            text = redacted;
        }
    }
    clipped(&text, max_chars)
}

fn redact(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (key, value) in object.iter_mut() {
                let key = key.to_ascii_lowercase();
                if key == "tokensaver" || key == "token_saver" {
                    redact(value);
                    continue;
                }
                if [
                    "secret",
                    "token",
                    "credential",
                    "password",
                    "api_key",
                    "apikey",
                ]
                .iter()
                .any(|needle| key.contains(needle))
                {
                    *value = Value::String("[redacted]".into());
                } else {
                    redact(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::String(text) if text.chars().count() > MAX_TEXT_CHARS => {
            *text = clipped(text, MAX_TEXT_CHARS)
        }
        _ => {}
    }
}

fn tool_catalog() -> Vec<Value> {
    let mut tools: Vec<Value> = [
        ("list_harnesses", "Discover local installed harness types without exposing executable paths", json!({"type":"object","properties":{},"additionalProperties":false})),
        ("list_models", "Discover a harness's advertised model IDs and reasoning efforts; no inference", json!({"type":"object","properties":{"provider":{"type":"string","enum":task_contract::PROVIDERS},"offset":{"type":"integer","minimum":0,"maximum":10000},"limit":{"type":"integer","minimum":1,"maximum":10}},"required":["provider"],"additionalProperties":false})),
        ("list_team_profiles", "Page saved Team profile IDs and model selections for use in an authorized project; configuration only, no lead guidance, native launch or global settings changes", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"offset":{"type":"integer","minimum":0,"maximum":10000},"limit":{"type":"integer","minimum":1,"maximum":4},"snapshot":{"type":"boolean"},"snapshot_revision":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["project_id"],"additionalProperties":false})),
        ("list_council_reviewers", "Discover native Council reviewer eligibility for a task owned by this client", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"offset":{"type":"integer","minimum":0,"maximum":10000},"limit":{"type":"integer","minimum":1,"maximum":16}},"required":["task_id"],"additionalProperties":false})),
        ("get_capability_inventory", "Read the versioned public action permission matrix and explicit unsupported workflow operations; pairing is required, but an owner grant is not", json!({"type":"object","properties":{},"additionalProperties":false})),
        ("list_projects", "Page registered projects available to this client using the durable project ID cursor", json!({"type":"object","properties":{"cursor":{"type":"string","maxLength":128},"limit":{"type":"integer","minimum":1,"maximum":20}},"additionalProperties":false})),
        ("create_project", "Create and register a new project folder under an existing local directory", json!({"type":"object","properties":{"parent_path":{"type":"string","minLength":1,"maxLength":4096},"name":{"type":"string","minLength":1,"maxLength":80},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["parent_path","name","idempotency_key"],"additionalProperties":false})),
        ("register_project", "Register an existing local project folder without moving it", json!({"type":"object","properties":{"path":{"type":"string","minLength":1,"maxLength":4096},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["path","idempotency_key"],"additionalProperties":false})),
        ("list_project_branches", "Page native local branches in an authorized registered project; the native catalog is capped at 200 branches", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"offset":{"type":"integer","minimum":0,"maximum":200},"limit":{"type":"integer","minimum":1,"maximum":10}},"required":["project_id"],"additionalProperties":false})),
        ("list_project_worktrees", "Page registered worktree associations for tasks owned by this client in the specified project; follow the opaque nextCursor; legacy raw task ID cursors are unbound; does not enumerate other clients' checkouts or prove filesystem existence", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":148},"limit":{"type":"integer","minimum":1,"maximum":10}},"required":["project_id"],"additionalProperties":false})),
        ("list_tasks", "List tasks in a project; follow the opaque nextCursor in descending task creation order", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":1024},"limit":{"type":"integer","minimum":1,"maximum":100}},"required":["project_id"],"additionalProperties":false})),
        ("create_task", "Create a pending task in a registered project; submit_turn is the separate native start operation", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"provider":{"type":"string","minLength":1,"maxLength":40},"model":{"type":"string","minLength":1,"maxLength":200},"mode":{"type":"string","enum":["ask","auto","review","plan","full"]},"title":{"type":"string","minLength":1,"maxLength":160},"description":{"type":"string","maxLength":8192},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["project_id","provider","model","title","description","idempotency_key"],"additionalProperties":false})),
        ("submit_turn", "Admit a turn to a pending or settled local task with optional small inline image attachments; retry returns the same durable turn ID, not a harness-start assertion", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"prompt":{"type":"string","minLength":1,"maxLength":8192},"idempotency_key":{"type":"string","minLength":1,"maxLength":128},"attachments":{"type":"array","maxItems":4,"items":{"type":"object","properties":{"kind":{"type":"string","enum":["image"]},"name":{"type":"string","minLength":1,"maxLength":128},"data_url":{"type":"string","minLength":1,"maxLength":40960}},"required":["kind","name","data_url"],"additionalProperties":false}}},"required":["task_id","prompt","idempotency_key"],"additionalProperties":false})),
        ("steer_task", "Send an additional instruction to one exact running native task execution without starting a replacement run; retries replay its acceptance receipt", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"run_id":{"type":"string","minLength":1,"maxLength":128},"prompt":{"type":"string","minLength":1,"maxLength":8192},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","run_id","prompt","idempotency_key"],"additionalProperties":false})),
        ("resume_task_team", "Resume the exact paused, failed or interrupted native Team objective; accepted recovery is not a launch receipt", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"generation":{"type":"integer","minimum":0,"maximum":9007199254740991u64},"snapshot_revision":{"type":"integer","minimum":0,"maximum":9007199254740991u64},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","generation","snapshot_revision","idempotency_key"],"additionalProperties":false})),
        ("get_task_status", "Read a task's canonical status and native approval/input state; optionally page owned decisions with decision_offset/decision_limit (each call is a live snapshot; pages are not bound across calls)", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"decision_offset":{"type":"integer","minimum":0,"maximum":task_contract::MAX_DECISION_OFFSET},"decision_limit":{"type":"integer","minimum":1,"maximum":task_contract::MAX_PENDING_DECISIONS}},"required":["task_id"],"additionalProperties":false})),
        ("get_task_results", "Read redacted saved assistant results from an owned task or its worker, optionally restricted to a recorded run_id; follow nextCursor across messages and within long messages, no tool or user transcript; oversized messages are explicitly withheld", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"run_id":{"type":"string","minLength":1,"maxLength":128},"worker_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":48},"limit":{"type":"integer","minimum":1,"maximum":4}},"required":["task_id"],"additionalProperties":false})),
        ("list_task_workers", "List owned Team workers with their native saved configuration and status; optionally bind a page to the exact current generation and snapshot_revision pair, which returns stale_snapshot if the Team changed; saved settings are not launch evidence", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"offset":{"type":"integer","minimum":0,"maximum":10000},"limit":{"type":"integer","minimum":1,"maximum":10},"generation":{"type":"integer","minimum":0,"maximum":9007199254740991u64},"snapshot_revision":{"type":"integer","minimum":0,"maximum":9007199254740991u64}},"required":["task_id"],"additionalProperties":false})),
        ("get_task_executions", "Page durable native execution records, or refresh one known run_id once per call without a cursor; exact refreshes return no cursor, while aggregate pages use matching versioned cursors (legacy numeric cursors are unbound); distinguish prepared configuration, provider handoff, native acknowledgement and provider-reported settings", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"run_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":39},"limit":{"type":"integer","minimum":1,"maximum":10}},"required":["task_id"],"additionalProperties":false})),
        ("get_task_events", "Page ordered redacted native lifecycle progress for an owned task and its workers; optionally select one exact run_id and worker_id, which requires run_id; no raw transcript, bounded per-run history and explicit omissions; follow matching versioned cursors, while legacy numeric cursors are unbound", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"run_id":{"type":"string","minLength":1,"maxLength":128},"worker_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":87},"limit":{"type":"integer","minimum":1,"maximum":50}},"required":["task_id"],"additionalProperties":false})),
        ("get_task_workspace", "Read a bounded current Git status page from the owned task's registered native checkout; no arbitrary filesystem paths", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"offset":{"type":"integer","minimum":0,"maximum":100000},"limit":{"type":"integer","minimum":1,"maximum":8}},"required":["task_id"],"additionalProperties":false})),
        ("get_task_tests", "Page bounded native Codex test receipts for an owned task and optional worker or exact run_id; keep task_id, run_id and worker_id selectors on every page; continuation cursors are selector-bound; never return raw command output or CI claims", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"run_id":{"type":"string","minLength":1,"maxLength":128},"worker_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":39},"limit":{"type":"integer","minimum":1,"maximum":10}},"required":["task_id"],"additionalProperties":false})),
        ("get_task_changes", "Page immutable native turn-change capture metadata from an owned task or worker; optionally filter by an exactly linked native run, preserving attribution and concurrent flags without raw patches", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"worker_id":{"type":"string","minLength":1,"maxLength":128},"run_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":42},"limit":{"type":"integer","minimum":1,"maximum":8}},"required":["task_id"],"additionalProperties":false})),
        ("get_task_delivery", "Inspect the exact local worktree HEAD and staged content digest before delivery", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id"],"additionalProperties":false})),
        ("stage_task_files", "Stage only explicitly selected changed files on an owned, settled worktree", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"branch":{"type":"string","minLength":1,"maxLength":128},"expected_head":{"type":"string","minLength":40,"maxLength":64},"paths":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"string","minLength":1,"maxLength":500}},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","branch","expected_head","paths","idempotency_key"],"additionalProperties":false})),
        ("commit_task", "Commit the exact staged content on an owned, settled worktree using native Git hooks and signing", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"branch":{"type":"string","minLength":1,"maxLength":128},"expected_head":{"type":"string","minLength":40,"maxLength":64},"staged_sha256":{"type":"string","minLength":64,"maxLength":64},"message":{"type":"string","minLength":1,"maxLength":4096},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","branch","expected_head","staged_sha256","message","idempotency_key"],"additionalProperties":false})),
        ("push_task", "Publish exactly one task branch and pinned commit to the registered GitHub origin without force, mirror, tags or submodule pushes", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"branch":{"type":"string","minLength":1,"maxLength":128},"expected_head":{"type":"string","minLength":40,"maxLength":64},"repository":{"type":"string","minLength":3,"maxLength":200},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","branch","expected_head","repository","idempotency_key"],"additionalProperties":false})),
        ("create_draft_pr", "Create a draft PR for the already-pushed exact task branch in its registered GitHub repository; never push, merge or mark ready", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"branch":{"type":"string","minLength":1,"maxLength":128},"expected_head":{"type":"string","minLength":40,"maxLength":64},"repository":{"type":"string","minLength":3,"maxLength":200},"base":{"type":"string","minLength":1,"maxLength":200},"title":{"type":"string","minLength":1,"maxLength":256},"body":{"type":"string","maxLength":8192},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","branch","expected_head","repository","base","title","body","idempotency_key"],"additionalProperties":false})),
        ("cancel_task", "Stop a running task owned by this client", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","idempotency_key"],"additionalProperties":false})),
    ].into_iter().map(|(name, description, input_schema)| json!({
        "name":name,
        "description":description,
        "inputSchema":input_schema,
        "outputSchema":{"type":"object","properties":{"status":{"type":"string"},"items":{"type":"array"},"nextCursor":{"type":["string","null"],"maxLength":1024}},"additionalProperties":true}
    }))
        .collect();
    tools.extend(task_contract::tool_catalog());
    tools
}

/// Describes the required authority, not the current client's grants or runtime proof.
/// Keep this exhaustive against the public tool catalog in the contract test.
pub(super) fn capability_inventory() -> Value {
    let actions = tool_catalog().into_iter().map(|tool| {
        let name = tool["name"].as_str().expect("catalog tool name");
        let (grants, scope, conditional) = match name {
            "get_capability_inventory" => (vec![], "public_paired", ""),
            "list_harnesses" | "list_models" | "list_projects" => (vec!["read"], "granted_projects", ""),
            "create_project" | "register_project" => (vec!["manageProjects"], "all_projects", ""),
            "list_project_branches" | "list_project_worktrees" | "list_tasks" |
            "get_task_status" => (vec!["read"], "granted_project", ""),
            "get_task_settings" => (vec!["read"], "granted_project", "teams to inspect Team/Council settings"),
            "list_team_profiles" => (vec!["read", "teams"], "granted_project", "saved profile selection only; no launch evidence"),
            "list_council_reviewers" => (vec!["read", "configureTasks", "teams"], "owned_task", "fullAccess when configuring a full-mode task"),
            "create_task" => (vec!["createTasks"], "granted_project", "fullAccess for full mode"),
            "configure_task" => (vec!["configureTasks"], "owned_task", "teams for Team/Council; fullAccess for full mode"),
            "submit_turn" => (vec!["submitTurns"], "owned_task", "teams for Team; fullAccess for full mode; settled local task only"),
            "steer_task" => (vec!["submitTurns"], "owned_task", "exact active root run; teams for Team; fullAccess for full mode"),
            "resume_task_team" => (vec!["submitTurns", "teams"], "owned_task", "exact paused/failed/interrupted Team revision and generation; fullAccess for full mode"),
            "get_task_delivery" => (vec!["read"], "owned_task", "verified attached worktree; local snapshot only"),
            "stage_task_files" | "commit_task" => (vec!["commitTasks"], "owned_task", "settled attached worktree; exact branch and HEAD; explicit paths or staged digest"),
            "push_task" => (vec!["pushTasks"], "owned_task", "settled clean worktree; exact branch and HEAD; verified GitHub origin; no force"),
            "create_draft_pr" => (vec!["draftPullRequests"], "owned_task", "settled clean worktree; exact pushed HEAD; existing base; draft only"),
            "cancel_task" => (vec!["cancelTasks"], "owned_task", "running or waiting task"),
            "add_task_worker" => (vec!["submitTurns", "teams"], "owned_task", "fullAccess for full mode; active Team generation"),
            "cancel_task_worker" => (vec!["cancelTasks", "teams"], "owned_task", "active Team generation"),
            "get_task_results" | "list_task_workers" | "get_task_executions" |
            "get_task_workspace" | "get_task_tests" | "get_task_changes" | "get_task_events" =>
                (vec!["read"], "owned_task", ""),
            _ => (vec![], "unclassified", ""),
        };
        json!({"tool":name,"state":"implemented","requiredGrants":grants,
            "scope":scope,"conditional":conditional})
    }).collect::<Vec<_>>();
    json!({"inventoryVersion":6,"transport":"windows_desktop_stdio",
        "readPolicy":"Any granted non-fullAccess capability implies read within the granted project scope.",
        "evidencePolicy":"Implemented identifies an exposed native or protocol path, not a successful real harness run.",
        "actions":actions,
        "unsupported":[
            {"operation":"document_or_folder_attachments","state":"not_exposed","nextAction":"Only bounded inline images are supported by submit_turn."},
            {"operation":"external_rook_connection","state":"external_setup_required","nextAction":"Verify the authorized external client path to the running Windows desktop."}
        ]})
}

fn tool_schema(name: &str) -> Option<Value> {
    tool_catalog().into_iter().find(|tool| tool["name"] == name)
}

pub fn validate_arguments(name: &str, args: &Value) -> Result<(), String> {
    if name == "list_team_profiles" {
        let revision = args.get("snapshot_revision");
        if revision.is_some_and(|value| !value.as_str().is_some_and(|text|
            text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()))) {
            return Err("invalid_arguments: snapshot_revision must be a lowercase SHA-256 token.".into());
        }
        if args.get("snapshot").is_some_and(|value| !value.is_boolean()) {
            return Err("invalid_arguments: snapshot must be a boolean.".into());
        }
    }
    if task_contract::tool_catalog()
        .iter()
        .any(|tool| tool["name"].as_str() == Some(name))
    {
        return task_contract::validate_arguments(name, args);
    }
    let schema = tool_schema(name).ok_or_else(|| "Unknown tool".to_owned())?;
    let args = args.as_object().ok_or("arguments must be an object")?;
    let properties = schema["inputSchema"]["properties"].as_object().unwrap();
    if args.keys().any(|key| !properties.contains_key(key)) {
        return Err("arguments contain an unknown property".into());
    }
    for required in schema["inputSchema"]["required"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let required = required.as_str().unwrap();
        if !args.contains_key(required) {
            return Err(format!("missing required property: {required}"));
        }
    }
    for (key, value) in args {
        let property = &properties[key];
        match property["type"].as_str() {
            Some("string") => {
                let text = value
                    .as_str()
                    .ok_or_else(|| format!("{key} must be a string"))?;
                let count = text.chars().count();
                if text.contains('\0')
                    || count < property["minLength"].as_u64().unwrap_or(0) as usize
                    || count > property["maxLength"].as_u64().unwrap_or(usize::MAX as u64) as usize
                {
                    return Err(format!("{key} is outside its allowed length"));
                }
                if key == "prompt"
                    && matches!(name, "submit_turn" | "steer_task")
                    && text.trim().is_empty()
                {
                    return Err("prompt must contain non-whitespace text".into());
                }
                if property["enum"]
                    .as_array()
                    .is_some_and(|values| !values.iter().any(|value| value.as_str() == Some(text)))
                {
                    return Err(format!("{key} is not a supported value"));
                }
            }
            Some("integer") => {
                let integer = value
                    .as_u64()
                    .ok_or_else(|| format!("{key} must be a positive integer"))?;
                if integer < property["minimum"].as_u64().unwrap_or(0)
                    || integer > property["maximum"].as_u64().unwrap_or(u64::MAX)
                {
                    return Err(format!("{key} is outside its allowed range"));
                }
            }
            Some("boolean") => {
                if !value.is_boolean() { return Err(format!("{key} must be a boolean")); }
            }
            Some("array") if name == "stage_task_files" && key == "paths" => {
                task_contract::validate_value(property, value, "arguments.paths")?;
            }
            Some("array") if name == "submit_turn" && key == "attachments" => {
                task_contract::validate_value(property, value, "arguments.attachments")?;
                let mut total = 0usize;
                for attachment in value.as_array().expect("validated array") {
                    let filename = attachment["name"].as_str().expect("validated name");
                    let url = attachment["data_url"].as_str().expect("validated data");
                    if filename.trim().is_empty() || filename.contains(['/', '\\', ':', '(', ')']) {
                        return Err("attachments require a simple display filename".into());
                    }
                    let (prefix, encoded) = url.split_once(',').ok_or("invalid inline image data")?;
                    if !matches!(prefix,"data:image/png;base64"|"data:image/jpeg;base64"|"data:image/webp;base64")
                        || encoded.is_empty() || encoded.len()%4!=0
                        || !encoded.bytes().all(|b|b.is_ascii_alphanumeric() || b"+/=".contains(&b)) {
                        return Err("attachments require inline PNG, JPEG or WebP base64 data".into());
                    }
                    total=total.saturating_add(url.len());
                    if total>40*1024 {
                        return Err("combined inline attachment data exceeds 40 KiB".into());
                    }
                }
            }
            _ => return Err(format!("unsupported schema for {key}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn model_fixture_effort(id: &str) -> bool {
        !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }

    #[test]
    fn model_page_matches_native_selection_constraints() {
        let make = |id: String, name: String, efforts: Vec<ModelCatalogEffort>, default: Option<String>| ModelCatalogRow {
            id, name, reasoning_efforts: efforts,
            default_reasoning_effort: default, context_window: None,
        };
        let models = [
            make("bad\nmodel".into(), "Bad".into(), vec![], None),
            make("界".repeat(68), "Oversized bytes".into(), vec![], None),
            make("exact-valid".into(), "A".repeat(90), vec![
                ModelCatalogEffort { id: "high".into(), name: "High".into() },
                ModelCatalogEffort { id: "bad\nflag".into(), name: "Invalid".into() },
            ], Some("".into())),
        ];
        let page = model_page(&models, 0, 3, model_fixture_effort);
        assert_eq!(page["omitted"], 2, "native selection rejects control IDs and IDs exceeding 200 bytes");
        let item = &page["items"][0];
        assert_eq!(item["id"], "exact-valid");
        assert_eq!(item["reasoningEfforts"], json!([{"id":"high","name":"High"}]));
        assert_eq!(item["defaultReasoningEffort"], Value::Null);
        assert_eq!(item["metadataOmitted"], true);
        assert_eq!(item["namePreview"], true);
        assert_eq!(item["reasoningEffortsComplete"], false);
    }

    #[test]
    fn model_page_overflow_preserves_traversal_state() {
        let models = (0..11)
            .map(|index| ModelCatalogRow {
                id: format!("model-{index}"),
                name: "😀\\\n".repeat(1000),

                reasoning_efforts: (0..100)
                    .map(|effort| ModelCatalogEffort {
                        id: format!("effort-{effort}"),
                        name: "😀\\\n".repeat(1000),

                    })
                    .collect(),
                default_reasoning_effort: None,
                context_window: None,
            })
            .collect::<Vec<_>>();
        let page = bounded_redacted(model_page(&models, 0, 10, model_fixture_effort));
        assert_eq!(page["nextOffset"], 10);
        assert_eq!(page["items"][0]["id"], "model-0");
        assert_eq!(page["items"][0]["reasoningEffortsComplete"], false);
        assert!(page["items"][0]["metadataOmitted"].as_bool().unwrap());
        assert!(serde_json::to_vec(&page).unwrap().len() <= 48 * 1024);
    }

    #[test]
    fn model_page_preserves_small_shape_and_advances_over_unusable_rows() {
        let models = vec![
            ModelCatalogRow {
                id: "m😀-id".into(),
                name: "Display".into(),

                reasoning_efforts: vec![ModelCatalogEffort {
                    id: "e-1".into(),
                    name: "Effort".into(),

                }],
                default_reasoning_effort: None,
                context_window: None,
            },
            ModelCatalogRow {
                id: "x".repeat(201),
                name: "unusable".into(),

                reasoning_efforts: vec![],
                default_reasoning_effort: None,
                context_window: None,
            },
            ModelCatalogRow {
                id: "tail".into(),
                name: "Tail".into(),

                reasoning_efforts: vec![],
                default_reasoning_effort: None,
                context_window: None,
            },
        ];
        let first = model_page(&models, 0, 2, model_fixture_effort);
        assert_eq!(
            first["items"][0],
            json!({"id":"m😀-id","name":"Display","reasoningEfforts":[{"id":"e-1","name":"Effort"}],"defaultReasoningEffort":null,"contextWindow":null})
        );
        assert_eq!(first["nextOffset"], 2);
        assert_eq!(first["omitted"], 1);
        assert_eq!(model_page(&models, 2, 10, model_fixture_effort)["items"][0]["id"], "tail");
    }

    #[test]
    fn one_oversized_catalog_row_keeps_the_page_continuation() {
        let models = vec![
            ModelCatalogRow {
                id: "large".into(), name: "Large".into(),
                reasoning_efforts: (0..100).map(|index| ModelCatalogEffort {
                    id: format!("effort-{index}"), name: "\u{0001}😀\\".repeat(1000),
                }).collect(), default_reasoning_effort: None, context_window: None,
            },
            ModelCatalogRow { id: "next".into(), name: "Next".into(),
                reasoning_efforts: vec![], default_reasoning_effort: None, context_window: None },
            ModelCatalogRow { id: "later".into(), name: "Later".into(),
                reasoning_efforts: vec![], default_reasoning_effort: None, context_window: None },
        ];
        let page = model_page(&models, 0, 2, model_fixture_effort);
        assert_eq!(page["nextOffset"], 2);
        assert_eq!(page["items"][0]["reasoningEffortsComplete"], false);
        assert_eq!(page["items"][1]["id"], "next");
        assert!(serde_json::to_vec(&page).unwrap().len() <= 48 * 1024);
    }

    #[test]
    fn execution_refresh_accepts_only_a_bounded_run_id() {
        assert!(validate_arguments("get_task_executions",&json!({"task_id":"task","run_id":"run"})).is_ok());
        assert!(validate_arguments("get_task_executions",&json!({"task_id":"task","cursor":"4"})).is_ok());
        assert!(validate_arguments("get_task_executions",&json!({"task_id":"task","run_id":""})).is_err());
        assert!(validate_arguments("get_task_executions",&json!({"task_id":"task","run_id":"r".repeat(129)})).is_err());
    }

    #[test]
    fn task_test_run_selector_is_bounded() {
        assert!(validate_arguments("get_task_tests",&json!({"task_id":"task","run_id":"run"})).is_ok());
        assert!(validate_arguments("get_task_tests",&json!({"task_id":"task","run_id":""})).is_err());
        assert!(validate_arguments("get_task_tests",&json!({"task_id":"task","run_id":"r".repeat(129)})).is_err());
        assert!(validate_arguments("get_task_tests",&json!({"task_id":"task","cursor":"c".repeat(39)})).is_ok());
        assert!(validate_arguments("get_task_tests",&json!({"task_id":"task","cursor":"c".repeat(40)})).is_err());
    }

    #[test]
    fn task_event_run_and_worker_selectors_are_bounded() {
        assert!(validate_arguments("get_task_events",&json!({"task_id":"task","run_id":"run","worker_id":"worker"})).is_ok());
        assert!(validate_arguments("get_task_events",&json!({"task_id":"task","worker_id":"worker"})).is_ok());
        assert!(validate_arguments("get_task_events",&json!({"task_id":"task","run_id":""})).is_err());
        assert!(validate_arguments("get_task_events",&json!({"task_id":"task","worker_id":""})).is_err());
        assert!(validate_arguments("get_task_events",&json!({"task_id":"task","run_id":"r".repeat(129)})).is_err());
        assert!(validate_arguments("get_task_events",&json!({"task_id":"task","worker_id":"w".repeat(129)})).is_err());
    }

    #[tokio::test]
    async fn blank_task_prompts_never_reach_the_executor() {
        let mut protocol = Protocol::new(client("a"), InertExecutor::default());

        for tool in ["submit_turn", "steer_task"] {
            for prompt in [" ", "\t\r\n", "\u{2003}\u{00a0}"] {
                let mut arguments = json!({"task_id":"t1","prompt":prompt,"idempotency_key":"key"});
                if tool == "steer_task" {
                    arguments["run_id"] = json!("run-1");
                }
                let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                    "params":{"name":tool,"arguments":arguments}});
                let response = protocol.handle(&request.to_string()).await.unwrap();
                assert_eq!(response["result"]["isError"], true, "{tool} accepted blank text");
                assert!(protocol.executor.calls.is_empty(), "{tool} reached task admission");
            }

            let actual_prompt = "\n  Run the tests.\n";
            let mut arguments = json!({"task_id":"t1","prompt":actual_prompt,"idempotency_key":"key"});
            if tool == "steer_task" {
                arguments["run_id"] = json!("run-1");
            }
            let request = json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
                "params":{"name":tool,"arguments":arguments}});
            protocol.handle(&request.to_string()).await.unwrap();
            assert_eq!(protocol.executor.calls.pop().unwrap().2["prompt"], actual_prompt);
        }
    }

    #[derive(Default)]
    struct InertExecutor {
        calls: Vec<(String, String, Value)>,
        results: HashMap<String, Value>,
    }

    impl ToolExecutor for InertExecutor {
        fn call<'a>(
            &'a mut self,
            client: &'a AuthenticatedClient,
            name: &'a str,
            arguments: &'a Value,
        ) -> ToolCall<'a> {
            Box::pin(async move {
                self.calls
                    .push((client.id().to_owned(), name.to_owned(), arguments.clone()));
                Ok(self
                    .results
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| json!({"status":"queued"})))
            })
        }
    }

    fn client(id: &str) -> AuthenticatedClient {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(id.as_bytes());
        let mut hex = String::with_capacity(64);
        for byte in digest {
            use std::fmt::Write;
            write!(&mut hex, "{byte:02x}").unwrap();
        }
        AuthenticatedClient::from_local_transport(format!("win:v1:{hex}")).unwrap()
    }

    #[tokio::test]
    async fn discovery_exposes_closed_schemas_for_the_global_contract() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        let response = protocol
            .handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
            .await
            .unwrap();
        let tools = response["result"]["tools"].as_array().unwrap();
        let names: Vec<_> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "list_harnesses",
                "list_models",
                "list_team_profiles",
                "list_council_reviewers",
                "get_capability_inventory",
                "list_projects",
                "create_project",
                "register_project",
                "list_project_branches",
                "list_project_worktrees",
                "list_tasks",
                "create_task",
                "submit_turn",
                "steer_task",
                "resume_task_team",
                "get_task_status",
                "get_task_results",
                "list_task_workers",
                "get_task_executions",
                "get_task_events",
                "get_task_workspace",
                "get_task_tests",
                "get_task_changes",
                "get_task_delivery",
                "stage_task_files",
                "commit_task",
                "push_task",
                "create_draft_pr",
                "cancel_task",
                "configure_task",
                "get_task_settings",
                "add_task_worker",
                "cancel_task_worker"
            ]
        );
        assert!(tools
            .iter()
            .all(|tool| tool["inputSchema"]["additionalProperties"] == false));
        let changes = tool_schema("get_task_changes").unwrap();
        assert!(changes["inputSchema"]["properties"].get("run_id").is_some());
        validate_arguments("get_task_changes", &json!({"task_id":"task","run_id":"run"})).unwrap();
    }

    #[test]
    fn resume_team_schema_requires_exact_generation_revision_and_key() {
        let valid=json!({"task_id":"task","generation":2,"snapshot_revision":4,"idempotency_key":"resume"});
        assert!(validate_arguments("resume_task_team",&valid).is_ok());
        for key in ["generation","snapshot_revision","idempotency_key"] {
            let mut missing=valid.clone();missing.as_object_mut().unwrap().remove(key);
            assert!(validate_arguments("resume_task_team",&missing).is_err());
        }
        let mut bad=valid.clone();bad["generation"]=json!(2.5);
        assert!(validate_arguments("resume_task_team",&bad).is_err());
        let mut bad=valid;bad["snapshot_revision"]=json!(-1);
        assert!(validate_arguments("resume_task_team",&bad).is_err());
    }

    #[test]
    fn list_task_workers_schema_keeps_legacy_and_accepts_snapshot_pair_fields() {
        assert!(validate_arguments("list_task_workers", &json!({"task_id":"task"})).is_ok());
        assert!(validate_arguments("list_task_workers", &json!({"task_id":"task","offset":10,"limit":2,
            "generation":2,"snapshot_revision":4})).is_ok());
        assert!(validate_arguments("list_task_workers", &json!({"task_id":"task","generation":9007199254740992u64,
            "snapshot_revision":4})).is_err());
    }

    #[test]
    fn capability_inventory_covers_every_public_tool_and_keeps_publication_explicit() {
        let inventory = capability_inventory();
        let actions = inventory["actions"].as_array().unwrap();
        assert_eq!(actions.len(), tool_catalog().len());
        for tool in tool_catalog() {
            let action = actions.iter().find(|action| action["tool"] == tool["name"]).unwrap();
            assert_ne!(action["scope"], "unclassified");
            if action["tool"] != "get_capability_inventory" {
                assert!(!action["requiredGrants"].as_array().unwrap().is_empty());
            }
        }
        let profiles = actions.iter().find(|item| item["tool"] == "list_team_profiles").unwrap();
        assert_eq!(profiles["requiredGrants"], json!(["read","teams"]));
        assert_eq!(profiles["scope"], "granted_project");
        assert_eq!(inventory["inventoryVersion"], 6);
        assert!(validate_arguments("list_team_profiles", &json!({"project_id":"p","limit":4})).is_ok());
        assert!(validate_arguments("list_team_profiles", &json!({"project_id":"p","snapshot":true})).is_ok());
        assert!(validate_arguments("list_team_profiles", &json!({"project_id":"p","snapshot_revision":"a"})).is_err());
        assert!(validate_arguments("list_team_profiles", &json!({"project_id":"p","snapshot":"yes"})).is_err());
        assert!(validate_arguments("list_team_profiles", &json!({"project_id":"p","snapshot_revision":"a".repeat(64)})).is_ok());
        assert!(validate_arguments("list_team_profiles", &json!({"project_id":"p","limit":5})).is_err());
        assert!(validate_arguments("list_team_profiles", &json!({"project_id":"p","client_id":"other"})).is_err());
        assert!(validate_arguments("list_team_profiles", &json!({})).is_err());
        let push = actions.iter().find(|item| item["tool"] == "push_task").unwrap();
        assert_eq!(push["requiredGrants"], json!(["pushTasks"]));
        assert!(!inventory["unsupported"].as_array().unwrap().iter().any(|item| item["operation"] == "push_task"));
        assert!(validate_arguments("push_task", &json!({"task_id":"task","branch":"pandacode/a","expected_head":"a".repeat(40),"repository":"owner/repo","idempotency_key":"push"})).is_ok());
        assert!(validate_arguments("push_task", &json!({"task_id":"task","branch":"pandacode/a","expected_head":"a".repeat(40),"repository":"owner/repo","idempotency_key":"push","force":true})).is_err());
        assert!(validate_arguments("get_capability_inventory", &json!({})).is_ok());
        assert!(validate_arguments("get_capability_inventory", &json!({"client_id":"other"})).is_err());
        assert!(validate_arguments("list_projects", &json!({"cursor":"project","limit":20})).is_ok());
        assert!(validate_arguments("list_projects", &json!({"limit":21})).is_err());
    }

    #[tokio::test]
    async fn initialization_and_notifications_follow_json_rpc() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        let request = include_str!("../../tests/fixtures/local-mcp/v1/initialize.request.json");
        let expected: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/local-mcp/v1/initialize.response.json"
        ))
        .unwrap();
        let initialized = protocol.handle(request).await.unwrap();
        assert_eq!(initialized, expected);
        assert!(protocol
            .handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await
            .is_none());
        assert_eq!(protocol.handle("{").await.unwrap()["error"]["code"], -32700);
    }

    #[tokio::test]
    async fn strict_validation_rejects_unknown_fields_and_bounds_strings_and_pages() {
        assert!(validate_arguments("list_projects", &json!({"extra":true})).is_err());
        assert!(validate_arguments(
            "create_task",
            &json!({"project_id":"p","provider":"codex","model":"m","title":"t","description":"d"})
        )
        .is_err());
        assert!(validate_arguments("list_tasks", &json!({"project_id":"p","limit":101})).is_err());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x\0y"})).is_err());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x","decision_offset":10000,"decision_limit":64})).is_ok());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x","decision_offset":10001})).is_err());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x","decision_offset":-1})).is_err());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x","decision_offset":1.5})).is_err());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x","decision_limit":0})).is_err());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x","decision_limit":65})).is_err());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x","decision_limit":"4"})).is_err());
        assert!(validate_arguments(
            "create_task",
            &json!({"project_id":"p","provider":"codex","model":"m","title":"t","description":"d","idempotency_key":"k"})
        )
        .is_ok());
        assert!(validate_arguments("create_task", &json!({"project_id":"p","provider":"codex","model":"m","mode":"magic","title":"t","description":"d","idempotency_key":"k"})).is_err());
        assert!(validate_arguments("create_task", &json!({"project_id":"p","provider":"codex","model":"m","title":"t","description":"d","worktree":true,"idempotency_key":"k"})).is_err());
        assert!(validate_arguments(
            "list_tasks",
            &json!({"project_id":"p","cursor":"x".repeat(MAX_CURSOR_CHARS)})
        )
        .is_ok());
        assert!(validate_arguments(
            "list_tasks",
            &json!({"project_id":"p","cursor":"x".repeat(MAX_CURSOR_CHARS + 1)})
        )
        .is_err());
    }

    #[tokio::test]
    async fn calls_are_inert_until_validated_and_results_are_bounded_and_redacted() {
        let mut executor = InertExecutor::default();
        executor.results.insert(
            "get_task_status".into(),
            json!({"status":"running","api_key":"secret","tokenSaver":{"packs":true,"level":"ultra","api_token":"nested-secret"}}),
        );
        let authenticated = client("fixture-client");
        let authenticated_id = authenticated.id().to_owned();
        let mut protocol = Protocol::new(authenticated, executor);
        let invalid = protocol.handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_projects","arguments":{"anything":true}}}"#).await.unwrap();
        assert_eq!(invalid["result"]["isError"], true);
        assert!(protocol.handle(r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"list_projects","arguments":{}}}"#).await.is_none());
        assert!(protocol.executor.calls.is_empty());
        let valid = protocol.handle(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_task_status","arguments":{"task_id":"t1"}}}"#).await.unwrap();
        assert_eq!(
            valid["result"]["structuredContent"]["api_key"],
            "[redacted]"
        );
        assert_eq!(
            valid["result"]["structuredContent"]["tokenSaver"]["level"],
            "ultra"
        );
        assert_eq!(
            valid["result"]["structuredContent"]["tokenSaver"]["api_token"],
            "[redacted]"
        );
        assert_eq!(protocol.executor.calls.len(), 1);
        assert_eq!(
            protocol.executor.calls[0],
            (authenticated_id, "get_task_status".into(), json!({"task_id":"t1"}))
        );
        protocol.executor.results.insert(
            "get_task_status".into(),
            json!({"payload":vec!["x".repeat(1200); 60]}),
        );
        let large = protocol.handle(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_task_status","arguments":{"task_id":"t1"}}}"#).await.unwrap();
        assert_eq!(large["result"]["structuredContent"]["truncated"], true);
    }

    #[tokio::test]
    async fn task_creation_and_turn_submission_are_distinct_calls() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        for (id, name, arguments) in [
            (
                1,
                "create_task",
                json!({"project_id":"p1","provider":"codex","model":"m","title":"t","description":"d","idempotency_key":"create-1"}),
            ),
            (
                2,
                "submit_turn",
                json!({"task_id":"task-1","prompt":"inert prompt","idempotency_key":"submit-1"}),
            ),
        ] {
            let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}});
            assert_eq!(
                protocol.handle(&request.to_string()).await.unwrap()["result"]["isError"],
                false
            );
        }
        assert_eq!(protocol.executor.calls.len(), 2);
        assert_eq!(protocol.executor.calls[0].1, "create_task");
        assert_eq!(protocol.executor.calls[1].1, "submit_turn");
        assert_eq!(protocol.executor.calls[1].2["task_id"], "task-1");
    }

    #[tokio::test]
    async fn tool_failures_have_bounded_machine_readable_errors() {
        struct Failing;
        impl ToolExecutor for Failing {
            fn call<'a>(
                &'a mut self,
                _: &'a AuthenticatedClient,
                _: &'a str,
                _: &'a Value,
            ) -> ToolCall<'a> {
                Box::pin(async {
                    Err(ToolFailure {
                        code: "denied".into(),
                        message: format!("api_key=secret password=hunter2 {}", "x".repeat(20_000)),
                        retryable: false,
                    })
                })
            }
        }
        let mut protocol = Protocol::new(client("fixture-client"), Failing);
        let response = protocol.handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_projects","arguments":{}}}"#).await.unwrap();
        let error = &response["result"]["structuredContent"];
        assert_eq!(error["code"], "denied");
        assert!(error["message"].as_str().unwrap().contains("[redacted]"));
        assert!(!error["message"].as_str().unwrap().contains("secret"));
        assert!(!error["message"].as_str().unwrap().contains("hunter2"));
        assert!(error["message"].as_str().unwrap().chars().count() <= MAX_TEXT_CHARS);
        assert_eq!(error["retryable"], false);
    }
}
