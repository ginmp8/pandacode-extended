use super::*;

fn protocol() -> Protocol {
    let mut protocol = Protocol::new(RunConfig { auto_retry: false, install_lock: None, 
        session_id: "local".into(),
        provider: "codex".into(),
        model: "default".into(),
        reasoning_effort: None,
        mode: "ask".into(),
        reviewer_boundary: false,
        reviewer_policy: None,
        native_reviewer_host: None,
        cwd: PathBuf::from("/tmp"),
        resume_id: None,
        prompt: "Explain this project".into(),
        instructions: String::new(),
        skill: None,
        goal: None,
        codex_settings: None,
        images: Vec::new(),
        no_fresh_resume_fallback: false,
    });
    protocol.remote_id = "main".into();
    protocol.turn_id = "turn-main".into();
    protocol
}

fn item(method: &str, id: &str, phase: &str, text: &str) -> Value {
    json!({"method":method,"params":{"threadId":"main","turnId":"turn-main","item":{"type":"agentMessage","id":id,"phase":phase,"text":text}}})
}

fn delta(id: &str, text: &str) -> Value {
    json!({"method":"item/agentMessage/delta","params":{"threadId":"main","turnId":"turn-main","itemId":id,"delta":text}})
}

fn text(step: &Step) -> String {
    step.events
        .iter()
        .filter(|event| event.kind == "text")
        .map(|event| event.text.as_str())
        .collect()
}

#[test]
fn commentary_and_final_messages_start_separately_before_their_text() {
    let mut p = protocol();
    let mut events = Vec::new();
    for envelope in [
        item("item/started", "commentary", "commentary", ""),
        delta("commentary", "Checking files."),
        item(
            "item/completed",
            "commentary",
            "commentary",
            "Checking files.",
        ),
        item("item/started", "answer", "final_answer", ""),
        delta("answer", "The issue is fixed."),
        item(
            "item/completed",
            "answer",
            "final_answer",
            "The issue is fixed.",
        ),
    ] {
        events.extend(p.receive(envelope).unwrap().events);
    }
    assert_eq!(
        events
            .iter()
            .map(|event| event.kind.as_str())
            .collect::<Vec<_>>(),
        ["message_start", "text", "message_start", "text"]
    );
    assert_eq!(events[1].text, "Checking files.");
    assert_eq!(events[3].text, "The issue is fixed.");
    assert_eq!(events[0].data.as_ref().unwrap()["messageId"], "commentary");
    assert_eq!(events[0].data.as_ref().unwrap()["phase"], "commentary");
    assert_eq!(events[2].data.as_ref().unwrap()["messageId"], "answer");
    assert_eq!(events[2].data.as_ref().unwrap()["phase"], "final_answer");
}

#[test]
fn child_thread_and_stale_turn_events_cannot_change_main_conversation() {
    for (thread_id, turn_id) in [("child", "turn-child"), ("main", "previous-turn")] {
        let mut p = protocol();
        for envelope in [
            json!({"method":"turn/started","params":{"threadId":thread_id,"turn":{"id":turn_id}}}),
            json!({"method":"item/agentMessage/delta","params":{"threadId":thread_id,"turnId":turn_id,"itemId":"foreign","delta":"Foreign response"}}),
            json!({"method":"item/completed","params":{"threadId":thread_id,"turnId":turn_id,"item":{"type":"agentMessage","id":"foreign","text":"Foreign snapshot"}}}),
            json!({"method":"item/started","params":{"threadId":thread_id,"turnId":turn_id,"item":{"type":"commandExecution","id":"foreign-tool","command":"pwd"}}}),
            json!({"method":"item/commandExecution/outputDelta","params":{"threadId":thread_id,"turnId":turn_id,"itemId":"foreign-tool","delta":"Foreign output"}}),
            json!({"method":"turn/completed","params":{"threadId":thread_id,"turn":{"id":turn_id,"status":"completed"}}}),
            json!({"method":"error","params":{"threadId":thread_id,"turnId":turn_id,"error":{"message":"Foreign failure"},"willRetry":false}}),
        ] {
            let step = p.receive(envelope).expect("unrelated failure is ignored");
            assert!(
                step.events.is_empty(),
                "foreign event reached main conversation"
            );
            assert!(!step.done, "foreign completion ended main turn");
            assert_eq!(p.turn_id, "turn-main");
        }
    }
}

