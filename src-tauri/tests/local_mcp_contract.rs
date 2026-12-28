#[path = "../src/local_mcp/admission.rs"]
mod admission;
#[path = "../src/local_mcp/connection_lifecycle.rs"]
mod connection_lifecycle;
#[path = "../src/local_mcp/protocol.rs"]
mod protocol;
#[path = "../src/local_mcp/receipt_decision.rs"]
mod receipt_decision;
#[path = "../src/local_mcp/task_contract.rs"]
mod task_contract;

use admission::{AdmissionError, AdmissionGate};
use protocol::{AuthenticatedClient, Protocol, ToolCall, ToolExecutor};
use receipt_decision::{decide_receipt, ReceiptDecision};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc, Arc,
};
use std::thread;
use std::time::Duration;

#[cfg(all(feature = "mcp-adapter", not(target_os = "windows")))]
mod native_non_windows_witness {
    use std::{
        fs,
        path::PathBuf,
        process::Stdio,
        time::Duration,
    };
    use tokio::{process::Command, time::timeout};

    const UNSUPPORTED: &str =
        "The app-wide local MCP stdio adapter is currently supported only on Windows.\n";
    const ARGUMENT_REJECTION: &str =
        "pandacode-mcp reads MCP JSON-RPC from stdin; it accepts no identity arguments.\n";

    struct IsolatedHome(PathBuf);

    impl IsolatedHome {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "pandacode-mcp-witness-{}",
                uuid::Uuid::new_v4()
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(&path).expect("create isolated adapter directory");
            Self(path)
        }

        fn assert_empty(&self) {
            assert_eq!(
                fs::read_dir(&self.0)
                    .expect("inspect isolated adapter directory")
                    .count(),
                0,
                "adapter created an unexpected file in its isolated directory"
            );
        }
    }

    impl Drop for IsolatedHome {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn isolated_command(home: &IsolatedHome) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pandacode-mcp"));
        command
            .current_dir(&home.0)
            .env_clear()
            .env("HOME", &home.0)
            .env("XDG_CONFIG_HOME", &home.0)
            .env("XDG_DATA_HOME", &home.0)
            .env("XDG_CACHE_HOME", &home.0)
            .env("XDG_STATE_HOME", &home.0)
            .env("XDG_RUNTIME_DIR", &home.0)
            .env("TMPDIR", &home.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    #[tokio::test]
    async fn native_adapter_fails_closed_on_non_windows() {
        let home = IsolatedHome::new();
        // The unsupported adapter may exit before reading stdin. A fixed input
        // file avoids a pipe-write race without requiring it to consume input.
        const INITIALIZE: &[u8] = concat!(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"witness","version":"1"}}}"#, "\n").as_bytes();
        let input = home.0.join("initialize.json");
        fs::write(&input, INITIALIZE).expect("write harmless MCP initialize fixture");
        let output = timeout(Duration::from_secs(5), async {
            isolated_command(&home)
                .stdin(Stdio::from(fs::File::open(&input).expect("open input fixture")))
                .output()
                .await
        })
        .await
        .expect("adapter exceeded bounded timeout")
        .expect("wait for adapter");
        assert_eq!(fs::read(&input).expect("read fixture"), INITIALIZE);
        fs::remove_file(&input).expect("remove input fixture");
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty(), "unsupported adapter emitted stdout");
        assert_eq!(output.stderr, UNSUPPORTED.as_bytes());
        home.assert_empty();
    }

    #[tokio::test]
    async fn native_adapter_rejects_identity_arguments_before_startup() {
        let home = IsolatedHome::new();
        let output = timeout(Duration::from_secs(5), async {
            isolated_command(&home)
                .arg("unexpected-identity")
                .output()
                .await
        })
        .await
        .expect("argument rejection exceeded bounded timeout")
        .expect("run built adapter");
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, ARGUMENT_REJECTION.as_bytes());
        home.assert_empty();
    }
}

#[derive(Default)]
struct ContractExecutor {
    calls: Arc<AtomicUsize>,
}

impl ToolExecutor for ContractExecutor {
    fn call<'a>(
        &'a mut self,
        _: &'a AuthenticatedClient,
        _: &'a str,
        _: &'a Value,
    ) -> ToolCall<'a> {
        let calls = self.calls.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!({"status":"pending"}))
        })
    }
}

