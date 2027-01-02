//! Goose (`goose acp`) over the shared ACP transport. Provider choice, keys
//! and extensions stay in Goose's own configuration (`goose configure`).
use super::*;

pub(super) const SIGN_IN: &str = "Goose is not configured with a model provider. Run `goose configure` in a terminal, then send again.";

/// Goose defaults to `auto` (approves every tool call), so the mode is always
/// set explicitly. `chat` disables all tools and `smart_approve` delegates
/// approvals to Goose's own heuristics; no PandaCode mode selects either.
/// Plan uses `approve` and declines state-changing requests on this side.
pub(super) fn mode_id(mode: &str) -> &'static str {
    if mode == "full" { "auto" } else { "approve" }
}

pub(super) fn configure(command: &mut Command) {
    command.arg("acp");
}

const INVALID_MODE: &str = "Goose did not confirm the requested tool approval mode.";

/// Goose dispatches by literal config ID. A category alias or duplicate cannot
/// establish which setting was applied.
pub(super) fn mode_option(snapshot: &Value) -> Result<&Value, String> {
    let mut modes = snapshot["configOptions"].as_array().ok_or(INVALID_MODE)?
        .iter().filter(|item| item["id"] == "mode" || item["category"] == "mode");
    let option = modes.next().ok_or(INVALID_MODE)?;
    let current = option["currentValue"].as_str().ok_or(INVALID_MODE)?;
    if modes.next().is_some()
        || current.trim().is_empty()
        || option["id"] != "mode"
        || option["type"] != "select"
        || option.get("category").is_some_and(|category| category != "mode")
        || !acp::choices(option).iter().any(|entry| entry["value"] == current)
        || snapshot.get("modes").is_some_and(|legacy| legacy["currentModeId"] != current)
        || snapshot.get("currentModeId").is_some_and(|id| id != current)
    {
        return Err(INVALID_MODE.into());
    }
    Ok(option)
}

impl Protocol {
    pub(super) fn goose_receive(&mut self, frame: Value) -> Result<Step, String> {
        // Consume before dispatch so errors cannot be undone by a late success.
        // Reverse requests have their own ID namespace and never advance startup.
        let expected = self.goose_expected_reply.take().ok_or(INVALID_MODE)?;
        let wanted = mode_id(&self.config.mode);
        if frame.get("method").is_some() {
            if frame.get("result").is_some() || frame.get("error").is_some() {
                return Err(INVALID_MODE.into());
            }
            let params = &frame["params"];
            if !matches!(expected, 1 | 2) && frame["method"] == "session/update"
                && params["sessionId"] == self.remote_id
            {
                let update = &params["update"];
                match update["sessionUpdate"].as_str() {
                    Some("current_mode_update") if update["currentModeId"] != wanted => {
                        return Err(INVALID_MODE.into());
                    }
                    Some("config_option_update") if mode_option(update)?["currentValue"] != wanted => {
                        return Err(INVALID_MODE.into());
                    }
                    _ => {}
                }
            }
            let step = self.acp_dispatch(frame)?;
            self.goose_expected_reply = Some(expected);
            return Ok(step);
        }
        if frame["id"].as_u64() != Some(expected) || frame["jsonrpc"] != "2.0"
            || frame.get("result").is_some() == frame.get("error").is_some()
        {
            return Err("Unexpected Goose ACP response.".into());
        }
        if let Some(result) = frame.get("result") {
            if !self.remote_id.is_empty()
                && result.get("sessionId").is_some_and(|id| id.as_str() != Some(self.remote_id.as_str()))
            {
                return Err("Goose returned a different session.".into());
            }
            // Validate the actual reply, never merged or previously streamed options.
            if expected == 2 {
                if self.remote_id.is_empty() && !result["sessionId"].as_str()
                    .is_some_and(|id| !id.trim().is_empty() && id.len() <= 256)
                {
                    return Err("Goose did not return a valid session ID.".into());
                }
                mode_option(result)?;
            } else if matches!(expected, 4..=6) && mode_option(result)?["currentValue"] != wanted {
                return Err(INVALID_MODE.into());
            }
        }
        let step = self.acp_dispatch(frame)?;
        if matches!(expected, 1 | 2) && step.write.iter().any(|request| request["method"] == "session/prompt") {
            return Err(INVALID_MODE.into());
        }
        self.goose_expected_reply = step.write.iter()
            .find(|request| request.get("method").is_some())
            .and_then(|request| request["id"].as_u64());
        Ok(step)
    }

