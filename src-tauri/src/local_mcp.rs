use serde_json::{json, Value};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Condvar, Mutex},
};

#[path = "local_mcp/authorization.rs"]
mod authorization;
#[path = "local_mcp/pairing.rs"]
pub mod pairing;

pub const PROTOCOL_VERSION: &str = "2025-11-25";
pub const MAX_TOOL_RESULT_BYTES: usize = 64 * 1024;
pub const MAX_TOOL_REQUEST_BYTES: usize = 64 * 1024;
const MAX_TEXT_CHARS: usize = 8 * 1024;
#[cfg(test)]
const MAX_CURSOR_CHARS: usize = 1_024;

#[cfg(not(test))]
#[path = "local_mcp/receipts.rs"]
pub(crate) mod receipts;
#[cfg(not(test))]
#[path = "local_mcp/service.rs"]
pub(crate) mod service;
#[path = "local_mcp/task_settings.rs"]
pub(crate) mod task_settings;
#[cfg(target_os = "windows")]
#[path = "local_mcp/transport.rs"]
pub(crate) mod transport;

#[derive(Default)]
pub(crate) struct AdmissionGate {
    lifecycle: Mutex<()>,
    state: Mutex<AdmissionState>,
    changed: Condvar,
}

#[derive(Default)]
struct AdmissionState {
    enabled: bool,
    blocked_clients: HashMap<String, usize>,
    active: HashMap<String, usize>,
    active_total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionError {
    ServiceDisabled,
    ClientBlocked,
    LockPoisoned,
}

impl std::fmt::Display for AdmissionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::ServiceDisabled => "service_disabled: app-wide local MCP is turned off.",
            Self::ClientBlocked => {
                "client_not_granted: this Windows host client needs an owner grant in PandaCode."
            }
            Self::LockPoisoned => "Local MCP admission lock was poisoned.",
        })
    }
}

pub(crate) struct AdmissionPermit<'a> {
    gate: &'a AdmissionGate,
    client_id: String,
}

impl Drop for AdmissionPermit<'_> {
    fn drop(&mut self) {
        let Ok(mut state) = self.gate.state.lock() else {
            return;
        };
        state.active_total = state.active_total.saturating_sub(1);
        let remove_client = if let Some(active) = state.active.get_mut(&self.client_id) {
            *active = active.saturating_sub(1);
            *active == 0
        } else {
            false
        };
        if remove_client {
            state.active.remove(&self.client_id);
        }
        self.gate.changed.notify_all();
    }
}

pub(crate) struct AdmissionBarrier<'a> {
    gate: &'a AdmissionGate,
    client_id: String,
}

impl AdmissionBarrier<'_> {
    pub(crate) fn wait_for_idle(&self) -> Result<(), AdmissionError> {
        let mut state = self
            .gate
            .state
            .lock()
            .map_err(|_| AdmissionError::LockPoisoned)?;
        while state.active.get(&self.client_id).copied().unwrap_or(0) != 0 {
            state = self
                .gate
                .changed
                .wait(state)
                .map_err(|_| AdmissionError::LockPoisoned)?;
        }
        Ok(())
    }
}

impl Drop for AdmissionBarrier<'_> {
    fn drop(&mut self) {
        let Ok(mut state) = self.gate.state.lock() else {
            return;
        };
        let remove_client = if let Some(blocks) = state.blocked_clients.get_mut(&self.client_id) {
            *blocks = blocks.saturating_sub(1);
            *blocks == 0
        } else {
            false
        };
        if remove_client {
            state.blocked_clients.remove(&self.client_id);
        }
        self.gate.changed.notify_all();
    }
}

