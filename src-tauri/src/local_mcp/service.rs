#[cfg(target_os = "windows")]
use super::admission::AdmissionEpoch;
#[cfg(target_os = "windows")]
use super::connection_lifecycle::{connection_io, read_idle_stdio_line, read_line_bounded};
#[cfg(target_os = "windows")]
use super::availability::{ListenerAvailability, ListenerState};
use super::{receipts, AdmissionGate};
#[cfg(target_os = "windows")]
use super::{AuthenticatedClient, Protocol, ToolCall, ToolExecutor, ToolFailure};
use super::grant_scope::{self, OwnerProjectScope};
use crate::{AppState, Result};
use serde::Serialize;
#[cfg(target_os = "windows")]
use serde_json::json;
use serde_json::Value;
use std::collections::HashMap;
#[cfg(target_os = "windows")]
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
#[cfg(target_os = "windows")]
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
#[cfg(target_os = "windows")]
use tauri::Emitter;
use tokio::sync::oneshot;

#[cfg(target_os = "windows")]
struct RunningService {
    task: tauri::async_runtime::JoinHandle<()>,
    stop: tokio::sync::watch::Sender<bool>,
}

#[cfg(target_os = "windows")]
static SERVICE_TASK: OnceLock<Mutex<Option<RunningService>>> = OnceLock::new();
static ADMISSIONS: OnceLock<AdmissionGate> = OnceLock::new();
#[cfg(target_os = "windows")]
static LISTENER_STATE: OnceLock<Mutex<ListenerState<AdmissionEpoch>>> = OnceLock::new();
static UI_REPLIES: OnceLock<Mutex<HashMap<String, oneshot::Sender<Value>>>> = OnceLock::new();
#[cfg(target_os = "windows")]
const MAX_PENDING_UI_REQUESTS: usize = 16;

#[cfg(target_os = "windows")]
const PAIRING_FRAME_LIMIT: usize = 256;
#[cfg(target_os = "windows")]
const PAIRING_ACK: &[u8] = b"paired-v1";

#[cfg(target_os = "windows")]
#[derive(serde::Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PairingHello {
    client_id: String,
    credential: String,
}

fn admissions() -> &'static AdmissionGate {
    ADMISSIONS.get_or_init(AdmissionGate::default)
}

#[cfg(target_os = "windows")]
fn listener_state() -> &'static Mutex<ListenerState<AdmissionEpoch>> {
    LISTENER_STATE.get_or_init(|| Mutex::new(ListenerState::default()))
}

#[cfg(target_os = "windows")]
fn update_listener_state(epoch: AdmissionEpoch, availability: ListenerAvailability) {
    if let Ok(mut state) = listener_state().lock() {
        state.update(epoch, availability);
    }
}

#[cfg(target_os = "windows")]
fn admit(
    client_id: &str,
    epoch: AdmissionEpoch,
) -> Result<super::admission::AdmissionPermit<'static>> {
    admissions()
        .admit(
            client_id,
            crate::feature_controls::get().local_mcp_enabled,
            epoch,
        )
        .map_err(|error| error.to_string())
}

#[cfg(target_os = "windows")]
fn validate_connection(epoch: AdmissionEpoch) -> Result<()> {
    admissions()
        .validate_connection_epoch(epoch, crate::feature_controls::get().local_mcp_enabled)
        .map_err(|error| error.to_string())
}

fn block_client_and_wait(client_id: &str) -> Result<super::AdmissionBarrier<'static>> {
    let barrier = admissions()
        .block_client(client_id)
        .map_err(|error| error.to_string())?;
    barrier.wait_for_idle().map_err(|error| error.to_string())?;
    Ok(barrier)
}

#[cfg(target_os = "windows")]
fn service_task() -> &'static Mutex<Option<RunningService>> {
    SERVICE_TASK.get_or_init(|| Mutex::new(None))
}

fn ui_replies() -> &'static Mutex<HashMap<String, oneshot::Sender<Value>>> {
    UI_REPLIES.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    id: String,
    name: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    enabled: bool,
    availability: &'static str,
    clients: Vec<receipts::Client>,
    projects: Vec<ProjectSummary>,
}

fn snapshot(store: &crate::storage::Store) -> Result<Snapshot> {
    let enabled = crate::feature_controls::get().local_mcp_enabled;
    #[cfg(target_os = "windows")]
    let availability = listener_state()
        .lock()
        .map_err(|_| "Local MCP availability state was poisoned.")?
        .snapshot(enabled)
        .as_str();
    #[cfg(not(target_os = "windows"))]
    let availability = "disabled";
    let projects = receipts::registered_projects(store)?
        .into_iter()
        .map(|project| ProjectSummary {
            id: project.id,
            name: project.name,
        })
        .collect();
    Ok(Snapshot {
        enabled,
        availability,
        clients: receipts::clients(store)?,
        projects,
    })
}

pub(crate) async fn local_mcp_clients_get(state: State<'_, AppState>) -> Result<Snapshot> {
    let store = state.store.lock().map_err(|error| error.to_string())?;
    snapshot(&store)
}

/// One-shot reply path for native requests to the first-party main webview.
#[tauri::command]
pub async fn local_mcp_ui_reply(request_id: String, response: Value) -> Result<()> {
    if request_id.is_empty() || request_id.len() > 128 {
        return Err("invalid_arguments: local MCP UI request ID is invalid.".into());
    }
    let sender = ui_replies()
        .lock()
        .map_err(|_| "Local MCP UI reply lock was poisoned.")?
        .remove(&request_id)
        .ok_or("ui_unavailable: the local MCP UI request has expired.")?;
    sender
        .send(response)
        .map_err(|_| "ui_unavailable: the local MCP UI request has expired.".into())
}

#[cfg(target_os = "windows")]
async fn request_ui(
    app: &AppHandle,
    operation: &str,
    session_id: &str,
    settings: Option<Value>,
) -> Result<Value> {
    let request_id = crate::storage::id();
    let (sender, receiver) = oneshot::channel();
    {
        let mut pending = ui_replies()
            .lock()
            .map_err(|_| "Local MCP UI reply lock was poisoned.")?;
        if pending.len() >= MAX_PENDING_UI_REQUESTS {
            return Err("ui_unavailable: too many local MCP settings requests are waiting for the main window.".into());
        }
        pending.insert(request_id.clone(), sender);
    }
    let event = json!({
        "requestId":request_id,
        "operation":operation,
        "sessionId":session_id,
        "settings":settings
    });
    if let Err(error) = app.emit_to("main", "local-mcp-ui-request", event) {
        ui_replies()
            .lock()
            .map_err(|_| "Local MCP UI reply lock was poisoned.")?
            .remove(&request_id);
        return Err(format!("ui_unavailable: the main window could not receive this settings request: {error}"));
    }
    let response = match tokio::time::timeout(Duration::from_secs(8), receiver).await {
        Ok(Ok(response)) => response,
        Ok(Err(_)) => return Err("ui_unavailable: the main window closed before replying to this settings request.".into()),
        Err(_) => {
            ui_replies()
                .lock()
                .map_err(|_| "Local MCP UI reply lock was poisoned.")?
                .remove(&request_id);
            return Err("ui_unavailable: the main window did not reply to this settings request in time.".into());
        }
    };
    if response.get("ok") == Some(&Value::Bool(true)) {
        response
            .get("value")
            .cloned()
            .ok_or_else(|| "ui_unavailable: the main window returned no settings value.".into())
    } else {
        Err(response
            .get("error")
            .and_then(Value::as_str)
            .filter(|message| !message.is_empty())
            .unwrap_or("the main window could not apply the requested settings")
            .to_owned())
    }
}

pub(crate) async fn local_mcp_client_grant(
    app: AppHandle,
    state: State<'_, AppState>,
    client_id: String,
    capabilities: Vec<String>,
    scope: OwnerProjectScope,
) -> Result<Snapshot> {
    let _barrier = block_client_and_wait(&client_id)?;
    let live = {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        let previous = receipts::clients(&store)?
            .into_iter()
            .find(|client| client.client_id == client_id);
        let removes_authority = previous.as_ref().is_some_and(|previous| {
            previous.state == "granted"
                && (previous.capabilities.iter().any(|cap| !capabilities.contains(cap))
                    || scope.removes_projects(previous.project_scope == "all_projects", &previous.project_ids))
        });
        let live = if removes_authority {
            receipts::live_task_ids(&store, &client_id)?
        } else {
            Vec::new()
        };
        grant_scope::replace(&store.db, &client_id, &capabilities, &scope)?;
        live
    };
    let mut stop_error = None;
    for session_id in live {
        if let Err(error) =
            crate::stop_session(app.clone(), app.state::<AppState>(), session_id).await
        {
            stop_error.get_or_insert(error);
        }
    }
    let store = state.store.lock().map_err(|error| error.to_string())?;
    if let Some(error) = stop_error {
        return Err(format!("The reduced grant was saved, but at least one running task could not be stopped: {error}"));
    }
    snapshot(&store)
}

pub(crate) async fn local_mcp_client_revoke(
    app: AppHandle,
    state: State<'_, AppState>,
    client_id: String,
) -> Result<Snapshot> {
    let _barrier = block_client_and_wait(&client_id)?;
    let live = match (|| -> Result<Vec<String>> {
        let store = state.store.lock().map_err(|error| error.to_string())?;
        let tasks = receipts::live_task_ids(&store, &client_id)?;
        receipts::revoke_client(&store, &client_id)?;
        Ok(tasks)
    })() {
        Ok(tasks) => tasks,
        Err(error) => return Err(error),
    };
    let mut stop_error = None;
    for session_id in live {
        if let Err(error) =
            crate::stop_session(app.clone(), app.state::<AppState>(), session_id).await
        {
            stop_error.get_or_insert(error);
        }
    }
    let store = state.store.lock().map_err(|error| error.to_string())?;
    if let Some(error) = stop_error {
        return Err(format!("Client access was revoked, but at least one running task could not be stopped: {error}"));
    }
    snapshot(&store)
}