    pub(super) fn goose_permission(&self, params: &Value) -> Option<&'static str> {
        if self.config.mode != "plan" {
            return None;
        }
        let tool = &params["toolCall"];
        let allow = self.phase == 1 && params["sessionId"] == self.remote_id
            && tool["toolCallId"].as_str().is_some_and(|id| !id.trim().is_empty())
            && tool["kind"] == "read" && tool["title"] == "developer__read_file"
            && scoped_read(&self.config.cwd, tool).is_some();
        Some(if allow { "allow_once" } else { "reject_once" })
    }
}

/// Require the actual input and the displayed location to identify the same
/// existing file. Canonicalize both sides to catch symlink and junction escapes.
fn scoped_read(cwd: &Path, tool: &Value) -> Option<()> {
    let input = tool["rawInput"].as_object()?;
    let [location] = tool["locations"].as_array()?.as_slice() else { return None };
    let path = input.get("path")?.as_str()?;
    if input.len() != 1 || path.trim().is_empty() || location["path"] != path
        || location.as_object()?.keys().any(|key| key != "path" && key != "line")
        || location.get("line").is_some_and(|line| line.as_u64().is_none())
    {
        return None;
    }
    let root = cwd.canonicalize().ok()?;
    let file = cwd.join(path).canonicalize().ok()?;
    (file.starts_with(root) && file.is_file()).then_some(())
}