#[tokio::test]
async fn catalog_only_advertises_project_scoped_operations_with_closed_options() {
    let client = AuthenticatedClient::from_local_transport(
        "win:v1:0000000000000000000000000000000000000000000000000000000000000000".into(),
    )
    .unwrap();
    let mut protocol = Protocol::new(client, ContractExecutor::default());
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
    assert!(AuthenticatedClient::from_local_transport("Claude Desktop".into()).is_err());
    let create = tools
        .iter()
        .find(|tool| tool["name"] == "create_task")
        .unwrap();
    assert!(!create["inputSchema"]["required"]
        .as_array()
        .unwrap()
        .iter()
        .any(|field| field == "mode"));
    assert!(create["inputSchema"]["properties"]["mode"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .any(|mode| mode == "full"));
    assert!(protocol::validate_arguments(
        "register_project",
        &json!({"path":"C:/outside","idempotency_key":"register-1"})
    )
    .is_ok());
    assert!(protocol::validate_arguments(
        "create_project",
        &json!({"parent_path":"C:/projects","name":"safe name","idempotency_key":"create-project-1"})
    )
    .is_ok());
    assert!(protocol::validate_arguments(
        "create_task",
        &json!({
            "project_id":"project", "provider":"codex", "model":"model", "title":"task",
            "description":"brief", "idempotency_key":"create-1", "permission_mode":"full"
        })
    )
    .is_err());
    assert!(protocol::validate_arguments(
        "create_task",
        &json!({"project_id":"project","provider":"codex","model":"model","title":"task","description":"brief","mode":"full","idempotency_key":"create-2"})
    )
    .is_ok());
    assert!(protocol::validate_arguments(
        "get_task_results", &json!({"task_id":"task-1","cursor":"10","limit":4})
    ).is_ok());
    assert!(protocol::validate_arguments(
        "get_task_results", &json!({"task_id":"task-1","limit":5})
    ).is_err());
    assert!(tools.iter().any(|tool| tool["name"] == "configure_task"));
    assert!(tools.iter().any(|tool| tool["name"] == "get_task_settings"));
    assert!(protocol::validate_arguments(
        "configure_task",
        &json!({"task_id":"task-1","provider":"codex","model":"gpt-6","mode":"plan"})
    )
    .is_ok());
    assert!(protocol::validate_arguments(
        "configure_task",
        &json!({"task_id":"task-1","mode":"full"})
    )
    .is_ok());
    assert!(protocol::validate_arguments(
        "configure_task",
        &json!({"task_id":"task-1","worktree":{"action":"attach","branch":"feature/mcp","base":"main","idempotency_key":"attach-1"}})
    )
    .is_ok());
    assert!(protocol::validate_arguments("configure_task",
        &json!({"task_id":"task-1","worktree":{"action":"attach","branch":"feature/mcp"}})).is_err());
    assert!(protocol::validate_arguments("configure_task",
        &json!({"task_id":"task-1","worktree":{"action":"attach","branch":"feature/mcp","existing":true}})).is_ok());
    assert!(protocol::validate_arguments("configure_task",
        &json!({"task_id":"task-1","worktree":{"action":"attach","branch":"feature/mcp","existing":true,"base":"main"}})).is_err());
    assert!(protocol::validate_arguments("configure_task",
        &json!({"task_id":"task-1","mode":"full","worktree":{"action":"attach","branch":"feature/mcp","base":"main"}})).is_err());
    assert!(protocol::validate_arguments("list_project_branches",
        &json!({"project_id":"p","offset":200,"limit":10})).is_ok());
    assert!(protocol::validate_arguments("list_project_branches",
        &json!({"project_id":"p","path":"C:/outside"})).is_err());
    assert!(protocol::validate_arguments("list_project_worktrees",
        &json!({"project_id":"p","limit":11})).is_err());
    assert!(protocol::validate_arguments("list_project_worktrees",
        &json!({"project_id":"p","cursor":"x".repeat(148)})).is_ok());
    assert!(protocol::validate_arguments("list_project_worktrees",
        &json!({"project_id":"p","cursor":"x".repeat(149)})).is_err());
    assert!(protocol::validate_arguments("get_task_tests",
        &json!({"task_id":"task-1","worker_id":"worker-1","cursor":"9","limit":10})).is_ok());
    assert!(protocol::validate_arguments("get_task_tests",
        &json!({"task_id":"task-1","command":"cargo test"})).is_err());
    assert!(protocol::validate_arguments("get_task_tests",
        &json!({"task_id":"task-1","limit":11})).is_err());
    let inline=json!({"kind":"image","name":"mockup.png","data_url":"data:image/png;base64,AAAA"});
    let submit=|attachments:Value|json!({"task_id":"t","prompt":"Inspect this","idempotency_key":"turn-1","attachments":attachments});
    assert!(protocol::validate_arguments("submit_turn",&submit(json!([inline.clone()]))).is_ok());
    assert!(protocol::validate_arguments("submit_turn",&submit(json!([{"kind":"image","name":"x","path":"C:/private.png"}]))).is_err());
    assert!(protocol::validate_arguments("submit_turn",&submit(json!([{"kind":"image","name":"x","data_url":"https://example.invalid/x.png"}]))).is_err());
    assert!(protocol::validate_arguments("submit_turn",&submit(json!([{"kind":"image","name":"x","data_url":"data:image/svg+xml;base64,AAAA"}]))).is_err());
    assert!(protocol::validate_arguments("submit_turn",&submit(json!([{"kind":"image","name":"C:/private.png","data_url":"data:image/png;base64,AAAA"}]))).is_err());
    assert!(protocol::validate_arguments("submit_turn",&submit(json!([inline.clone(),inline.clone(),inline.clone(),inline.clone(),inline.clone()]))).is_err());
    let large=json!({"kind":"image","name":"x.png","data_url":format!("data:image/png;base64,{}","AAAA".repeat(6000))});
    assert!(protocol::validate_arguments("submit_turn",&submit(json!([large.clone(),large]))).is_err());
    assert!(protocol::validate_arguments(
        "configure_task",
        &json!({"task_id":"task-1","worktree":{"action":"new","branch":"feature/mcp"}})
    )
    .is_err());
    assert!(protocol::validate_arguments(
        "configure_task",
        &json!({"task_id":"task-1","mode":"unavailable"})
    )
    .is_err());
}

#[test]
fn client_barriers_reject_queued_calls_and_overlapping_updates_do_not_unblock_early() {
    let gate = AdmissionGate::default();
    let epoch = gate.transition(true, |epoch| Ok(epoch.unwrap())).unwrap();
    let in_flight = gate.admit("host", true, epoch).unwrap();
    let revoke = gate.block_client("host").unwrap();
    let concurrent_grant_update = gate.block_client("host").unwrap();

    assert!(matches!(
        gate.admit("host", true, epoch),
        Err(AdmissionError::ClientBlocked)
    ));
    drop(in_flight);
    revoke.wait_for_idle().unwrap();
    drop(revoke);
    assert!(matches!(
        gate.admit("host", true, epoch),
        Err(AdmissionError::ClientBlocked)
    ));

    concurrent_grant_update.wait_for_idle().unwrap();
    drop(concurrent_grant_update);
    let admitted_after_update = gate.admit("host", true, epoch).unwrap();
    drop(admitted_after_update);
}

#[test]
fn disable_drains_admitted_work_and_serializes_reenable_with_listener_stop() {
    let gate = Arc::new(AdmissionGate::default());
    let epoch = gate.transition(true, |epoch| Ok(epoch.unwrap())).unwrap();
    let in_flight = gate.admit("host", true, epoch).unwrap();
    let (stop_started_tx, stop_started_rx) = mpsc::channel();
    let (finish_stop_tx, finish_stop_rx) = mpsc::channel();
    let (events_tx, events_rx) = mpsc::channel();
    let stop_events = events_tx.clone();
    let disable_gate = Arc::clone(&gate);
    let disable = thread::spawn(move || {
        disable_gate
            .transition(false, |_| {
                stop_events.send("stop-started").unwrap();
                stop_started_tx.send(()).unwrap();
                finish_stop_rx.recv().unwrap();
                stop_events.send("stop-finished").unwrap();
                Ok(())
            })
            .unwrap();
    });

    gate.wait_for_enabled_for_test(false);
    assert!(gate.lifecycle_is_locked_for_test());
    assert!(matches!(
        gate.admit("host", true, epoch),
        Err(AdmissionError::ServiceDisabled)
    ));
    drop(in_flight);
    stop_started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("disable waits for active work before stopping the listener");
    assert!(gate.lifecycle_is_locked_for_test());

    let (enable_attempt_tx, enable_attempt_rx) = mpsc::channel();
    let enable_gate = Arc::clone(&gate);
    let enable_events = events_tx.clone();
    let enable = thread::spawn(move || {
        enable_attempt_tx.send(()).unwrap();
        enable_gate
            .transition(true, |epoch| {
                enable_events.send("enable-started").unwrap();
                Ok(epoch.unwrap())
            })
            .unwrap()
    });
    enable_attempt_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("reenable request started");

    finish_stop_tx.send(()).unwrap();
    disable.join().unwrap();
    let fresh_epoch = enable.join().unwrap();
    assert_eq!(events_rx.recv().unwrap(), "stop-started");
    assert_eq!(events_rx.recv().unwrap(), "stop-finished");
    assert_eq!(events_rx.recv().unwrap(), "enable-started");
    assert!(matches!(
        gate.admit("host", true, epoch),
        Err(AdmissionError::StaleConnection)
    ));
    let admitted_after_enable = gate.admit("host", true, fresh_epoch).unwrap();
    drop(admitted_after_enable);
}

#[tokio::test]
async fn unsupported_project_and_task_options_fail_before_executor_admission() {
    let client = AuthenticatedClient::from_local_transport(
        "win:v1:1111111111111111111111111111111111111111111111111111111111111111".into(),
    )
    .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut protocol = Protocol::new(
        client,
        ContractExecutor {
            calls: calls.clone(),
        },
    );
    for (id, name, arguments) in [
        (
            1,
            "register_project",
            json!({"path":"C:/outside"}),
        ),
        (
            2,
            "create_task",
            json!({"project_id":"p","provider":"codex","model":"m","title":"t","description":"d","worktree":true,"idempotency_key":"c1"}),
        ),
    ] {
        let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}});
        let response = protocol.handle(&request.to_string()).await.unwrap();
        assert_eq!(response["result"]["isError"], true);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn durable_receipt_decision_replays_same_payload_and_conflicts_on_change() {
    let result = json!({"taskId":"task-1","status":"running"}).to_string();
    assert_eq!(
        decide_receipt("same", None).unwrap(),
        ReceiptDecision::Claim
    );
    assert_eq!(
        decide_receipt("same", Some(("same", "pending", None))).unwrap(),
        ReceiptDecision::Pending
    );
    assert_eq!(
        decide_receipt("same", Some(("same", "complete", Some(&result)))).unwrap(),
        ReceiptDecision::Replay(json!({"taskId":"task-1","status":"running"}))
    );
    assert_eq!(
        decide_receipt("changed", Some(("same", "complete", Some(&result)))).unwrap(),
        ReceiptDecision::Conflict
    );
}