pub(crate) fn set_enabled(app: &AppHandle, enabled: bool) -> Result<()> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        if enabled {
            Err("App-wide local MCP is currently supported only on Windows.".into())
        } else {
            admissions().transition(false, |_| Ok(()))
        }
    }
    #[cfg(target_os = "windows")]
    {
        admissions().transition(enabled, |epoch| {
            let mut current = service_task()
                .lock()
                .map_err(|_| "Local MCP lifecycle lock was poisoned.")?;
            match (enabled, epoch) {
                (true, Some(epoch)) => {
                    if current.is_none() {
                        if let Ok(mut state) = listener_state().lock() {
                            state.begin(epoch);
                        }
                        let handle = app.clone();
                        let (stop, stop_receiver) = tokio::sync::watch::channel(false);
                        let task = tauri::async_runtime::spawn(async move {
                            let result = run_listener(handle, epoch, stop_receiver).await;
                            if let Err(error) = result {
                                eprintln!("Local MCP named-pipe service stopped: {error}");
                            }
                            update_listener_state(epoch, ListenerAvailability::Ended);
                        });
                        *current = Some(RunningService { task, stop });
                    }
                }
                (false, None) => {
                    if let Ok(mut state) = listener_state().lock() {
                        state.disable();
                    }
                    if let Some(service) = current.take() {
                        // The transition has already closed admissions and
                        // drained active calls. Now close accepted idle pipes
                        // before a later listener claims first_pipe_instance.
                        let _ = service.stop.send(true);
                        service.task.abort();
                    }
                }
                _ => {
                    return Err(
                        "Local MCP lifecycle epoch did not match the requested state.".into(),
                    );
                }
            }
            Ok(())
        })
    }
}

/// Turn the listener off first, drain admitted MCP calls, and stop any tasks
/// that were started by MCP. A failed stop leaves the service disabled.
pub(crate) async fn disable_and_stop(app: &AppHandle) -> Result<()> {
    set_enabled(app, false)?;
    let live = {
        let state = app.state::<AppState>();
        let store = state.store.lock().map_err(|error| error.to_string())?;
        receipts::live_task_ids_all(&store)?
    };
    let mut stop_error = None;
    for session_id in live {
        if let Err(error) =
            crate::stop_session(app.clone(), app.state::<AppState>(), session_id).await
        {
            stop_error.get_or_insert(error);
        }
    }
    if let Some(error) = stop_error {
        return Err(format!("Local MCP is disabled, but at least one task could not be stopped: {error}"));
    }
    Ok(())
}

pub(crate) fn stop(app: &AppHandle) {
    let _ = set_enabled(app, false);
}

pub async fn run_stdio() -> Result<()> {
    #[cfg(not(target_os = "windows"))]
    {
        Err("The app-wide local MCP stdio adapter is currently supported only on Windows.".into())
    }
    #[cfg(target_os = "windows")]
    {
        use super::transport;
        use tokio::{
            io::{AsyncWriteExt, BufReader},
            net::windows::named_pipe::ClientOptions,
        };
        let name = transport::pipe_name().map_err(|error| error.to_string())?;
        let mut last_error = None;
        let mut pipe = None;
        for _ in 0..30 {
            match ClientOptions::new().open(&name) {
                Ok(connected) => {
                    pipe = Some(connected);
                    break;
                }
                Err(error) => {
                    last_error = Some(error.to_string());
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
        }
        let pipe = pipe.ok_or_else(|| {
            format!(
                "PandaCode local MCP is unavailable or disabled: {}",
                last_error.unwrap_or_else(|| "named pipe not found".into())
            )
        })?;
        // Never forward credentials to a process that merely registered the pipe name.
        use std::os::windows::io::AsRawHandle;
        transport::verify_pipe_server(windows::Win32::Foundation::HANDLE(pipe.as_raw_handle() as _))
            .map_err(|_| "The local pipe is not owned by the installed PandaCode desktop.")?;
        let hello = PairingHello {
            client_id: std::env::var("PANDACODE_LOCAL_MCP_CLIENT_ID")
                .map_err(|_| "Pair this MCP client in PandaCode before connecting.")?,
            credential: std::env::var("PANDACODE_LOCAL_MCP_CLIENT_CREDENTIAL")
                .map_err(|_| "Pair this MCP client in PandaCode before connecting.")?,
        };
        let mut frame = serde_json::to_vec(&hello).map_err(|_| "Invalid pairing proof.")?;
        if frame.len() >= PAIRING_FRAME_LIMIT {
            return Err("Invalid pairing proof.".into());
        }
        frame.push(b'\n');
        let (pipe_read, mut pipe_write) = tokio::io::split(pipe);
        let mut pipe_reader = BufReader::new(pipe_read);
        tokio::time::timeout(Duration::from_secs(5), async {
            pipe_write.write_all(&frame).await.map_err(|_| "Pairing failed.")?;
            pipe_write.flush().await.map_err(|_| "Pairing failed.")?;
            match read_line_bounded(&mut pipe_reader, 32).await {
                Ok(Some(reply)) if reply == PAIRING_ACK => Ok(()),
                _ => Err("PandaCode did not accept this client pairing."),
            }
        }).await.map_err(|_| "PandaCode pairing timed out.")??;
        drop(frame);
        drop(hello);
        let mut stdin = BufReader::new(tokio::io::stdin());
        let mut stdout = tokio::io::stdout();
        loop {
            let line = read_idle_stdio_line(
                &mut stdin,
                &mut pipe_reader,
                super::MAX_TOOL_REQUEST_BYTES,
            )
            .await?;
            let Some(line) = line else {
                return Ok(());
            };
            let expects_response = serde_json::from_slice::<Value>(&line)
                .map_or(true, |request| request.get("id").is_some());
            pipe_write
                .write_all(&line)
                .await
                .map_err(|error| error.to_string())?;
            pipe_write
                .write_all(b"\n")
                .await
                .map_err(|error| error.to_string())?;
            pipe_write
                .flush()
                .await
                .map_err(|error| error.to_string())?;
            if expects_response {
                let Some(response) =
                    read_line_bounded(&mut pipe_reader, super::MAX_TOOL_RESULT_BYTES * 2 + 4096)
                        .await?
                else {
                    return Err("PandaCode closed the MCP connection before replying.".into());
                };
                stdout
                    .write_all(&response)
                    .await
                    .map_err(|error| error.to_string())?;
                stdout
                    .write_all(b"\n")
                    .await
                    .map_err(|error| error.to_string())?;
                stdout.flush().await.map_err(|error| error.to_string())?;
            }
        }
    }
}

#[cfg(target_os = "windows")]
async fn run_listener(
    app: AppHandle,
    epoch: AdmissionEpoch,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    use super::transport;
    use std::os::windows::io::AsRawHandle;
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows::Win32::Foundation::HANDLE;

    let name = transport::pipe_name().map_err(|error| error.to_string())?;
    let app_executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut first = true;
    // The enable transition launches this task while keeping the gate closed
    // until its synchronous callback returns. Wait on the captured epoch, not
    // a newly acquired epoch, so a stale listener can never revive after off/on.
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        if validate_connection(epoch).is_ok() {
            break;
        }
        tokio::select! {
            biased;
            _ = stop.changed() => return Ok(()),
            _ = tokio::time::sleep(Duration::from_millis(10)) => {}
        }
    }
    loop {
        let mut options = ServerOptions::new();
        options.reject_remote_clients(true).max_instances(16);
        if first {
            options.first_pipe_instance(true);
        }
        let pipe = match transport::create_server(&options, &name) {
            Ok(pipe) => pipe,
            Err(error) => {
                eprintln!("Local MCP pipe could not be created: {error}");
                update_listener_state(epoch, ListenerAvailability::Retrying);
                tokio::select! {
                    biased;
                    _ = stop.changed() => return Ok(()),
                    _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {}
                }
                continue;
            }
        };
        // Ready means Windows successfully created the named-pipe server.
        // It says nothing about pairing or a connected client's execution.
        update_listener_state(epoch, ListenerAvailability::Ready);
        first = false;
        pipe.connect().await.map_err(|error| error.to_string())?;
        let raw = pipe.as_raw_handle();
        if transport::identify_pipe_client(HANDLE(raw as _), &app_executable).is_err() {
            continue;
        }
        let handle = app.clone();
        let connection_stop = stop.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = handle_connection(handle, pipe, epoch, connection_stop).await {
                eprintln!("Local MCP pipe connection ended: {error}");
            }
        });
    }
}

#[cfg(target_os = "windows")]
async fn handle_connection(
    app: AppHandle,
    pipe: tokio::net::windows::named_pipe::NamedPipeServer,
    epoch: AdmissionEpoch,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    use tokio::io::{AsyncWriteExt, BufReader};

    let (read_half, mut write_half) = tokio::io::split(pipe);
    let mut reader = BufReader::new(read_half);
    let Some(frame) = tokio::time::timeout(
        Duration::from_secs(5),
        connection_io(
            &mut stop,
            read_line_bounded(&mut reader, PAIRING_FRAME_LIMIT),
        ),
    )
    .await
    .map_err(|_| "PandaCode pairing timed out.")??
    else {
        return Ok(());
    };
    let Some(frame) = frame else {
        return Err("Missing PandaCode pairing proof.".into());
    };
    let hello: PairingHello = serde_json::from_slice(&frame)
        .map_err(|_| "Invalid PandaCode pairing proof.")?;
    let client = {
        let state = app.state::<AppState>();
        let store = state.store.lock().map_err(|_| "Local MCP store unavailable.")?;
        super::pairing::store::authenticate(&store.db, &hello.client_id, &hello.credential)
            .map_err(|_| "Local MCP pairing state unavailable.")?
            .ok_or("PandaCode did not accept this client pairing.")?
    };
    // The listener's epoch was captured before accept. An old pipe must not
    // gain a fresh session if the service was switched off and back on while
    // its proof was being read or authenticated.
    validate_connection(epoch)?;
    drop(frame);
    drop(hello);
    let Some(()) = connection_io(&mut stop, async {
        write_half
            .write_all(PAIRING_ACK)
            .await
            .map_err(|_| "Pairing failed.")?;
        write_half
            .write_all(b"\n")
            .await
            .map_err(|_| "Pairing failed.")?;
        write_half.flush().await.map_err(|_| "Pairing failed.")?;
        Ok(())
    })
    .await?
    else {
        return Ok(());
    };
    let mut protocol = Protocol::new(client, DesktopExecutor { app, epoch });
    loop {
        let Some(line) = connection_io(
            &mut stop,
            read_line_bounded(&mut reader, super::MAX_TOOL_REQUEST_BYTES),
        )
        .await?
        else {
            return Ok(());
        };
        let Some(line) = line else {
            return Ok(());
        };
        // Check each request frame, including protocol metadata calls that do
        // not dispatch a tool and therefore never reach DesktopExecutor.
        validate_connection(epoch)?;
        let input = std::str::from_utf8(&line).map_err(|_| "MCP request must be UTF-8.")?;
        let Some(response) = connection_io(&mut stop, async {
            Ok(protocol.handle(input).await)
        })
        .await?
        else {
            return Ok(());
        };
        if let Some(response) = response {
            // A tool call may have completed just as disable began. Its own
            // admission permit drains before disable returns; this second
            // epoch check also suppresses replies from a stale connection.
            validate_connection(epoch)?;
            let mut response = serde_json::to_vec(&response).map_err(|error| error.to_string())?;
            if response.len() > super::MAX_TOOL_RESULT_BYTES * 2 + 4096 {
                return Err("MCP response exceeds the configured output limit.".into());
            }
            response.push(b'\n');
            let Some(()) = connection_io(&mut stop, async {
                write_half
                    .write_all(&response)
                    .await
                    .map_err(|error| error.to_string())?;
                write_half
                    .flush()
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(())
            })
            .await?
            else {
                return Ok(());
            };
        }
    }
}