/// The catalog is session metadata only: never send a prompt during discovery.
/// Session creation loads the user's configured extensions and can take a
/// while; the shared discovery timeout applies.
pub(super) async fn models(path: &Path) -> Result<Vec<ModelInfo>, String> {
    if let Some(models) = acp_catalog::get("goose", path) { return Ok(models); }
    let _refresh = acp_catalog::refresh_lock("goose", path).await;
    if let Some(models) = acp_catalog::get("goose", path) { return Ok(models); }
    let discovery = acp_catalog::begin("goose", path);
    let mut command = super::provider_command("goose", path)?;
    command.arg("acp");
    let (metadata, _) = acp::inspect(command, &std::env::temp_dir(), false).await?;
    acp_catalog::store(discovery, &metadata);
    Ok(acp::parse_models_for("goose", &metadata))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recorded from `goose acp` 1.38.0; catalogs shortened, session ID anonymized.
    fn initialize() -> Value {
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,
            "agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":false,"embeddedContext":true},"mcpCapabilities":{"http":true,"sse":false},"sessionCapabilities":{"list":{},"close":{}},"auth":{}},
            "authMethods":[{"id":"goose-provider","name":"Configure Provider","description":"Run `goose configure` to set up your AI provider and API key"}]}})
    }

    fn session() -> Value {
        json!({"sessionId":"ses_goose_test",
            "modes":{"currentModeId":"auto","availableModes":[
                {"id":"auto","name":"auto","description":"Automatically approve tool calls"},
                {"id":"approve","name":"approve","description":"Ask before every tool call"},
                {"id":"smart_approve","name":"smart_approve","description":"Ask only for sensitive tool calls"},
                {"id":"chat","name":"chat","description":"Chat only, no tool calls"}]},
            "models":{"currentModelId":"anthropic/claude-sonnet-4","availableModels":[
                {"modelId":"anthropic/claude-sonnet-4.5","name":"Claude Sonnet 4.5 (latest)"},
                {"modelId":"anthropic/claude-sonnet-4","name":"Claude Sonnet 4"},
                {"modelId":"google/gemini-2.5-pro","name":"Gemini 2.5 Pro"}]},
            "configOptions":[
                {"id":"provider","name":"Provider","type":"select","currentValue":"openrouter","options":[
                    {"value":"anthropic","name":"Anthropic"},{"value":"openrouter","name":"OpenRouter"}]},
                {"id":"mode","name":"Mode","category":"mode","type":"select","currentValue":"auto","options":[
                    {"value":"auto","name":"auto"},{"value":"approve","name":"approve"},{"value":"smart_approve","name":"smart_approve"},{"value":"chat","name":"chat"}]},
                {"id":"model","name":"Model","category":"model","type":"select","currentValue":"anthropic/claude-sonnet-4","options":[
                    {"value":"anthropic/claude-sonnet-4.5","name":"Claude Sonnet 4.5 (latest)"},
                    {"value":"anthropic/claude-sonnet-4","name":"Claude Sonnet 4"},
                    {"value":"google/gemini-2.5-pro","name":"Gemini 2.5 Pro"}]},
                {"id":"thinking_effort","name":"Thinking effort","category":"thought_level","type":"select","currentValue":"off","options":[
                    {"value":"off","name":"Off"},{"value":"low","name":"Low"},{"value":"medium","name":"Medium"},{"value":"high","name":"High"},{"value":"max","name":"Max"}]}]})
    }

    fn ready(mode: &str) -> (Protocol, Step) {
        let mut cfg = super::super::tests::config("goose");
        cfg.mode = mode.into();
        let mut p = Protocol::new(cfg);
        let request = p.receive(initialize()).unwrap();
        assert_eq!(request.write[0]["method"], "session/new");
        let step = p.receive(json!({"jsonrpc":"2.0","id":2,"result":session()})).unwrap();
        (p, step)
    }

    fn confirmed(id: u64, mode: &str) -> Value {
        let mut options = session()["configOptions"].take();
        options[1]["currentValue"] = json!(mode);
        json!({"jsonrpc":"2.0","id":id,"result":{"configOptions":options}})
    }

    #[test]
    fn recorded_modes_are_set_explicitly_before_prompting() {
        for mode in ["ask", "auto", "plan", "full"] {
            let (mut p, step) = ready(mode);
            assert_eq!(step.write[0]["method"], "session/set_config_option", "{mode}");
            assert_eq!(step.write[0]["params"]["value"], mode_id(mode), "{mode}");
            assert!(!matches!(mode_id(mode), "smart_approve" | "chat"));
            assert_eq!(step.write.len(), 1);
            let prompt = p.receive(confirmed(4, mode_id(mode))).unwrap();
            assert_eq!(prompt.write[0]["method"], "session/prompt");
            assert!(p.receive(confirmed(4, mode_id(mode))).is_err());
        }
    }

    #[test]
    fn config_must_be_fresh_matching_and_in_order() {
        let mut duplicate = confirmed(4, "approve");
        duplicate["result"]["configOptions"][0] = session()["configOptions"][1].clone();
        let mut foreign = confirmed(4, "approve");
        foreign["result"]["sessionId"] = json!("another");
        for bad in [
            json!({"jsonrpc":"2.0","id":4,"error":{"code":-32602,"message":"rejected"}}),
            json!({"jsonrpc":"2.0","id":4,"result":{}}),
            json!({"jsonrpc":"2.0","id":4,"result":{"configOptions":[]}}),
            confirmed(4, "auto"), confirmed(5, "approve"), confirmed(6, "approve"),
            confirmed(3, "approve"), duplicate, foreign,
        ] {
            let (mut p, _) = ready("plan");
            let update = json!({"method":"session/update","params":{"sessionId":"ses_goose_test",
                "update":{"sessionUpdate":"config_option_update","configOptions":confirmed(4,"approve")["result"]["configOptions"]}}});
            assert!(p.receive(update).unwrap().write.is_empty());
            assert!(p.receive(bad).is_err());
            assert!(p.receive(confirmed(4, "approve")).is_err());
        }
    }

    #[test]
    fn legacy_or_conflicting_metadata_cannot_start_a_prompt() {
        for options in [json!([]), json!([{"id":"other","category":"mode","type":"select",
            "currentValue":"auto","options":[{"value":"approve"},{"value":"auto"}]}]),
            confirmed(4, "approve")["result"]["configOptions"].clone()] {
            let mut p = Protocol::new(super::super::tests::config("goose"));
            p.receive(initialize()).unwrap();
            let mut metadata = session();
            metadata["configOptions"] = options;
            assert!(p.receive(json!({"jsonrpc":"2.0","id":2,"result":metadata})).is_err());
            assert!(p.receive(confirmed(4, "approve")).is_err());
        }
    }

    #[test]
    fn later_settings_cannot_revert_the_mode() {
        let mut cfg = super::super::tests::config("goose");
        cfg.mode = "ask".into();
        cfg.model = "google/gemini-2.5-pro".into();
        cfg.reasoning_effort = Some("high".into());
        let mut p = Protocol::new(cfg);
        p.receive(initialize()).unwrap();
        p.receive(json!({"jsonrpc":"2.0","id":2,"result":session()})).unwrap();
        for id in [4, 5] {
            let step = p.receive(confirmed(id, "approve")).unwrap();
            assert_eq!(step.write.len(), 1);
            assert_eq!(step.write[0]["id"], id + 1);
        }
        assert!(p.receive(confirmed(6, "auto")).is_err());
        assert!(p.receive(confirmed(6, "approve")).is_err());
    }

    #[test]
    fn mode_notifications_cannot_replace_or_contradict_the_reply() {
        let (mut p, _) = ready("ask");
        let update = |mode: &str| json!({"jsonrpc":"2.0","method":"session/update",
            "params":{"sessionId":"ses_goose_test","update":{
                "sessionUpdate":"current_mode_update","currentModeId":mode}}});
        assert!(p.receive(update("approve")).unwrap().write.is_empty());
        assert!(p.receive(update("auto")).is_err());
        assert!(p.receive(confirmed(4, "approve")).is_err());
    }

    #[test]
    fn worker_requires_approval_mode_and_cancels_the_active_session() {
        let mut cfg = super::super::tests::config("goose");
        cfg.mode = "ask".into();
        let mut command = Command::new("goose");
        super::super::configure_command(&mut command, &cfg);
        assert_eq!(command.as_std().get_args().next().unwrap(), "acp");
        let mut p = Protocol::new(cfg);
        assert_eq!(p.initial()["method"], "initialize");
        p.receive(initialize()).unwrap();
        let mut metadata = session();
        metadata["configOptions"] = json!([]);
        metadata["modes"] = Value::Null;
        assert!(p.receive(json!({"jsonrpc":"2.0","id":2,"result":metadata})).is_err());

        let (mut p, step) = ready("plan");
        assert_eq!(step.write[0]["params"]["value"], "approve");
        p.receive(confirmed(4, "approve")).unwrap();
        let request = json!({"jsonrpc":"2.0","id":42,"method":"session/request_permission",
            "params":{"sessionId":"ses_goose_test","toolCall":{"toolCallId":"edit-1","kind":"edit","title":"Write file"},
            "options":[{"kind":"allow_once","optionId":"yes"},{"kind":"reject_once","optionId":"no"}]}});
        let reply = p.receive(request).unwrap();
        assert_eq!(reply.write[0]["result"]["outcome"]["optionId"], "no");
        let cancel = p.cancel();
        assert_eq!(cancel["method"], "session/cancel");
        assert_eq!(cancel["params"]["sessionId"], "ses_goose_test");
    }

    #[test]
    fn recorded_models_scope_efforts_to_the_current_model_only() {
        let models = acp::parse_models_for("goose", &session());
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["default", "anthropic/claude-sonnet-4.5", "anthropic/claude-sonnet-4", "google/gemini-2.5-pro"]);
        let current = models.iter().find(|m| m.id == "anthropic/claude-sonnet-4").unwrap();
        let efforts: Vec<&str> = current.reasoning_efforts.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(efforts, ["off", "low", "medium", "high", "max"]);
        assert_eq!(current.default_reasoning_effort.as_deref(), Some("off"));
    }

    #[test]
    fn resume_cancel_and_authentication_use_gooses_protocol() {
        let mut cfg = super::super::tests::config("goose");
        cfg.resume_id = Some("ses_goose_test".into());
        let mut p = Protocol::new(cfg);
        let step = p.receive(initialize()).unwrap();
        assert_eq!(step.write[0]["method"], "session/load");
        assert_eq!(step.write[0]["params"]["sessionId"], "ses_goose_test");
        assert_eq!(p.cancel()["method"], "session/cancel");
        let error = p.receive(json!({"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}})).err().unwrap();
        assert_eq!(error, SIGN_IN);
    }

    #[test]
    fn plan_requires_a_verifiable_scoped_read() {
        for mode in ["ask", "auto", "full"] {
            let (p, _) = ready(mode);
            assert_eq!(p.goose_permission(&json!({})), None);
        }
        let (mut p, _) = ready("plan");
        p.receive(confirmed(4, "approve")).unwrap();
        p.config.cwd = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let read = json!({"kind":"read","title":"developer__read_file","toolCallId":"r",
            "rawInput":{"path":"providers.rs"},"locations":[{"path":"providers.rs"}]});
        let mut request = json!({"jsonrpc":"2.0","id":42,"method":"session/request_permission",
            "params":{"sessionId":"ses_goose_test","toolCall":read,
            "options":[{"kind":"allow_once","optionId":"yes"},{"kind":"reject_once","optionId":"no"}]}});
        assert_eq!(p.receive(request.clone()).unwrap().write[0]["result"]["outcome"]["optionId"], "yes");
        let mut ambiguous = request.clone();
        ambiguous["params"]["options"] = json!([{"kind":"allow_once","optionId":"q0_opt_0"},{"kind":"allow_once","optionId":"q0_opt_1"},{"kind":"reject_once","optionId":"no"}]);
        assert_eq!(p.receive(ambiguous).unwrap().write[0]["result"]["outcome"]["optionId"], "no");

        for (key, bad) in [
            ("locations", Value::Null), ("locations", json!([])), ("locations", json!("providers.rs")),
            ("locations", json!([{"path":"lib.rs"}])), ("rawInput", json!({})),
            ("rawInput", json!({"path":42})), ("rawInput", json!({"path":"providers.rs","command":"write"})),
            ("title", json!("shell")), ("kind", json!("search")), ("kind", json!("fetch")),
            ("kind", json!("think")), ("kind", json!("execute")),
        ] {
            let mut tool = read.clone();
            tool[key] = bad;
            request["params"]["toolCall"] = tool;
            assert_eq!(p.receive(request.clone()).unwrap().write[0]["result"]["outcome"]["optionId"], "no");
        }
        for path in ["", "../Cargo.toml", "providers", "missing-goose-test-file"] {
            let mut tool = read.clone();
            tool["rawInput"]["path"] = json!(path);
            tool["locations"][0]["path"] = json!(path);
            assert!(scoped_read(&p.config.cwd, &tool).is_none());
        }
    }

    #[tokio::test]
    #[ignore = "needs the goose CLI configured; metadata only, never sends a prompt"]
    async fn installed_goose_lists_models() {
        widen_process_path();
        let path = executable("goose").expect("Install Goose first");
        let models = models(&path).await.unwrap();
        assert!(models.len() > 1, "{models:?}");
    }
}