#[test]
fn child_approval_requests_wait_for_the_user_and_preserve_the_rpc_id() {
    for method in [
        "item/commandExecution/requestApproval",
        "item/fileChange/requestApproval",
        "item/permissions/requestApproval",
    ] {
        for approved in [true, false] {
            let mut p = protocol();
            let rpc_id = json!(format!("child-{method}-{approved}"));
            let permissions = json!({"fileSystem":{"write":["/tmp"]}});
            let step = p.receive(json!({"id":rpc_id,"method":method,"params":{"threadId":"child","turnId":"child-turn","itemId":"tool","command":"pwd","permissions":permissions}})).unwrap();
            assert!(step.write.is_empty());
            assert_eq!(step.events.len(), 1);
            assert_eq!(step.events[0].kind, "approval");
            let request_id = step.events[0].request_id.as_ref().unwrap();
            assert_eq!(p.pending.len(), 1);
            let response = p.approve(request_id, approved).unwrap();
            assert_eq!(response["id"], rpc_id);
            assert!(p.pending.is_empty());
            assert!(p.approve(request_id, approved).is_none());
            let result = if method == "item/permissions/requestApproval" {
                json!({"permissions":if approved {permissions} else {json!({})},"scope":"turn"})
            } else {
                json!({"decision":if approved {"accept"} else {"decline"}})
            };
            assert_eq!(response["result"], result);
        }
    }
}

#[test]
fn unknown_foreign_requests_receive_an_error_without_entering_pending_queue() {
    let mut p = protocol();
    let step = p.receive(json!({"id":77,"method":"item/unknownInteractiveRequest","params":{"threadId":"child","turnId":"child-turn","itemId":"tool"}})).unwrap();
    assert!(step.events.is_empty());
    assert!(p.pending.is_empty());
    assert_eq!(step.write.len(), 1);
    assert_eq!(step.write[0]["id"], 77);
    assert_eq!(step.write[0]["error"]["code"], -32602);
}

#[test]
fn repeated_completed_snapshots_are_not_duplicated_without_deltas() {
    let mut p = protocol();
    let envelope = item(
        "item/completed",
        "answer",
        "final_answer",
        "A complete answer.",
    );
    assert_eq!(
        text(&p.receive(envelope.clone()).unwrap()),
        "A complete answer."
    );
    assert!(p.receive(envelope).unwrap().events.is_empty());
}

#[test]
fn completion_recovers_only_the_missing_streamed_suffix() {
    let mut p = protocol();
    assert_eq!(
        text(&p.receive(delta("answer", "Hello ")).unwrap()),
        "Hello "
    );
    let completed = p
        .receive(item(
            "item/completed",
            "answer",
            "final_answer",
            "Hello world.",
        ))
        .unwrap();
    assert_eq!(text(&completed), "world.");
    assert!(completed
        .events
        .iter()
        .all(|event| event.kind != "message_start"));
    assert!(p
        .receive(item(
            "item/completed",
            "answer",
            "final_answer",
            "Hello world."
        ))
        .unwrap()
        .events
        .is_empty());
}

#[test]
fn empty_delta_does_not_discard_the_completed_answer() {
    let mut p = protocol();
    assert!(p.receive(delta("answer", "")).unwrap().events.is_empty());
    assert_eq!(
        text(
            &p.receive(item("item/completed", "answer", "final_answer", "Answer."))
                .unwrap()
        ),
        "Answer."
    );
}

#[test]
fn notifications_without_routing_ids_keep_legacy_compatibility() {
    let mut p = protocol();
    let step = p.receive(json!({"method":"item/agentMessage/delta","params":{"itemId":"answer","delta":"Legacy answer."}})).unwrap();
    assert_eq!(text(&step), "Legacy answer.");
    assert!(
        p.receive(json!({"method":"turn/completed","params":{"turn":{"status":"completed"}}}))
            .unwrap()
            .done
    );
}