#[cfg(target_os = "windows")]
struct DesktopExecutor {
    app: AppHandle,
    epoch: AdmissionEpoch,
}

#[cfg(target_os = "windows")]
impl ToolExecutor for DesktopExecutor {
    fn call<'a>(
        &'a mut self,
        client: &'a AuthenticatedClient,
        name: &'a str,
        arguments: &'a Value,
    ) -> ToolCall<'a> {
        Box::pin(async move {
            self.call_inner(client, name, arguments)
                .await
                .map_err(tool_failure)
        })
    }
}

#[cfg(target_os = "windows")]
fn tool_failure(error: String) -> ToolFailure {
    const CODES: &[&str] = &[
        "client_not_granted",
        "capability_required",
        "app_scope_required",
        "full_access_denied",
        "project_not_granted",
        "project_not_found",
        "project_conflict",
        "task_not_owned",
        "task_not_pending",
        "task_not_running",
        "idempotency_conflict",
        "receipt_pending",
        "submit_failed",
        "attachment_invalid",
        "permission_denied",
        "assignment_limit",
        "invalid_arguments",
        "invalid_cursor",
        "unsupported_tool",
        "service_disabled",
        "ui_unavailable",
        "workspace_busy",
        "workspace_unavailable",
        "workspace_changed",
        "worktree_failed",
        "work_limit",
    ];
    let (code, message) = CODES
        .iter()
        .find_map(|code| {
            error
                .strip_prefix(&format!("{code}:"))
                .map(|message| (*code, message.trim()))
        })
        .unwrap_or(("local_mcp_error", error.as_str()));
    ToolFailure {
        code: code.into(),
        message: message.into(),
        retryable: matches!(code, "receipt_pending" | "ui_unavailable"),
    }
}