impl AdmissionGate {
    pub(crate) fn admit(
        &self,
        client_id: &str,
        app_enabled: bool,
    ) -> Result<AdmissionPermit<'_>, AdmissionError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| AdmissionError::LockPoisoned)?;
        if !state.enabled || !app_enabled {
            return Err(AdmissionError::ServiceDisabled);
        }
        if state.blocked_clients.contains_key(client_id) {
            return Err(AdmissionError::ClientBlocked);
        }
        state.active_total += 1;
        *state.active.entry(client_id.to_owned()).or_default() += 1;
        Ok(AdmissionPermit {
            gate: self,
            client_id: client_id.to_owned(),
        })
    }

    pub(crate) fn block_client(
        &self,
        client_id: &str,
    ) -> Result<AdmissionBarrier<'_>, AdmissionError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| AdmissionError::LockPoisoned)?;
        *state
            .blocked_clients
            .entry(client_id.to_owned())
            .or_default() += 1;
        Ok(AdmissionBarrier {
            gate: self,
            client_id: client_id.to_owned(),
        })
    }

    pub(crate) fn transition<R>(
        &self,
        enabled: bool,
        action: impl FnOnce() -> Result<R, String>,
    ) -> Result<R, String> {
        let _lifecycle = self
            .lifecycle
            .lock()
            .map_err(|_| "Local MCP lifecycle lock was poisoned.")?;
        if enabled {
            let result = action()?;
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Local MCP admission lock was poisoned.")?;
            state.enabled = true;
            self.changed.notify_all();
            return Ok(result);
        }

        let mut state = self
            .state
            .lock()
            .map_err(|_| "Local MCP admission lock was poisoned.")?;
        state.enabled = false;
        self.changed.notify_all();
        while state.active_total != 0 {
            state = self
                .changed
                .wait(state)
                .map_err(|_| "Local MCP admission lock was poisoned.")?;
        }
        drop(state);
        action()
    }

    #[cfg(test)]
    pub(crate) fn wait_for_enabled_for_test(&self, enabled: bool) {
        let mut state = self.state.lock().expect("admission state lock");
        while state.enabled != enabled {
            state = self.changed.wait(state).expect("admission state lock");
        }
    }

    #[cfg(test)]
    pub(crate) fn lifecycle_is_locked_for_test(&self) -> bool {
        match self.lifecycle.try_lock() {
            Ok(_guard) => false,
            Err(std::sync::TryLockError::WouldBlock) => true,
            Err(std::sync::TryLockError::Poisoned(_)) => true,
        }
    }
}

#[cfg(test)]
pub(crate) mod service {
    use tauri::State;

    pub(crate) struct TestAppState;
    pub(crate) fn set_enabled(_: &tauri::AppHandle, _: bool) -> Result<(), String> {
        Ok(())
    }
    pub(crate) fn stop(_: &tauri::AppHandle) {}

    #[tauri::command]
    pub async fn local_mcp_ui_reply(
        _request_id: String,
        _response: serde_json::Value,
    ) -> Result<(), String> {
        Ok(())
    }