#[test]
fn reasoning_summary_deltas_surface_as_thinking_events() {
    let mut p = protocol();
    let mut thinking = String::new();
    for frame in [
        json!({"method":"item/reasoning/summaryTextDelta","params":{"threadId":"main","turnId":"turn-main","itemId":"r1","delta":"Plan","summaryIndex":0}}),
        json!({"method":"item/reasoning/summaryPartAdded","params":{"threadId":"main","turnId":"turn-main","itemId":"r1","summaryIndex":1}}),
        json!({"method":"item/reasoning/summaryTextDelta","params":{"threadId":"main","turnId":"turn-main","itemId":"r1","delta":"Act","summaryIndex":1}}),
    ] {
        for event in p.receive(frame).unwrap().events {
            assert_eq!(event.kind, "thinking");
            thinking.push_str(&event.text);
        }
    }
    assert_eq!(thinking, "Plan\n\nAct");
}

fn tool_item(p: &mut Protocol, method: &str, item: Value) -> ToolActivity {
    let step = p.receive(json!({"method":method,"params":{"threadId":"main","turnId":"turn-main","item":item}})).unwrap();
    step.events.iter().rev().find_map(|event| event.tool.clone()).expect("tool event")
}

#[test]
fn command_exit_codes_come_only_from_structured_completed_events() {
    let mut p = protocol();
    let text = tool_item(&mut p, "item/completed", json!({
        "type":"commandExecution","id":"text","aggregatedOutput":"Exit code: 0"
    }));
    assert_eq!(text.exit_code, None);
    let native = tool_item(&mut p, "item/completed", json!({
        "type":"commandExecution","id":"native","exitCode":7
    }));
    assert_eq!(native.exit_code, Some(7));
    assert_eq!(native.status, "failed");
}

#[test]
fn image_view_items_keep_the_viewed_path() {
    let mut p = protocol();
    let item = json!({"type":"imageView","id":"img1","path":"/tmp/shot.png"});
    let started = tool_item(&mut p, "item/started", item.clone());
    assert_eq!((started.name.as_str(), started.status.as_str()), ("View image", "running"));
    let done = tool_item(&mut p, "item/completed", item);
    assert_eq!(done.name, "View image");
    assert_eq!(done.status, "completed");
    assert_eq!(serde_json::from_str::<Value>(&done.input).unwrap(), json!({"path":"/tmp/shot.png"}));
    assert!(done.input.contains('\n'), "pretty JSON like other inputs");
    assert_eq!(done.output, "");
}

#[test]
fn web_search_items_keep_query_action_and_result_links() {
    let mut p = protocol();
    let started = tool_item(&mut p, "item/started", json!({"type":"webSearch","id":"ws1","query":""}));
    assert_eq!((started.name.as_str(), started.input.as_str()), ("web_search", ""));
    let done = tool_item(&mut p, "item/completed", json!({
        "type":"webSearch","id":"ws1","query":"rust serde",
        "action":{"type":"search","query":"rust serde","queries":["rust serde","serde json"],"secret":{"nested":"HIDDEN"}},
        "results":[
            {"title":"Serde","url":"https://serde.rs","extra":{"nested":"HIDDEN"}},
            {"url":"https://docs.rs/serde"},
            {"title":"No url"}
        ]
    }));
    assert_eq!(done.name, "web_search");
    assert_eq!(done.status, "completed");
    assert_eq!(serde_json::from_str::<Value>(&done.input).unwrap(), json!({
        "query":"rust serde",
        "action":{"type":"search","query":"rust serde","queries":["rust serde","serde json"]}
    }));
    let links = done.output.strip_prefix("Links: ").expect("Links prefix");
    assert_eq!(serde_json::from_str::<Value>(links).unwrap(), json!([
        {"title":"Serde","url":"https://serde.rs"},
        {"title":"https://docs.rs/serde","url":"https://docs.rs/serde"}
    ]));
    assert!(!done.output.contains("HIDDEN") && !done.input.contains("HIDDEN"));
}