#[cfg(target_os = "windows")]
impl DesktopExecutor {
    async fn call_inner(
        &mut self,
        client: &AuthenticatedClient,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        let _admission = admit(client.id(), self.epoch)?;
        {
            let state = self.app.state::<AppState>();
            let store = state.store.lock().map_err(|_| "Local MCP store unavailable.")?;
            receipts::require_active_pairing(&store, client.id())?;
        }
        match name {
            "get_capability_inventory" => Ok(super::protocol::capability_inventory()),
            "list_team_profiles" => {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|error| error.to_string())?;
                super::task_settings::profile_page(&store, client.id(), args)
            }
            "list_harnesses" | "list_models" | "list_council_reviewers" => {
                {
                    let state = self.app.state::<AppState>();
                    let store = state.store.lock().map_err(|error| error.to_string())?;
                    receipts::authorize(&store, client.id(), "read", None, false)?;
                    if name == "list_council_reviewers" {
                        let task = receipts::task_for_client(&store, client.id(), args["task_id"].as_str().unwrap(), "configureTasks")?;
                        receipts::authorize(&store, client.id(), "teams", Some(&task.project_id), false)?;
                        receipts::authorize(&store, client.id(), "read", Some(&task.project_id), false)?;
                    }
                }
                if name == "list_harnesses" {
                    let items = crate::providers::discover().into_iter().map(|provider|
                        json!({"id":provider.id,"name":provider.name,"installed":provider.installed})
                    ).collect::<Vec<_>>();
                    return Ok(json!({"items":items}));
                }
                let offset = args["offset"].as_u64().unwrap_or(0) as usize;
                let limit = args["limit"].as_u64().unwrap_or(10) as usize;
                if name == "list_models" {
                    let provider = args["provider"].as_str().unwrap();
                    let models: Vec<_> = crate::providers::list_models(provider).await?.into_iter().map(|model|
                        super::protocol::ModelCatalogRow {
                            id: model.id, name: model.name,
                            reasoning_efforts: model.reasoning_efforts.into_iter().map(|effort|
                                super::protocol::ModelCatalogEffort { id: effort.id, name: effort.name }).collect(),
                            default_reasoning_effort: model.default_reasoning_effort,
                            context_window: model.context_window,
                        }).collect();
                    return Ok(super::protocol::model_page(&models, offset, limit,
                        |effort| crate::providers::validate_reasoning_effort(provider, Some(effort)).is_ok()));
                }
                let items: Vec<Value> = {
                    crate::architect::architect_council_reviewer_options(
                        self.app.state::<AppState>(), args["task_id"].as_str().unwrap().to_owned()
                    ).await?.into_iter().map(|item| {
                        let mut safe = json!({});
                        for key in ["id","name","role","provider","model","paused","available","reason"] {
                            if let Some(value) = item.get(key) { safe[key] = value.clone(); }
                        }
                        safe
                    }).collect()
                };
                let total = items.len();
                let page = items.into_iter().skip(offset).take(limit).collect::<Vec<_>>();
                Ok(json!({"items":page,"nextOffset":(offset+page.len()<total).then_some(offset+page.len())}))
            }
            "list_projects" => {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|error| error.to_string())?;
                receipts::authorize(&store, client.id(), "read", None, false)?;
                let projects = receipts::projects_for_client(&store, client.id())?
                    .into_iter().map(|project| (project.id, project.name)).collect();
                super::task_observation::projects_page(projects, args)
            }
            "create_project" => self.create_project(client, args),
            "register_project" => self.register_project(client, args),
            "list_project_branches" => self.project_branches(client,args).await,
            "list_project_worktrees" => {
                let state=self.app.state::<AppState>();
                let store=state.store.lock().map_err(|e|e.to_string())?;
                super::task_observation::project_worktrees(&store.db,client.id(),args)
            }
            "list_tasks" => self.list_tasks(client, args),
            "create_task" => self.create_task(client, args).await,
            "submit_turn" => self.submit_turn(client, args).await,
            "steer_task" => self.steer_task(client,args).await,
            "resume_task_team" => {
                let hash = receipts::payload_hash(args)?;
                crate::architect::mcp_resume_team(&self.app,
                    args["task_id"].as_str().expect("validated task id"),
                    args["generation"].as_u64().expect("validated generation"),
                    args["snapshot_revision"].as_u64().expect("validated snapshot revision"),
                    client.id(), args["idempotency_key"].as_str().expect("validated receipt key"), &hash)
            }
            "configure_task" | "get_task_settings" => self.task_settings(client, name, args).await,
            "get_task_status" => self.get_task_status(client, args),
            "get_task_results" => {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|error| error.to_string())?;
                super::task_observation::results(&store.db, client.id(), args)
            }
            "list_task_workers" => {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|error| error.to_string())?;
                super::task_observation::workers(&store,client.id(),args)
            }
            "get_task_executions" => {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|error| error.to_string())?;
                super::run_observation::page(&store.db,client.id(),args)
            }
            "get_task_events" => {
                let state=self.app.state::<AppState>();
                let store=state.store.lock().map_err(|e|e.to_string())?;
                super::run_observation::event_page(&store.db,client.id(),args)
            }
            "get_task_tests" => {
                let state=self.app.state::<AppState>();
                let store=state.store.lock().map_err(|e|e.to_string())?;
                super::test_observation::page(&store.db,client.id(),args)
            }
            "get_task_changes" => {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|e|e.to_string())?;
                super::task_observation::changes(&store.db,client.id(),args)
            }
            "get_task_workspace" => self.task_workspace(client,args).await,
            "get_task_delivery" | "stage_task_files" | "commit_task" | "push_task" | "create_draft_pr" => self.task_delivery(client,name,args).await,
            "add_task_worker" | "cancel_task_worker" => self.worker_action(client,name,args),
            "cancel_task" => self.cancel_task(client, args).await,
            _ => Err("unsupported_tool: this local MCP operation is not implemented.".into()),
        }
    }

    fn register_project(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let path_argument = args["path"].as_str().expect("schema requires path");
        let key = args["idempotency_key"].as_str().expect("schema requires idempotency_key");
        let hash = receipts::payload_hash(args)?;
        let state = self.app.state::<AppState>();
        let store = state.store.lock().map_err(|error| error.to_string())?;
        receipts::authorize(&store, client.id(), "manageProjects", None, false)?;
        let path = existing_project_directory(path_argument)?;
        match receipts::claim(&store, client.id(), "register_project", key, &hash)? {
            receipts::ReceiptClaim::Replay(result) => return Ok(result),
            receipts::ReceiptClaim::Conflict => return Err("idempotency_conflict: this receipt key was already used with a different register_project payload.".into()),
            receipts::ReceiptClaim::Pending => {
                if let Some(project) = registered_project_at(&store, &path)? {
                    let result = project_result(&project, false);
                    receipts::complete(&store, client.id(), "register_project", key, &result)?;
                    drop(store);
                    notify_projects_changed(&self.app);
                    return Ok(result);
                }
                return Err("receipt_pending: this register_project request is still being reconciled; it will not register a second project.".into());
            }
            receipts::ReceiptClaim::New => {}
        }
        let project = match store.add_project(&path) {
            Ok(project) => project,
            Err(error) => {
                receipts::abandon(&store, client.id(), "register_project", key, &hash)?;
                return Err(error);
            }
        };
        let result = project_result(&project, false);
        receipts::complete(&store, client.id(), "register_project", key, &result)?;
        drop(store);
        notify_projects_changed(&self.app);
        Ok(result)
    }

    fn create_project(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let parent_argument = args["parent_path"].as_str().expect("schema requires parent_path");
        let name = args["name"].as_str().expect("schema requires name");
        let key = args["idempotency_key"].as_str().expect("schema requires idempotency_key");
        let hash = receipts::payload_hash(args)?;
        let state = self.app.state::<AppState>();
        let store = state.store.lock().map_err(|error| error.to_string())?;
        receipts::authorize(&store, client.id(), "manageProjects", None, false)?;
        let parent = existing_project_directory(parent_argument)?;
        validate_project_name(name)?;
        let path = parent.join(name);
        match receipts::claim(&store, client.id(), "create_project", key, &hash)? {
            receipts::ReceiptClaim::Replay(result) => return Ok(result),
            receipts::ReceiptClaim::Conflict => return Err("idempotency_conflict: this receipt key was already used with a different create_project payload.".into()),
            receipts::ReceiptClaim::Pending => {
                if let Some(project) = registered_project_at(&store, &path)? {
                    let result = project_result(&project, true);
                    receipts::complete(&store, client.id(), "create_project", key, &result)?;
                    drop(store);
                    notify_projects_changed(&self.app);
                    return Ok(result);
                }
                if !creation_marker_matches(&path, &hash) {
                    return Err("receipt_pending: this create_project request is still being reconciled; the existing path will not be adopted or overwritten.".into());
                }
            }
            receipts::ReceiptClaim::New => {
                if let Some(project) = registered_project_at(&store, &path)? {
                    let result = project_result(&project, false);
                    receipts::complete(&store, client.id(), "create_project", key, &result)?;
                    drop(store);
                    notify_projects_changed(&self.app);
                    return Ok(result);
                }
                if let Err(error) = std::fs::create_dir(&path) {
                    receipts::abandon(&store, client.id(), "create_project", key, &hash)?;
                    if error.kind() == std::io::ErrorKind::AlreadyExists {
                        return Err("project_conflict: the requested project path already exists and will not be changed.".into());
                    }
                    return Err(format!("Could not create the project folder: {error}"));
                }
                if let Err(error) = write_creation_marker(&path, &hash) {
                    let _ = std::fs::remove_dir(&path);
                    receipts::abandon(&store, client.id(), "create_project", key, &hash)?;
                    return Err(error);
                }
            }
        }
        let project = match store.add_project(&path) {
            Ok(project) => project,
            Err(error) => {
                if creation_marker_matches(&path, &hash) {
                    let _ = std::fs::remove_file(creation_marker(&path));
                    let _ = std::fs::remove_dir(&path);
                    receipts::abandon(&store, client.id(), "create_project", key, &hash)?;
                }
                return Err(error);
            }
        };
        if creation_marker_matches(&path, &hash) {
            let _ = std::fs::remove_file(creation_marker(&path));
        }
        let result = project_result(&project, true);
        receipts::complete(&store, client.id(), "create_project", key, &result)?;
        drop(store);
        notify_projects_changed(&self.app);
        Ok(result)
    }

    fn list_tasks(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let state = self.app.state::<AppState>();
        let store = state.store.lock().map_err(|error| error.to_string())?;
        super::task_observation::tasks_page(&store.db, client.id(), args)
    }

    async fn create_task(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let project_id = args["project_id"]
            .as_str()
            .ok_or("invalid_arguments: project_id is required.")?;
        let provider = args["provider"]
            .as_str()
            .ok_or("invalid_arguments: provider is required.")?;
        let model = args["model"]
            .as_str()
            .ok_or("invalid_arguments: model is required.")?;
        let title = args["title"]
            .as_str()
            .ok_or("invalid_arguments: title is required.")?;
        let description = args["description"].as_str().unwrap_or_default();
        let mode = args.get("mode").and_then(Value::as_str);
        let key = args["idempotency_key"]
            .as_str()
            .ok_or("invalid_arguments: idempotency_key is required.")?;
        let hash = receipts::payload_hash(args)?;
        let selected_mode = mode.unwrap_or("ask");
        crate::local_mcp::authorization::validate_full_access_provider(provider, selected_mode)?;
        let catalog_check = if super::task_settings::requires_advertised_model(provider, model) {
            // Existing receipts must not depend on today's provider availability.
            // Do not reserve a receipt or hold Store across native discovery.
            {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|error| error.to_string())?;
                receipts::authorize(&store, client.id(), "createTask", Some(project_id), selected_mode == "full")?;
                if let Some(result) = super::receipt_store::inspect_create_task(&store.db, client.id(), key, &hash)? {
                    return Ok(result);
                }
            }
            super::task_settings::validate_native_selection(provider, model, selected_mode, None)?;
            let catalog = crate::providers::list_models(provider).await;
            super::task_settings::validate_created_model(provider, model, catalog)
        } else {
            Ok(())
        };
        let state = self.app.state::<AppState>();
        let store = state.store.lock().map_err(|error| error.to_string())?;
        if !crate::feature_controls::get().local_mcp_enabled {
            return Err("service_disabled: local MCP was switched off during task creation.".into());
        }
        receipts::authorize(&store, client.id(), "createTask", Some(project_id), selected_mode == "full")?;
        // A competing request may have completed while metadata was in flight.
        // Preserve the exact receipt even when the discovery itself failed.
        if let Some(result) = super::receipt_store::inspect_create_task(&store.db, client.id(), key, &hash)? {
            return Ok(result);
        }
        catalog_check?;
        super::task_settings::validate_native_selection(provider, model, selected_mode, None)?;
        use crate::architect::profiles::{create_local_mcp_task, LocalMcpTaskRequest};

        let result = create_local_mcp_task(
            &store,
            LocalMcpTaskRequest {
                client_id: client.id(),
                project_id,
                provider,
                model,
                mode,
                title,
                description,
                receipt_key: key,
                payload_hash: &hash,
            },
        )?;
        drop(store);
        let _ = self.app.emit("sessions-changed", json!({}));
        Ok(result)
    }

    async fn submit_turn(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?.to_owned();
        let prompt = args["prompt"].as_str().ok_or("invalid_arguments: prompt is required.")?.to_owned();
        let key = args["idempotency_key"].as_str().ok_or("invalid_arguments: idempotency_key is required.")?.to_owned();
        let hash = receipts::payload_hash(args)?;
        let (project_id, previous_turn_id) = {
            let state = self.app.state::<AppState>();
            let store = state.store.lock().map_err(|error| error.to_string())?;
            let task = receipts::task_for_client(&store, client.id(), &task_id, "submitTurn")?;
            // Preparation below is read-only. Keep the claim uncommitted until it succeeds, so a
            // local lookup error cannot leave an ambiguous receipt for a turn we never dispatched.
            let transaction = store.db.unchecked_transaction().map_err(|error| error.to_string())?;
            match receipts::claim_in(&transaction, client.id(), "submit_turn", &key, &hash)? {
                receipts::ReceiptClaim::Replay(result) => {
                    if result.get("_mcpTerminalError").is_some() {
                        return Err("submit_failed: submit_turn could not start the task; retrying this key will not launch another run.".into());
                    }
                    return Ok(result);
                }
                receipts::ReceiptClaim::Conflict => return Err("idempotency_conflict: this receipt key was already used with a different submit_turn payload.".into()),
                receipts::ReceiptClaim::Pending => {
                    // New accepted turns complete their receipt in the native
                    // message transaction. Legacy or pre-admission pending
                    // receipts are ambiguous: never infer identity from text.
                    return Err("receipt_pending: this key has no durable native turn acknowledgement; it will not launch a second run.".into());
                }
                receipts::ReceiptClaim::New => {}
            }
            if task.archived || task.task_stage == "completed"
                || !matches!(task.status.as_str(), "idle" | "interrupted" | "error")
                || crate::send_target(&store, &task_id)? == crate::SendTarget::Mirror
                || crate::cloud_agents::transport::is_cloud(&task_id)
            {
                return Err("task_not_pending: submit_turn requires a settled, non-archived local task; use its existing native Team controls if work remains active.".into());
            }
            let previous_turn_id = super::turn_claim::latest_turn(&transaction, &task_id)?;
            transaction.commit().map_err(|error| error.to_string())?;
            (task.project_id, previous_turn_id)
        };
        let saver_context = match request_ui(&self.app, "token_saver.context", &task_id, None).await {
            Ok(value) => value.as_str().filter(|context| context.len() <= 16 * 1024 && context.starts_with("\n\nResponse style (PandaCode token saver")).map(str::to_owned).ok_or_else(||
                "ui_unavailable: Token Saver returned an invalid context block.".to_string()),
            Err(error) => Err(error),
        };
        let saver_context = match saver_context {
            Ok(context) => context,
            Err(error) => {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|lock_error| lock_error.to_string())?;
                receipts::abandon(&store, client.id(), "submit_turn", &key, &hash)?;
                return Err(error);
            }
        };
        // Import only the caller's inline bytes after ownership and receipt
        // admission. Never accept an existing capture UUID or local file path.
        let imported: Result<Vec<(String,String)>> = async {
            let attachments=args.get("attachments").and_then(Value::as_array).cloned().unwrap_or_default();
            if attachments.is_empty() {return Ok(Vec::new());}
            let dir=self.app.path().app_cache_dir()
                .map_err(|_|"attachment_invalid: native capture storage is unavailable.".to_owned())?
                .join("browser-captures");
            tauri::async_runtime::spawn_blocking(move || -> Result<Vec<(String,String)>> {
                let mut imported: Vec<(String,String)>=Vec::new();
                for attachment in attachments {
                    let name=attachment["name"].as_str().ok_or("attachment_invalid: missing image name.")?;
                    let data=attachment["data_url"].as_str().ok_or("attachment_invalid: missing inline image data.")?;
                    match crate::prompt_attachments::import_mcp_image(&dir,name.to_owned(),data.to_owned()) {
                        Ok(image)=>imported.push((image.id,image.name)),
                        Err(_)=>{
                            for (id,_) in imported {
                                let _=std::fs::remove_file(dir.join(format!("{id}.png")));
                            }
                            return Err("attachment_invalid: image could not be decoded within the native MCP limits.".into());
                        }
                    }
                }
                Ok(imported)
            }).await.map_err(|_|"attachment_invalid: native image import did not complete.".to_owned())?
        }.await;
        let imported=match imported {
            Ok(images)=>images,
            Err(error)=>{
                let state=self.app.state::<AppState>();
                let store=state.store.lock().map_err(|e|e.to_string())?;
                receipts::abandon(&store,client.id(),"submit_turn",&key,&hash)?;
                return Err(error);
            }
        };
        let attachment_count=imported.len();
        let mut prompt=prompt;
        for (_,name) in &imported {
            prompt.push_str(&format!("\nAttached image: {name}"));
        }
        let image_ids=(!imported.is_empty()).then(||imported.into_iter().map(|(id,_)|id).collect::<Vec<_>>());
        let claim = super::turn_claim::TurnClaim {
            client_id:client.id().to_owned(), task_id:task_id.clone(), project_id,
            receipt_key:key.clone(),payload_hash:hash.clone(),previous_turn_id,
            saver_context:saver_context.clone(),
            attachment_images_supplied:attachment_count,
        };
        let prompt = format!("{prompt}{saver_context}");
        let launch = super::turn_claim::MCP_TURN_CLAIM.scope(claim, crate::send_prompt(
            self.app.clone(), self.app.state::<AppState>(), task_id.clone(), prompt, image_ids,
        )).await;
        let state = self.app.state::<AppState>();
        let store = state.store.lock().map_err(|error| error.to_string())?;
        match receipts::claim(&store, client.id(), "submit_turn", &key, &hash)? {
            receipts::ReceiptClaim::Replay(result) => {
                // Acceptance proves the native turn was persisted, not that the
                // harness acknowledged execution. Poll get_task_status/results.
                Ok(result)
            }
            receipts::ReceiptClaim::Pending if launch.is_err() => {
                let terminal_error = json!({"_mcpTerminalError":{"code":"submit_failed","message":"submit_turn could not start the task."}});
                receipts::complete(&store, client.id(), "submit_turn", &key, &terminal_error)?;
                Err("submit_failed: native turn admission failed; retrying this key will not launch another run.".into())
            }
            _ => Err("receipt_pending: native launch has no durable turn acknowledgement; it will not be automatically repeated.".into()),
        }
    }

    async fn steer_task(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let task=args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?;
        let run=args["run_id"].as_str().ok_or("invalid_arguments: run_id is required.")?;
        let prompt=args["prompt"].as_str().filter(|p|!p.trim().is_empty())
            .ok_or("invalid_arguments: a nonempty prompt is required.")?;
        let key=args["idempotency_key"].as_str().ok_or("invalid_arguments: idempotency_key is required.")?;
        let hash=receipts::payload_hash(args)?;
        let state=self.app.state::<AppState>();
        {
            let store=state.store.lock().map_err(|e|e.to_string())?;
            let owned=receipts::task_for_client(&store,client.id(),task,"submitTurn")?;
            receipts::authorize_task_start(&store,task,"submitTurn")?;
            if owned.remote_device.is_some() || owned.cloud.is_some() {
                return Err("permission_denied: only local tasks can be steered through local MCP.".into());
            }
            match receipts::claim(&store,client.id(),"steer_task",key,&hash)? {
                receipts::ReceiptClaim::Replay(result) => return Ok(result),
                receipts::ReceiptClaim::Conflict => return Err("idempotency_conflict: steering key already belongs to another payload.".into()),
                receipts::ReceiptClaim::Pending => return Err("receipt_pending: steering may have been accepted; the same key will never dispatch another instruction.".into()),
                receipts::ReceiptClaim::New => {}
            }
            if let Err(error)=super::authorization::authorize_steer(&store.db,client.id(),task,run) {
                receipts::abandon(&store,client.id(),"steer_task",key,&hash)?;
                return Err(error);
            }
        }
        let reply=crate::message_queue::steer_task_from_local_mcp(&state,task,client.id(),run,prompt)
            .await.map_err(|_| "receipt_pending: native steering was refused or its acceptance is uncertain; inspect the selected run before using another key.".to_owned())?;
        if reply["steered"] != true || !matches!(reply["mode"].as_str(),Some("live"|"next-turn")) {
            return Err("receipt_pending: native steering returned no recognized acceptance; it will not be repeated.".into());
        }
        let id=reply["id"].as_str().filter(|id|!id.is_empty()&&id.len()<=128)
            .ok_or("receipt_pending: native steering did not return its bounded instruction ID.")?;
        let result=json!({"taskId":task,"runId":run,"steerId":id,"mode":reply["mode"],"status":"accepted"});
        let store=state.store.lock().map_err(|e|e.to_string())?;
        receipts::complete(&store,client.id(),"steer_task",key,&result)?;
        Ok(result)
    }

    fn get_task_status(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let task_id = args["task_id"]
            .as_str()
            .ok_or("invalid_arguments: task_id is required.")?;
        let paged = args.get("decision_offset").is_some() || args.get("decision_limit").is_some();
        let decision_offset = args.get("decision_offset").map_or(Some(0), |value| {
            value.as_u64().filter(|n| *n <= crate::local_mcp::task_contract::MAX_DECISION_OFFSET as u64).map(|n| n as usize)
        }).ok_or("invalid_arguments: decision_offset must be an integer from 0 to 10000.")?;
        let decision_limit = args.get("decision_limit").map_or(Some(crate::local_mcp::task_contract::MAX_PENDING_DECISIONS), |value| {
            value.as_u64().filter(|n| (1..=crate::local_mcp::task_contract::MAX_PENDING_DECISIONS as u64).contains(n)).map(|n| n as usize)
        }).ok_or("invalid_arguments: decision_limit must be an integer from 1 to 64.")?;
        let state = self.app.state::<AppState>();
        // Match native lock order (agent registry before Store). Release the
        // Store before inspecting approval locks used by the live harness.
        let agents = state.agents.lock().map_err(|error| error.to_string())?;
        let store = state.store.lock().map_err(|error| error.to_string())?;
        receipts::authorize(&store, client.id(), "read", None, false)?;
        let task = store.session(task_id)?;
        receipts::authorize(&store, client.id(), "read", Some(&task.project_id), false)?;
        let owned: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_mcp_tasks WHERE session_id=?1 AND client_id=?2)",
            rusqlite::params![task_id, client.id()],
            |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        let stop_requested: bool = store.db.query_row(
            "SELECT stop_requested FROM sessions WHERE id=?1", [task_id], |row| row.get(0)
        ).map_err(|error| error.to_string())?;
        let mut execution_ids = vec![task.id.clone()];
        if owned {
            let mut statement = store.db.prepare(
                "WITH RECURSIVE descendants(id) AS (
                   SELECT ?1 UNION SELECT w.session_id FROM architect_workers w JOIN descendants d ON w.parent_session_id=d.id
                 ) SELECT id FROM descendants WHERE id<>?1"
            ).map_err(|error| error.to_string())?;
            let workers = statement.query_map([task_id], |row| row.get::<_, String>(0))
                .map_err(|error| error.to_string())?
                .collect::<std::result::Result<Vec<_>, _>>().map_err(|error| error.to_string())?;
            execution_ids.extend(workers);
        }
        drop(store);
        execution_ids.sort();
        execution_ids.dedup();
        let states = execution_ids.iter().filter_map(|id| agents.get(id).map(|agent| {
            (id.as_str(), crate::local_mcp::status_projection::LiveState {
                live: true,
                waiting_for_input: owned && agent.waiting_for_input(),
                has_pending_approvals: owned && agent.has_pending_approvals(),
            })
        })).collect::<Vec<_>>();
        let settled_status = if task.task_stage == "completed" {
            "completed"
        } else if task.task_stage == "pending" && task.status == "idle" {
            "pending"
        } else if task.task_stage == "review" && task.status == "idle" {
            "turn_completed"
        } else {
            task.status.as_str()
        };
        let projection = if paged {
            crate::local_mcp::status_projection::project_page(
                owned, stop_requested, task.status.as_str(), settled_status, &states,
                decision_offset, decision_limit,
            )
        } else {
            crate::local_mcp::status_projection::project(
                owned, stop_requested, task.status.as_str(), settled_status, &states,
            )
        };
        let title = super::protocol::redacted_text(&task.title, 256);
        let title_preview = title != task.title;
        let mut result = json!({"taskId":task.id,"projectId":task.project_id,"title":title,
            "titlePreview":title_preview,"status":task.status,"stage":task.task_stage,"updatedAt":task.updated_at,
            "executionState":projection.execution_state,"pendingDecisions":projection.pending,"resultsAvailableToClient":owned});
        if paged && owned {
            result["pendingDecisionsTotal"] = json!(projection.total);
            result["pendingDecisionsOmitted"] = json!(projection.omitted);
            result["pendingDecisionsNextOffset"] = if decision_offset + projection.pending.len() < projection.total {
                json!(decision_offset + projection.pending.len())
            } else {
                Value::Null
            };
        }
        Ok(result)
    }

    async fn task_settings(
        &self,
        client: &AuthenticatedClient,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        let task_id = args
            .get("task_id")
            .and_then(Value::as_str)
            .ok_or("invalid_arguments: task_id is required.")?;
        if name == "get_task_settings" {
            let mut result = {
                let state = self.app.state::<AppState>();
                let store = state.store.lock().map_err(|error| error.to_string())?;
                receipts::authorize(&store, client.id(), "read", None, false)?;
                let task = store.session(task_id)?;
                receipts::authorize(&store, client.id(), "read", Some(&task.project_id), false)?;
                super::task_settings::execute(&store.db, client.id(), name, args)?
            };
            match request_ui(&self.app, "token_saver.get", task_id, None).await {
                Ok(saver) => apply_token_saver_snapshot(&mut result, saver),
                Err(error) => set_token_saver_unavailable(&mut result, &error),
            }
            return Ok(result);
        }

        if args.get("worktree").is_some() {
            return self.attach_task_worktree(client,args).await;
        }

        let core_model_change = ["provider","model","reasoning_effort"].iter().any(|key| args.get(*key).is_some());
        let owner_group = ["worktree","attachments","token_saver","team","council"].iter().any(|key| args.get(*key).is_some());
        if core_model_change && !owner_group {
            let selected = {
                let state=self.app.state::<AppState>();
                let store=state.store.lock().map_err(|e| e.to_string())?;
                receipts::task_for_client(&store,client.id(),task_id,"configureTasks")?;
                super::task_settings::prepare_core_selection(&store.db,client.id(),args)?
            };
            // Metadata discovery is potentially asynchronous; never hold Store
            // or make an unverified model selection look like provider execution.
            let catalog = crate::providers::list_models(&selected.provider).await;
            let evidence = super::task_settings::validate_catalog_selection(&selected,catalog)?;
            let result = {
                let state=self.app.state::<AppState>();
                let store=state.store.lock().map_err(|e| e.to_string())?;
                if !crate::feature_controls::get().local_mcp_enabled {
                    return Err("service_disabled: local MCP was switched off during model discovery.".into());
                }
                receipts::task_for_client(&store,client.id(),task_id,"configureTasks")?;
                super::task_settings::apply_core_selection(&store.db,client.id(),args,&selected,evidence)?
            };
            let _=self.app.emit("sessions-changed",json!({}));
            return Ok(result);
        }

        let (owner_setting, core_result) = {
            let state = self.app.state::<AppState>();
            let store = state.store.lock().map_err(|error| error.to_string())?;
            receipts::authorize(&store, client.id(), "configureTasks", None, false)?;
            let task = receipts::task_for_client(&store, client.id(), task_id, "configureTasks")?;
            let (draft, resume_id, has_messages): (bool, Option<String>, bool) = store
                .db
                .query_row(
                    "SELECT draft,resume_id,EXISTS(SELECT 1 FROM messages WHERE session_id=?1) FROM sessions WHERE id=?1",
                    [task_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .map_err(|error| error.to_string())?;
            if task.archived
                || task.task_stage != "pending"
                || task.status != "idle"
                || draft
                || resume_id.is_some()
                || has_messages
            {
                return Err("task_not_pending: configure_task requires an idle pending task.".into());
            }
            let owner_settings = ["worktree", "attachments", "token_saver", "team", "council"]
                .into_iter()
                .filter(|field| args.get(*field).is_some())
                .collect::<Vec<_>>();
            if owner_settings.len() > 1 {
                return Err("invalid_arguments: configure one native-owned setting group per configure_task call.".into());
            }
            let owner_setting = owner_settings.first().copied();
            let has_core_change = ["provider", "model", "reasoning_effort", "mode", "project_id"]
                .iter()
                .any(|field| args.get(*field).is_some());
            if owner_setting.is_some_and(|field| field != "attachments") && has_core_change {
                return Err("invalid_arguments: configure core task fields separately from worktree, Token Saver, Team, or Council changes.".into());
            }
            if owner_setting == Some("attachments") {
                return Err("unsupported_tool: attachments are per-turn context; configure_task does not change them.".into());
            }
            if matches!(owner_setting, Some("team" | "council")) {
                receipts::authorize(&store, client.id(), "teams", Some(&task.project_id), false)?;
            }
            let mut core_args = args.clone();
            if let Some(field) = owner_setting {
                core_args
                    .as_object_mut()
                    .expect("validated task settings are an object")
                    .remove(field);
            }
            let result = if owner_setting.is_some() {
                // Owner-specific paths must not rewrite the native session fields.
                Value::Null
            } else {
                super::task_settings::execute(&store.db, client.id(), name, &core_args)?
            };
            (owner_setting, result)
        };
        match owner_setting {
            None => {
                if ["provider", "model", "reasoning_effort", "mode", "project_id"]
                    .iter()
                    .any(|field| args.get(*field).is_some())
                {
                    let _ = self.app.emit("sessions-changed", json!({}));
                }
                Ok(core_result)
            }
            Some("token_saver") => {
                let requested = args["token_saver"].clone();
                let effective = request_ui(
                    &self.app,
                    "token_saver.set",
                    task_id,
                    Some(requested.clone()),
                )
                .await?;
                let mut result = json!({
                    "taskId":task_id,
                    "requested":{"tokenSaver":requested},
                    "effective":{},
                    "blocked":[]
                });
                apply_token_saver_snapshot(&mut result, effective);
                Ok(result)
            }
            Some("team") => {
                let requested = args["team"].clone();
                let effective = self.configure_team(client, task_id, &requested).await?;
                Ok(json!({
                    "taskId":task_id,
                    "requested":{"team":requested},
                    "effective":{"team":effective},
                    "blocked":[]
                }))
            }
            Some("council") => {
                let requested = args["council"].clone();
                let effective = self.configure_council(client, task_id, &requested).await?;
                Ok(json!({
                    "taskId":task_id,
                    "requested":{"council":requested},
                    "effective":{"council":effective},
                    "blocked":[]
                }))
            }
            Some(_) => unreachable!("all owner settings were matched above"),
        }
    }

    async fn configure_team(&self, client: &AuthenticatedClient, session_id: &str, requested: &Value) -> Result<Value> {
        let enabled = !requested.is_null()
            && requested
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
        let (config, architect) = if let Some(explicit) = requested.get("setup") {
            let setup = explicit_team_setup(explicit)?;
            // Discovery is native and may perform I/O. Validate exact IDs before
            // mutating the task; native admission rechecks ownership afterward.
            let mut catalogs = std::collections::HashMap::new();
            for (provider, model, effort) in std::iter::once((
                setup.architect.provider.as_str(), setup.architect.model.as_str(), setup.architect.reasoning_effort.as_deref()
            )).chain(setup.config.workers.iter().map(|worker| (
                worker.provider.as_str(), worker.model.as_str(), worker.reasoning_effort.as_deref()
            ))) {
                if !catalogs.contains_key(provider) {
                    catalogs.insert(provider, crate::providers::list_models(provider).await?);
                }
                let advertised = catalogs[provider].iter().find(|item| item.id == model)
                    .ok_or_else(|| format!("invalid_arguments: model {model} is not advertised by {provider}."))?;
                if effort.is_some_and(|id| !advertised.reasoning_efforts.iter().any(|item| item.id == id)) {
                    return Err(format!("invalid_arguments: reasoning effort is not advertised for {provider}/{model}."));
                }
            }
            (Some(setup.config), Some(setup.architect))
        } else if enabled {
            let state = self.app.state::<AppState>();
            let store = state.store.lock().map_err(|error| error.to_string())?;
            let library = crate::architect::profiles::read(&store)?;
            let selected_id = requested
                .get("profile_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| library.active_profile_id.clone());
            let setup = if let Some(profile_id) = selected_id.as_deref() {
                library
                    .profiles
                    .iter()
                    .find(|profile| profile.id == profile_id)
                    .map(|profile| profile.setup.clone())
                    .ok_or_else(|| "invalid_arguments: profile_id is not a saved Team profile.".to_string())?
            } else {
                library
                    .last_setup
                    .clone()
                    .ok_or_else(|| "invalid_arguments: enable Team with a saved profile or configure one in PandaCode first.".to_string())?
            };
            drop(store);
            (Some(setup.config), Some(setup.architect))
        } else {
            (None, None)
        };
        let snapshot = crate::architect::architect_configure_mcp(
            self.app.clone(),
            self.app.state::<AppState>(),
            session_id.to_owned(),
            config,
            architect,
            client.id(),
        )
        .await?;
        serde_json::to_value(snapshot).map_err(|error| error.to_string())
    }

    async fn configure_council(&self, client: &AuthenticatedClient, session_id: &str, requested: &Value) -> Result<Value> {
        let council = if requested.is_null() {
            None
        } else {
            let current = crate::architect::architect_get(
                self.app.state::<AppState>(),
                session_id.to_owned(),
            )
            .await?
            .ok_or_else(|| "task_not_pending: enable Team before configuring Council.".to_string())?;
            let mut config = current.config.council.unwrap_or_default();
            if let Some(target) = requested.get("target").and_then(Value::as_f64) {
                config.target = target;
            }
            if let Some(rounds) = requested.get("max_rounds").and_then(Value::as_u64) {
                config.max_rounds = rounds as usize;
            }
            if let Some(reviewers) = requested.get("reviewers").and_then(Value::as_u64) {
                config.reviewers = reviewers as usize;
            }
            if let Some(ids) = requested.get("reviewer_bot_ids").and_then(Value::as_array) {
                config.reviewer_bot_ids = ids.iter().map(|id| id.as_str().unwrap().to_owned()).collect();
            }
            Some(config)
        };
        let snapshot = crate::architect::architect_set_council_mcp(
            self.app.clone(),
            self.app.state::<AppState>(),
            session_id.to_owned(),
            council,
            client.id(),
        )
        .await?;
        serde_json::to_value(snapshot).map_err(|error| error.to_string())
    }

    async fn project_branches(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let project=args["project_id"].as_str().ok_or("invalid_arguments: project_id required.")?;
        let offset=args["offset"].as_u64().unwrap_or(0) as usize;
        let limit=args["limit"].as_u64().unwrap_or(10) as usize;
        if offset>200 || !(1..=10).contains(&limit) { return Err("invalid_arguments: invalid branch page.".into()); }
        let state=self.app.state::<AppState>();
        let root={
            let store=state.store.lock().map_err(|e|e.to_string())?;
            receipts::authorize(&store,client.id(),"read",Some(project),false)?;
            store.workspace_root(project,None)?
        };
        let checkout=root.clone();
        let branches=tauri::async_runtime::spawn_blocking(move ||crate::workspace::git_branches(&checkout))
            .await.map_err(|e|e.to_string())?.map_err(|_|"workspace_unavailable: local branch discovery failed.".to_owned())?;
        let store=state.store.lock().map_err(|e|e.to_string())?;
        receipts::authorize(&store,client.id(),"read",Some(project),false)?;
        if store.workspace_root(project,None)?!=root {
            return Err("workspace_changed: project checkout changed during discovery.".into());
        }
        Ok(super::task_observation::branches_page(branches,project,offset,limit))
    }

    async fn attach_task_worktree(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let app=self.app.clone();
        let client_id=client.id().to_owned();
        let args=args.clone();
        let result=tauri::async_runtime::spawn_blocking(move || -> Result<Value> {
            let task_id=args["task_id"].as_str().ok_or("invalid_arguments: task_id required.")?;
            let requested=&args["worktree"];
            let branch=requested["branch"].as_str().ok_or("invalid_arguments: worktree branch required.")?;
            let base=requested["base"].as_str();
            let existing=requested["existing"].as_bool().unwrap_or(false);
            if args.as_object().is_none_or(|value|value.len()!=2) || requested["action"]!="attach"
                || (existing && base.is_some()) || (!existing && base.is_none_or(|value|value.trim().is_empty())) {
                return Err("invalid_arguments: attach one worktree using an explicit base or an existing branch.".into());
            }
            crate::workspace::worktree_branch_name(branch)?;
            let hash=receipts::payload_hash(&args)?;
            // An omitted key uses the exact payload identity; explicit keys also
            // detect conflicts. Never repeat a filesystem mutation with an ambiguous receipt.
            let key=requested["idempotency_key"].as_str().unwrap_or(&hash);
            let state=app.state::<AppState>();
            // Native run admission takes agents before Store. Hold the Store
            // through the bounded native Git mutation and durable attachment so
            // another request cannot move or start this pending task in between.
            let agents=state.agents.lock().map_err(|e|e.to_string())?;
            let store=state.store.lock().map_err(|e|e.to_string())?;
            let task=receipts::task_for_client(&store,&client_id,task_id,"configureTasks")?;
            let agent_active=agents.contains_key(task_id);
            drop(agents);
            if task.remote_device.is_some() || task.cloud.is_some() {
                return Err("permission_denied: only local pending tasks can attach local worktrees.".into());
            }
            // Consult existing receipts before checking pending state, so a
            // retry after a successful attachment or subsequent start is safe.
            match receipts::claim(&store,&client_id,"attach_worktree",key,&hash)? {
                receipts::ReceiptClaim::Replay(result) => return Ok(result),
                receipts::ReceiptClaim::Conflict => return Err("idempotency_conflict: worktree key already belongs to another payload.".into()),
                receipts::ReceiptClaim::Pending => return Err("receipt_pending: worktree mutation outcome is ambiguous; inspect the native checkout before retrying.".into()),
                receipts::ReceiptClaim::New => {}
            }
            let pending: bool=store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND draft=0 AND archived=0 AND status='idle' AND task_stage='pending')",
                [task_id],|row|row.get(0)).map_err(|e|e.to_string())?;
            if agent_active || !pending || !store.worktree_attachable(task_id)? {
                receipts::abandon(&store,&client_id,"attach_worktree",key,&hash)?;
                return Err("task_not_pending: a worktree can only be attached to an unstarted local task.".into());
            }
            let root=store.workspace_root(&task.project_id,None)?;
            let worktree=crate::workspace::create_worktree_with(&root,branch,base,existing)
                .map_err(|_|"worktree_failed: native Git worktree creation did not complete; inspect the checkout and receipt before another attempt.".to_owned())?;
            // The native attachment and receipt settle in one SQLite transaction.
            // If Git succeeds but persistence fails, the pending receipt prevents replay.
            let tx=store.db.unchecked_transaction().map_err(|e|e.to_string())?;
            let attached=store.attach_worktree(task_id,&worktree.path,&worktree.branch)?;
            let result=json!({"taskId":task_id,"requested":{"worktree":requested},
                "effective":{"worktree":{"path":attached.worktree_path,"branch":attached.worktree_branch}},
                "blocked":[]});
            super::receipt_store::complete_in(&tx,&client_id,"attach_worktree",key,&result)?;
            tx.commit().map_err(|e|e.to_string())?;
            drop(store);
            crate::skill_manager::projects_changed();
            Ok(result)
        }).await.map_err(|e|e.to_string())??;
        let _=self.app.emit("sessions-changed",json!({}));
        Ok(result)
    }

    async fn task_workspace(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let task_id=args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?;
        let offset=args["offset"].as_u64().unwrap_or(0) as usize;
        let limit=args["limit"].as_u64().unwrap_or(8) as usize;
        if !(1..=8).contains(&limit) || offset>100000 { return Err("invalid_arguments: invalid workspace page.".into()); }
        let state=self.app.state::<AppState>();
        let (root,attached,expected) = {
            let store=state.store.lock().map_err(|e|e.to_string())?;
            let project=super::task_observation::owned_project(&store.db,client.id(),task_id)?;
            let task=store.session(task_id)?;
            (store.workspace_root(&project,Some(task_id))?,task.worktree_path.is_some(),task.worktree_branch)
        };
        let checkout=root.clone();
        let status=tauri::async_runtime::spawn_blocking(move ||crate::workspace::git_status(&checkout))
            .await.map_err(|e|e.to_string())?.map_err(|_|"workspace_unavailable: Git status inspection failed.".to_string())?;
        let store=state.store.lock().map_err(|e|e.to_string())?;
        let project=super::task_observation::owned_project(&store.db,client.id(),task_id)?;
        let current=store.session(task_id)?;
        if store.workspace_root(&project,Some(task_id))?!=root ||
            current.worktree_path.is_some()!=attached || current.worktree_branch!=expected {
            return Err("workspace_changed: task checkout changed during inspection.".into());
        }
        Ok(super::task_observation::workspace_page(status,task_id,attached,expected.as_deref(),offset,limit))
    }

    async fn task_delivery(&self, client: &AuthenticatedClient, name: &str, args: &Value) -> Result<Value> {
        let app=self.app.clone();
        let client_id=client.id().to_owned();
        let args=args.clone();
        let operation=name.to_owned();
        tauri::async_runtime::spawn_blocking(move || -> Result<Value> {
            let task_id=args["task_id"].as_str().ok_or("invalid_arguments: task_id required.")?;
            let capability=match operation.as_str() {
                "get_task_delivery" => "read",
                "stage_task_files" | "commit_task" => "commitTasks",
                "push_task" => "pushTasks",
                "create_draft_pr" => "draftPullRequests",
                _ => return Err("unsupported_tool: unknown delivery operation.".into()),
            };
            let state=app.state::<AppState>();
            let agents=state.agents.lock().map_err(|e|e.to_string())?;
            let store=state.store.lock().map_err(|e|e.to_string())?;
            let task=receipts::task_for_client(&store,&client_id,task_id,capability)?;
            super::task_observation::owned_project(&store.db,&client_id,task_id)?;
            if task.remote_device.is_some() || task.cloud.is_some() || task.archived || task.draft {
                return Err("permission_denied: delivery requires an owned, non-archived local task.".into());
            }
            let read=operation=="get_task_delivery";
            // Native starts take the same locks in this order. A single publisher
            // waits for the project's existing native agents to settle; unrelated
            // projects need not be idle. Keep Store locked until the receipt settles.
            let active_agent=!read && agents.keys().any(|id| store.session(id).map_or(true,|session|session.project_id==task.project_id));
            drop(agents);
            if read {
                let branch=task.worktree_branch.as_deref().ok_or("workspace_unavailable: attach an isolated worktree first.")?;
                let main=store.workspace_root(&task.project_id,None)?;
                let root=store.workspace_root(&task.project_id,Some(task_id))?;
                crate::workspace::verify_task_worktree(&main,&root,branch)?;
                return Ok(super::delivery::snapshot(&root,branch)?.receipt(task_id,"local_snapshot"));
            }
            let key=args["idempotency_key"].as_str().ok_or("invalid_arguments: idempotency_key required.")?;
            let hash=receipts::payload_hash(&args)?;
            match receipts::claim(&store,&client_id,&operation,key,&hash)? {
                receipts::ReceiptClaim::Replay(result) => return Ok(result),
                receipts::ReceiptClaim::Conflict => return Err("idempotency_conflict: delivery key already belongs to another payload.".into()),
                receipts::ReceiptClaim::Pending => return Err("receipt_pending: delivery outcome is uncertain; inspect the native checkout or remote before using another key.".into()),
                receipts::ReceiptClaim::New => {}
            }
            let prepared=(|| -> Result<(std::path::PathBuf,super::delivery::Snapshot)> {
                let active: bool=store.db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE project_id=?1 AND status IN ('running','waiting'))", [&task.project_id], |row|row.get(0)).map_err(|e|e.to_string())?;
                if active_agent || active || !matches!(task.status.as_str(),"idle"|"interrupted"|"error") {
                    return Err("workspace_busy: wait for the project's native tasks and workers to settle before delivery.".into());
                }
                let branch=task.worktree_branch.as_deref().ok_or("workspace_unavailable: attach an isolated worktree first.")?;
                if task.worktree_path.is_none() || args["branch"].as_str()!=Some(branch) {
                    return Err("workspace_changed: explicitly select the registered task branch.".into());
                }
                let main=store.workspace_root(&task.project_id,None)?;
                let root=store.workspace_root(&task.project_id,Some(task_id))?;
                crate::workspace::verify_task_worktree(&main,&root,branch)?;
                let snapshot=super::delivery::snapshot(&root,branch)?;
                super::delivery::validate(&root,&operation,&args,&snapshot)?;
                Ok((root,snapshot))
            })();
            let (root,snapshot)=match prepared {
                Ok(value)=>value,
                Err(error)=>{
                    receipts::abandon(&store,&client_id,&operation,key,&hash)?;
                    return Err(error);
                }
            };
            let result=super::delivery::execute(&root,&operation,&args,&snapshot)
                .map_err(|_|"receipt_pending: native delivery did not return verified evidence; inspect its outcome before issuing a new key.".to_owned())?;
            receipts::complete(&store,&client_id,&operation,key,&result)?;
            Ok(result)
        }).await.map_err(|e|e.to_string())?
    }

    fn worker_action(&self, client: &AuthenticatedClient, name: &str, args: &Value) -> Result<Value> {
        let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?;
        let generation = args["generation"].as_u64().ok_or("invalid_arguments: generation is required.")?;
        let key = args["idempotency_key"].as_str().ok_or("invalid_arguments: idempotency_key is required.")?;
        let hash = receipts::payload_hash(args)?;
        let cancel = name == "cancel_task_worker";
        let native = if cancel {
            json!({"workerId":args["worker_id"],"reason":args["reason"]})
        } else {
            if args["profile_id"].as_str() == Some("auto") {
                return Err("invalid_arguments: choose an explicit configured worker profile.".into());
            }
            json!({"assignments":[{
                "key":args["assignment_key"],"profileId":args["profile_id"],"name":args["name"],
                "prompt":args["prompt"],"files":args["files"],
                "dependsOn":args["depends_on"].as_array().cloned().unwrap_or_default(),
                "readOnly":args["read_only"].as_bool().unwrap_or(false)
            }]})
        };
        crate::architect::mcp_worker_action(&self.app,task_id,generation,client.id(),key,&hash,cancel,native)
    }

    async fn cancel_task(&self, client: &AuthenticatedClient, args: &Value) -> Result<Value> {
        let task_id = args["task_id"]
            .as_str()
            .ok_or("invalid_arguments: task_id is required.")?
            .to_owned();
        let key = args["idempotency_key"]
            .as_str()
            .ok_or("invalid_arguments: idempotency_key is required.")?
            .to_owned();
        let hash = receipts::payload_hash(args)?;
        {
            let state = self.app.state::<AppState>();
            let store = state.store.lock().map_err(|error| error.to_string())?;
            receipts::authorize(&store, client.id(), "cancelTask", None, false)?;
            let task = receipts::task_for_client(&store, client.id(), &task_id, "cancelTask")?;
            match receipts::claim(&store, client.id(), "cancel_task", &key, &hash)? {
                receipts::ReceiptClaim::Replay(result) => return Ok(result),
                receipts::ReceiptClaim::Conflict => return Err("idempotency_conflict: this receipt key was already used with a different cancel_task payload.".into()),
                receipts::ReceiptClaim::Pending => {
                    let stop_requested: bool = store.db.query_row("SELECT stop_requested FROM sessions WHERE id=?1", [&task_id], |row| row.get(0)).map_err(|error| error.to_string())?;
                    if stop_requested {
                        let result = json!({"taskId":task_id,"status":"cancelling","replayed":true});
                        receipts::complete(&store, client.id(), "cancel_task", &key, &result)?;
                        return Ok(result);
                    }
                    return Err("receipt_pending: this cancel_task may already have signalled Stop; it will not signal again.".into());
                }
                receipts::ReceiptClaim::New => {}
            }
            if !matches!(task.status.as_str(), "running" | "waiting") {
                receipts::abandon(&store, client.id(), "cancel_task", &key, &hash)?;
                return Err("task_not_running: cancel_task only stops a running task.".into());
            }
        }
        crate::stop_session_from_local_mcp(
            self.app.clone(),
            task_id.clone(),
            client.id().to_owned(),
        )
        .await?;
        let result = json!({"taskId":task_id,"status":"cancelling"});
        let state = self.app.state::<AppState>();
        let store = state.store.lock().map_err(|error| error.to_string())?;
        receipts::complete(&store, client.id(), "cancel_task", &key, &result)?;
        Ok(result)
    }
}