    #[tauri::command]
    pub async fn local_mcp_clients_get(
        _state: State<'_, TestAppState>,
    ) -> Result<serde_json::Value, String> {
        Ok(serde_json::json!({"clients":[],"projects":[]}))
    }
    #[tauri::command]
    pub async fn local_mcp_client_grant(
        _app: tauri::AppHandle,
        _state: State<'_, TestAppState>,
        _client_id: String,
        _capabilities: Vec<String>,
        _project_ids: Vec<String>,
    ) -> Result<serde_json::Value, String> {
        Err("local MCP is unavailable in this test build".into())
    }
    #[tauri::command]
    pub async fn local_mcp_client_revoke(
        _app: tauri::AppHandle,
        _state: State<'_, TestAppState>,
        _client_id: String,
    ) -> Result<serde_json::Value, String> {
        Err("local MCP is unavailable in this test build".into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolFailure {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReceiptDecision {
    Claim,
    Replay(Value),
    Pending,
    Conflict,
}

pub fn decide_receipt(
    requested_hash: &str,
    existing: Option<(&str, &str, Option<&str>)>,
) -> Result<ReceiptDecision, String> {
    let Some((payload_hash, state, result)) = existing else {
        return Ok(ReceiptDecision::Claim);
    };
    if payload_hash != requested_hash {
        return Ok(ReceiptDecision::Conflict);
    }
    match state {
        "complete" => Ok(ReceiptDecision::Replay(
            serde_json::from_str(result.ok_or("Completed receipt has no stored result.")?)
                .map_err(|error| error.to_string())?,
        )),
        "pending" => Ok(ReceiptDecision::Pending),
        _ => Err("Receipt state is invalid.".into()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticatedClient {
    id: String,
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

fn bounded_redacted(mut value: Value) -> Value {
    redact(&mut value);
    if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > MAX_TOOL_RESULT_BYTES) {
        return json!({"truncated":true,"reason":"output_limit"});
    }
    value
}

fn redacted_text(text: &str, max_chars: usize) -> String {
    let mut text = clipped(text, max_chars);
    for marker in [
        "secret",
        "token",
        "credential",
        "password",
        "api_key",
        "apikey",
    ] {
        let mut offset = 0;
        loop {
            let lower = text.to_ascii_lowercase();
            let Some(found) = lower.get(offset..).and_then(|tail| tail.find(marker)) else {
                break;
            };
            let start = offset + found + marker.len();
            let tail = &text[start..];
            let separator = tail
                .char_indices()
                .find(|(_, character)| !character.is_ascii_whitespace());
            if let Some((separator_index, separator_char)) = separator {
                if matches!(separator_char, '=' | ':') {
                    let value_start = start + separator_index + separator_char.len_utf8();
                    let value_end = text[value_start..]
                        .find(char::is_whitespace)
                        .map_or(text.len(), |length| value_start + length);
                    text.replace_range(value_start..value_end, "[redacted]");
                    offset = value_start + "[redacted]".len();
                    continue;
                }
            }
            offset = start;
            if offset >= text.len() {
                break;
            }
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
        ("list_projects", "List all registered projects available to this client", json!({"type":"object","properties":{},"additionalProperties":false})),
        ("create_project", "Create and register a new project folder under an existing local directory", json!({"type":"object","properties":{"parent_path":{"type":"string","minLength":1,"maxLength":4096},"name":{"type":"string","minLength":1,"maxLength":80},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["parent_path","name","idempotency_key"],"additionalProperties":false})),
        ("register_project", "Register an existing local project folder without moving it", json!({"type":"object","properties":{"path":{"type":"string","minLength":1,"maxLength":4096},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["path","idempotency_key"],"additionalProperties":false})),
        ("list_tasks", "List tasks in a project", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":1024},"limit":{"type":"integer","minimum":1,"maximum":100}},"required":["project_id"],"additionalProperties":false})),
        ("create_task", "Create a pending task in a registered project; submit_turn is the separate native start operation", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"provider":{"type":"string","minLength":1,"maxLength":40},"model":{"type":"string","minLength":1,"maxLength":200},"mode":{"type":"string","enum":["ask","auto","review","plan"]},"title":{"type":"string","minLength":1,"maxLength":160},"description":{"type":"string","maxLength":8192},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["project_id","provider","model","title","description","idempotency_key"],"additionalProperties":false})),
        ("submit_turn", "Submit one turn for an existing pending task", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"prompt":{"type":"string","minLength":1,"maxLength":8192},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","prompt","idempotency_key"],"additionalProperties":false})),
        ("get_task_status", "Read a task's canonical status", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id"],"additionalProperties":false})),
        ("cancel_task", "Stop a running task owned by this client", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","idempotency_key"],"additionalProperties":false})),
    ].into_iter().map(|(name, description, input_schema)| json!({
        "name":name,
        "description":description,
        "inputSchema":input_schema,
        "outputSchema":{"type":"object","properties":{"status":{"type":"string","enum":["queued","running","approval_required","waiting_for_input","cancelling","completed","failed","cancelled","interrupted"]},"items":{"type":"array"},"nextCursor":{"type":"string","maxLength":1024}},"additionalProperties":true}
    }))
        .collect();
    tools.extend(task_settings::tool_catalog());
    tools
}

fn tool_schema(name: &str) -> Option<Value> {
    tool_catalog().into_iter().find(|tool| tool["name"] == name)
}

pub fn validate_arguments(name: &str, args: &Value) -> Result<(), String> {
    if task_settings::tool_catalog()
        .iter()
        .any(|tool| tool["name"].as_str() == Some(name))
    {
        return task_settings::validate_arguments(name, args);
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
            _ => return Err(format!("unsupported schema for {key}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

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
                "list_projects",
                "create_project",
                "register_project",
                "list_tasks",
                "create_task",
                "submit_turn",
                "get_task_status",
                "cancel_task",
                "configure_task",
                "get_task_settings"
            ]
        );
        assert!(tools
            .iter()
            .all(|tool| tool["inputSchema"]["additionalProperties"] == false));
    }

    #[tokio::test]
    async fn initialization_and_notifications_follow_json_rpc() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        let request = include_str!("../tests/fixtures/local-mcp/v1/initialize.request.json");
        let expected: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/local-mcp/v1/initialize.response.json"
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