#[test]
fn web_search_without_results_has_empty_output_and_bounded_links() {
    let mut p = protocol();
    let done = tool_item(&mut p, "item/completed", json!({"type":"webSearch","id":"ws2","query":"q","action":{"type":"openPage","url":"https://example.com"}}));
    assert_eq!(serde_json::from_str::<Value>(&done.input).unwrap(), json!({"query":"q","action":{"type":"openPage","url":"https://example.com"}}));
    assert_eq!(done.output, "");
    let many: Vec<Value> = (0..50).map(|i| json!({"title":"t".repeat(300),"url":format!("https://example.com/{i}/{}", "p".repeat(400))})).collect();
    let done = tool_item(&mut p, "item/completed", json!({"type":"webSearch","id":"ws3","query":"q","results":many}));
    assert!(done.output.len() <= TOOL_OUTPUT_LIMIT);
    let links: Vec<Value> = serde_json::from_str(done.output.strip_prefix("Links: ").unwrap()).unwrap();
    assert!(!links.is_empty() && links.len() < 50);
}

#[test]
fn sleep_and_agent_items_keep_named_fields() {
    let mut p = protocol();
    let sleep = tool_item(&mut p, "item/completed", json!({"type":"sleep","id":"s1","durationMs":1500}));
    assert_eq!(sleep.name, "sleep");
    assert_eq!(serde_json::from_str::<Value>(&sleep.input).unwrap(), json!({"durationMs":1500}));
    let agent = tool_item(&mut p, "item/completed", json!({
        "type":"collabAgentToolCall","id":"a1","tool":"spawnAgent","status":"completed","senderThreadId":"main",
        "prompt":"Review the diff","model":"gpt-5","receiverThreadIds":["child"],
        "agentsStates":{"child":{"status":"completed","message":"Looks good"}}
    }));
    assert_eq!(agent.name, "Agent · spawnAgent");
    assert_eq!(serde_json::from_str::<Value>(&agent.input).unwrap(), json!({"prompt":"Review the diff","model":"gpt-5","receiverThreadIds":["child"]}));
    assert_eq!(agent.output, "child: completed — Looks good");
    let unknown = tool_item(&mut p, "item/completed", json!({"type":"futureThing","id":"u1","payload":{"secret":"HIDDEN"}}));
    assert_eq!((unknown.name.as_str(), unknown.input.as_str(), unknown.output.as_str()), ("futureThing", "", ""));
}