#[cfg(target_os = "windows")]
fn apply_token_saver_snapshot(result: &mut Value, saver: Value) {
    let packs = saver.get("packs").cloned().unwrap_or_else(|| json!([]));
    let level = saver.get("level").cloned().unwrap_or_else(|| json!("full"));
    let active_packs = saver
        .get("activePacks")
        .cloned()
        .unwrap_or_else(|| packs.clone());
    let requested = json!({"packs":packs,"level":level});
    let effective = json!({"packs":active_packs,"level":level,"source":"webview_token_saver"});
    if let Some(object) = result.get_mut("requested").and_then(Value::as_object_mut) {
        object.insert("tokenSaver".into(), requested);
    }
    if let Some(object) = result.get_mut("effective").and_then(Value::as_object_mut) {
        object.insert("tokenSaver".into(), effective);
    }
    let unavailable_rtk = saver.get("rtkAvailable") == Some(&Value::Bool(false))
        && saver
            .get("packs")
            .and_then(Value::as_array)
            .is_some_and(|packs| packs.iter().any(|pack| pack.as_str() == Some("rtk")));
    if let Some(blocked) = result.get_mut("blocked").and_then(Value::as_array_mut) {
        blocked.retain(|item| item.get("setting").and_then(Value::as_str) != Some("token_saver"));
        if unavailable_rtk {
            blocked.push(json!({
                "setting":"token_saver",
                "state":"partially_applied",
                "reason":"RTK is requested but is not installed; local MCP does not install tools."
            }));
        }
    }
}

