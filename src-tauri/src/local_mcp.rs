use serde_json::{json, Value};

#[path = "local_mcp/pairing.rs"]
pub mod pairing;

pub const PROTOCOL_VERSION: &str = "2025-11-25";
pub const MAX_TOOL_RESULT_BYTES: usize = 64 * 1024;
pub const MAX_TOOL_REQUEST_BYTES: usize = 64 * 1024;
const MAX_TEXT_CHARS: usize = 8 * 1024;
const MAX_CURSOR_CHARS: usize = 1_024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolFailure {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticatedClient {
    id: String,
}

impl AuthenticatedClient {
    pub(crate) fn from_local_transport(id: String) -> Result<Self, String> {
        if id.is_empty()
            || id.starts_with(pairing::ID_PREFIX)
            || id.chars().count() > 128
            || id.chars().any(char::is_control)
        {
            return Err("Invalid authenticated client identity".into());
        }
        Ok(Self { id })
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

pub trait ToolExecutor {
    fn call(
        &mut self,
        client: &AuthenticatedClient,
        name: &str,
        arguments: &Value,
    ) -> Result<Value, ToolFailure>;
}

pub struct Protocol<E> {
    client: AuthenticatedClient,
    executor: E,
}

impl<E: ToolExecutor> Protocol<E> {
    pub fn new(client: AuthenticatedClient, executor: E) -> Self {
        Self { client, executor }
    }

    pub fn handle(&mut self, input: &str) -> Option<Value> {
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
                Ok((name, arguments)) => Some(Ok(self.tool_call(name, arguments))),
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

    fn tool_call(&mut self, name: &str, arguments: &Value) -> Value {
        if !tool_schema(name).is_some() {
            return tool_error("unknown_tool", "Unknown tool", false);
        }
        if let Err(message) = validate_arguments(name, arguments) {
            return tool_error("invalid_arguments", &message, false);
        }
        match self.executor.call(&self.client, name, arguments) {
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
    [
        ("list_projects", "List registered projects", json!({"type":"object","properties":{},"additionalProperties":false})),
        ("create_project", "Create a project under an approved local root", json!({"type":"object","properties":{"root":{"type":"string","minLength":1,"maxLength":4096},"name":{"type":"string","minLength":1,"maxLength":160},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["root","name","idempotency_key"],"additionalProperties":false})),
        ("register_project", "Register an existing eligible directory", json!({"type":"object","properties":{"path":{"type":"string","minLength":1,"maxLength":4096},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["path","idempotency_key"],"additionalProperties":false})),
        ("list_tasks", "List tasks in a project", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"cursor":{"type":"string","maxLength":1024},"limit":{"type":"integer","minimum":1,"maximum":100}},"required":["project_id"],"additionalProperties":false})),
        ("create_task", "Create a pending task in a project", json!({"type":"object","properties":{"project_id":{"type":"string","minLength":1,"maxLength":128},"title":{"type":"string","minLength":1,"maxLength":160},"description":{"type":"string","maxLength":8192},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["project_id","title","description","idempotency_key"],"additionalProperties":false})),
        ("submit_turn", "Submit one turn for an existing pending task", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128},"prompt":{"type":"string","minLength":1,"maxLength":8192},"idempotency_key":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id","prompt","idempotency_key"],"additionalProperties":false})),
        ("get_task_status", "Read a task's canonical status", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id"],"additionalProperties":false})),
        ("cancel_task", "Cancel an authorized task", json!({"type":"object","properties":{"task_id":{"type":"string","minLength":1,"maxLength":128}},"required":["task_id"],"additionalProperties":false})),
    ].into_iter().map(|(name, description, input_schema)| json!({
        "name":name,
        "description":description,
        "inputSchema":input_schema,
        "outputSchema":{"type":"object","properties":{"status":{"type":"string","enum":["queued","running","approval_required","waiting_for_input","cancelling","completed","failed","cancelled","interrupted"]},"items":{"type":"array"},"next_cursor":{"type":"string","maxLength":1024}},"additionalProperties":true}
    })).collect()
}

fn tool_schema(name: &str) -> Option<Value> {
    tool_catalog().into_iter().find(|tool| tool["name"] == name)
}

pub fn validate_arguments(name: &str, args: &Value) -> Result<(), String> {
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
        fn call(
            &mut self,
            client: &AuthenticatedClient,
            name: &str,
            arguments: &Value,
        ) -> Result<Value, ToolFailure> {
            self.calls
                .push((client.id().to_owned(), name.to_owned(), arguments.clone()));
            Ok(self
                .results
                .get(name)
                .cloned()
                .unwrap_or_else(|| json!({"status":"queued"})))
        }
    }

    fn client(id: &str) -> AuthenticatedClient {
        AuthenticatedClient::from_local_transport(id.into()).unwrap()
    }

    #[test]
    fn discovery_exposes_closed_schemas_for_the_global_contract() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        let response = protocol
            .handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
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
                "cancel_task"
            ]
        );
        assert!(tools
            .iter()
            .all(|tool| tool["inputSchema"]["additionalProperties"] == false));
    }

    #[test]
    fn initialization_and_notifications_follow_json_rpc() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        let request = include_str!("../tests/fixtures/local-mcp/v1/initialize.request.json");
        let expected: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/local-mcp/v1/initialize.response.json"
        ))
        .unwrap();
        let initialized = protocol.handle(request).unwrap();
        assert_eq!(initialized, expected);
        assert!(protocol
            .handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());
        assert_eq!(protocol.handle("{").unwrap()["error"]["code"], -32700);
    }

    #[test]
    fn strict_validation_rejects_unknown_fields_and_bounds_strings_and_pages() {
        assert!(validate_arguments("list_projects", &json!({"extra":true})).is_err());
        assert!(validate_arguments(
            "register_project",
            &json!({"path":"x","idempotency_key":"k","overwrite":true})
        )
        .is_err());
        assert!(validate_arguments(
            "create_task",
            &json!({"project_id":"p","title":"t","description":"d"})
        )
        .is_err());
        assert!(validate_arguments("list_tasks", &json!({"project_id":"p","limit":101})).is_err());
        assert!(validate_arguments("get_task_status", &json!({"task_id":"x\0y"})).is_err());
        assert!(validate_arguments(
            "create_task",
            &json!({"project_id":"p","title":"t","description":"d","idempotency_key":"k"})
        )
        .is_ok());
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

    #[test]
    fn calls_are_inert_until_validated_and_results_are_bounded_and_redacted() {
        let mut executor = InertExecutor::default();
        executor.results.insert(
            "get_task_status".into(),
            json!({"status":"running","api_key":"secret"}),
        );
        let mut protocol = Protocol::new(client("fixture-client"), executor);
        let invalid = protocol.handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_projects","arguments":{"anything":true}}}"#).unwrap();
        assert_eq!(invalid["result"]["isError"], true);
        assert!(protocol.handle(r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"list_projects","arguments":{}}}"#).is_none());
        assert!(protocol.executor.calls.is_empty());
        let valid = protocol.handle(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_task_status","arguments":{"task_id":"t1"}}}"#).unwrap();
        assert_eq!(
            valid["result"]["structuredContent"]["api_key"],
            "[redacted]"
        );
        assert_eq!(protocol.executor.calls[0].0, "fixture-client");
        protocol.executor.results.insert(
            "get_task_status".into(),
            json!({"payload":vec!["x".repeat(1200); 60]}),
        );
        let large = protocol.handle(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_task_status","arguments":{"task_id":"t1"}}}"#).unwrap();
        assert_eq!(large["result"]["structuredContent"]["truncated"], true);
    }

    #[test]
    fn request_frame_limit_is_measured_in_bytes_before_dispatch() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        let ping = r#"{"jsonrpc":"2.0","id":11,"method":"ping"}"#;
        let at_limit = format!("{ping}{}", " ".repeat(MAX_TOOL_REQUEST_BYTES - ping.len()));
        assert_eq!(protocol.handle(&at_limit).unwrap()["id"], 11);
        let request = r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"list_projects","arguments":{}}}"#;
        let oversized = format!(
            "{request}{}",
            " ".repeat(MAX_TOOL_REQUEST_BYTES - request.len() + 1)
        );
        let response = protocol.handle(&oversized).unwrap();
        assert_eq!(response["error"]["code"], -32600);
        assert!(response["id"].is_null());
        assert!(protocol.executor.calls.is_empty());
    }

    #[test]
    fn request_ids_follow_the_mcp_contract() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        for id in [Value::Null, json!(false), json!({}), json!([]), json!(1.5)] {
            let request = json!({"jsonrpc":"2.0","id":id,"method":"ping"});
            let response = protocol.handle(&request.to_string()).unwrap();
            assert_eq!(response["error"]["code"], -32600);
            assert!(response["id"].is_null());
        }
        for id in [json!("request-1"), json!(-1), json!(0)] {
            let request = json!({"jsonrpc":"2.0","id":id,"method":"ping"});
            assert_eq!(protocol.handle(&request.to_string()).unwrap()["id"], id);
        }
        assert!(protocol
            .handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none());
    }

    #[test]
    fn task_creation_and_turn_submission_are_distinct_calls() {
        let mut protocol = Protocol::new(client("fixture-client"), InertExecutor::default());
        for (id, name, arguments) in [
            (
                1,
                "create_task",
                json!({"project_id":"p1","title":"t","description":"d","idempotency_key":"create-1"}),
            ),
            (
                2,
                "submit_turn",
                json!({"task_id":"task-1","prompt":"inert prompt","idempotency_key":"submit-1"}),
            ),
        ] {
            let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}});
            assert_eq!(
                protocol.handle(&request.to_string()).unwrap()["result"]["isError"],
                false
            );
        }
        assert_eq!(protocol.executor.calls.len(), 2);
        assert_eq!(protocol.executor.calls[0].1, "create_task");
        assert_eq!(protocol.executor.calls[1].1, "submit_turn");
        assert_eq!(protocol.executor.calls[1].2["task_id"], "task-1");
    }

    #[test]
    fn tool_failures_have_bounded_machine_readable_errors() {
        struct Failing;
        impl ToolExecutor for Failing {
            fn call(
                &mut self,
                _: &AuthenticatedClient,
                _: &str,
                _: &Value,
            ) -> Result<Value, ToolFailure> {
                Err(ToolFailure {
                    code: "denied".into(),
                    message: format!("api_key=secret password=hunter2 {}", "x".repeat(20_000)),
                    retryable: false,
                })
            }
        }
        let mut protocol = Protocol::new(client("fixture-client"), Failing);
        let response = protocol.handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_projects","arguments":{}}}"#).unwrap();
        let error = &response["result"]["structuredContent"];
        assert_eq!(error["code"], "denied");
        assert!(error["message"].as_str().unwrap().contains("[redacted]"));
        assert!(!error["message"].as_str().unwrap().contains("secret"));
        assert!(!error["message"].as_str().unwrap().contains("hunter2"));
        assert!(error["message"].as_str().unwrap().chars().count() <= MAX_TEXT_CHARS);
        assert_eq!(error["retryable"], false);
    }
}