#[test]
fn durable_receipt_decision_rejects_incomplete_or_invalid_receipts() {
    assert!(decide_receipt("same", Some(("same", "complete", None))).is_err());
    assert!(decide_receipt("same", Some(("same", "complete", Some("not-json")))).is_err());
    assert!(decide_receipt("same", Some(("same", "unknown", Some("{}")))).is_err());
}

#[test]
fn durable_submit_failure_replays_the_same_terminal_error_for_a_retry() {
    let failure = json!({"_mcpTerminalError":{"code":"submit_failed","message":"submit_turn could not start the task."}});
    let encoded = failure.to_string();
    for _ in 0..2 {
        assert_eq!(
            decide_receipt("same", Some(("same", "complete", Some(&encoded)))).unwrap(),
            ReceiptDecision::Replay(failure.clone())
        );
    }
}

#[tokio::test]
async fn oversized_protocol_frames_are_rejected_before_tool_calls() {
    let client = AuthenticatedClient::from_local_transport(
        "win:v1:2222222222222222222222222222222222222222222222222222222222222222".into(),
    )
    .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut protocol = Protocol::new(
        client,
        ContractExecutor {
            calls: calls.clone(),
        },
    );
    let response = protocol
        .handle(&"x".repeat(protocol::MAX_TOOL_REQUEST_BYTES + 1))
        .await
        .unwrap();
    assert_eq!(response["error"]["code"], -32600);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn rejects_non_correlation_ids_before_dispatch_in_native_contract() {
    let client = AuthenticatedClient::from_local_transport(
        "win:v1:0000000000000000000000000000000000000000000000000000000000000000".into(),
    )
    .unwrap();
    let executor = ContractExecutor::default();
    let calls = executor.calls.clone();
    let mut protocol = Protocol::new(client, executor);
    let response = protocol
        .handle(r#"{"jsonrpc":"2.0","id":true,"method":"tools/call","params":{"name":"list_projects","arguments":{}}}"#)
        .await
        .unwrap();
    assert_eq!(response["error"]["code"], -32600);
    assert!(response["id"].is_null());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn explicit_mcp_team_contract_bounds_and_disambiguates_configuration() {
    let args = json!({"task_id":"task","team":{"setup":{
        "coordinator":{"provider":"codex","model":"fixture-model","reasoning_effort":"max"},
        "workers":[{"id":"worker","name":"Worker","provider":"codex","model":"fixture-model","reasoning_effort":"max"}],
        "max_parallel":4,"max_assignments":8
    }}});
    assert!(protocol::validate_arguments("configure_task", &args).is_ok());
    let mut bad = args.clone();
    bad["team"]["profile_id"] = json!("saved");
    assert!(protocol::validate_arguments("configure_task", &bad).is_err());
    let mut bad = args.clone();
    bad["team"]["setup"]["max_assignments"] = json!(2);
    assert!(protocol::validate_arguments("configure_task", &bad).is_err());
    let mut bad = args.clone();
    let worker = bad["team"]["setup"]["workers"][0].clone();
    bad["team"]["setup"]["workers"].as_array_mut().unwrap().push(worker);
    assert!(protocol::validate_arguments("configure_task", &bad).is_err());
    assert!(protocol::validate_arguments("list_models", &json!({"provider":"codex","limit":10})).is_ok());
    assert!(protocol::validate_arguments("list_models", &json!({"provider":"unknown"})).is_err());
    assert!(protocol::validate_arguments("configure_task", &json!({"task_id":"task","council":{"reviewer_bot_ids":["one"]}})).is_err());
    assert!(protocol::validate_arguments("configure_task", &json!({"task_id":"task","council":{"reviewer_bot_ids":["one","two"]}})).is_ok());
}

#[test]
fn worker_tools_require_generation_explicit_scope_and_typed_arguments() {
    let add = json!({"task_id":"task","generation":2,"assignment_key":"worker-one","profile_id":"fast",
        "name":"Worker","prompt":"Implement and test.\nReport results.","files":["src"],"idempotency_key":"add"});
    assert!(protocol::validate_arguments("add_task_worker",&add).is_ok());
    let mut missing = add.clone();
    missing.as_object_mut().unwrap().remove("generation");
    assert!(protocol::validate_arguments("add_task_worker",&missing).is_err());
    let mut extra = add.clone();
    extra["mode"] = json!("full");
    assert!(protocol::validate_arguments("add_task_worker",&extra).is_err());
    let mut missing_files = add.clone();
    missing_files.as_object_mut().unwrap().remove("files");
    assert!(protocol::validate_arguments("add_task_worker",&missing_files).is_err());
    assert!(protocol::validate_arguments("cancel_task_worker",&json!({"task_id":"task","generation":2,
        "worker_id":"worker","reason":"Stop","idempotency_key":"cancel"})).is_ok());
}

#[test]
fn steering_requires_an_exact_run_and_idempotency_key() {
    let request = json!({"task_id":"task","run_id":"run","prompt":"continue","idempotency_key":"one"});
    assert!(protocol::validate_arguments("steer_task",&request).is_ok());
    for field in ["run_id","idempotency_key"] {
        let mut missing = request.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(protocol::validate_arguments("steer_task",&missing).is_err());
    }
    let mut extra = request;
    extra["worker_id"] = json!("unrelated");
    assert!(protocol::validate_arguments("steer_task",&extra).is_err());
}