#[cfg(target_os = "windows")]
fn set_token_saver_unavailable(result: &mut Value, error: &str) {
    let unavailable = json!({"state":"unavailable","source":"webview_local_storage"});
    if let Some(object) = result.get_mut("requested").and_then(Value::as_object_mut) {
        object.insert("tokenSaver".into(), unavailable.clone());
    }
    if let Some(object) = result.get_mut("effective").and_then(Value::as_object_mut) {
        object.insert("tokenSaver".into(), unavailable);
    }
    if let Some(blocked) = result.get_mut("blocked").and_then(Value::as_array_mut) {
        if let Some(item) = blocked
            .iter_mut()
            .find(|item| item.get("setting").and_then(Value::as_str) == Some("token_saver"))
        {
            if let Some(object) = item.as_object_mut() {
                object.insert("reason".into(), json!(error));
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn existing_project_directory(value: &str) -> Result<PathBuf> {
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return Err("invalid_arguments: project paths must be under 4096 bytes and contain no control characters.".into());
    }
    let supplied = Path::new(value);
    if !supplied.is_absolute() || value.starts_with("\\\\") || value.starts_with("//") {
        return Err("invalid_arguments: project paths must be absolute local paths.".into());
    }
    let path = supplied.canonicalize().map_err(|_| "project_not_found: the requested project directory does not exist.".to_owned())?;
    if !path.is_dir() || path.file_name().is_none() {
        return Err("invalid_arguments: choose an existing directory below a filesystem root.".into());
    }
    Ok(path)
}

#[cfg(target_os = "windows")]
fn validate_project_name(name: &str) -> Result<()> {
    let reserved = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let windows_reserved = matches!(reserved.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            reserved.strip_prefix(prefix).is_some_and(|number| {
                number.len() == 1 && number.as_bytes()[0].is_ascii_digit() && number != "0"
            })
        });
    if name.is_empty()
        || name.len() > 80
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(|character| {
            character.is_control() || matches!(character, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        || windows_reserved
    {
        return Err("invalid_arguments: name must be a safe single directory name.".into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn creation_marker(path: &Path) -> PathBuf {
    path.join(".pandacode-local-mcp-create")
}

#[cfg(target_os = "windows")]
fn creation_marker_matches(path: &Path, hash: &str) -> bool {
    std::fs::read_to_string(creation_marker(path)).is_ok_and(|contents| contents == hash)
}

#[cfg(target_os = "windows")]
fn write_creation_marker(path: &Path, hash: &str) -> Result<()> {
    use std::io::Write;
    let marker = creation_marker(path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .map_err(|error| format!("Could not mark the new project folder for safe retry: {error}"))?;
    if let Err(error) = file.write_all(hash.as_bytes()) {
        drop(file);
        let _ = std::fs::remove_file(marker);
        return Err(format!("Could not mark the new project folder for safe retry: {error}"));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn registered_project_at(
    store: &crate::storage::Store,
    path: &Path,
) -> Result<Option<crate::storage::Project>> {
    let wanted = normalized_path(path);
    Ok(store.projects()?.into_iter().find(|project| {
        Path::new(&project.path)
            .canonicalize()
            .is_ok_and(|registered| normalized_path(&registered) == wanted)
    }))
}

#[cfg(target_os = "windows")]
fn normalized_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(windows)]
    {
        path.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        path.into_owned()
    }
}

#[cfg(target_os = "windows")]
fn project_result(project: &crate::storage::Project, created: bool) -> Value {
    json!({"projectId":project.id,"name":project.name,"path":project.path,"created":created,"status":"registered"})
}

#[cfg(target_os = "windows")]
fn notify_projects_changed(app: &AppHandle) {
    crate::skill_manager::projects_changed();
    let _ = app.emit("local-mcp-projects-changed", ());
}

#[cfg(target_os = "windows")]
fn explicit_team_setup(value: &Value) -> Result<crate::architect::profiles::TeamSetup> {
    use crate::architect::{profiles::{ModelSelection, TeamSetup}, TeamConfig, WorkerProfile};
    let coordinator = &value["coordinator"];
    let workers = value["workers"].as_array().ok_or("invalid_arguments: workers are required.")?
        .iter().map(|worker| WorkerProfile {
            id: worker["id"].as_str().unwrap_or_default().to_owned(),
            name: worker["name"].as_str().unwrap_or_default().to_owned(),
            provider: worker["provider"].as_str().unwrap_or_default().to_owned(),
            model: worker["model"].as_str().unwrap_or_default().to_owned(),
            reasoning_effort: worker["reasoning_effort"].as_str().map(str::to_owned),
        }).collect();
    let setup = TeamSetup {
        architect: ModelSelection {
            provider: coordinator["provider"].as_str().unwrap_or_default().to_owned(),
            model: coordinator["model"].as_str().unwrap_or_default().to_owned(),
            reasoning_effort: coordinator["reasoning_effort"].as_str().map(str::to_owned),
        },
        config: TeamConfig {
            auto:false, roster_only:false, name:None, workers, catalog:Vec::new(),
            max_parallel:value["max_parallel"].as_u64().unwrap_or(0) as usize,
            max_assignments:value["max_assignments"].as_u64().unwrap_or(0) as usize,
            max_rounds:0, workspace:"shared".into(), summary_limit:0,
            lead_guidance:None, council:None,
        },
    };
    setup.validate()?;
    Ok(setup)
}