#[cfg(unix)]
#[test]
fn python_runner_preference_uses_only_matched_native_command_pairs() {
    use crate::superagent::scheduler::python_runner_preference as pref;
    use std::fs;
    let root = std::env::temp_dir().join(format!("pandacode-codex-pref-{}", crate::storage::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".venv").join("bin")).unwrap();
    fs::write(root.join("pyproject.toml"), "[project]\nname = \"fixture\"\n").unwrap();
    fs::write(root.join(".venv").join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
    fs::write(root.join(".venv").join("bin").join("python"), b"#!/bin/sh\nexit 0\n").unwrap();
    let cwd = root.to_string_lossy().to_string();

    fn items(p: &mut Protocol, method: &str, thread: &str, turn: &str, item: Value) -> Vec<ToolActivity> {
        let step = p.receive(json!({
            "method": method,
            "params": {"threadId": thread, "turnId": turn, "item": item}
        })).unwrap();
        step.events.into_iter().filter_map(|event| event.tool).collect()
    }
    fn record(
        db: &rusqlite::Connection, tool: &ToolActivity, task: &str, root: &std::path::Path,
        authorized: bool, now: i64,
    ) -> pref::ObserveOutcome {
        let Some(obs) = pref::observation_from_tool(
            tool, task, "assignment", "work-item", "native|fixture", root, authorized,
        ) else { return pref::ObserveOutcome::Ignored; };
        pref::observe(db, true, &obs, now).unwrap()
    }
    fn hint(db: &rusqlite::Connection, root: &std::path::Path) -> Option<pref::PythonRunnerHint> {
        pref::current_hint(db, &pref::HintContext {
            enabled: true, authorized: true, desktop: true,
            authority: "native|fixture", worktree_root: root,
        }).unwrap()
    }

    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(pref::SCHEMA).unwrap();
    let mut task_a = protocol();
    for (now, task, step) in [(10_i64, "task-a", 0), (20, "task-b", 1)] {
        assert!(items(&mut task_a, "item/started", "main", "turn-main", json!({
            "type":"commandExecution","id":format!("{task}-default"),
            "command":"python -m pytest","cwd":cwd,"status":"inProgress"
        })).iter().all(|tool| tool.status == "running"));
        let completed = items(&mut task_a, "item/completed", "main", "turn-main", json!({
            "type":"commandExecution","id":format!("{task}-default"),
            "status":"completed","aggregatedOutput":"No module named pytest","exitCode":1
        }));
        let tool = completed.last().expect("sparse completion keeps the matched start");
        let origin = tool.native_command.as_ref().expect("matched start classification");
        assert_eq!(origin.class, crate::providers::NativeCommandClass::DefaultPythonPytest);
        assert!(origin.matched_completion && origin.missing_pytest && !origin.truncated);
        assert_eq!(record(&db, tool, task, &root, true, now), pref::ObserveOutcome::Recorded);
        assert!(hint(&db, &root).is_none(), "one task is insufficient, step {step}");

        assert!(items(&mut task_a, "item/started", "main", "turn-main", json!({
            "type":"commandExecution","id":format!("{task}-venv"),
            "command":".venv/bin/python -m pytest","cwd":cwd,"status":"inProgress"
        })).iter().all(|tool| tool.status == "running"));
        let completed = items(&mut task_a, "item/completed", "main", "turn-main", json!({
            "type":"commandExecution","id":format!("{task}-venv"),
            "status":"completed","aggregatedOutput":"1 passed","exitCode":0
        }));
        let tool = completed.last().expect("sparse completion");
        let origin = tool.native_command.as_ref().expect("matched venv start");
        assert_eq!(origin.class, crate::providers::NativeCommandClass::VenvPythonPytest);
        assert!(origin.matched_completion);
        let outcome = record(&db, tool, task, &root, true, now + 1);
        if task == "task-a" {
            assert_eq!(outcome, pref::ObserveOutcome::Recorded);
            assert!(hint(&db, &root).is_none());
        } else {
            assert_eq!(outcome, pref::ObserveOutcome::Promoted);
            let hints: Vec<_> = (0..1).filter_map(|_| hint(&db, &root)).collect();
            assert_eq!(hints.len(), 1);
            assert_eq!(hints[0].preference, pref::PREFERENCE_VENV_PYTEST);
        }
    }

    // Duplicate completion: no fresh matched pair and no additional evidence.
    let duplicate = items(&mut task_a, "item/completed", "main", "turn-main", json!({
        "type":"commandExecution","id":"task-b-venv",
        "status":"completed","aggregatedOutput":"1 passed","exitCode":0
    }));
    assert!(duplicate.iter().all(|tool| tool.native_command.as_ref().is_none_or(|origin| !origin.matched_completion)));
    for tool in &duplicate {
        assert_eq!(record(&db, tool, "task-b", &root, true, 30), pref::ObserveOutcome::Ignored);
    }
    let counts = |db: &rusqlite::Connection| -> (i64, i64) {
        (
            db.query_row("SELECT COUNT(*) FROM sa_python_runner_preferences", [], |r| r.get(0)).unwrap(),
            db.query_row("SELECT COUNT(*) FROM sa_python_runner_evidence", [], |r| r.get(0)).unwrap(),
        )
    };
    assert_eq!(counts(&db), (1, 0), "duplicate completion adds no evidence");

    // Orphan completion without a matched start cannot teach a fact.
    let mut orphan_protocol = protocol();
    let orphan = items(&mut orphan_protocol, "item/completed", "main", "turn-main", json!({
        "type":"commandExecution","id":"orphan",
        "status":"completed","aggregatedOutput":"1 passed","exitCode":0
    }));
    assert!(orphan.iter().all(|tool| tool.native_command.is_none()));
    for tool in &orphan {
        assert_eq!(record(&db, tool, "task-orphan", &root, true, 31), pref::ObserveOutcome::Ignored);
    }

    // Reusing an execution item id in a different turn cannot reuse the start.
    let mut reuse = protocol();
    let _ = items(&mut reuse, "item/started", "main", "turn-main", json!({
        "type":"commandExecution","id":"reused",
        "command":"python -m pytest","cwd":cwd,"status":"inProgress"
    }));
    reuse.turn_id = "turn-other".into();
    let reused = items(&mut reuse, "item/completed", "main", "turn-other", json!({
        "type":"commandExecution","id":"reused",
        "status":"completed","aggregatedOutput":"No module named pytest","exitCode":1
    }));
    assert!(reused.iter().all(|tool| tool.native_command.as_ref().is_none_or(|origin| !origin.matched_completion)));
    for tool in &reused {
        assert_eq!(record(&db, tool, "task-reuse", &root, true, 32), pref::ObserveOutcome::Ignored);
    }

    // Missing authority records nothing (same worktree, never promoted).
    let mut auth_protocol = protocol();
    let _ = items(&mut auth_protocol, "item/started", "main", "turn-main", json!({
        "type":"commandExecution","id":"auth-default",
        "command":"python -m pytest","cwd":cwd,"status":"inProgress"
    }));
    let auth_done = items(&mut auth_protocol, "item/completed", "main", "turn-main", json!({
        "type":"commandExecution","id":"auth-default",
        "status":"completed","aggregatedOutput":"No module named pytest","exitCode":1
    }));
    let auth_tool = auth_done.last().expect("matched pair");
    assert_eq!(record(&db, auth_tool, "task-c", &root, false, 33), pref::ObserveOutcome::Ignored);
    assert_eq!(counts(&db), (1, 0));

    // A generic test assertion failure contributes zero evidence.
    let assertion_db = rusqlite::Connection::open_in_memory().unwrap();
    assertion_db.execute_batch(pref::SCHEMA).unwrap();
    let mut assertion = protocol();
    let _ = items(&mut assertion, "item/started", "main", "turn-main", json!({
        "type":"commandExecution","id":"assert-default",
        "command":"python -m pytest","cwd":cwd,"status":"inProgress"
    }));
    let assertion_done = items(&mut assertion, "item/completed", "main", "turn-main", json!({
        "type":"commandExecution","id":"assert-default",
        "status":"completed","aggregatedOutput":"AssertionError: 1 != 2","exitCode":1
    }));
    let assertion_tool = assertion_done.last().expect("matched pair");
    let origin = assertion_tool.native_command.as_ref().unwrap();
    assert!(!origin.missing_pytest);
    assert_eq!(record(&assertion_db, assertion_tool, "task-assert", &root, true, 34), pref::ObserveOutcome::Ignored);
    assert_eq!(counts(&assertion_db), (0, 0));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn native_command_pairs_bind_the_canonical_start_cwd() {
    use std::fs;
    let root = std::env::temp_dir().join(format!("pandacode-codex-cwd-{}", crate::storage::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let cwd = root.to_string_lossy().to_string();
    let canonical = fs::canonicalize(&root).unwrap();

    let mut p = protocol();
    let started = tool_item(&mut p, "item/started", json!({
        "type":"commandExecution","id":"matched","command":"python -m pytest",
        "cwd":cwd,"status":"inProgress"
    }));
    let origin = started.native_command.as_ref().expect("start origin");
    assert_eq!(origin.cwd_canonical.as_deref(), Some(canonical.as_path()));
    assert!(!origin.matched_completion);

    let completed = tool_item(&mut p, "item/completed", json!({
        "type":"commandExecution","id":"matched","cwd":cwd,
        "status":"completed","aggregatedOutput":"1 passed","exitCode":0
    }));
    let origin = completed.native_command.as_ref().expect("matched origin");
    assert_eq!(origin.cwd_canonical.as_deref(), Some(canonical.as_path()));
    assert!(origin.matched_completion);
    assert_eq!(origin.class, NativeCommandClass::DefaultPythonPytest);

    let sparse = tool_item(&mut p, "item/started", json!({
        "type":"commandExecution","id":"sparse","command":"python -m pytest",
        "cwd":cwd,"status":"inProgress"
    }));
    assert!(sparse.native_command.is_some());
    let sparse_done = tool_item(&mut p, "item/completed", json!({
        "type":"commandExecution","id":"sparse",
        "status":"completed","aggregatedOutput":"1 passed","exitCode":0
    }));
    let origin = sparse_done.native_command.as_ref().expect("sparse completion keeps matched start");
    assert!(origin.matched_completion);
    assert_eq!(origin.class, NativeCommandClass::DefaultPythonPytest);
    assert_eq!(origin.cwd_canonical.as_deref(), Some(canonical.as_path()));
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn native_command_pairs_reject_unresolvable_cwds() {
    use std::fs;
    let root = std::env::temp_dir().join(format!("pandacode-codex-cwd-{}", crate::storage::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let cwd = root.to_string_lossy().to_string();
    let missing = root.join("missing").to_string_lossy().to_string();

    let mut p = protocol();
    for (id, start_cwd) in [
        ("missing-start", missing.as_str()),
        ("relative-start", "relative/worktree"),
        ("control-start", "/tmp/bad\ncwd"),
    ] {
        let started = tool_item(&mut p, "item/started", json!({
            "type":"commandExecution","id":id,"command":"python -m pytest",
            "cwd":start_cwd,"status":"inProgress"
        }));
        assert!(started.native_command.is_none(), "invalid start cwd {start_cwd:?} must not match");
        let completed = tool_item(&mut p, "item/completed", json!({
            "type":"commandExecution","id":id,"status":"completed",
            "aggregatedOutput":"1 passed","exitCode":0
        }));
        assert!(completed.native_command.is_none(), "failed start must not leave a pending match");
    }

    let _ = tool_item(&mut p, "item/started", json!({
        "type":"commandExecution","id":"missing-completion","command":"python -m pytest",
        "cwd":cwd,"status":"inProgress"
    }));
    let completed = tool_item(&mut p, "item/completed", json!({
        "type":"commandExecution","id":"missing-completion","cwd":missing,
        "status":"completed","aggregatedOutput":"1 passed","exitCode":0
    }));
    assert!(completed.native_command.is_none(), "unresolvable completion cwd must be rejected");
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn native_command_pairs_reject_changed_or_divergent_completion_cwds() {
    use std::fs;
    use std::os::unix::fs::symlink;
    let base = std::env::temp_dir().join(format!("pandacode-codex-cwd-{}", crate::storage::id()));
    let _ = fs::remove_dir_all(&base);
    let root = base.join("root");
    let other = base.join("other");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&other).unwrap();
    let cwd = root.to_string_lossy().to_string();
    let other_cwd = other.to_string_lossy().to_string();

    let mut raw = protocol();
    let _ = tool_item(&mut raw, "item/started", json!({
        "type":"commandExecution","id":"raw","command":"python -m pytest",
        "cwd":cwd,"status":"inProgress"
    }));
    let changed = tool_item(&mut raw, "item/completed", json!({
        "type":"commandExecution","id":"raw","cwd":format!("{cwd}/."),
        "status":"completed","aggregatedOutput":"1 passed","exitCode":0
    }));
    assert!(changed.native_command.is_none(), "changed raw cwd must be rejected");

    let mut different = protocol();
    let _ = tool_item(&mut different, "item/started", json!({
        "type":"commandExecution","id":"different","command":"python -m pytest",
        "cwd":cwd,"status":"inProgress"
    }));
    let divergent = tool_item(&mut different, "item/completed", json!({
        "type":"commandExecution","id":"different","cwd":other_cwd,
        "status":"completed","aggregatedOutput":"1 passed","exitCode":0
    }));
    assert!(divergent.native_command.is_none(), "different canonical cwd must be rejected");

    let link = base.join("link");
    symlink(&root, &link).unwrap();
    let link_cwd = link.to_string_lossy().to_string();
    let mut retargeted = protocol();
    let started = tool_item(&mut retargeted, "item/started", json!({
        "type":"commandExecution","id":"retargeted","command":"python -m pytest",
        "cwd":link_cwd,"status":"inProgress"
    }));
    assert_eq!(
        started.native_command.as_ref().unwrap().cwd_canonical.as_deref(),
        Some(fs::canonicalize(&root).unwrap().as_path())
    );
    fs::remove_file(&link).unwrap();
    symlink(&other, &link).unwrap();
    let swapped = tool_item(&mut retargeted, "item/completed", json!({
        "type":"commandExecution","id":"retargeted","cwd":link_cwd,
        "status":"completed","aggregatedOutput":"1 passed","exitCode":0
    }));
    assert!(swapped.native_command.is_none(), "canonical cwd divergence with same raw cwd must be rejected");
    let _ = fs::remove_dir_all(&base);
}
