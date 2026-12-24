mod account_config;
mod account_identity;
mod account_pool;
mod account_sign_in;
mod agent_tools;
mod agents_dock;
mod agent_usage;
mod agent_usage_claude;
mod agent_usage_claude_env;
mod agent_usage_claude_limits;
mod agent_usage_claude_remote;
mod agent_usage_claude_store;
mod agent_updates;
mod agent_usage_providers;

pub(crate) fn is_main_webview(label: &str) -> bool {
    label == "main"
}
mod memory;
mod app_updates;
#[cfg(target_os = "macos")]
mod app_menu;
mod appearance;
mod architect;
mod bots;
mod chats;
mod browser;
mod child_env;
mod checks;
mod code_search;
mod connections;
mod crash_guard;
mod command_operations;
mod commit_message;
mod context_recovery;
mod conversation_fork;
mod conversation_import;
mod design;
mod progress;
mod file_preview;
mod run_script;
mod github;
mod github_pull;
mod github_hub;
mod project_icon;
mod simulator;
mod vm;
mod secret_store;
mod voice;
mod cloud;
mod cloud_agents;
mod feature_controls;
mod capabilities;
mod vsix_themes;
mod token_saver;
mod tool_images;
mod tool_images_auth;
mod task_usage;
mod skill_manager;
mod skills;
mod goal_state;
#[cfg(test)]
mod goal_workflow_tests;
#[cfg(test)]
mod retry_tests;
mod integrations;
mod jev;
mod jev_decisions;
mod local_servers;
mod local_signing;
mod message_queue;
mod model_health;
mod model_routing;
mod moodboards;
mod attachments;
mod prompt_attachments;
mod notifications;
mod overlay;
mod panda_router;
mod provider_settings;
mod remote;
mod registry_locks;
mod worker_approvals;
mod providers;
mod session_titles;
mod slash_commands;
mod recipes;
mod schedules;
mod stale_resume;
mod storage;
mod subagent_state;
mod debug_bundle;
mod support;
mod task_controls;
mod task_deletion;
mod terminal;
mod terminal_preferences;
mod turn_changes;
mod usage_keychain;
mod usage_ledger;
mod workspace;
mod jj;
mod tray;
mod headless;
mod headless_bots;
mod extended_bot_manifest;
mod extended_bot_git;
mod superagent;

pub use usage_keychain::handle_usage_keychain_helper;
pub use cloud_agents::handle_cloud_bridge;
pub use headless::handle as handle_serve;
pub use headless::handle_version;
pub use crash_guard::handle as handle_crash_guard;
// Native-only task API: no webview command or caller-provided authority is exposed.
pub use architect::native_council_task;
pub use voice::local::handle_speech_worker;

use providers::{AgentEvent, RunConfig, RunInput};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc, Mutex,
    },
};
use storage::{ContextUsage, MessagePage, Project, Session, Store};
use tauri::{Emitter, Manager, State};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Copy)]
struct NativeDesktopRun {
    epoch: crate::tray::OpenEpoch,
    /// Council seats are not native bot assignments or gateway threads.
    assignment: bool,
}

impl NativeDesktopRun {
    fn is_current(self) -> bool {
        crate::tray::open_epoch() == Some(self.epoch)
    }
}

struct RunningAgent {
    input: UnboundedSender<RunInput>,
    stopped: Arc<AtomicBool>,
    run_id: String,
    approvals: Arc<Mutex<HashSet<String>>>,
    pending_requests: Arc<Mutex<HashMap<String, AgentEvent>>>,
    started_at_ms: i64,
    subagents: Arc<Mutex<subagent_state::SubagentState>>,
    assistant: Arc<Mutex<String>>,
    /// When the harness last sent anything; team watchdogs stop a turn that went silent.
    last_event: Arc<std::sync::atomic::AtomicI64>,
    /// A maintenance command on a team's lead: Stop ends this run and leaves the team alone.
    team_maintenance: bool,
    /// Only an explicitly admitted, native full-access, non-reviewer worker may auto-answer.
    team_worker: bool,
    native_desktop: Option<NativeDesktopRun>,
}
impl RunningAgent {
    fn new(input: UnboundedSender<RunInput>, stopped: Arc<AtomicBool>) -> Self {
        Self {
            input,
            stopped,
            run_id: uuid::Uuid::new_v4().to_string(),
            team_maintenance: false,
            team_worker: false,
            native_desktop: None,
            approvals: Arc::new(Mutex::new(HashSet::new())),
            pending_requests: Arc::new(Mutex::new(HashMap::new())),
            started_at_ms: storage::now(),
            subagents: Arc::new(Mutex::new(subagent_state::SubagentState::default())),
            assistant: Arc::new(Mutex::new(String::new())),
            last_event: Arc::new(std::sync::atomic::AtomicI64::new(storage::now())),
        }
    }

    pub(crate) fn silent_for(&self, now: i64) -> i64 {
        now.saturating_sub(self.last_event.load(Ordering::SeqCst))
    }

    pub(crate) fn has_pending_approvals(&self) -> bool {
        self.approvals.lock().map_or(true, |approvals| !approvals.is_empty())
    }

    fn waiting_for_input(&self) -> bool {
        self.pending_requests
            .lock()
            .is_ok_and(|requests| requests.values().any(|request| request.kind == "input_request"))
    }

    fn respond_approval(
        &self,
        store: &Mutex<Store>,
        session_id: &str,
        request_id: String,
        approved: bool,
    ) -> Result<()> {
        self.respond_approval_from(store, session_id, request_id, approved, false)
    }

    fn respond_approval_from(
        &self,
        store: &Mutex<Store>,
        session_id: &str,
        request_id: String,
        approved: bool,
        local_native: bool,
    ) -> Result<()> {
        // Lock order is registry (caller) -> approvals -> pending requests -> store. A new request
        // cannot become waiting between deciding the status and persisting it.
        let mut approvals = self.approvals.lock().map_err(|error| error.to_string())?;
        let mut pending_requests = self.pending_requests.lock().map_err(|error| error.to_string())?;
        if self.stopped.load(Ordering::SeqCst) || !approvals.contains(&request_id) {
            return Err("This approval is no longer pending.".into());
        }
        let original_id = request_id
            .strip_prefix(&format!("{}:", self.run_id))
            .ok_or("This approval belongs to an earlier run.")?
            .to_string();
        let store = store.lock().map_err(|error| error.to_string())?;
        let input = RunInput::Approval { request_id: original_id, approved };
        use bots::gateway::NativeApprovalGate;
        let gate = bots::gateway::native_approval_gate(&store, session_id);
        let mut update_status = true;
        if approved {
            let gate = gate?;
            match (self.native_desktop, gate) {
                (None, NativeApprovalGate::Ordinary) => {
                    self.send(input).map_err(|_| "Agent has stopped.".to_string())?;
                }
                (Some(run), NativeApprovalGate::Pending) if run.assignment && local_native => {
                    // Recheck the same desktop epoch at the in-memory dispatch boundary.
                    // Store stays held across the authority check and send; the epoch
                    // visitor does not touch SQLite or acquire any secondary lock.
                    crate::tray::with_open_epoch(|epoch| {
                        if epoch != Some(run.epoch) {
                            return Err("The original native desktop run is no longer open.".to_string());
                        }
                        self.send(input).map_err(|_| "Agent has stopped.".to_string())
                    })?;
                }
                // No positive approval may cross an inactive assignment, an orphan
                // internal thread, a read-only Coordinator or a bound Council seat.
                _ => return Err("This task has no current native Worker approval authority.".into()),
            }
        } else {
            // A denial remains deliverable even if authority was revoked in the meantime,
            // but must not bring a revoked or detached task's persisted status back to running.
            update_status = match (self.native_desktop, gate) {
                (None, Ok(NativeApprovalGate::Ordinary)) => true,
                (Some(run), Ok(NativeApprovalGate::Pending | NativeApprovalGate::Deny)) if run.assignment => run.is_current(),
                (Some(run), Ok(NativeApprovalGate::Ordinary)) if !run.assignment => run.is_current(),
                _ => false,
            };
            self.send(input).map_err(|_| "Agent has stopped.".to_string())?;
        }
        remove_pending_request(&mut approvals, Some(&mut pending_requests), &request_id);
        if !update_status { return Ok(()); }
        store.status(
            session_id,
            if approvals.is_empty() {
                "running"
            } else {
                "waiting"
            },
        )
    }

    fn send(
        &self,
        input: RunInput,
    ) -> std::result::Result<(), tokio::sync::mpsc::error::SendError<RunInput>> {
        if matches!(input, RunInput::Stop) {
            if self.native_desktop.is_some() {
                providers::with_desktop_provider_launch_lease(|| self.stopped.store(true, Ordering::SeqCst));
            } else {
                self.stopped.store(true, Ordering::SeqCst);
            }
            if self.team_worker {
                worker_approvals::stopped_by_owner(&self.run_id);
            }
        } else {
            // An answered approval or question restarts the silence clock.
            self.last_event.store(storage::now(), Ordering::SeqCst);
        }
        self.input.send(input)
    }
}
type Agents = Arc<Mutex<HashMap<String, RunningAgent>>>;

#[cfg(test)]
fn save_approval(
    store: &Mutex<Store>,
    approvals: &Mutex<HashSet<String>>,
    run_id: &str,
    activity: &mut AgentEvent,
) -> Result<()> {
    save_approval_with_pending(store, approvals, None, run_id, activity)
}

/// The pending-request save with the task status following it (tests use it directly).
#[cfg(test)]
fn save_approval_with_pending(
    store: &Mutex<Store>,
    approvals: &Mutex<HashSet<String>>,
    pending_requests: Option<&Mutex<HashMap<String, AgentEvent>>>,
    run_id: &str,
    activity: &mut AgentEvent,
) -> Result<()> {
    save_pending_request(store, approvals, pending_requests, run_id, activity, true)
}

/// `write_status`: whether the task's running/waiting status follows the pending list.
fn save_pending_request(
    store: &Mutex<Store>,
    approvals: &Mutex<HashSet<String>>,
    pending_requests: Option<&Mutex<HashMap<String, AgentEvent>>>,
    run_id: &str,
    activity: &mut AgentEvent,
    write_status: bool,
) -> Result<()> {
    let request_id = activity
        .request_id
        .as_ref()
        .ok_or("Approval request ID is missing.")?;
    let request_id = format!("{run_id}:{request_id}");
    activity.request_id = Some(request_id.clone());
    let mut approvals = approvals.lock().map_err(|error| error.to_string())?;
    let mut pending_requests = pending_requests.map(|requests| requests.lock().map_err(|error| error.to_string())).transpose()?;
    update_pending_request(&mut approvals, pending_requests.as_deref_mut(), &request_id, activity);
    if !write_status {
        return Ok(());
    }
    store.lock().map_err(|error| error.to_string())?.status(
        &activity.session_id,
        if approvals.is_empty() {
            "running"
        } else {
            "waiting"
        },
    )
}

/// Saves an approval or question and, for a team worker, resolves it or stops the run at once,
/// even when it could not be saved (no request ID, a storage error). Command Code plan exits
/// require explicit human approval and are recorded like other interactive requests.
///
/// # Locking
/// Resolving a worker's request locks the agents registry (`worker_approvals::resolve_if_worker`)
/// with a plain `std::sync::Mutex`, which is not reentrant: the run's event sink, and so this
/// function, must never be called on a thread that already holds `agents`, or it deadlocks.
/// Providers emit events from their own tasks with no registry lock held; keep it that way, and
/// release any `agents` guard before emitting from code that holds one. Debug builds assert it
/// for guards taken through `lock_agents`, which every non-test registry lock uses; a plain
/// `agents.lock()` is not tracked, so don't add one.
pub(crate) fn record_request_event(
    store: &Arc<Mutex<Store>>,
    run: &worker_approvals::Run,
    worker: bool,
    agents: &Arc<Mutex<HashMap<String, RunningAgent>>>,
    event: &mut AgentEvent,
) -> Result<()> {
    #[cfg(debug_assertions)]
    debug_assert!(!registry_locks::registry_held(), "the run's event sink was called with the agents registry locked");
    let had_id = event.request_id.is_some();
    // The harness cancelled its own request: a decline reason kept for it has nothing to reach.
    if event.kind == "approval_cancelled" {
        if let Some(id) = &event.request_id {
            providers::take_decline_reason(&event.session_id, id);
        }
    }
    // Automatically resolved requests only join the internal approvals set. Human
    // approvals also enter the snapshot payload list and set the task's waiting status.
    let quiet = worker && worker_approvals::resolves_automatically(event);
    let requests = (!quiet).then_some(&*run.requests);
    let saved = save_pending_request(store, &run.approvals, requests, &run.id, event, !quiet);
    if saved.is_ok() || worker {
        let handled = worker_approvals::resolve_if_worker(worker, run, agents, store, event);
        // A worker request resolved or stopped here does not fail the run for its save: the
        // error is logged, and the run's error slot stays clear.
        if worker && handled {
            if let Err(error) = &saved {
                if had_id {
                    eprintln!("PandaCode: could not save team worker {} request: {error}", event.session_id);
                }
            }
            return Ok(());
        }
    }
    saved
}

/// Records and shows a confirmed automatic stop: its transcript notes and its error event.
pub(crate) fn show_settled_stop(app: &tauri::AppHandle, store: &Arc<Mutex<Store>>, settled: worker_approvals::Settled) {
    if !settled.notes.is_empty() {
        if let Ok(db) = store.lock() {
            for (session_id, text) in &settled.notes {
                if let Err(error) = db.message(session_id, "system", text) {
                    eprintln!("PandaCode: could not record a team worker stop: {error}");
                }
            }
        }
    }
    for event in settled.shown {
        let _ = app.emit("agent-event", event);
    }
}

/// A pooled run moved to another account (any run, a user's too): the old account's open
/// requests are cleared, the task reads as running again, approval cards forwarded to a bot
/// conversation are withdrawn, and the returned cancel events drop the window's cards.
pub(crate) fn settle_account_switch(store: &Arc<Mutex<Store>>, run: &worker_approvals::Run, session_id: &str) -> Vec<AgentEvent> {
    let cancelled = worker_approvals::account_switched(run, session_id);
    if cancelled.is_empty() {
        return cancelled;
    }
    if let Ok(db) = store.lock() {
        if let Err(error) = db.status(session_id, "running") {
            eprintln!("PandaCode: could not update task {session_id} after an account switch: {error}");
        }
    }
    let withdrawn: Vec<String> = cancelled.iter().filter(|e| e.kind == "approval_cancelled").filter_map(|e| e.request_id.clone()).collect();
    bots::gateway::approvals_withdrawn(session_id, &withdrawn);
    cancelled
}

fn update_pending_request(
    approvals: &mut HashSet<String>,
    pending_requests: Option<&mut HashMap<String, AgentEvent>>,
    request_id: &str,
    activity: &AgentEvent,
) {
    if matches!(activity.kind.as_str(), "approval" | "input_request") {
        approvals.insert(request_id.to_owned());
        if let Some(pending_requests) = pending_requests {
            pending_requests.insert(request_id.to_owned(), activity.clone());
        }
    } else {
        remove_pending_request(approvals, pending_requests, request_id);
    }
}

fn remove_pending_request(
    approvals: &mut HashSet<String>,
    pending_requests: Option<&mut HashMap<String, AgentEvent>>,
    request_id: &str,
) {
    approvals.remove(request_id);
    if let Some(pending_requests) = pending_requests {
        pending_requests.remove(request_id);
    }
}

#[cfg(test)]
mod pending_request_tests {
    use super::*;

    #[test]
    fn remote_pending_request_payloads_are_added_and_cancelled_with_the_approval_id() {
        let request_id = "run-id:provider-id";
        let mut approvals = HashSet::new();
        let mut pending = HashMap::new();
        let request = AgentEvent {
            session_id: "task-id".into(),
            kind: "input_request".into(),
            text: "Choose one".into(),
            request_id: Some(request_id.into()),
            data: Some(serde_json::json!({"questions": [{"question": "Which?"}]})),
            tool: None,
        };
        update_pending_request(&mut approvals, Some(&mut pending), request_id, &request);
        assert!(approvals.contains(request_id));
        assert_eq!(pending.get(request_id).unwrap().text, "Choose one");
        assert_eq!(pending.get(request_id).unwrap().data, request.data);

        let cancelled = AgentEvent { kind: "input_cancelled".into(), ..request };
        update_pending_request(&mut approvals, Some(&mut pending), request_id, &cancelled);
        assert!(!approvals.contains(request_id));
        assert!(!pending.contains_key(request_id));
    }
}

#[cfg(test)]
mod concurrent_task_tests;

/// A provider can finish while the database is temporarily unable to write its
/// final status. The process registry remains authoritative for whether work is
/// actually running; retry persistence when that task is next read or started.
fn reconcile_inactive_task(
    store: &Store,
    agents: &HashMap<String, RunningAgent>,
    task: Session,
) -> Session {
    reconcile_inactive_task_with_active(store, agents, None, task)
}

/// `tasks` as a listing shows them: every working team is read once
/// (`architect::active_team_session_ids`) instead of once per task; if that read fails, each task
/// falls back to its own lookup.
pub(crate) fn reconcile_listed(store: &Store, agents: &HashMap<String, RunningAgent>, tasks: Vec<Session>) -> Vec<Session> {
    let active_teams = architect::active_team_session_ids(store).ok();
    tasks
        .into_iter()
        .map(|task| reconcile_inactive_task_with_active(store, agents, active_teams.as_ref(), task))
        .collect()
}

/// `reconcile_inactive_task` with the working teams already known (`None` reads this task's).
fn reconcile_inactive_task_with_active(
    store: &Store,
    agents: &HashMap<String, RunningAgent>,
    active_teams: Option<&HashSet<String>>,
    mut task: Session,
) -> Session {
    // A damaged row may display a synthetic ID, even one matching another real task.
    if task.unreadable_fields.contains(&"id") {
        return task;
    }
    let team_active = match active_teams {
        Some(leads) => leads.contains(&task.id),
        None => architect::is_active(store, &task.id),
    };
    // Team coordination continues while the architect process is between review rounds.
    // The raw row remains idle for internal admission; the UI sees logical activity.
    if team_active {
        if !agents.contains_key(&task.id) {
            task.status = "waiting".into();
        }
        task.task_stage = "in_progress".into();
        return task;
    }
    // A mirror runs on its host; its events keep the status. A cloud run keeps going on its
    // machine until `cloud_agents::resume` re-attaches and finishes it.
    if matches!(task.status.as_str(), "running" | "waiting") && !agents.contains_key(&task.id) {
        let mut confirmed_stale = false;
        let result = store.in_transaction_immediate(|| {
            if store.local_recovery_status(&task.id)?.is_some_and(|s| matches!(s.as_str(), "running" | "waiting")) {
                confirmed_stale = true;
                store.finish_task_turn(&task.id, false, true)?;
                store.finish_subagents(&task.id, "stopped")?;
            }
            Ok(())
        });
        if let Err(error) = result {
            static WARN: std::sync::Once = std::sync::Once::new();
            WARN.call_once(|| eprintln!("Could not reconcile interrupted task: {error}"));
        }
        // Confirmed local work has stopped even if saving its status must wait for the next read.
        if !confirmed_stale {
            return task;
        }
        task.status = "interrupted".into();
        task.task_stage = "in_progress".into();
        task.completed_at = None;
    }
    task
}

#[cfg(test)]
mod task_agent_tests {
    use super::*;

    #[test]
    fn stale_listing_never_settles_an_unreadable_or_live_external_route() {
        for (team, cloud) in [
            (Some("{}"), None),
            (Some("not json"), None),
            (None, Some("not json")),
            (None, Some(r#"{"runId":"live"}"#)),
        ] {
            let store = Store::open(std::path::Path::new(":memory:")).unwrap();
            let project = store.add_project(&std::env::temp_dir()).unwrap();
            let task = store.create_session(&project.id, "claude", "default", "ask").unwrap();
            store.begin_task_turn(&task.id, "Recover safely").unwrap();
            let listed = store.session(&task.id).unwrap();
            if let Some(snapshot) = team {
                store.db.execute(
                    "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
                    [task.id.as_str(), snapshot],
                ).unwrap();
            }
            if let Some(snapshot) = cloud {
                let write = || store.db.execute("UPDATE sessions SET cloud=?2 WHERE id=?1",
                    [task.id.as_str(), snapshot]);
                if snapshot == "not json" {
                    // Fresh databases reject malformed JSON. Simulate a damaged legacy row
                    // only in this isolated test, then restore normal constraint enforcement.
                    assert!(write().is_err(), "the production JSON constraint rejects malformed cloud data");
                    store.db.execute_batch("PRAGMA ignore_check_constraints=ON;").unwrap();
                    let injected = write();
                    store.db.execute_batch("PRAGMA ignore_check_constraints=OFF;").unwrap();
                    injected.unwrap();
                    assert!(write().is_err(), "the JSON constraint is active again");
                } else {
                    write().unwrap();
                }
            }
            let recovered = reconcile_inactive_task(&store, &HashMap::new(), listed);
            assert_eq!(recovered.status, "running", "{team:?} {cloud:?}");
            let status: String = store.db.query_row("SELECT status FROM sessions WHERE id=?1",
                [&task.id], |row| row.get(0)).unwrap();
            assert_eq!(status, "running");
        }
    }


    #[test]
    fn a_listing_reads_a_teams_status_alone_and_survives_a_corrupt_row() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store.create_session(&project.id, "codex", "default", "ask").unwrap();
        let listed = |content: &str| {
            store.db.execute("INSERT INTO architect_teams(session_id,content) VALUES(?1,?2) ON CONFLICT(session_id) DO UPDATE SET content=excluded.content", rusqlite::params![task.id, content]).unwrap();
            reconcile_inactive_task(&store, &HashMap::new(), store.session(&task.id).unwrap()).status
        };
        // Nothing but the status: a full parse of this row would fail.
        assert_eq!(listed(r#"{"status":"waiting"}"#), "waiting");
        assert_eq!(listed(r#"{"status":"paused"}"#), "idle");
        assert_eq!(listed("not json"), "idle");
    }

    #[test]
    fn a_listing_reads_every_working_team_once_with_the_same_answer_as_each_task() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let contents = [Some(r#"{"status":"running"}"#), Some(r#"{"status":"waiting"}"#), Some(r#"{status:'waiting'}"#), Some(r#"{"status":"paused"}"#), Some("not json"), None];
        let tasks = contents.map(|content| {
            let task = store.create_session(&project.id, "codex", "default", "ask").unwrap();
            if let Some(content) = content {
                store.db.execute("INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)", rusqlite::params![task.id, content]).unwrap();
            }
            task.id
        });
        let leads = architect::active_team_session_ids(&store).unwrap();
        assert_eq!(leads, tasks[..3].iter().cloned().collect::<HashSet<_>>());
        for id in &tasks {
            let one = reconcile_inactive_task(&store, &HashMap::new(), store.session(id).unwrap());
            let batched = reconcile_inactive_task_with_active(&store, &HashMap::new(), Some(&leads), store.session(id).unwrap());
            assert_eq!((one.status, one.task_stage), (batched.status, batched.task_stage));
        }
    }

    #[test]
    fn account_switch_notes_preserve_the_marker_and_body_in_message_pages() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store.create_session(&project.id, "claude", "sonnet", "ask").unwrap();
        let assistant = Mutex::new("Checking the project.".to_string());
        let body = "Account switched\nThe default Claude account reached its usage limit, so this task continues on “Backup”.";
        let mut switch = event(&task.id, "note", body);
        switch.data = Some(serde_json::json!({"accountPool": {"connectionId": "b"}}));
        save_agent_activity(&store, &assistant, &mut switch, None).unwrap();
        let mut ordinary = event(&task.id, "note", "Waiting for a background task.");
        save_agent_activity(&store, &assistant, &mut ordinary, None).unwrap();
        let page = store.message_page(&task.id, None).unwrap();
        let rows: Vec<_> = page.messages.iter().map(|message| (message.role.as_str(), message.content.as_str())).collect();
        assert_eq!(rows, [
            ("assistant", "Checking the project."),
            ("system", body),
            ("system", "Waiting for a background task."),
        ]);
        assert!(!page.has_older);
        assert!(assistant.lock().unwrap().is_empty());
        assert_eq!(switch.kind, "note");
        assert_eq!(switch.text, body);
        assert_eq!(switch.data.unwrap()["accountPool"]["connectionId"], "b");
    }

    #[test]
    fn assistant_boundaries_preserve_separate_commentary_and_final_rows_without_tools() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store
            .create_session(&project.id, "codex", "default", "ask")
            .unwrap();
        store.begin_task_turn(&task.id, "Build a game").unwrap();
        let assistant = Mutex::new(String::new());
        let mut boundary = event(&task.id, "message_start", "");
        boundary.data = Some(serde_json::json!({"messageId": "commentary", "phase": "commentary"}));
        save_agent_activity(&store, &assistant, &mut boundary, None).unwrap();
        assistant.lock().unwrap().push_str("I’ll build it ");
        assistant.lock().unwrap().push_str("with a timer.");
        // Deltas stay in memory until a real message boundary; the first
        // response is durable before the final response begins streaming.
        assert_eq!(store.messages(&task.id, None).unwrap().len(), 1);
        boundary.data = Some(serde_json::json!({"messageId": "final", "phase": "final_answer"}));
        save_agent_activity(&store, &assistant, &mut boundary, None).unwrap();
        assert_eq!(
            store.messages(&task.id, None).unwrap()[1].content,
            "I’ll build it with a timer."
        );
        assistant.lock().unwrap().push_str("The game is ready.");
        flush_assistant(&store, &task.id, &assistant).unwrap();
        flush_assistant(&store, &task.id, &assistant).unwrap();
        let messages = store.messages(&task.id, None).unwrap();
        assert_eq!(
            messages
                .iter()
                .map(|message| message.role.as_str())
                .collect::<Vec<_>>(),
            ["user", "assistant", "assistant"]
        );
        assert_eq!(messages[2].content, "The game is ready.");
        assert!(messages[1].id < messages[2].id);
    }

    #[test]
    fn boundaries_after_tools_do_not_add_empty_or_duplicate_assistant_rows() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store
            .create_session(&project.id, "claude", "sonnet", "ask")
            .unwrap();
        let assistant = Mutex::new("Checking the project.".to_string());
        let mut tool = event(&task.id, "tool", "Read");
        tool.tool = Some(providers::ToolActivity {
            id: "run:read".into(),
            name: "Read".into(),
            status: "completed".into(),
            input: "README.md".into(),
            output: "Project details".into(),
            write_paths: None,
            exit_code: None,
        });
        save_agent_activity(&store, &assistant, &mut tool, None).unwrap();
        let mut boundary = event(&task.id, "message_start", "");
        save_agent_activity(&store, &assistant, &mut boundary, None).unwrap();
        save_agent_activity(&store, &assistant, &mut boundary, None).unwrap();
        assistant
            .lock()
            .unwrap()
            .push_str("This is a game project.");
        flush_assistant(&store, &task.id, &assistant).unwrap();
        let messages = store.messages(&task.id, None).unwrap();
        assert_eq!(
            messages
                .iter()
                .map(|message| message.role.as_str())
                .collect::<Vec<_>>(),
            ["assistant", "tool", "assistant"]
        );
        assert_eq!(messages[0].content, "Checking the project.");
        assert_eq!(messages[2].content, "This is a game project.");
    }

    #[test]
    fn failed_boundary_write_keeps_response_buffer_until_a_successful_retry() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store
            .create_session(&project.id, "codex", "default", "ask")
            .unwrap();
        let assistant = Mutex::new("Preserve this response.".to_string());
        store.db.execute_batch("CREATE TRIGGER reject_response BEFORE INSERT ON messages WHEN NEW.role='assistant' BEGIN SELECT RAISE(ABORT,'injected storage failure'); END;").unwrap();
        let mut boundary = event(&task.id, "message_start", "");
        assert!(save_agent_activity(&store, &assistant, &mut boundary, None).is_err());
        assert_eq!(*assistant.lock().unwrap(), "Preserve this response.");
        assert!(store.messages(&task.id, None).unwrap().is_empty());
        store
            .db
            .execute_batch("DROP TRIGGER reject_response;")
            .unwrap();
        save_agent_activity(&store, &assistant, &mut boundary, None).unwrap();
        assert!(assistant.lock().unwrap().is_empty());
        flush_assistant(&store, &task.id, &assistant).unwrap();
        assert_eq!(store.messages(&task.id, None).unwrap().len(), 1);
    }

    #[test]
    fn late_tool_updates_do_not_split_an_assistant_response_that_is_still_streaming() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store
            .create_session(&project.id, "codex", "default", "ask")
            .unwrap();
        let assistant = Mutex::new("I’ll inspect the files.".to_string());
        let mut tool = event(&task.id, "tool", "Read");
        tool.tool = Some(providers::ToolActivity {
            id: "run:read".into(),
            name: "Read".into(),
            status: "running".into(),
            input: "README.md".into(),
            output: String::new(),
            write_paths: None,
            exit_code: None,
        });
        save_agent_activity(&store, &assistant, &mut tool, None).unwrap();
        let mut boundary = event(&task.id, "message_start", "");
        save_agent_activity(&store, &assistant, &mut boundary, None).unwrap();
        assistant.lock().unwrap().push_str("The project has ");
        tool.tool.as_mut().unwrap().output = "Partial file content".into();
        save_agent_activity(&store, &assistant, &mut tool, None).unwrap();
        assistant.lock().unwrap().push_str("a simple structure ");
        tool.tool.as_mut().unwrap().status = "completed".into();
        tool.tool.as_mut().unwrap().output = "Complete file content".into();
        save_agent_activity(&store, &assistant, &mut tool, None).unwrap();
        assert_eq!(store.messages(&task.id, None).unwrap().len(), 2);
        assistant.lock().unwrap().push_str("and is ready to build.");
        flush_assistant(&store, &task.id, &assistant).unwrap();
        let messages = store.messages(&task.id, None).unwrap();
        assert_eq!(
            messages
                .iter()
                .map(|message| message.role.as_str())
                .collect::<Vec<_>>(),
            ["assistant", "tool", "assistant"]
        );
        assert_eq!(
            messages[2].content,
            "The project has a simple structure and is ready to build."
        );
        assert!(messages[1].content.contains("Complete file content"));
    }

    #[test]
    fn stop_is_recorded_even_when_provider_returns_success_or_has_closed_its_input() {
        let (input, mut receiver) = unbounded_channel();
        let stopped = Arc::new(AtomicBool::new(false));
        let agent = RunningAgent::new(input, stopped.clone());
        agent
            .send(RunInput::Approval {
                request_id: "test".into(),
                approved: true,
            })
            .unwrap();
        assert!(!stopped.load(Ordering::SeqCst));
        assert!(receiver.try_recv().is_ok());
        agent.send(RunInput::Stop).unwrap();
        assert!(stopped.load(Ordering::SeqCst));
        stopped.store(false, Ordering::SeqCst);
        drop(receiver);
        assert!(agent.send(RunInput::Stop).is_err());
        assert!(stopped.load(Ordering::SeqCst));
    }

    #[test]
    fn stale_running_status_recovers_after_completion_write_failure_without_hiding_live_runs() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store
            .create_session(&project.id, "claude", "sonnet", "ask")
            .unwrap();
        store.begin_task_turn(&task.id, "Build a game").unwrap();
        let (input, _receiver) = unbounded_channel();
        let mut agents = HashMap::new();
        agents.insert(
            task.id.clone(),
            RunningAgent::new(input, Arc::new(AtomicBool::new(false))),
        );
        let live = reconcile_inactive_task(&store, &agents, store.session(&task.id).unwrap());
        assert_eq!(live.status, "running");
        store.db.execute_batch("CREATE TRIGGER reject_completion BEFORE UPDATE ON sessions BEGIN SELECT RAISE(ABORT,'injected storage failure'); END;").unwrap();
        assert!(store.finish_task_turn(&task.id, true, false).is_err());
        agents.clear();
        let visible = reconcile_inactive_task(&store, &agents, store.session(&task.id).unwrap());
        assert_eq!(visible.status, "interrupted");
        assert_eq!(visible.task_stage, "in_progress");
        assert_eq!(store.session(&task.id).unwrap().status, "running");
        store
            .db
            .execute_batch("DROP TRIGGER reject_completion;")
            .unwrap();
        let recovered = reconcile_inactive_task(&store, &agents, store.session(&task.id).unwrap());
        assert_eq!(recovered.status, "interrupted");
        assert_eq!(store.session(&task.id).unwrap().status, "interrupted");
        store.begin_task_turn(&task.id, "Retry").unwrap();
        assert_eq!(store.session(&task.id).unwrap().status, "running");
    }
}
struct AppState {
    store: Arc<Mutex<Store>>,
    agents: Agents,
    terminals: terminal::Terminals,
    shutdown: AtomicU8,
}
impl AppState {
    fn root(&self, project_id: &str, session_id: Option<&str>) -> Result<PathBuf> {
        self.store
            .lock()
            .map_err(|e| e.to_string())?
            .workspace_root(project_id, session_id)
    }
}

/// Shared command-boundary logic. The exported Tauri commands and their
/// regressions use these functions so no caller-supplied label can bypass the
/// bearer capability check.
fn superagent_council_task_request_for_client(
    store: &storage::Store,
    ticket_id: &str,
    task_client_capability: &str,
) -> Result<Option<superagent::council_adapter::CouncilObservation>> {
    let task_client = superagent::authorize_task_client_capability(
        store,
        ticket_id,
        task_client_capability,
    )?;
    superagent::council_adapter::request_task_review(store, &task_client)
}

fn superagent_council_evidence_read_for_client(
    store: &storage::Store,
    ticket_id: &str,
    task_client_capability: &str,
    request_id: &str,
    evidence_ref: &str,
) -> Result<serde_json::Value> {
    let task_client = superagent::authorize_task_client_capability(
        store,
        ticket_id,
        task_client_capability,
    )?;
    superagent::council_adapter::read_task_evidence(
        store,
        &task_client,
        request_id,
        evidence_ref,
    )
}

/// Request the existing Council result for a finished native task. A random,
/// assignment-bound bearer capability is checked here before creating a task
/// client context; caller labels and ticket IDs alone never authenticate.
#[tauri::command]
async fn superagent_council_task_request(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    ticket_id: String,
    task_client_capability: String,
) -> Result<Option<superagent::council_adapter::CouncilObservation>> {
    if window.label() != "main" {
        return Err("Council task requests require the main window.".into());
    }
    let store = state.store.lock().map_err(|e| e.to_string())?;
    superagent_council_task_request_for_client(
        &store,
        &ticket_id,
        &task_client_capability,
    )
}

/// Resolve one opaque evidence reference from the current approved Council
/// receipt. The adapter revalidates the task and mandate on every read.
#[tauri::command]
async fn superagent_council_evidence_read(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    ticket_id: String,
    task_client_capability: String,
    request_id: String,
    evidence_ref: String,
) -> Result<serde_json::Value> {
    if window.label() != "main" {
        return Err("Council evidence reads require the main window.".into());
    }
    let store = state.store.lock().map_err(|e| e.to_string())?;
    superagent_council_evidence_read_for_client(
        &store,
        &ticket_id,
        &task_client_capability,
        &request_id,
        &evidence_ref,
    )
}

/// Fixed instructions for every task turn: sidebar titles, the run script, change tracking.
/// Projectless chats have nothing to run, so they skip the run script. Managed team workers
/// report to their lead, not the user: no titles (they never get a title run), run script,
/// rich questions or generative UI.
fn app_instructions(chat: bool, worker: bool) -> String {
    if worker {
        return [turn_changes::instruction(), TURN_ENDS].concat();
    }
    let run = if chat { "" } else { run_script::INSTRUCTIONS };
    [session_titles::GUIDANCE, run, turn_changes::instruction(), TURN_ENDS, RICH_QUESTIONS, GENERATIVE_UI, VISUAL_PROGRESS].concat()
}

/// The largest prompt, steer or task description PandaCode accepts: large enough for long
/// objectives and assignments, small enough that one message can't exhaust a harness pipe.
pub(crate) const MESSAGE_LIMIT: usize = 16 * 1024 * 1024;
/// PandaCode closes the harness when a turn ends, so background waits never come back.
/// Claude Code's background agents are the exception: the run stays open until they hand back.
const TURN_ENDS: &str = "\n\nYour turn ends when you reply, and PandaCode then closes this session's process: background commands, monitors and harness wakeups started in this turn never report back (pandacode_schedule_wakeup, when listed, does: it wakes this thread later). Background Agent subagents in Claude Code are different: they do report back, because the run stays open until they finish. On any other harness, a subagent still running when you reply is stopped and its report is lost: wait for every subagent you started (Codex: its wait tool) before you reply. Wait for long-running commands in the foreground (or poll them) before you reply.";

/// Questions to the user render rich Markdown in PandaCode; agents only use it if told.
const RICH_QUESTIONS: &str = "\n\nQuestions you ask through the request_user_input tool, where available, render Markdown in PandaCode: use links, images by workspace path (![alt](relative/path.png)), ```chart blocks with JSON {\"type\":\"bar\"|\"line\"|\"pie\",\"title\",\"labels\":[…],\"series\":[{\"name\",\"values\":[…]}]}, ```svg drawings, or static ```html views when a visual helps the user decide. Remote images show as links; scripts never run.";

/// Replies may carry generative UI blocks that PandaCode draws in the thread.
const GENERATIVE_UI: &str = "\n\nGenerative UI: when a visual beats prose, a reply may include a ```ui block holding JSON {\"type\":…}; ```chart, ```svg and ```html work too. Types (fields): callout(tone info|success|warning|danger|note,title,body), card(title,body,footer,actions,children), stats(items[{label,value,delta,hint,spark[]}]), table(title,columns[],rows[[…]]), chart(chart bar|line|pie|area|sparkline,title,labels,series[{name,values}]), progress(label,value,max), plan|steps|timeline(title,summary,items[{title,detail,status done|active|pending|error|skipped,time}],actions), checklist(items[{text,done}]), tabs|accordion(items[{label,body,children}]), tree(paths[] or items[{name,status,children}]), diff(file,diff), code(file,language,code), terminal(command,output,exitCode), compare(items[{title,pros,cons,verdict}]), gallery(images[{path,caption}]), actions(buttons[{label,prompt,tone}]), chips|followups(options[{label,prompt}]), or inline :codex-followup[Label]{prompt=\"…\"}, form(title,fields[{name,label,type text|textarea|number|select|checkbox,options}],submit,prompt with {name}), stack|grid(columns,children), custom(html,css,state; data-ui-toggle=\"#id\", data-ui-tab/data-ui-panel, data-ui-set=\"k=v\", data-ui-bind=\"k\", data-ui-prompt). Bodies are Markdown. Buttons and forms only put a prompt in the user's composer; nothing runs, and remote URLs are not loaded. ```mermaid shows as labelled source. For a page that needs scripts, write an HTML file and open it with pandacode_preview_file.";

/// Agents building a GUI post one annotated screenshot per iteration to the progress timeline.
const VISUAL_PROGRESS: &str = "\n\nVisual progress: only when your work has a graphical interface you can actually capture (a web page, desktop or mobile app, simulator, VM screen or design artboard), after each meaningful visual iteration save a screenshot of only that app's own window or page (a headless browser screenshot, a simulator or VM screenshot tool, or `screencapture -l<windowid>` on macOS; never the whole screen or other windows) under .pandacode/progress-shots/, call pandacode_progress_snapshot with a short title, an optional note and a few annotations pointing at what changed, then delete the file, since the image is copied. Before a UI exists you may post an svg idea sketch instead. Post at most one per iteration, and skip this entirely for CLIs, libraries, backend or docs work, or when no such screenshot can be taken.";

/// Harnesses without a system prompt hear the app instructions again every few turns.
const INSTRUCTION_REMINDER_EVERY: i64 = 8;
fn reminder_turn(turns: i64) -> bool {
    turns > 0 && turns % INSTRUCTION_REMINDER_EVERY == 1
}

#[cfg(test)]
mod instruction_tests {
    use super::*;

    #[test]
    fn harnesses_without_a_system_prompt_are_reminded_every_eighth_turn() {
        let reminded: Vec<i64> = (1..=20).filter(|turn| reminder_turn(*turn)).collect();
        assert_eq!(reminded, [1, 9, 17]);
        assert!(!reminder_turn(0));
        let text = app_instructions(false, false);
        for part in ["Sidebar titles:", "Run and preview workflow:", "File change tracking:", "Questions you ask through the request_user_input tool", "Your turn ends when you reply", "Generative UI:", "Visual progress:"] {
            assert!(text.contains(part), "{part}");
        }
        assert!(text.contains("wait for every subagent you started"), "a harness whose turn end closes its subagents waits for them");
        let chat = app_instructions(true, false);
        assert!(!chat.contains("Run and preview workflow:") && chat.contains("Sidebar titles:") && chat.contains("Visual progress:"));
    }

    #[test]
    fn team_workers_get_only_change_tracking_and_turn_end() {
        let lead = app_instructions(false, false);
        let worker = app_instructions(false, true);
        assert_eq!(lead, [session_titles::GUIDANCE, run_script::INSTRUCTIONS, turn_changes::instruction(), TURN_ENDS, RICH_QUESTIONS, GENERATIVE_UI, VISUAL_PROGRESS].concat());
        assert_eq!(worker, [turn_changes::instruction(), TURN_ENDS].concat());
        assert!(worker.contains("File change tracking:") && worker.contains("Your turn ends when you reply"));
        for gone in ["Sidebar titles:", "Run and preview workflow:", "Generative UI:", "request_user_input"] {
            assert!(!worker.contains(gone), "{gone}");
        }
        eprintln!("app instructions: lead {} B, worker {} B", lead.len(), worker.len());
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command(rename = "delete_session")]
async fn delete_session_with_attachment_cleanup(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    session_id: String,
) -> Result<task_deletion::DeletedSessions> {
    let deleted = task_deletion::delete_session(app.clone(), window, session_id).await?;
    for sid in &deleted.deleted_session_ids { cloud::colab::activity::forget_session(sid); }
    match app.path().app_data_dir() {
        Ok(data_dir) => {
            let sessions = deleted.deleted_session_ids.clone();
            if let Err(error) = crate::blocking(move || {
                for sid in sessions {
                    let path = data_dir.join("attachments").join(sid);
                    if let Err(error) = std::fs::remove_dir_all(path) {
                        if error.kind() != std::io::ErrorKind::NotFound {
                            eprintln!("PandaCode: could not remove deleted task attachments: {error}");
                        }
                    }
                }
                Ok(())
            }).await {
                eprintln!("PandaCode: could not clean up deleted task attachments: {error}");
            }
        }
        Err(error) => eprintln!("PandaCode: could not locate deleted task attachments: {error}"),
    }
    Ok(deleted)
}

#[tauri::command]
async fn list_projects(state: State<'_, AppState>) -> Result<Vec<storage::ListedProject>> {
    state.store.lock().map_err(|e| e.to_string())?.listed_projects()
}
#[tauri::command]
async fn add_project(state: State<'_, AppState>, path: String) -> Result<Project> {
    let project = state
        .store
        .lock()
        .map_err(|e| e.to_string())?
        .add_project(&PathBuf::from(path));
    skill_manager::projects_changed();
    project
}
#[tauri::command]
async fn remove_project(state: State<'_, AppState>, project_id: String) -> Result<()> {
    let agents = state.agents.lock().map_err(|e| e.to_string())?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    for session_id in agents.keys() {
        if store.session(session_id)?.project_id == project_id {
            return Err("Stop this project's agents first.".into());
        }
    }
    let removed = remove_project_with_team_check(&store, &project_id);
    skill_manager::projects_changed();
    removed
}
pub(crate) fn remove_project_with_team_check(store: &Store, project_id: &str) -> Result<()> {
    store.in_transaction_immediate(|| {
        // Check the saved snapshots before cascading deletion, even if tracker rows are missing.
        store.check_project_teams_for_removal(project_id)?;
        store.remove_project(project_id)
    })
}

#[cfg(test)]
mod project_removal_tests {
    use super::*;

    fn assert_removal_rejects_untracked_team(snapshot: &str, expected: &str) {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        assert!(store.team_meta_usable());
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        store.db.execute(
            "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
            [session.id.as_str(), snapshot],
        ).unwrap();
        assert_eq!(store.db.execute("DELETE FROM architect_team_meta", []).unwrap(), 1);

        assert_eq!(remove_project_with_team_check(&store, &project.id), Err(expected.into()));
        assert!(store.project(&project.id).is_ok());
        let content: String = store.db.query_row(
            "SELECT content FROM architect_teams WHERE session_id=?1",
            [&session.id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(content, snapshot);
    }

    #[test]
    fn project_removal_rejects_untracked_running_team() {
        assert_removal_rejects_untracked_team(
            r#"{"status":"running"}"#,
            "Stop this project's architect teams first.",
        );
    }

    #[test]
    fn project_removal_rejects_untracked_json5_team() {
        assert_removal_rejects_untracked_team(
            "{status:'running',}",
            "Stop this project's architect teams first.",
        );
    }

    #[test]
    fn project_removal_allows_completed_json5_team_snapshots() {
        use crate::storage::{id, SCHEMA_VERSION};

        for version in [SCHEMA_VERSION, SCHEMA_VERSION + 1] {
            let path = std::env::temp_dir().join(format!("pandacode-project-removal-{}.db", id()));
            let store = Store::open(&path).unwrap();
            let project = store.add_project(&std::env::temp_dir()).unwrap();
            let session = store.create_session(&project.id, "claude", "default", "ask").unwrap();
            store.db.execute(
                "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
                [session.id.as_str(), "{status:'completed',}"],
            ).unwrap();
            store.db.pragma_update(None, "user_version", version).unwrap();
            drop(store);

            let store = Store::open(&path).unwrap();
            assert_eq!(store.team_meta_usable(), version == SCHEMA_VERSION);
            let result = remove_project_with_team_check(&store, &project.id);
            let project_preserved = store.project(&project.id).is_ok();
            drop(store);
            std::fs::remove_file(path).unwrap();
            assert_eq!(
                result,
                Ok(()),
                "schema v{version}",
            );
            assert!(!project_preserved, "schema v{version}");
        }
    }

    #[test]
    fn project_removal_guards_active_and_malformed_team_snapshots() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        let save_snapshot = |content: &str| {
            store.db.execute(
                "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)
                 ON CONFLICT(session_id) DO UPDATE SET content=excluded.content",
                [session.id.as_str(), content],
            ).unwrap();
        };
        for snapshot in [r#"{"status":"running"}"#, "{status:'waiting',}"] {
            save_snapshot(snapshot);
            assert_eq!(
                remove_project_with_team_check(&store, &project.id),
                Err("Stop this project's architect teams first.".into()),
            );
        }

        let malformed = r#"{"status":"completed""#;
        save_snapshot(malformed);
        assert!(remove_project_with_team_check(&store, &project.id).unwrap_err().contains("malformed JSON"));
        assert!(store.project(&project.id).is_ok());
        assert!(store.session(&session.id).is_ok());
        let content: String = store.db.query_row(
            "SELECT content FROM architect_teams WHERE session_id=?1",
            [&session.id],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(content, malformed);

        save_snapshot(r#"{"status":"completed"}"#);
        remove_project_with_team_check(&store, &project.id).unwrap();
        assert!(store.project(&project.id).is_err());
        assert!(store.session(&session.id).is_err());
        assert!(!store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM architect_teams WHERE session_id=?1)",
            [&session.id],
            |row| row.get::<_, bool>(0),
        ).unwrap());
    }

    #[test]
    fn project_removal_refuses_unreadable_status_without_touching_rows() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        for snapshot in [r#"{}"#, r#"{"status":7}"#, r#"{"status":null}"#, r#"{"status":"future"}"#] {
            store.db.execute(
                "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)
                 ON CONFLICT(session_id) DO UPDATE SET content=excluded.content",
                [session.id.as_str(), snapshot],
            ).unwrap();
            assert_eq!(remove_project_with_team_check(&store, &project.id),
                Err("Cannot remove this project: a saved architect team has an unreadable status.".into()));
            assert!(store.project(&project.id).is_ok());
            assert!(store.session(&session.id).is_ok());
            let saved: String = store.db.query_row(
                "SELECT content FROM architect_teams WHERE session_id=?1",
                [&session.id], |row| row.get(0),
            ).unwrap();
            assert_eq!(saved, snapshot);
        }
    }

}

#[tauri::command]
async fn relink_project(state: State<'_, AppState>, project_id: String, path: String) -> Result<Project> {
    let (project, worktrees) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let updated = store.in_transaction_immediate(|| {
            let worktrees = store.project_worktrees(&project_id)?;
            let project = store.relink_project(&project_id, &PathBuf::from(path))?;
            Ok((project, worktrees))
        })?;
        skill_manager::projects_changed();
        updated
    };
    // Task worktrees stay where they are, but their `.git` files still name the old folder:
    // `git worktree repair` from the moved checkout points them back. Best effort, since a
    // folder that is not a Git repository has no worktrees to repair.
    if !worktrees.is_empty() {
        let root = PathBuf::from(&project.path);
        if let Err(error) = tauri::async_runtime::spawn_blocking(move || {
            let args: Vec<&str> = ["worktree", "repair"].into_iter().chain(worktrees.iter().map(String::as_str)).collect();
            workspace::run_git_bounded(&root, &args, 64 * 1024, false, std::time::Duration::from_secs(30))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.and_then(|out| if out.status.success() { Ok(()) } else { Err(format!("git exited with {}", out.status)) }))
        {
            eprintln!("relink_project: worktree repair failed: {error}");
        }
    }
    Ok(project)
}
#[tauri::command]
async fn list_sessions(state: State<'_, AppState>) -> Result<Vec<Session>> {
    listed_sessions_with(&state, Store::display_sessions)
}
/// The ids among `ids` with no task row at all (launch restore drops their saved drafts).
/// Store lock alone, on the blocking pool.
#[tauri::command]
async fn sessions_missing(state: State<'_, AppState>, ids: Vec<String>) -> Result<Vec<String>> {
    let store = state.store.clone();
    blocking(move || store.lock().map_err(|e| e.to_string())?.missing_sessions(&ids)).await
}
/// The native tray does not carry damage markers in its wire rows: keep its strict read.
pub(crate) fn listed_sessions(state: &AppState) -> Result<Vec<Session>> {
    listed_sessions_with(state, Store::sessions)
}

fn listed_sessions_with(
    state: &AppState,
    read: impl FnOnce(&Store) -> Result<Vec<Session>>,
) -> Result<Vec<Session>> {
    let agents = registry_locks::lock_agents(&state.agents).map_err(|e| e.to_string())?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    let tasks = read(&store)?;
    Ok(reconcile_listed(&store, &agents, tasks))
}
#[tauri::command]
async fn set_resume_at_reset(state: State<'_, AppState>, session_id: String, enabled: bool) -> Result<Session> {
    state.store.lock().map_err(|e| e.to_string())?.set_resume_at_reset(&session_id, enabled)
}
#[tauri::command]
async fn clear_usage_limit(app: tauri::AppHandle, state: State<'_, AppState>, session_id: String) -> Result<()> {
    state.store.lock().map_err(|e| e.to_string())?.clear_limited(&session_id)?;
    // A team held on this limit goes now, not at the next watchdog tick.
    architect::wake(app);
    Ok(())
}
#[tauri::command]
async fn prompt_activity(state: State<'_, AppState>) -> Result<Vec<(i64, String, u64)>> {
    let since = storage::now() - 366 * 86_400_000;
    state.store.lock().map_err(|e| e.to_string())?.prompt_activity(since)
}
#[tauri::command]
async fn pin_session(app: tauri::AppHandle, state: State<'_, AppState>, session_id: String, pinned: bool) -> Result<Session> {
    let task = state.store.lock().map_err(|e| e.to_string())?.pin_session(&session_id, pinned)?;
    let _ = app.emit("sessions-changed", ());
    Ok(task)
}
#[tauri::command]
async fn dismiss_error_messages(state: State<'_, AppState>, session_id: String, ids: Vec<i64>) -> Result<usize> {
    let store = state.store.clone();
    blocking(move || store.lock().map_err(|e| e.to_string())?.dismiss_error_messages(&session_id, &ids)).await
}
#[tauri::command]
async fn reorder_sessions(app: tauri::AppHandle, state: State<'_, AppState>, session_ids: Vec<String>) -> Result<Vec<Session>> {
    let store = state.store.clone();
    let tasks = blocking(move || store.lock().map_err(|e| e.to_string())?.reorder_sessions(&session_ids)).await?;
    let _ = app.emit("sessions-changed", ());
    Ok(tasks)
}
#[tauri::command]
async fn get_task(state: State<'_, AppState>, session_id: String) -> Result<Session> {
    let agents = registry_locks::lock_agents(&state.agents).map_err(|e| e.to_string())?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    Ok(reconcile_inactive_task(
        &store,
        &agents,
        store.display_session(&session_id)?,
    ))
}
#[tauri::command]
async fn configure_window_appearance(
    window: tauri::Webview,
    reduced_transparency: bool,
    increased_contrast: bool,
    dark_mode: Option<bool>,
    solid_surfaces: Option<bool>,
) -> Result<appearance::Appearance> {
    // Settings → Solid surfaces, kept natively so the next launch starts solid (#556).
    if let Some(enabled) = solid_surfaces {
        if let Err(error) = appearance::store_solid(enabled) {
            eprintln!("Could not store Solid surfaces: {error}");
        }
        #[cfg(target_os = "macos")]
        app_menu::sync_solid(window.app_handle(), enabled);
    }
    appearance::configure(
        window,
        reduced_transparency,
        increased_contrast,
        dark_mode.unwrap_or(true),
    )
    .await
}
// Each argument is a field of the `create_session` IPC call.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn create_session(
    state: State<'_, AppState>,
    project_id: String,
    provider: String,
    model: String,
    mode: Option<String>,
    draft: Option<bool>,
    team: Option<bool>,
    main_session_id: Option<String>,
) -> Result<Session> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    // A /btw side thread names its main thread, so a team worker's full access stays out of it.
    let mode = architect::side_thread_mode(&store, main_session_id.as_deref(), mode)?;
    // `team: false` (a /btw side thread) skips the saved default team.
    let create = if team.unwrap_or(true) {
        architect::profiles::create_user_task
    } else {
        architect::profiles::create_task_without_team
    };
    let task = create(&store, &project_id, &provider, &model, mode.as_deref(), None)?;
    if draft.unwrap_or(false) {
        store.mark_draft(&task.id)
    } else {
        Ok(task)
    }
}
/// Deletes a New task draft that was left before its first prompt. A task
/// that has since saved a prompt, or never was a draft, is left untouched.
#[tauri::command]
async fn discard_draft(app: tauri::AppHandle, window: tauri::WebviewWindow, session_id: String) -> Result<bool> {
    if window.label() != "main" {
        return Err("Only the main window can discard new tasks.".into());
    }
    blocking(move || {
        let state = app.state::<AppState>();
        if !state.store.lock().map_err(|e| e.to_string())?.is_empty_draft(&session_id)? {
            return Ok(false);
        }
        task_deletion::delete_state(&state, &session_id)?;
        Ok(true)
    })
    .await
}
#[tauri::command]
async fn create_board_task(
    state: State<'_, AppState>,
    project_id: String,
    provider: String,
    model: String,
    mode: Option<String>,
    title: String,
    description: String,
) -> Result<Session> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    architect::profiles::create_user_task(
        &store,
        &project_id,
        &provider,
        &model,
        mode.as_deref(),
        Some((&title, &description)),
    )
}
#[tauri::command]
async fn update_task_details(
    state: State<'_, AppState>,
    session_id: String,
    title: String,
    description: String,
) -> Result<Session> {
    let agents = state.agents.lock().map_err(|e| e.to_string())?;
    if agents.contains_key(&session_id) {
        return Err("Stop the agent before editing its task details.".into());
    }
    state
        .store
        .lock()
        .map_err(|e| e.to_string())?
        .update_task_details(&session_id, &title, &description)
}
#[tauri::command]
async fn set_task_stage(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    stage: String,
    automatic: Option<bool>,
) -> Result<Session> {
    let task = {
        let agents = state.agents.lock().map_err(|e| e.to_string())?;
        if agents.contains_key(&session_id) {
            return Err("Stop the agent before changing its task stage.".into());
        }
        let store = state.store.lock().map_err(|e| e.to_string())?;
        // A merged pull request is not a SuperAgent ticket approval. Keep the native
        // assignment lifecycle authoritative, including detached or settled assignments.
        if automatic.unwrap_or(false) && superagent::read_only_policy(&store, &session_id)?.is_some() {
            return Err("Use the SuperAgent controls to settle this task.".into());
        }
        store.set_task_stage(&session_id, &stage)?
    };
    // Reopened: machine threads that settled meanwhile are reported now.
    remote::orchestrate::retry(&app, &session_id);
    Ok(task)
}
#[tauri::command]
async fn configure_session(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    provider: String,
    model: String,
    project_id: Option<String>,
) -> Result<Session> {
    if project_id.is_none() {
        remote::catalog::check_mirror(&app, &state, &session_id, &provider, &model)?;
        remote::route(&app, &state, &session_id, "task.configure", serde_json::json!({"provider": provider, "model": model})).await?;
    }
    let agents = state.agents.lock().map_err(|e| e.to_string())?;
    if agents.contains_key(&session_id) {
        return Err("Stop the agent before changing its project, provider, or model.".into());
    }
    state.store.lock().map_err(|e| e.to_string())?.configure(
        &session_id,
        &provider,
        &model,
        project_id.as_deref(),
    )
}
#[tauri::command]
async fn set_reasoning_effort(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    reasoning_effort: Option<String>,
) -> Result<Session> {
    remote::route(&app, &state, &session_id, "task.configure", serde_json::json!({"effort": reasoning_effort})).await?;
    // Match send/configure's lock order so a send cannot capture the old
    // configuration halfway through a settings change.
    let agents = state.agents.lock().map_err(|e| e.to_string())?;
    if agents.contains_key(&session_id) {
        return Err("Stop the agent before changing its reasoning effort.".into());
    }
    state
        .store
        .lock()
        .map_err(|e| e.to_string())?
        .set_reasoning_effort(&session_id, reasoning_effort.as_deref())
}
#[tauri::command]
async fn update_session(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    title: Option<String>,
    archived: Option<bool>,
    model: Option<String>,
    mode: Option<String>,
) -> Result<()> {
    // A mirror's permissions are its host's; the local row follows below.
    if let Some(mode) = &mode {
        remote::route(&app, &state, &session_id, "task.configure", serde_json::json!({"mode": mode})).await?;
    }
    if let Some(title) = title
        .as_deref()
        .filter(|_| model.is_none() && mode.is_none() && archived.is_none())
    {
        let task = state
            .store
            .lock()
            .map_err(|e| e.to_string())?
            .session(&session_id)?;
        if task.provider == "codex" {
            return task_controls::rename_task(&state, &session_id, title).await;
        }
    }
    let agents = state.agents.lock().map_err(|e| e.to_string())?;
    if (model.is_some() || mode.is_some()) && agents.contains_key(&session_id) {
        return Err("Stop the agent before changing its model or permissions.".into());
    }
    let restored = archived == Some(false);
    state
        .store
        .lock()
        .map_err(|e| e.to_string())?
        .update(&session_id, title, archived, model, mode)?;
    drop(agents);
    if restored {
        remote::orchestrate::retry(&app, &session_id);
    }
    Ok(())
}
#[tauri::command]
async fn get_messages(
    state: State<'_, AppState>,
    session_id: String,
    before_id: Option<i64>,
) -> Result<MessagePage> {
    state
        .store
        .lock()
        .map_err(|e| e.to_string())?
        .message_page(&session_id, before_id)
}

#[tauri::command]
async fn list_subagents(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Vec<storage::ListedChildRow>> {
    listed_task_subagents(&state, &session_id)
}

/// One child in full, for the row the user opened; `None` if it no longer exists.
#[tauri::command]
async fn get_subagent(
    state: State<'_, AppState>,
    session_id: String,
    agent_id: String,
) -> Result<Option<providers::SubagentActivity>> {
    task_subagent(&state, &session_id, &agent_id)
}

fn live_subagents(state: &AppState, session_id: &str) -> Result<Option<Arc<Mutex<subagent_state::SubagentState>>>> {
    Ok(state.agents.lock().map_err(|error| error.to_string())?.get(session_id).map(|agent| agent.subagents.clone()))
}

/// A task's children as list rows. Live snapshots are read after the store, so stale disk data
/// can't beat an in-memory update or the final flush, and neither lock waits on the other.
pub(crate) fn task_subagents(state: &AppState, session_id: &str) -> Result<Vec<subagent_state::SubagentRow>> {
    Ok(listed_task_subagents(state, session_id)?.into_iter().map(storage::ListedChildRow::into_row).collect())
}

fn listed_task_subagents(state: &AppState, session_id: &str) -> Result<Vec<storage::ListedChildRow>> {
    let live = {
        // Held only when no run owns the task, so none can start while its children are settled.
        let agents = state.agents.lock().map_err(|error| error.to_string())?;
        let live = agents.get(session_id).map(|agent| agent.subagents.clone());
        if live.is_none() {
            let store = state.store.lock().map_err(|error| error.to_string())?;
            store.in_transaction_immediate(|| {
                match store.local_recovery_status(session_id) {
                    Ok(Some(status)) => store.finish_subagents(session_id, if status == "error" { "failed" } else { "stopped" })?,
                    Ok(None) => {}
                    Err(error) => {
                        static WARN: std::sync::Once = std::sync::Once::new();
                        WARN.call_once(|| eprintln!("Skipping child settlement with unreadable routing data: {error}"));
                    }
                }
                Ok(())
            })?;
        }
        live
    };
    let history = state.store.lock().map_err(|error| error.to_string())?.listed_subagent_rows(session_id)?;
    Ok(match live {
        Some(live) => {
            let live = live.lock().map_err(|error| error.to_string())?;
            storage::ListedChildRow::merge_live(&live, history)
        }
        None => history,
    })
}

fn task_subagent(state: &AppState, session_id: &str, agent_id: &str) -> Result<Option<providers::SubagentActivity>> {
    if let Some(child) = live_subagents(state, session_id)?.and_then(|live| live.lock().ok()?.get(agent_id)) {
        return Ok(Some(child));
    }
    state.store.lock().map_err(|error| error.to_string())?.subagent(session_id, agent_id)
}

// Boundary callbacks are synchronous; move their bounded filesystem work off Tokio's
// cooperative core so unrelated task streams and Stop continue to be serviced.
fn blocking_snapshot<T>(work: impl FnOnce() -> T) -> T {
    if tokio::runtime::Handle::try_current()
        .is_ok_and(|handle| handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
    {
        tokio::task::block_in_place(work)
    } else {
        work()
    }
}
fn persist_turn_changes(
    app: &tauri::AppHandle,
    store: &Mutex<Store>,
    sid: &str,
    capture: turn_changes::Captured,
    last_write: i64,
) {
    let change_id = capture.summary.id.clone();
    match store
        .lock()
        .map_err(|e| e.to_string())
        .and_then(|store| {
            let message_id = turn_changes::persist_dated(&store, sid, capture, last_write)?;
            Ok((message_id, turn_changes::summary(&store, sid, &change_id)?))
        })
    {
        Ok((message_id, summary)) => {
            let mut e = event(sid, "turn_changes", "");
            e.data = Some(serde_json::json!({"messageId":message_id,"turnChanges":summary}));
            let _ = app.emit("agent-event", e);
        }
        Err(error) => {
            let _ = app.emit(
                "agent-event",
                event(
                    sid,
                    "status",
                    &format!("Changes could not be saved: {error}"),
                ),
            );
        }
    }
}

fn event(sid: &str, kind: &str, text: &str) -> AgentEvent {
    AgentEvent {
        session_id: sid.into(),
        kind: kind.into(),
        text: text.into(),
        request_id: None,
        data: None,
        tool: None,
    }
}
#[derive(Serialize)]
struct StoredToolActivity<'a> {
    #[serde(rename = "type")]
    record_type: &'static str,
    version: u8,
    #[serde(flatten)]
    tool: &'a providers::ToolActivity,
}
fn run_tool_id(run_id: &str, native_turn_id: &str, tool_id: &str) -> String {
    if native_turn_id.is_empty() {
        return format!("{run_id}:{tool_id}");
    }
    // Native IDs are opaque. A short per-turn digest keeps the persistent key
    // bounded while separating call IDs reused by automatic goal turns.
    let mut hash = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(native_turn_id, &mut hash);
    format!(
        "{run_id}:{:016x}:{tool_id}",
        std::hash::Hasher::finish(&hash)
    )
}

fn bounded_tail(text: &mut String, limit: usize) {
    if text.len() > limit {
        let mut i = text.len() - limit;
        while !text.is_char_boundary(i) {
            i += 1;
        }
        text.drain(..i);
    }
}

fn flush_assistant(db: &Store, sid: &str, assistant: &Mutex<String>) -> Result<()> {
    let mut text = assistant.lock().map_err(|error| error.to_string())?;
    if !text.is_empty() {
        db.message(sid, "assistant", &text)?;
        text.clear();
    }
    Ok(())
}

/// Streams an agent event to the window and remote viewers, merging text deltas
/// (`providers::Coalescer`). The lock is held while emitting so order is kept.
fn emit_coalesced(app: &tauri::AppHandle, coalescer: &Arc<Mutex<providers::Coalescer>>, event: AgentEvent) {
    let mut buffer = coalescer.lock().unwrap_or_else(|poison| poison.into_inner());
    let now = std::time::Instant::now();
    for event in buffer.push(event, now) {
        remote::agent_event(app, &event);
        let _ = app.emit("agent-event", event);
    }
    if buffer.started_at() == Some(now) {
        let (app, coalescer) = (app.clone(), coalescer.clone());
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(providers::COALESCE_WINDOW).await;
            let mut buffer = coalescer.lock().unwrap_or_else(|poison| poison.into_inner());
            if buffer.started_at() == Some(now) {
                if let Some(event) = buffer.flush() {
                    remote::agent_event(&app, &event);
                    let _ = app.emit("agent-event", event);
                }
            }
        });
    }
}

fn flush_coalesced(app: &tauri::AppHandle, coalescer: &Arc<Mutex<providers::Coalescer>>) {
    let mut buffer = coalescer.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(event) = buffer.flush() {
        remote::agent_event(app, &event);
        let _ = app.emit("agent-event", event);
    }
}

/// The saved content of a classified failure: the error row's text with the failure class (and,
/// for a login, the harness's sign-in command) around it, so `retry_last_turn` and a reloaded
/// thread read the same actions off the row. `None` leaves the row plain text.
fn turn_failure_content(activity: &AgentEvent) -> Option<String> {
    if activity.kind != "error" {
        return None;
    }
    let failure = activity.data.as_ref()?["failure"].as_str()?;
    let mut envelope = serde_json::json!({
        "type": "turn_failure",
        "version": 1,
        "failure": failure,
        "text": activity.text,
    });
    if let Some(login) = activity.data.as_ref().and_then(|data| data["loginCommand"].as_str()) {
        envelope["loginCommand"] = login.into();
    }
    Some(envelope.to_string())
}

fn save_agent_activity(
    db: &Store,
    assistant: &Mutex<String>,
    activity: &mut AgentEvent,
    usage: Option<&ContextUsage>,
) -> Result<()> {
    match activity.kind.as_str() {
        "goal" => {
            let goal = activity
                .data
                .clone()
                .filter(|v| !v.is_null())
                .map(serde_json::from_value::<goal_state::GoalState>)
                .transpose()
                .map_err(|_| "Invalid goal metadata.".to_string())?;
            db.record_goal(&activity.session_id, goal.as_ref())
        }
        "task_settings" => {
            let task = db.session(&activity.session_id)?;
            let settings = activity.data.as_ref().ok_or("Missing task settings.")?;
            let object = settings.as_object().ok_or("Invalid task settings.")?;
            if task.provider != "codex"
                || object.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "collaborationMode" | "serviceTier" | "personality"
                    )
                })
            {
                return Err("Task settings do not belong to this Codex task.".into());
            }
            let data = serde_json::to_string(settings).map_err(|error| error.to_string())?;
            if data.len() > 32 * 1024 {
                return Err("Task settings are too large.".into());
            }
            db.db
                .execute(
                    "UPDATE sessions SET codex_settings=?2 WHERE id=?1",
                    rusqlite::params![activity.session_id, data],
                )
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        "goal_input" => {
            flush_assistant(db, &activity.session_id, assistant)?;
            db.message(&activity.session_id, "user", &activity.text)
                .map(|_| ())
        }
        "session" => db.resume(&activity.session_id, &activity.text),
        "limited" => db.set_limited(&activity.session_id, activity.data.as_ref().and_then(|data| data["resetsAt"].as_i64())),
        "approval" => db.status(&activity.session_id, "waiting"),
        "usage" => match usage {
            Some(usage) => db.record_context_usage(&activity.session_id, usage),
            None => Ok(()),
        },
        // Provider message boundaries separate commentary from subsequent
        // replies even when no tool call appears between them. Persist the
        // previous text before forwarding the boundary; the marker is not a row.
        "message_start" | "turn_complete" => flush_assistant(db, &activity.session_id, assistant),
        // PandaCode's own line about the run, never the agent's reply: readers of a worker's
        // report and of a thread's last reply take `assistant` rows only.
        "note" => {
            bounded_tail(&mut activity.text, 8192);
            let flushed = flush_assistant(db, &activity.session_id, assistant);
            flushed.and(db.message(&activity.session_id, "system", &activity.text))
        }
        "tool" | "error" => {
            // Tool progress can arrive after the agent has begun its next
            // response. Only a newly encountered call is a text boundary;
            // updates must not split that response. Reuse the persisted unique
            // tool index instead of keeping an unbounded per-turn ID cache.
            let starts_tool = match &activity.tool {
                Some(tool) => db.db.query_row(
                    "SELECT NOT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 AND tool_id=?2)",
                    rusqlite::params![activity.session_id, tool.id],
                    |row| row.get::<_, bool>(0),
                ).map_err(|error| error.to_string())?,
                None => true,
            };
            let flushed = if activity.kind == "error" || starts_tool {
                flush_assistant(db, &activity.session_id, assistant)
            } else {
                Ok(())
            };
            let saved = if let Some(tool) = &activity.tool {
                serde_json::to_string(&StoredToolActivity {
                    record_type: "tool_activity",
                    version: 1,
                    tool,
                })
                .map_err(|error| error.to_string())
                .and_then(|content| {
                    db.tool_message(&activity.session_id, &tool.id, &content)?;
                    // Provider-native tool evidence uses the same session; a
                    // failed attestation must not alter the agent's permission.
                    let _ = superagent::scheduler::test_runner::observe_native_tool(
                        db, &activity.session_id, tool,
                    );
                    Ok(())
                })
            } else {
                bounded_tail(&mut activity.text, 8192);
                let content = turn_failure_content(activity).unwrap_or_else(|| activity.text.clone());
                db.message(&activity.session_id, &activity.kind, &content)
            };
            // Keep recording tool/error activity if a response write fails,
            // while still surfacing that persistence error to the turn owner.
            flushed.and(saved)
        }
        _ => Ok(()),
    }
}
fn recipes_dir(app: &tauri::AppHandle, state: &State<'_, AppState>, project_id: &str, scope: &str) -> Result<PathBuf> {
    if scope == "global" {
        return Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("recipes"));
    }
    let root = state.store.lock().map_err(|e| e.to_string())?.workspace_root(project_id, None)?;
    Ok(recipes::project_dir(&root))
}
#[tauri::command]
async fn recipes_list(app: tauri::AppHandle, state: State<'_, AppState>, project_id: String) -> Result<Vec<recipes::Recipe>> {
    let root = state.store.lock().map_err(|e| e.to_string())?.workspace_root(&project_id, None).ok();
    let global = recipes_dir(&app, &state, &project_id, "global")?;
    blocking(move || Ok(recipes::list(root.as_deref(), &global))).await
}
#[tauri::command]
async fn recipes_save(app: tauri::AppHandle, state: State<'_, AppState>, project_id: String, scope: String, recipe: recipes::Recipe) -> Result<()> {
    let dir = recipes_dir(&app, &state, &project_id, &scope)?;
    blocking(move || recipes::save(&dir, &recipe)).await
}
#[tauri::command]
async fn recipes_delete(app: tauri::AppHandle, state: State<'_, AppState>, project_id: String, scope: String, name: String) -> Result<()> {
    let dir = recipes_dir(&app, &state, &project_id, &scope)?;
    blocking(move || recipes::delete(&dir, &name)).await
}
#[tauri::command]
async fn recipes_dry_run(recipe: recipes::Recipe, provider: String, slash: Vec<String>) -> Result<recipes::Plan> {
    recipes::plan(&recipe, &provider, &slash)
}
#[tauri::command]
async fn list_slash_commands(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    force: Option<bool>,
    cached_only: Option<bool>,
) -> Result<slash_commands::Catalog> {
    let (provider, cwd) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let task = store.session(&session_id)?;
        let cwd = if task.remote_device.is_some() {
            store.workspace_root(&task.project_id, None)?
        } else {
            store.workspace_root(&task.project_id, Some(&session_id))?
        };
        let main = store.workspace_root(&task.project_id, None)?;
        skill_manager::remember_project(&cwd, &task.project_id, &main);
        (task.provider, cwd)
    };
    let mut catalog = if cached_only.unwrap_or(false) {
        slash_commands::snapshot(&provider, &cwd).await?
    } else {
        slash_commands::catalog(&provider, &cwd, force.unwrap_or(false)).await?
    };
    let (provider_for_library, cwd_for_library) = (provider.clone(), cwd.clone());
    match blocking(move || skills::active_slash_skills(&app, &provider_for_library, &cwd_for_library)).await {
        Ok(entries) => slash_commands::append_library_skills(&mut catalog, entries),
        Err(_) => catalog.warnings.push("Could not read activated PandaCode skills. Review Skills & rules.".into()),
    }
    slash_commands::filter_disabled(&provider, catalog, &cwd).await
}

#[tauri::command]
async fn resolve_slash_command(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: String,
) -> Result<slash_commands::Resolution> {
    if text.len() > MESSAGE_LIMIT {
        return Err("Message must be under 16 MiB.".into());
    }
    let (provider, cwd) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let task = store.session(&session_id)?;
        let cwd = if task.remote_device.is_some() {
            store.workspace_root(&task.project_id, None)?
        } else {
            store.workspace_root(&task.project_id, Some(&session_id))?
        };
        let main = store.workspace_root(&task.project_id, None)?;
        skill_manager::remember_project(&cwd, &task.project_id, &main);
        (task.provider, cwd)
    };
    slash_commands::resolve_with_library(&app, &provider, &cwd, &text).await
}

struct PreparedCommand {
    provider: String,
    cwd: PathBuf,
    original: String,
    resolution: slash_commands::Resolution,
}

impl PreparedCommand {
    /// Whether this runs on a team's lead without the team. Only `/compact` takes arguments:
    /// "/status of the migration" is a request for the team, not a command.
    fn runs_bare_on_team(&self) -> bool {
        self.resolution.maintenance
            && slash_commands::split_command(&self.original)
                .is_some_and(|(name, arguments)| arguments.is_empty() || name == "/compact")
    }
}

const COMPACT_NEEDS_CONVERSATION: &str = "Start a conversation before compacting its context.";

async fn prepare_command(
    state: &AppState,
    session_id: &str,
    text: Option<&str>,
    app: Option<&tauri::AppHandle>,
) -> Result<Option<PreparedCommand>> {
    let (provider, cwd, original) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let task = store.session(session_id)?;
        let original = text
            .unwrap_or_else(|| {
                if task.task_description.trim().is_empty() {
                    &task.title
                } else {
                    &task.task_description
                }
            })
            .trim()
            .to_string();
        if original.len() > MESSAGE_LIMIT {
            return Err("Message and attached context must be under 16 MiB.".into());
        }
        let Some((name, _)) = slash_commands::split_command(&original) else {
            return Ok(None);
        };
        if task.provider == "codex" && name == "/compact" && task.resume_id.is_none() {
            return Err(COMPACT_NEEDS_CONVERSATION.into());
        }
        let cwd = store.workspace_root(&task.project_id, Some(session_id))?;
        let main = store.workspace_root(&task.project_id, None)?;
        skill_manager::remember_project(&cwd, &task.project_id, &main);
        (task.provider, cwd, original)
    };
    let resolution = if let Some(app) = app {
        slash_commands::resolve_with_library(app, &provider, &cwd, &original).await?
    } else {
        slash_commands::resolve(&provider, &cwd, &original).await?
    };
    if resolution.action.is_some() {
        return Err("This command opens a PandaCode control. Run it from the message box.".into());
    }
    Ok(Some(PreparedCommand {
        provider,
        cwd,
        original,
        resolution,
    }))
}

/// A lead's message is the team's unless it is a maintenance command. It may be ordinary text
/// that starts with a slash, so a failed lookup never fails it; only a guard error is final.
fn team_command_gate(prepared: Result<Option<PreparedCommand>>) -> Result<Option<PreparedCommand>> {
    match prepared {
        Err(error) if error == COMPACT_NEEDS_CONVERSATION => Err(error),
        Err(_) => Ok(None),
        Ok(command) => Ok(command.filter(PreparedCommand::runs_bare_on_team)),
    }
}

pub(crate) async fn team_maintenance_command(
    state: &AppState,
    session_id: &str,
    text: &str,
) -> Result<Option<PreparedCommand>> {
    team_command_gate(prepare_command(state, session_id, Some(text), None).await)
}

/// Where a prompt goes. A mirror goes to its host even when a team was saved on it (a
/// default team applies to every new task): a team here would run in a checkout this
/// computer does not have.
#[derive(Debug, PartialEq)]
pub(crate) enum SendTarget {
    Mirror,
    Team,
    Local,
}

pub(crate) fn send_target(store: &Store, session_id: &str) -> Result<SendTarget> {
    if remote::mirror::of(store, session_id)?.is_some() {
        return Ok(SendTarget::Mirror);
    }
    Ok(if architect::load(store, session_id)?.is_some() { SendTarget::Team } else { SendTarget::Local })
}

#[tauri::command]
async fn send_message(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    mut text: String,
    image_ids: Option<Vec<String>>,
    moodboard_ids: Option<Vec<String>>,
) -> Result<()> {
    if let Some(ids) = moodboard_ids.as_deref().filter(|ids| !ids.is_empty()) {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let project_id = store.session(&session_id)?.project_id;
        text.push_str(&moodboards::resolve_refs(&store, &project_id, ids)?);
    }
    send_prompt(app, state, session_id, text, image_ids).await
}

/// Sends a prompt the way the composer does (see `send_target`). Scheduled messages use it too.
pub(crate) async fn send_prompt(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: String,
    image_ids: Option<Vec<String>>,
) -> Result<()> {
    let (target, project_id) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let task = store.session(&session_id)?;
        (send_target(&store, &session_id)?, task.project_id)
    };
    if target == SendTarget::Team {
        return architect::architect_start_in_project(
            app,
            state,
            session_id,
            text,
            image_ids,
            Some(project_id),
        )
        .await;
    }
    if target == SendTarget::Mirror {
        // Screenshots and images are files on this computer: they are copied to the host first.
        return remote::mirror::send(&app, &state, &session_id, text, image_ids.as_deref().unwrap_or_default()).await;
    }
    if image_ids.as_ref().is_some_and(|ids| !ids.is_empty()) && cloud_agents::transport::is_cloud(&session_id) {
        return Err("Images can't be sent to a cloud machine yet.".into());
    }
    launch_task_in_project(
        app,
        state,
        session_id,
        Some(text),
        image_ids,
        Some(project_id),
    )
    .await
}

/// Retry only a saved, still-current failure on an ordinary local desktop task.
#[tauri::command]
async fn retry_last_turn(
    app: tauri::AppHandle, state: State<'_, AppState>, session_id: String, expected_error_id: i64,
) -> Result<()> {
    let (retry, project_id) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let task = store.session(&session_id)?;
        if headless::active() || task.archived || task.task_stage == "completed"
            || send_target(&store, &session_id)? != SendTarget::Local || task.cloud.is_some()
            || superagent::has_task_assignment_history(&store, &session_id)? {
            return Err("Retry this task through its original authorizing host.".into());
        }
        let failed = store.last_failed_turn(&session_id)?.ok_or("Nothing to retry.")?;
        if task.status != "error" || failed.error_id != expected_error_id
            || store.has_message_after(&session_id, failed.error_id, "user")?
            || store.has_message_after(&session_id, failed.error_id, "coordination")? {
            return Err("The last turn did not fail.".into());
        }
        let (prompt, resume) = retry_turn(task.resume_id.as_deref(), &failed.text);
        (RetryTurn { message_id: failed.message_id, error_id: failed.error_id,
            text: failed.text, prompt, resume, resume_id: task.resume_id, provider: task.provider }, task.project_id)
    };
    let command = prepare_command(&state, &session_id, Some(&retry.text), Some(&app)).await?;
    launch_operation_admitted(app, state, session_id, None, None, OperationAdmission {
        expected_project: Some(project_id), goal: None, team: None, cloud_attach: false,
        kind: None, command, native_claim: None, retry: Some(retry),
    }).await
}

#[derive(Clone, Debug)]
struct RetryTurn {
    message_id: i64,
    error_id: i64,
    text: String,
    prompt: String,
    resume: bool,
    resume_id: Option<String>,
    provider: String,
}

/// What a retry of a failed turn sends to the harness: with a saved harness session it resumes
/// it and asks to continue (the way an account-pool rotation does); with no session ever
/// established it sends the original message again. The second value is whether the prompt must
/// not fall through to a fresh session: a fresh one would never have the turn's context.
fn retry_turn(resume_id: Option<&str>, saved_text: &str) -> (String, bool) {
    match resume_id.filter(|id| !id.trim().is_empty()) {
        Some(_) => ("Continue where you left off.".to_string(), true),
        None => (saved_text.to_string(), false),
    }
}

#[tauri::command]
async fn start_task(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<()> {
    let team_prompt = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        if architect::load(&store, &session_id)?.is_some() {
            let task = store.session(&session_id)?;
            Some(if task.task_description.trim().is_empty() {
                task.title
            } else {
                task.task_description
            })
        } else {
            None
        }
    };
    if let Some(prompt) = team_prompt {
        return architect::architect_start(app, state, session_id, prompt, None).await;
    }
    launch_task(app, state, session_id, None, None).await
}

#[derive(Default)]
struct RunAdmission<'a> {
    retry: Option<RetryTurn>,
    observed_desktop: Option<crate::tray::OpenEpoch>,
    native_claim: Option<&'a superagent::NativeLaunchWitness>,
    expected_project: Option<&'a str>,
    command: Option<PreparedCommand>,
    goal: Option<goal_state::GoalRequest>,
    team: Option<architect::Admission>,
    /// Re-attach to a cloud task's remote run (`cloud_agents::resume`): no new turn.
    cloud_attach: bool,
    /// An app-origin turn PandaCode itself starts (`launch_app_turn`).
    kind: Option<architect::internal_turns::CoordinationKind>,
}

struct PreparedRun {
    config: RunConfig,
    restore_stage: Option<String>,
    turn_message_id: i64,
    turn_started: std::time::Instant,
    context_handoff: Option<i64>,
    run_id: String,
    pending_approvals: Arc<Mutex<HashSet<String>>>,
    pending_requests: Arc<Mutex<HashMap<String, AgentEvent>>>,
    subagents: Arc<Mutex<subagent_state::SubagentState>>,
    assistant: Arc<Mutex<String>>,
    last_event: Arc<std::sync::atomic::AtomicI64>,
    team: Option<architect::Admission>,
    team_worker: bool,
    native_desktop: Option<NativeDesktopRun>,
}

/// Reviewer boundaries and human-approval modes are never elevated by upstream worker automation.
fn automatic_worker_approvals_allowed(team: Option<&architect::Admission>, session_id: &str, mode: &str, reviewer: bool) -> bool {
    mode == "full" && !reviewer && worker_approvals::is_worker_launch(team, session_id)
}

#[cfg(test)]
#[test]
fn automatic_worker_approvals_require_explicit_full_worker_admission() {
    let admission = architect::Admission { parent: "lead".into(), generation: 1 };
    assert!(automatic_worker_approvals_allowed(Some(&admission), "worker", "full", false));
    for mode in ["ask", "plan", "unknown"] {
        assert!(!automatic_worker_approvals_allowed(Some(&admission), "worker", mode, false));
    }
    assert!(!automatic_worker_approvals_allowed(Some(&admission), "worker", "full", true));
    assert!(!automatic_worker_approvals_allowed(Some(&admission), "lead", "full", false));
    assert!(!automatic_worker_approvals_allowed(None, "worker", "full", false));
}

#[cfg(test)]
fn prepare_task_run(
    state: &AppState,
    session_id: String,
    text: Option<String>,
    images: Vec<PathBuf>,
    tx: UnboundedSender<RunInput>,
    stopped: Arc<AtomicBool>,
) -> Result<PreparedRun> {
    prepare_task_run_in_project(
        state,
        session_id,
        text,
        images,
        tx,
        stopped,
        RunAdmission::default(),
    )
}

fn prepare_task_run_in_project(
    state: &AppState,
    session_id: String,
    text: Option<String>,
    images: Vec<PathBuf>,
    tx: UnboundedSender<RunInput>,
    stopped: Arc<AtomicBool>,
    admission: RunAdmission<'_>,
) -> Result<PreparedRun> {
    let mut agents = state.agents.lock().map_err(|e| e.to_string())?;
    agent_updates::ensure_not_installing()?;
    if state.shutdown.load(Ordering::SeqCst) != 0 {
        return Err("PandaCode is shutting down.".into());
    }
    if agents.contains_key(&session_id) || terminal::harness_running(&state.terminals, &session_id)?
    {
        return Err("This task is already running in an agent or harness console.".into());
    }
    let store = state.store.lock().map_err(|e| e.to_string())?;
    let team_maintenance = admission.team.is_none()
        && admission.command.as_ref().is_some_and(PreparedCommand::runs_bare_on_team);
    if team_maintenance {
        // An idle team stays as it is; an active one, or a worker, is still refused.
        architect::check_manual(&store, &session_id)?;
    } else {
        architect::validate_admission(&store, &session_id, admission.team.as_ref())?;
    }
    let mut session = reconcile_inactive_task(&store, &agents, store.session(&session_id)?);
    // Both admission and registration hold agents -> Store in the same order,
    // so a running ordinary task cannot slip between SuperAgent's early busy
    // snapshot and this final project/lease check.
    let running_sessions = agents.keys().cloned().collect::<Vec<_>>();
    superagent::guard_run_admission(&store, &session_id, &running_sessions)?;
    let native_assignment = superagent::has_task_assignment_history(&store, &session_id)?;
    if native_assignment != admission.native_claim.is_some()
        || !admission.native_claim.map(|claim| claim.still_owns(&store, &session_id)).transpose()?.unwrap_or(true)
    {
        return Err("Native assignment registration requires its current launch claim.".into());
    }
    let (native_council_policy, native_council_checkout) = if let Some(team) = admission.team.as_ref() {
        if let Some(root) = architect::native_review_root_for_team(&store, &team.parent)? {
            superagent::council_adapter::guard_native_review_launch(&store, &root)?;
            if native_assignment || headless::active() {
                return Err("A bound native Council seat cannot also be a native assignment or a headless run.".into());
            }
            let policy = architect::reviewer_policy(&store, &session_id, Some(team))?;
            if !matches!(&policy, Some(architect::reviewer_security::ReviewerToolPolicy::NativeReadOnly)) {
                return Err("A bound native Council requires an exact native read-only reviewer policy.".into());
            }
            let checkout = superagent::council_adapter::native_review_checkout(&store, &root, &session_id)?;
            (policy, Some(checkout))
        } else { (None, None) }
    } else {
        if team_maintenance && architect::native_review_root_for_team(&store, &session_id)?.is_some() {
            return Err("A bound native Council does not admit generic maintenance turns.".into());
        }
        (None, None)
    };
    let native_council = native_council_policy.is_some();
    let native_desktop = if native_assignment || native_council {
        if admission.cloud_attach || session.remote_device.is_some() || session.cloud.is_some() {
            return Err("SuperAgent assignments and Council seats require a local desktop.".into());
        }
        let epoch = admission.observed_desktop
            .filter(|expected| crate::tray::open_epoch() == Some(*expected))
            .ok_or("SuperAgent requires the same open local PandaCode workspace.")?;
        Some(NativeDesktopRun { epoch, assignment: native_assignment })
    } else {
        None
    };
    if admission.cloud_attach {
        return prepare_cloud_attach(&store, &mut agents, session, tx, stopped);
    }
    if admission.goal.is_some() && session.provider != "codex" {
        return Err(
            "Goals require the Codex harness. The task provider changed before it started.".into(),
        );
    }
    if admission
        .expected_project
        .is_some_and(|project| project != session.project_id)
    {
        return Err("Task moved to a different project. Read its details again.".into());
    }
    if let Some(retry) = admission.retry.as_ref() {
        if headless::active() || session.archived || session.task_stage == "completed"
            || send_target(&store, &session_id)? != SendTarget::Local || session.cloud.is_some()
            || native_assignment || native_council || session.provider != retry.provider
            || session.resume_id != retry.resume_id || session.status != "error" {
            return Err("The task changed before retry. Read the current task again.".into());
        }
        let failed = store.last_failed_turn(&session_id)?.ok_or("Nothing to retry.")?;
        if failed.error_id != retry.error_id || failed.message_id != retry.message_id || failed.text != retry.text
            || store.has_message_after(&session_id, failed.error_id, "user")?
            || store.has_message_after(&session_id, failed.error_id, "coordination")? {
            return Err("The failed turn changed before retry.".into());
        }
    }
    // A wake turn reports the task's settled machine threads, claimed under this lock and
    // marked reported in the transaction that saves the turn.
    // A link answer stays unread until its turn is saved.
    let (text, reported, link_answer) = match admission.kind {
        Some(architect::internal_turns::CoordinationKind::MachineThreads) => {
            let (message, ids) = remote::orchestrate::claim(&store, &session_id)?.ok_or("No machine threads to report.")?;
            (Some(message), ids, None)
        }
        Some(architect::internal_turns::CoordinationKind::MachineLink) => {
            let (message, id) = remote::orchestrate::claim_link(&session_id).ok_or("No machine link answer to report.")?;
            (Some(message), Vec::new(), Some(id))
        }
        _ => (text, Vec::new(), None),
    };
    // Resolve the saved task details under the same lock as the execution
    // claim, so Start cannot race a details edit or completion action.
    let text = if admission.retry.is_some() { Some(String::new()) } else { text };
    let text = text
        .unwrap_or_else(|| {
            if session.task_description.trim().is_empty() {
                session.title.clone()
            } else {
                session.task_description.clone()
            }
        })
        .trim()
        .to_string();
    // Extended bot-only hook after execution admission and before history handoff.
    // All non-bot tasks and special maintenance/Architect turns retain upstream behavior.
    let text = if admission.retry.is_none() && admission.team.is_none() && admission.goal.is_none()
        && admission.kind.is_none() && admission.command.is_none()
        && slash_commands::split_command(&text).is_none()
    {
        if let Some(fresh) = bots::extended::prepare_turn(&store, &session_id, &text)? {
            session.resume_id = None;
            session.context_usage = None;
            fresh
        } else {
            text
        }
    } else {
        text
    };
    if admission.retry.is_none() && text.is_empty() {
        return Err("Write a message first.".into());
    }
    if text.len() > MESSAGE_LIMIT || admission.retry.as_ref().is_some_and(|retry| retry.text.len() > MESSAGE_LIMIT) {
        return Err("Message and attached context must be under 16 MiB.".into());
    }
    let cwd = match native_council_checkout {
        Some(checkout) => checkout,
        None => store.workspace_root(&session.project_id, Some(&session_id))?,
    };
    // Discovery awaits outside the locks. Recheck the exact command and checkout
    // when claiming the task so changing its harness/project cannot run stale metadata.
    let (prompt, skill, maintenance) = if let Some(retry) = admission.retry.as_ref().filter(|_| admission.command.is_none()) {
        if slash_commands::split_command(&retry.text).is_some() { return Err("The task command changed. Try again to load its commands.".into()); }
        (retry.prompt.clone(), None, false)
    } else {
        match admission.command {
        Some(command) => {
            if command.provider != session.provider
                || command.cwd != cwd
                || command.original != admission.retry.as_ref().map(|retry| retry.text.trim()).unwrap_or(text.as_str())
            {
                return Err("The task changed while commands were loading. Try again.".into());
            }
            if !command.resolution.accepts_attachments && !images.is_empty() {
                return Err(
                    "This command does not accept attachments. Remove them before running it."
                        .into(),
                );
            }
            (
                command.resolution.prompt,
                command.resolution.skill,
                command.resolution.maintenance,
            )
        }
        None if admission.goal.is_none()
            && admission.team.is_none()
            && admission.kind.is_none()
            && slash_commands::split_command(&text).is_some() =>
        {
            return Err("The task command changed. Try again to load its commands.".into());
        }
        None => (text.clone(), None, false),
        }
    };
    let needs_context = context_recovery::pending(&store, &session)?;
    let goal_control = matches!(
        admission.goal,
        Some(
            goal_state::GoalRequest::Get
                | goal_state::GoalRequest::Pause
                | goal_state::GoalRequest::Clear
        )
    );
    if needs_context
        && ((!goal_control && admission.goal.is_some())
            || slash_commands::split_command(&prompt).is_some())
    {
        return Err(context_recovery::RECOVERY_REQUIRED.into());
    }
    let (prompt, context_handoff) = if goal_control {
        if needs_context {
            context_recovery::queue(&store, &session_id)?;
        }
        (prompt, None)
    } else {
        context_recovery::prepare(&store, &session, &prompt)?
    };
    let turn_started = std::time::Instant::now();
    let turn_message_id = if let Some(retry) = admission.retry.as_ref() {
        store.retry_task_turn(&session_id, retry.message_id, retry.error_id)?;
        retry.message_id
    } else if admission.goal.is_some() {
        if matches!(admission.goal, Some(goal_state::GoalRequest::Set { .. })) {
            store.begin_task_turn(&session_id, &text)?
        } else {
            store.begin_goal_operation(&session_id)?;
            0
        }
    } else {
        let kind = match admission.kind {
            Some(kind) => Some(kind),
            None => architect::internal_turns::pending_kind(
                &store,
                &session_id,
                &text,
                admission.team.as_ref(),
            )?,
        };
        let id = store.begin_task_turn_reporting(&session_id, &text, kind, &reported)?;
        if let Some(answer) = &link_answer {
            remote::orchestrate::link_claimed(&session_id, answer);
        }
        id
    };
    let maintenance = maintenance
        || matches!(
            admission.goal,
            Some(
                goal_state::GoalRequest::Get
                    | goal_state::GoalRequest::Pause
                    | goal_state::GoalRequest::Clear
            )
        );
    // A wake turn that cannot start after it was saved gives its claim back.
    let restore = |error: String| {
        if matches!(admission.kind, Some(architect::internal_turns::CoordinationKind::MachineThreads | architect::internal_turns::CoordinationKind::MachineLink)) {
            if let Err(cleanup) = remote::orchestrate::abandon_wake(&store, &session_id, turn_message_id) {
                eprintln!("Machine orchestration: could not give a wake back: {cleanup}");
            }
        }
        error
    };
    let prompt = architect::prompt(&store, &session_id, &prompt, admission.team.as_ref()).map_err(restore)?;
    let reviewer_policy = if native_council {
        // The exact native policy was checked before the turn was persisted.
        native_council_policy
    } else {
        match superagent::read_only_policy(&store, &session_id).map_err(restore)? {
            Some(_) if headless::active() => {
                return Err(restore("SuperAgent is desktop-only. Open PandaCode to run Demands.".into()));
            }
            Some(policy) => Some(policy),
            None => architect::reviewer_policy(&store, &session_id, admission.team.as_ref()).map_err(restore)?,
        }
    };
    let reviewer_boundary = reviewer_policy.is_some();
    let config = RunConfig {
        session_id: session_id.clone(),
        provider: session.provider,
        model: session.model,
        reasoning_effort: session.reasoning_effort,
        mode: if reviewer_boundary { "plan".into() } else { session.mode },
        reviewer_boundary,
        reviewer_policy,
        native_reviewer_host: None,
        no_fresh_resume_fallback: admission.retry.as_ref().is_some_and(|retry| retry.resume),
        cwd,
        resume_id: session.resume_id,
        prompt,
        instructions: String::new(),
        images,
        skill: if reviewer_boundary { None } else { skill },
        goal: if reviewer_boundary { None } else { admission.goal },
        codex_settings: if reviewer_boundary { None } else { session.codex_settings },
    };
    architect::mark_started(&store, &session_id, admission.team.as_ref()).map_err(restore)?;
    let mut agent = RunningAgent::new(tx, stopped.clone());
    agent.team_maintenance = team_maintenance;
    let team_worker = automatic_worker_approvals_allowed(admission.team.as_ref(), &session_id, &config.mode, config.reviewer_boundary);
    agent.team_worker = team_worker;
    agent.native_desktop = native_desktop;
    let run_id = agent.run_id.clone();
    let pending_approvals = agent.approvals.clone();
    let pending_requests = agent.pending_requests.clone();
    let subagents = agent.subagents.clone();
    let assistant = agent.assistant.clone();
    let last_event = agent.last_event.clone();
    let restore_stage = maintenance.then_some(session.task_stage);
    if let Some(run) = native_desktop {
        // We already hold Agents. Commit only the in-memory registration
        // under the original OpenEpoch; do not hold the gate across SQLite.
        let claim_current = admission.native_claim.is_none_or(|claim| {
            claim.still_owns(&store,&session_id).unwrap_or(false)
        });
        let registered = crate::tray::with_open_epoch(|open| {
            if !claim_current || open != Some(run.epoch) { return false; }
            agents.insert(session_id.clone(), agent);
            true
        });
        if !registered {
            let error = restore("PandaCode workspace closed or native claim changed before SuperAgent registration.".into());
            if let Err(cleanup) = store.finish_task_operation(
                &session_id, false, true, restore_stage.as_deref(),
            ) {
                eprintln!("SuperAgent registration cleanup failed: {cleanup}");
            }
            return Err(error);
        }
    } else {
        agents.insert(session_id.clone(), agent);
    }
    Ok(PreparedRun {
        config,
        restore_stage,
        turn_message_id,
        turn_started,
        context_handoff,
        run_id,
        pending_approvals,
        pending_requests,
        subagents,
        assistant,
        last_event,
        team: admission.team,
        team_worker,
        native_desktop,
    })
}

/// A run that re-attaches to a cloud task's remote run: the turn it belongs to was saved
/// before; what came after is rebuilt by replaying the run's whole log.
fn prepare_cloud_attach(
    store: &Store,
    agents: &mut HashMap<String, RunningAgent>,
    session: Session,
    tx: UnboundedSender<RunInput>,
    stopped: Arc<AtomicBool>,
) -> Result<PreparedRun> {
    let session_id = session.id.clone();
    // Cloud reattachment is a separate provider entrypoint from normal run
    // preparation. Never let a task-owned SuperAgent session reattach through
    // this unrestricted path (reviewer_boundary=false, reviewer_policy=None).
    superagent::guard_cloud_attach(store, &session_id)?;
    let cloud = cloud_agents::load(store, &session_id)?
        .filter(|cloud| cloud.active())
        .ok_or("This cloud run already ended.")?;
    let cwd = store.workspace_root(&session.project_id, Some(&session_id))?;
    store.db.execute("DELETE FROM messages WHERE session_id=?1 AND id>?2", rusqlite::params![session_id, cloud.turn_message]).map_err(|e| e.to_string())?;
    store.reattach_turn(&session_id)?;
    let config = RunConfig {
        session_id: session_id.clone(),
        provider: session.provider,
        model: session.model,
        reasoning_effort: session.reasoning_effort,
        mode: session.mode,
        reviewer_boundary: false,
        reviewer_policy: None,
        native_reviewer_host: None,
        no_fresh_resume_fallback: false,
        cwd,
        resume_id: session.resume_id,
        prompt: String::new(),
        instructions: String::new(),
        images: Vec::new(),
        skill: None,
        goal: None,
        codex_settings: session.codex_settings,
    };
    let agent = RunningAgent::new(tx, stopped);
    let prepared = PreparedRun {
        config,
        restore_stage: None,
        turn_message_id: cloud.turn_message,
        turn_started: std::time::Instant::now(),
        context_handoff: None,
        run_id: agent.run_id.clone(),
        pending_approvals: agent.approvals.clone(),
        pending_requests: agent.pending_requests.clone(),
        subagents: agent.subagents.clone(),
        assistant: agent.assistant.clone(),
        last_event: agent.last_event.clone(),
        team: None,
        // A cloud re-attach does not itself confer a new team-worker authorization.
        team_worker: false,
        native_desktop: None,
    };
    agents.insert(session_id, agent);
    Ok(prepared)
}

/// Starts a run that re-attaches to a cloud task's remote run (`cloud_agents::resume`).
pub(crate) async fn attach_cloud_run(app: tauri::AppHandle, session_id: String) -> Result<()> {
    let state = app.state::<AppState>();
    launch_operation_admitted(
        app.clone(),
        state,
        session_id,
        None,
        None,
        OperationAdmission {
            retry: None,
            expected_project: None,
            goal: None,
            team: None,
            cloud_attach: true,
            kind: None,
            command: None,
            native_claim: None,
        },
    )
    .await
}

/// Starts a turn PandaCode writes itself, saved as a typed app-origin message
/// (`architect::internal_turns`) so the transcript shows its label, not the prompt. The
/// prompt is made under the run's admission lock (`MachineThreads`: the settled threads).
pub(crate) async fn launch_app_turn(
    app: tauri::AppHandle,
    session_id: String,
    kind: architect::internal_turns::CoordinationKind,
) -> Result<()> {
    let state = app.state::<AppState>();
    launch_operation_admitted(
        app.clone(),
        state,
        session_id,
        None,
        None,
        OperationAdmission {
            retry: None,
            expected_project: None,
            goal: None,
            team: None,
            cloud_attach: false,
            kind: Some(kind),
            command: None,
            native_claim: None,
        },
    )
    .await
}

async fn launch_task(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: Option<String>,
    image_ids: Option<Vec<String>>,
) -> Result<()> {
    launch_task_in_project(app, state, session_id, text, image_ids, None).await
}

async fn launch_task_in_project(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: Option<String>,
    image_ids: Option<Vec<String>>,
    expected_project: Option<String>,
) -> Result<()> {
    launch_operation(
        app,
        state,
        session_id,
        text,
        image_ids,
        expected_project,
        None,
    )
    .await
}

async fn launch_operation(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: Option<String>,
    image_ids: Option<Vec<String>>,
    expected_project: Option<String>,
    goal: Option<task_controls::GoalLaunch>,
) -> Result<()> {
    launch_operation_admitted(
        app,
        state,
        session_id,
        text,
        image_ids,
        OperationAdmission {
            retry: None,
            expected_project,
            goal,
            team: None,
            cloud_attach: false,
            kind: None,
            command: None,
            native_claim: None,
        },
    )
    .await
}

pub(crate) fn launch_team_task<'a>(
    app: tauri::AppHandle,
    state: State<'a, AppState>,
    session_id: String,
    text: String,
    image_ids: Option<Vec<String>>,
    admission: architect::Admission,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
    Box::pin(launch_operation_admitted(
        app,
        state,
        session_id,
        Some(text),
        image_ids,
        OperationAdmission {
            retry: None,
            expected_project: None,
            goal: None,
            team: Some(admission),
            cloud_attach: false,
            kind: None,
            command: None,
            native_claim: None,
        },
    ))
}

/// Runs a maintenance command on a team's lead as an ordinary task run, with no team admission.
pub(crate) fn launch_team_maintenance<'a>(
    app: tauri::AppHandle,
    state: State<'a, AppState>,
    session_id: String,
    text: String,
    image_ids: Option<Vec<String>>,
    expected_project: Option<String>,
    command: PreparedCommand,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
    Box::pin(launch_operation_admitted(
        app,
        state,
        session_id,
        Some(text),
        image_ids,
        OperationAdmission {
            retry: None,
            expected_project,
            goal: None,
            team: None,
            cloud_attach: false,
            kind: None,
            command: Some(command),
            native_claim: None,
        },
    ))
}

async fn launch_native_superagent_task(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: String,
    expected_project: String,
    claim: &superagent::NativeLaunchWitness,
) -> Result<()> {
    launch_operation_admitted(
        app,state,session_id,Some(text),None,
        OperationAdmission {
            retry: None,
            expected_project: Some(expected_project),
            goal: None,
            team: None,
            cloud_attach: false,
            kind: None,
            command: None,
            native_claim: Some(claim),
        },
    ).await
}

struct OperationAdmission<'a> {
    retry: Option<RetryTurn>,
    expected_project: Option<String>,
    goal: Option<task_controls::GoalLaunch>,
    team: Option<architect::Admission>,
    cloud_attach: bool,
    kind: Option<architect::internal_turns::CoordinationKind>,
    /// Already resolved by the caller, so it is not looked up again.
    command: Option<PreparedCommand>,
    native_claim: Option<&'a superagent::NativeLaunchWitness>,
}

async fn launch_operation_admitted(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: Option<String>,
    image_ids: Option<Vec<String>>,
    admission: OperationAdmission<'_>,
) -> Result<()> {
    let OperationAdmission {
        retry,
        expected_project,
        goal,
        team: team_admission,
        cloud_attach,
        kind,
        command: prepared,
        native_claim,
    } = admission;
    if state.shutdown.load(Ordering::SeqCst) != 0 {
        return Err("PandaCode is shutting down.".into());
    }
    // Reject unowned native direct/maintenance requests before asynchronous
    // command resolution can remember or materialize any Skills. Recheck the
    // exact claim under Agents + Store again at final registration.
    {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        if superagent::has_task_assignment_history(&store, &session_id)? != native_claim.is_some() {
            return Err("policy_unsupported: Native assignment requires its exact launch claim.".into());
        }
        if !native_claim.map(|claim| claim.still_owns(&store,&session_id))
            .transpose()?.unwrap_or(true)
        {
            return Err("Native assignment launch claim is stale.".into());
        }
    }
    let observed_desktop = match native_claim {
        Some(claim) => Some(claim.epoch()),
        None => crate::tray::open_epoch(),
    };
    let command = if prepared.is_some() {
        prepared
    } else if retry.is_none() && goal.is_none() && team_admission.is_none() && !cloud_attach && kind.is_none() {
        prepare_command(&state, &session_id, text.as_deref(), Some(&app)).await?
    } else {
        None
    };
    let goal_request = goal.as_ref().map(|g| g.request.clone());
    let goal_reply = Arc::new(Mutex::new(goal.map(|g| g.reply)));
    let image_ids = image_ids.unwrap_or_default();
    let attachment_ids = image_ids.clone();
    let attachment_text = text.clone().unwrap_or_default();
    if image_ids.len() > 4 {
        return Err("Attach up to four screenshots per message.".into());
    }
    let capture_dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("browser-captures");
    let mut images = image_ids
        .into_iter()
        .map(|id| {
            let parsed = uuid::Uuid::parse_str(&id)
                .map_err(|_| "Invalid screenshot attachment.".to_string())?;
            if parsed.to_string() != id {
                return Err("Invalid screenshot attachment.".to_string());
            }
            let path = capture_dir.join(format!("{id}.png"));
            let metadata = std::fs::symlink_metadata(&path)
                .map_err(|_| "Screenshot is unavailable. Capture it again.".to_string())?;
            if !metadata.file_type().is_file() || metadata.len() > 5 * 1024 * 1024 {
                return Err("Invalid screenshot attachment.".to_string());
            }
            Ok(path)
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(retry) = retry.as_ref().filter(|retry| !retry.resume) {
        let app_data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
        let store = state.store.lock().map_err(|e| e.to_string())?;
        images = crate::attachments::durable_prompt_images(&store.db, &app_data_dir, &session_id, retry.message_id);
    }
    let (tx, rx) = unbounded_channel();
    let own_input = tx.downgrade();
    let stopped = Arc::new(AtomicBool::new(false));
    let PreparedRun {
        mut config,
        restore_stage,
        turn_message_id,
        turn_started,
        context_handoff,
        run_id,
        pending_approvals,
        pending_requests,
        subagents,
        assistant,
        last_event,
        team,
        team_worker,
        native_desktop,
    } = prepare_task_run_in_project(
        &state,
        session_id.clone(),
        text,
        images,
        tx,
        stopped.clone(),
        RunAdmission {
            retry,
            observed_desktop,
            native_claim,
            expected_project: expected_project.as_deref(),
            command,
            goal: goal_request,
            team: team_admission,
            cloud_attach,
            kind,
        },
    )?;
    // Test-only continuation after the real claim, turn and Agents registration.
    // Never let a synthetic gateway epoch reach ordinary app/provider setup.
    #[cfg(all(test, windows))]
    if crate::tray::TEST_NATIVE_GATEWAY_EPOCH.try_with(|_| ()).is_ok() {
        let fixture = providers::desktop_process_tests::TEST_NATIVE_GATEWAY_PROCESS
            .try_with(Clone::clone).expect("synthetic gateway cannot start a real provider");
        assert!(native_claim.is_some() && attachment_ids.is_empty());
        let run = native_desktop.expect("native fixture must register its original epoch");
        assert!(run.assignment);
        fixture.start(config, rx, run.epoch, stopped);
        return Ok(());
    }
    if !cloud_attach && turn_message_id > 0 && (!attachment_ids.is_empty() || attachment_text.contains("(moodboard ID: ")) {
        match app.path().app_data_dir() {
            Ok(app_data_dir) => {
                let store = state.store.clone();
                let sid = session_id.clone();
                let content = attachment_text;
                let captures = capture_dir.clone();
                if let Err(error) = crate::blocking(move || {
                    let store = store.lock().map_err(|error| error.to_string())?;
                    crate::attachments::link_message_attachments(
                        &store, &sid, turn_message_id, &content, &attachment_ids, &captures, &app_data_dir,
                    ).map(|_| ())
                }).await {
                    eprintln!("PandaCode: could not persist task attachments: {error}");
                }
            }
            Err(error) => eprintln!("PandaCode: could not find attachment storage: {error}"),
        }
    }
    // A cloud task's agent runs on its machine (cloud_agents::transport). Quitting must
    // leave that run alone, so this run neither stops it nor records an end while closing.
    let cloud = cloud_agents::transport::is_cloud(&session_id);
    let _ = app.emit("agent-event", event(&session_id, "status", "running"));
    tray::refresh(&app);
    let store = state.store.clone();
    let agents = state.agents.clone();
    // Optional metadata must never block a conversation when its storage cannot
    // be inspected. It is unavailable for maintenance, coordination, or named tasks.
    let title_run = if restore_stage.is_none() {
        store.lock().ok().and_then(|db| {
            session_titles::TitleRun::prepare(&db, &session_id, turn_message_id)
                .ok()
                .flatten()
        })
    } else {
        None
    };
    if let Some(title) = &title_run {
        config.prompt.push_str(&title.instruction());
    }
    if restore_stage.is_none() {
        let worker = team.as_ref().is_some_and(|admission| admission.parent != session_id);
        let instructions = app_instructions(chats::is_chat_folder(&config.cwd), worker);
        if providers::takes_system_instructions(&config.provider) {
            // Cached with the system prompt: paid once, then read at a tenth of the price.
            config.instructions = instructions;
        } else {
            // In the message: on a new conversation, then as a periodic reminder.
            let turns = store.lock().ok().and_then(|db| db.user_turns(&session_id).ok()).unwrap_or(1);
            if config.resume_id.is_none() || reminder_turn(turns) {
                config.prompt.push_str(&instructions);
            }
        }
    }
    // Keep the managed-worker marker scoped to this exact admitted run.
    // Unknown ancestry is restricted rather than granting worker-only tools.
    let managed_worker = team.as_ref().map_or_else(
        || store.lock().map_or(true, |db| architect::parent_of(&db, &session_id).map_or(true, |parent| parent.is_some())),
        |admission| admission.parent != session_id,
    );
    providers::mark_worker_run(&session_id, &run_id, managed_worker);
    struct WorkerRunMarker { session: String, run: String, settled: bool }
    impl WorkerRunMarker {
        fn settle(&mut self, stopped: bool) -> worker_approvals::Settled {
            self.settled = true;
            let settled = worker_approvals::settle_run(&self.run, stopped);
            providers::clear_worker_run(&self.session, &self.run);
            settled
        }
    }
    impl Drop for WorkerRunMarker {
        fn drop(&mut self) {
            if !self.settled {
                worker_approvals::forget_run(&self.run);
                providers::clear_worker_run(&self.session, &self.run);
            }
        }
    }
    let mut worker_marker = WorkerRunMarker { session: session_id.clone(), run: run_id.clone(), settled: false };
    tauri::async_runtime::spawn(async move {
        let changes_root = config.cwd.clone();
        let changes_cache = app
            .path()
            .app_cache_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("pandacode"))
            .join("turn-captures");
        // Goal inspection/pause/clear are control operations, not model turns.
        let tracker = if matches!(
            config.goal.as_ref(),
            Some(
                goal_state::GoalRequest::Get
                    | goal_state::GoalRequest::Pause
                    | goal_state::GoalRequest::Clear
            )
        ) {
            None
        } else {
            tauri::async_runtime::spawn_blocking(move || {
                turn_changes::Tracker::start(changes_root, changes_cache)
            })
            .await
            .ok()
            .map(|tracker| Arc::new(Mutex::new(tracker)))
        };
        let tracker_sink = tracker.clone();
        let persistence_error = Arc::new(Mutex::new(None::<String>));
        let errors_sink = persistence_error.clone();
        let assistant_sink = assistant.clone();
        let store_sink = store.clone();
        let app_sink = app.clone();
        let subagents_sink = subagents.clone();
        let goal_reply_sink = goal_reply.clone();
        let goal_agents_sink = agents.clone();
        let native_turn_sink = Mutex::new(String::new());
        let team_sink = team.clone();
        let settle_id = run_id.clone();
        let own_run = worker_approvals::Run {
            id: run_id.clone(),
            input: own_input,
            stopped: stopped.clone(),
            approvals: pending_approvals.clone(),
            requests: pending_requests.clone(),
        };
        let coalescer = Arc::new(Mutex::new(providers::Coalescer::default()));
        let coalescer_sink = coalescer.clone();
        // Capture the refused resume ID and any session ID reported by this run.
        let resumed = (config.provider.clone(), config.resume_id.clone());
        let resumed_sink = resumed.clone();
        let reported_session = Arc::new(Mutex::new(None::<String>));
        let reported_sink = reported_session.clone();
        let sink: providers::Sink = Arc::new(move |mut e: AgentEvent| {
            if native_desktop.is_some_and(|run| !run.is_current()) { return; }
            if cloud && app_sink.state::<AppState>().shutdown.load(Ordering::SeqCst) != 0 {
                return;
            }
            last_event.store(storage::now(), Ordering::SeqCst);
            if e.kind == "done" || e.kind == providers::HEARTBEAT {
                return;
            }
            if e.kind == storage::model_audit::REPORTED_MODEL_EVENT {
                if store_sink.lock().is_ok_and(|db| db.record_reported_model(turn_message_id, &e.text).is_err()) {
                    eprintln!("Could not save the reported model for this turn.");
                }
                return;
            }
            if e.kind == "session" {
                *reported_sink.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(e.text.clone());
            } else if e.kind == "error" && stale_resume::refused(&resumed_sink.0, resumed_sink.1.as_deref(), &e.text) {
                eprintln!("Claude Code refused the saved session.");
                e.text = stale_resume::MESSAGE.into();
            }
            let usage = if e.kind == "usage" {
                let Some(usage) = e.data.as_ref().and_then(ContextUsage::from_value) else {
                    return;
                };
                // Forward only bounded, recognized metadata, never the raw
                // provider response or cumulative billing totals.
                e.data = serde_json::to_value(&usage).ok();
                Some(usage)
            } else {
                None
            };
            if e.kind == "turn_start" {
                if let Some(tracker) = &tracker_sink {
                    blocking_snapshot(|| {
                        if let Ok(mut tracker) = tracker.lock() {
                            tracker.started();
                        }
                    });
                }
                if let Some(turn) = e.data.as_ref().and_then(|data| data["turnId"].as_str()) {
                    *native_turn_sink
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner()) = turn.into();
                }
            }
            if let Some(tool) = &mut e.tool {
                let turn = native_turn_sink
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                tool.id = run_tool_id(&run_id, &turn, &tool.id);
            }
            if let Some(tracker) = tracker_sink.as_ref().filter(|_| e.tool.is_some() || e.kind == "subagent") {
                blocking_snapshot(|| {
                    if let Ok(mut tracker) = tracker.lock() {
                        tracker.observe(&e);
                    }
                });
            }
            if e.kind == providers::ACCOUNT_SWITCHED {
                let cancelled = settle_account_switch(&store_sink, &own_run, &e.session_id);
                if !cancelled.is_empty() {
                    for event in cancelled {
                        emit_coalesced(&app_sink, &coalescer_sink, event);
                    }
                    tray::refresh(&app_sink);
                }
                return;
            }
            if e.kind == providers::UNANSWERED_APPROVAL && team_worker {
                worker_approvals::stop_unanswered(team_worker, &own_run, &e);
                return;
            }
            if e.kind == "text" {
                if let Ok(mut text) = assistant_sink.lock() {
                    text.push_str(&e.text);
                    bounded_tail(&mut text, 512 * 1024);
                }
            } else {
                let saved = if e.kind == "subagent" {
                    subagents_sink
                        .lock()
                        .map_err(|error| error.to_string())
                        .and_then(|mut children| children.record(&store_sink, &run_id, &mut e))
                } else if matches!(
                    e.kind.as_str(),
                    "approval" | "approval_cancelled" | "input_request" | "input_cancelled"
                ) {
                    let saved = record_request_event(&store_sink, &own_run, team_worker, &goal_agents_sink, &mut e);
                    if saved.is_ok() && e.kind == "approval" {
                        if let Some(request_id) = &e.request_id {
                            let lasting_only = e.data.as_ref().is_some_and(|data| data[providers::LASTING_ONLY] == true);
                            bots::approval_requested(&app_sink, &e.session_id, request_id, &e.text, lasting_only);
                        }
                        tray::refresh(&app_sink);
                    }
                    saved
                } else {
                    store_sink
                        .lock()
                        .map_err(|error| error.to_string())
                        .and_then(|db| {
                            save_agent_activity(&db, &assistant_sink, &mut e, usage.as_ref())
                        })
                };
                if let Err(error) = saved {
                    if let Ok(mut slot) = errors_sink.lock() {
                        *slot = Some(error);
                    }
                    if matches!(e.kind.as_str(), "goal" | "goal_input") {
                        if let Ok(registry) = goal_agents_sink.lock() {
                            if let Some(agent) = registry.get(&e.session_id) {
                                let _ = agent.send(RunInput::Stop);
                            }
                        }
                    }
                }
            }
            if e.kind == "goal_ready" {
                let result = errors_sink
                    .lock()
                    .map_err(|_| "Goal persistence is unavailable.".to_string())
                    .and_then(|error| {
                        if let Some(error) = error.as_ref() {
                            Err(error.clone())
                        } else {
                            e.data
                                .clone()
                                .filter(|v| !v.is_null())
                                .map(serde_json::from_value)
                                .transpose()
                                .map_err(|_| "Invalid goal metadata.".to_string())
                        }
                    });
                if let Ok(mut slot) = goal_reply_sink.lock() {
                    if let Some(reply) = slot.take() {
                        let _ = reply.send(result);
                    }
                }
            }
            if matches!(
                e.kind.as_str(),
                "approval" | "approval_cancelled" | "input_request" | "input_cancelled"
            ) {
                architect::activity(&app_sink, &e.session_id, team_sink.as_ref());
            }
            // Cloned only for the turn boundary below.
            let completed = (e.kind == "turn_complete").then(|| e.session_id.clone());
            emit_coalesced(&app_sink, &coalescer_sink, e);
            if let Some(changes_sid) = completed {
                if let Some(tracker) = &tracker_sink {
                    let capture = blocking_snapshot(|| {
                        tracker
                            .lock()
                            .ok()
                            .and_then(|mut tracker| {
                                let last_write = tracker.last_write();
                                tracker.boundary().map(|capture| (capture, last_write))
                            })
                    });
                    if let Some((capture, last_write)) = capture {
                        persist_turn_changes(&app_sink, &store_sink, &changes_sid, capture, last_write);
                    }
                }
            }
        });
        // Build host tools only when needed; a Council seat receives an exact,
        // task-scoped filtered catalog with a second check at handler dispatch.
        let scoped_reviewer = matches!(
            config.reviewer_policy.as_ref(),
            Some(architect::reviewer_security::ReviewerToolPolicy::Scoped(_))
        );
        let native_read_only = matches!(
            config.reviewer_policy.as_ref(),
            Some(architect::reviewer_security::ReviewerToolPolicy::NativeReadOnly)
        );
        let native_child_coordinator = native_read_only
            && team.as_ref().is_some_and(|admission| admission.parent == session_id)
            && store.lock().ok().and_then(|db|
                architect::native_child_coordinator_admitted(&db, &session_id).ok()
            ).unwrap_or(false);
        let native_leaf_reviewer = native_read_only
            && team.as_ref().is_some_and(|admission| admission.parent != session_id);
        let native_council_epoch = native_desktop.filter(|run| !run.assignment).map(|run| run.epoch);
        let (host, team_tools_missing, reviewer_host_error, native_host_kind) =
            if native_desktop.is_some_and(|run| run.assignment) && native_read_only {
                // The native gateway admitted this exact SuperAgent assignment.
                // Never mix these scoped tools with Council, Architect, generic
                // host tools, or a normal Full Access Worker.
                let run = native_desktop.expect("native assignment has a desktop epoch");
                if team.is_some() {
                    (None, false, Some("Native SuperAgent assignment cannot share a Council/Architect host.".into()), None)
                } else {
                    match superagent::write_grants::host(
                        app.clone(), session_id.clone(), stopped.clone(), run.epoch,
                    ).and_then(|existing| superagent::subagents::extend_host(
                        existing, app.clone(), session_id.clone(), stopped.clone(), run.epoch,
                    )) {
                        Ok(host) => {
                            let kind = host.as_ref().map(|_| providers::NativeReviewerHostKind::SuperAgentScoped);
                            (host, false, None, kind)
                        }
                        Err(error) => (None, false, Some(error), None),
                    }
                }
            } else if native_council_epoch.is_none() && (native_child_coordinator || native_leaf_reviewer) {
                // Build only the Architect's app-owned task host. In particular,
                // do NOT append the general bot, shell, deployment or MCP catalogs.
                let host = team.as_ref().and_then(|admission| {
                    architect::host(app.clone(), session_id.clone(), stopped.clone(), admission)
                });
                let missing = host.is_none();
                let filtered = config.reviewer_policy.as_ref()
                    .ok_or_else(|| "policy_unsupported: native reviewer policy is missing.".to_string())
                    .and_then(|policy| if native_child_coordinator {
                        policy.restrict_child_coordinator_host(host)
                    } else {
                        policy.restrict_host(host)
                    });
                match filtered {
                    Ok(filtered) => {
                        let kind = filtered.as_ref().map(|_| if native_child_coordinator {
                            providers::NativeReviewerHostKind::ChildCoordinator
                        } else {
                            providers::NativeReviewerHostKind::Evidence
                        });
                        (filtered, missing, None, kind)
                    }
                    Err(error) => (None, missing, Some(error), None),
                }
            } else if !config.reviewer_boundary || scoped_reviewer {
                let host = if let Some(admission) = team.as_ref() {
                    architect::host(app.clone(), session_id.clone(), stopped.clone(), admission)
                        .map(|host| {
                            // Task tools are for leads; do not expand native Council reviewer authority.
                            if admission.parent == session_id && !config.reviewer_boundary {
                                agent_tools::with_app_host(host, agent_tools::host(app.clone(), session_id.clone(), stopped.clone()))
                            } else {
                                host
                            }
                        })
                } else {
                    Some(agent_tools::host(app.clone(), session_id.clone(), stopped.clone()))
                };
                let missing = team.is_some() && host.is_none();
                let host = agent_tools::with_jev(host, app.clone(), session_id.clone(), stopped.clone());
                let host = bots::tools::with_bot(host, app.clone(), session_id.clone(), stopped.clone());
                let host = schedules::tools::with_schedules(host, app.clone(), session_id.clone(), stopped.clone());
                let host = simulator::tools::with_simulator_for(host, app.clone(), session_id.clone(), stopped.clone());
                let host = vm::tools::with_vm(host, app.clone(), session_id.clone(), stopped.clone());
                // Keep native Colab tools outside reviewer and managed-team authority.
                let host = if cloud || config.reviewer_boundary || team.is_some() { host } else { cloud::colab_tools::with_colab(host, app.clone(), session_id.clone(), stopped.clone()) };
                let host = remote::orchestrate::with_machines(host, app.clone(), session_id.clone(), stopped.clone(), team.is_some());
                let host = design::with_design(host, app.clone(), session_id.clone(), stopped.clone());
                let host = if cloud { host } else { progress::with_progress(host, app.clone(), session_id.clone(), stopped.clone()) };
                let host = cloud::deploy::with_deploy(host, app.clone(), session_id.clone(), stopped.clone());
                let host = Some(agent_tools::with_preview(host, app.clone(), session_id.clone(), stopped.clone()));
                let host = Some(turn_changes::with_host(host, tracker.clone(), stopped.clone()));
                let host = Some(session_titles::with_host(title_run.as_ref(), host, stopped.clone()));
                if config.reviewer_boundary {
                    let result = config.reviewer_policy.as_ref()
                        .ok_or_else(|| "policy_unsupported: reviewer policy is missing.".to_string())
                        .and_then(|policy| policy.restrict_host(host));
                    match result {
                        Ok(filtered) => (filtered, missing, None, None),
                        Err(error) => (None, missing, Some(error), None),
                    }
                } else {
                    (host, missing, None, None)
                }
            } else if matches!(
                config.reviewer_policy.as_ref(),
                Some(architect::reviewer_security::ReviewerToolPolicy::NativeReadOnly)
            ) {
                // Revalidate task-owned native reviewer authority on each tool
                // call. Child coordinators receive only their isolated Architect
                // dispatch/finish tools; reviewer leaves receive only evidence.
                let built = team.as_ref().map(|admission| {
                    architect::native_reviewer_host(
                        app.clone(), session_id.clone(), stopped.clone(), admission, native_council_epoch,
                    )
                }).transpose();
                match built {
                    Ok(Some((host, coordinator))) => {
                        let kind = host.as_ref().map(|_| if coordinator {
                            providers::NativeReviewerHostKind::ChildCoordinator
                        } else {
                            providers::NativeReviewerHostKind::Evidence
                        });
                        (host, false, None, kind)
                    }
                    Ok(None) => (None, false, None, None),
                    Err(error) => (None, false, Some(error), None),
                }
            } else {
                (None, false, None, None)
            };
        // Only a trusted, schema-filtered native reviewer host may carry the
        // provider-level host token. It is never derived from a prompt or bot.
        config.native_reviewer_host = native_host_kind;
        // What the next turn's warm agent needs: this launch and the tools it listed.
        // Team workers rarely get a follow-up, and their warm agents would push out the
        // architect's, whose review turn starts as soon as they settle.
        let warm_next = (providers::warms(&config) && !managed_worker && !cloud && native_desktop.is_none()).then(|| {
            let tools = host.as_ref().map(|host| (host.tools.clone(), host.approval_tools.clone())).unwrap_or_default();
            (config.clone(), tools)
        });
        // The harness and model this run used, for model health.
        let ran = (config.provider.clone(), config.model.clone());
        let reached_harness = Arc::new(AtomicBool::new(false));
        let loop_took_stop = Arc::new(AtomicBool::new(false));
        let result = if stopped.load(Ordering::SeqCst)
            || native_desktop.is_some_and(|run| !run.is_current())
        {
            stopped.store(true, Ordering::SeqCst);
            Ok(())
        } else if let Some(error) = reviewer_host_error {
            Err(error)
        } else if team_tools_missing {
            Err(
                "Team tools could not be initialized. No unrestricted tool fallback was used."
                    .into(),
            )
        } else {
            if !cloud_attach && store.lock().is_ok_and(|db| {
                db.record_requested_model(turn_message_id, &config.provider, &config.model, config.reasoning_effort.as_deref()).is_err()
            }) {
                eprintln!("Could not save the requested model for this turn.");
            }
            if let Some(run) = native_desktop {
                providers::run_with_desktop_tools(
                    config, sink, rx, host, reached_harness.clone(), loop_took_stop.clone(),
                    providers::DesktopProviderRun::new(run.epoch, stopped.clone()),
                ).await
            } else {
                providers::run_with_tools_reporting(config, sink, rx, host, reached_harness.clone(), loop_took_stop.clone()).await
            }
        };
        if native_desktop.is_some() {
            providers::end_lingering(&session_id).await;
        }
        flush_coalesced(&app, &coalescer);
        if cloud && app.state::<AppState>().shutdown.load(Ordering::SeqCst) != 0 {
            // The remote run continues; the next launch re-attaches to it.
            if let Ok(mut registry) = agents.lock() {
                registry.remove(&session_id);
            }
            return;
        }
        if let Ok(mut slot) = goal_reply.lock() {
            if let Some(reply) = slot.take() {
                let _ =
                    reply.send(Err(result.as_ref().err().cloned().unwrap_or_else(|| {
                        "Codex did not acknowledge the goal operation.".into()
                    })));
            }
        }
        let turn_duration_ms = turn_started.elapsed().as_millis().min(i64::MAX as u128) as i64;
        // The terminal change marker must follow the final assistant response,
        // including harnesses that emit no native completion boundary.
        if let Err(error) = store
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|db| flush_assistant(&db, &session_id, &assistant))
        {
            if let Ok(mut slot) = persistence_error.lock() {
                *slot = Some(error);
            }
        }
        if let Some(tracker) = tracker {
            if let Ok(Some((capture, last_write))) = tauri::async_runtime::spawn_blocking(move || {
                tracker.lock().ok().and_then(|mut tracker| {
                    let last_write = tracker.last_write();
                    tracker.finish().map(|capture| (capture, last_write))
                })
            })
            .await
            {
                persist_turn_changes(&app, &store, &session_id, capture, last_write);
            }
        }
        if cloud {
            // The run's messages are saved; now its changes come back, before the turn ends,
            // so a queued follow-up starts from them. Until that is done the run stays
            // re-attachable (its run ID is kept), so a quit or an outage loses nothing.
            let (cloud_app, cloud_id) = (app.clone(), session_id.clone());
            if let Err(error) = blocking(move || cloud_agents::tasks::after_run(&cloud_app, &cloud_id)).await {
                eprintln!("Cloud agents: could not finish a cloud run yet: {error}");
            }
            let unfinished = store.lock().ok().and_then(|db| cloud_agents::load(&db, &session_id).ok().flatten()).is_some_and(|cloud| cloud.active());
            if unfinished && app.state::<AppState>().shutdown.load(Ordering::SeqCst) != 0 {
                if let Ok(mut registry) = agents.lock() {
                    registry.remove(&session_id);
                }
                return;
            }
        }
        // Match the registry -> store lock order used for Start and Stop. Stop
        // cannot arrive between the final stage decision and registry removal.
        let mut registry = registry_locks::lock_agents(&agents).ok();
        if native_desktop.is_some() && !registry.as_ref().is_some_and(|entries| {
            entries.get(&session_id).is_some_and(|run| run.run_id == settle_id)
        }) {
            // Cannot persist or remove another run's state after losing the
            // registry identity. This applies only to the scoped lane.
            return;
        }
        if loop_took_stop.load(Ordering::SeqCst) && team_worker {
            worker_approvals::stop_taken(&settle_id);
        }
        let mut settled = worker_marker.settle(stopped.load(Ordering::SeqCst));
        if settled.reason.is_some() && store.lock().ok().is_some_and(|db| architect::stopped_by_team(&db, team.as_ref(), &session_id)) {
            settled = worker_approvals::Settled { stopped: true, ..Default::default() };
        }
        let unresolved = settled.reason.clone();
        let was_stopped = (settled.stopped && unresolved.is_none()) || native_desktop.is_some_and(|run| !run.is_current());
        show_settled_stop(&app, &store, settled);
        // Provider completion revokes callbacks too; a delayed collaboration/MCP
        // request must not write into the next run while the team remains active.
        stopped.store(true, Ordering::SeqCst);
        let mut successful = result.is_ok() && !was_stopped && unresolved.is_none();
        // Only the harness's own outcome counts for model health (Settings → Model routing): a stop
        // says nothing, and PandaCode's own failures before the harness (validation, attachments,
        // connections, team tools) are not the model's.
        // A refused saved session is stale local state, not a model failure.
        let refused_resume = !was_stopped
            && reached_harness.load(Ordering::SeqCst)
            && result.as_ref().err().is_some_and(|error| stale_resume::refused(&resumed.0, resumed.1.as_deref(), error));
        let provider_error = match &result {
            Err(error) if !was_stopped && !refused_resume && unresolved.is_none() && reached_harness.load(Ordering::SeqCst) => Some(error.to_string()),
            _ => None,
        };
        if let Some(error) = &provider_error {
            model_health::record_failure(&ran.0, &ran.1, error);
        } else if successful {
            model_health::record_success(&ran.0, &ran.1);
        }
        if refused_resume {
            let reported = reported_session.lock().ok().and_then(|id| id.clone());
            let ids: Vec<&str> = resumed.1.as_deref().into_iter().chain(reported.as_deref()).collect();
            if let Err(error) = store.lock().map_err(|e| e.to_string()).and_then(|db| stale_resume::recover(&db, &session_id, &ids)) {
                eprintln!("Could not clear a refused saved session: {error}");
            }
        }
        let mut children = subagents.lock().ok();
        if let Ok(db) = store.lock() {
            let child_status = if was_stopped || successful {
                "stopped"
            } else {
                "failed"
            };
            let (changed, saved) = children
                .as_mut()
                .map(|children| children.finish(&db, &session_id, child_status))
                .unwrap_or_else(|| {
                    (
                        Vec::new(),
                        Err("Could not lock subagent snapshots.".to_string()),
                    )
                });
            for child in changed {
                let mut activity = event(&session_id, "subagent", "");
                activity.data = serde_json::to_value(child).ok();
                let _ = app.emit("agent-event", activity);
            }
            if let Err(error) = saved {
                if let Ok(mut slot) = persistence_error.lock() {
                    *slot = Some(error);
                }
            }
            // Success, provider failure, and explicit cancellation all return
            // through here. Startup recovery intentionally leaves unknown time null.
            if let Err(error) = if turn_message_id != 0 {
                db.finish_turn(&session_id, turn_message_id, turn_duration_ms)
            } else {
                Ok(())
            } {
                if let Ok(mut slot) = persistence_error.lock() {
                    *slot = Some(error);
                }
            }
            if let Err(error) = db.finish_tools(&session_id) {
                if let Ok(mut slot) = persistence_error.lock() {
                    *slot = Some(error);
                }
            }
            if let Err(error) = flush_assistant(&db, &session_id, &assistant) {
                if let Ok(mut slot) = persistence_error.lock() {
                    *slot = Some(error);
                }
            }
            successful &= persistence_error
                .lock()
                .map(|error| error.is_none())
                .unwrap_or(false);
            if let Ok(task) = db.session(&session_id) {
                if let Some(mut goal) = task.goal_state.filter(|g| g.status == "active") {
                    goal.status = "paused".into();
                    if db.record_goal(&session_id, Some(&goal)).is_ok() {
                        let mut e = event(&session_id, "goal", "");
                        e.data = serde_json::to_value(goal).ok();
                        let _ = app.emit("agent-event", e);
                    }
                }
            }
            if let Err(error) = db.finish_task_operation(
                &session_id,
                successful,
                was_stopped,
                restore_stage.as_deref(),
            ) {
                successful = false;
                if let Ok(mut slot) = persistence_error.lock() {
                    *slot = Some(error);
                }
            }
            if successful {
                if let Some(through) = context_handoff {
                    let resumed = db
                        .session(&session_id)
                        .is_ok_and(|task| task.resume_id.is_some_and(|id| !id.trim().is_empty()));
                    if resumed {
                        if let Err(error) = context_recovery::acknowledge(&db, &session_id, through)
                        {
                            successful = false;
                            if let Ok(mut slot) = persistence_error.lock() {
                                *slot = Some(error);
                            }
                        }
                    }
                }
            }
            if let Some(title) = &title_run {
                if title.finish(&db, successful).unwrap_or(false) {
                    let _ = app.emit("sessions-changed", ());
                }
            }
        } else {
            successful = false;
        }
        if let Ok(error) = persistence_error.lock() {
            if let Some(error) = error.as_ref() {
                let _ = app.emit(
                    "agent-event",
                    event(
                        &session_id,
                        "error",
                        &format!("Could not save this conversation: {error}"),
                    ),
                );
            }
        }
        if let Some(registry) = registry.as_mut() {
            if let Some(agent) = registry.get(&session_id) {
                if let Ok(mut approvals) = agent.approvals.lock() {
                    approvals.clear();
                }
                if let Ok(mut pending) = agent.pending_requests.lock() {
                    pending.clear();
                }
            }
            registry.remove(&session_id);
            if registry.is_empty() {
                memory::release_soon();
            }
        }
        let done = if was_stopped {
            "Turn stopped"
        } else if successful {
            "Turn complete"
        } else {
            "Turn failed"
        };
        // Before `done`, so the window's tray_seen for the open task lands after it.
        tray::finished(&app, &session_id, was_stopped, successful);
        // Report the actual native outcome even when a window missed the preceding events.
        let outcome = if was_stopped { "stopped" } else if successful { "successful" } else { "failed" };
        let mut end = event(&session_id, "done", done);
        end.data = Some(serde_json::json!({ "outcome": outcome }));
        let _ = app.emit("agent-event", end);
        remote::run_finished(&app, &session_id, successful, was_stopped, done);
        // A wake turn that never reached the agent gives its claim back (at-least-once).
        let restored = kind.is_some() && turn_message_id != 0 && store.lock().ok().is_some_and(|db| remote::orchestrate::restore_wake(&db, &session_id, turn_message_id).unwrap_or(false));
        // Settled machine threads wake this task now that it is idle.
        remote::orchestrate::parent_finished(&app, &session_id, was_stopped, restored);
        // Schedules are independent of the bot's native Council completion gate.
        if !was_stopped {
            schedules::run_finished(&app, &session_id, successful);
        }
        // Serve has no window: link pull requests and send the next queued message natively.
        if headless::active() {
            let (pr_app, pr_session) = (app.clone(), session_id.clone());
            tauri::async_runtime::spawn(async move {
                if successful {
                    if let Err(error) =
                        github_detect_pull_request(pr_app.state::<AppState>(), pr_session).await
                    {
                        eprintln!("serve: pull request detection failed: {error}");
                    }
                }
            });
            // Only a clean run end delivers the next queued message; failed, stopped and
            // limited runs hold it, as on the desktop.
            if successful && !was_stopped {
                headless::drain_queue(app.clone(), session_id.clone());
            }
        }
        // Keep Start blocked until the old run's final event has been queued.
        // Otherwise its delayed `done` can finish a newly started UI stream.
        drop(children);
        // Read before the team scheduler can start this task's next turn.
        let launch = providers::warm_epoch(&session_id);
        if let Some(registry) = registry.as_ref().filter(|_| native_desktop.is_none_or(NativeDesktopRun::is_current)) {
            if let Some(reason) = &unresolved {
                architect::completed_after_request_failure(&app, &session_id, team.as_ref(), reason, registry);
            } else if refused_resume {
                // Keep the existing Extended callback admission and unresolved outcome path.
                architect::completed_after_request_failure(&app, &session_id, team.as_ref(), stale_resume::MESSAGE, registry);
            } else {
                architect::completed(&app, &session_id, team.as_ref(), successful, was_stopped, provider_error.as_deref(), registry);
            }
        }
        drop(registry);
        // A turn's approval requests expire even if Council is still reviewing
        // or the user stopped the run. This must precede deferred final callbacks.
        bots::gateway::turn_ended(&session_id);
        // Inspect the exact native root only after Architect persisted its
        // seat result. The ordinary Channel callback below keeps its order.
        if let Some(run) = native_desktop.filter(|run| !run.assignment && run.is_current()) {
            if let Err(error) = superagent::council_adapter::finalize_after_native_run_from_app(&app, &session_id, run.epoch) {
                eprintln!("SuperAgent Council finalization failed: {error}");
            }
        }
        if successful && !was_stopped && unresolved.is_none() && !refused_resume {
            if let Some(run) = native_desktop.filter(|run| run.assignment && run.is_current()) {
                match superagent::council_adapter::settle_required_worker_for_review(&store, &session_id, run.epoch) {
                    Ok(true) if run.is_current() => {
                        if let Err(error) = superagent::council_adapter::start_after_worker_completion(&app, &session_id, run.epoch) {
                            eprintln!("SuperAgent Council dispatch failed: {error}");
                        }
                    }
                    Ok(_) => {},
                    Err(error) => eprintln!("SuperAgent pre-Council settlement failed: {error}"),
                }
            }
        }
        // The Architect must persist its final Council verdict before bot callbacks
        // inspect it; otherwise an asynchronous bot finish may race the Team save
        // and strand a genuinely completed Channel Council delivery.
        if !was_stopped {
            match native_desktop {
                Some(run) if run.assignment && run.is_current() =>
                    bots::run_finished_with_desktop_epoch(&app, &session_id, successful, run.epoch),
                Some(_) => {},
                None => bots::run_finished(&app, &session_id, successful),
            }
        }
        superagent::scheduler::wake();
        // Start the next turn's agent now, so a follow-up skips the CLI's own startup.
        if let (true, Some((mut next, (tools, approvals)))) = (successful && !was_stopped, warm_next) {
            // A turn that ended without any reply (seen after background commands) may have
            // left the session in a state a spare would inherit: start the next one fresh.
            let replied = store.lock().ok().and_then(|db| db.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 AND role='assistant' AND id>(SELECT COALESCE(MAX(id),0) FROM messages WHERE session_id=?1 AND role IN ('user','coordination')))",
                [&session_id],
                |row| row.get::<_, bool>(0),
            ).ok()).unwrap_or(false);
            // A lead whose workers are still unsettled is woken only after they settle, often
            // past the spare's idle limit: skip the spare (the wake starts cold, ~1.4 s).
            let lead = team.as_ref().is_some_and(|admission| admission.parent == session_id);
            let waiting_on_workers = lead && store.lock().ok().and_then(|db| architect::load(&db, &session_id).ok().flatten()).is_some_and(|snapshot| {
                snapshot.workers.iter().any(|worker| !worker.abandoned && architect::unsettled(&worker.status))
            });
            let task = store.lock().ok().filter(|_| replied && !waiting_on_workers).and_then(|db| db.session(&session_id).ok());
            if let Some(task) = task {
                next.resume_id = task.resume_id;
                next.model = task.model;
                next.mode = task.mode;
                next.reasoning_effort = task.reasoning_effort;
                next.prompt.clear();
                next.images.clear();
                tauri::async_runtime::spawn(async move {
                    let _ = providers::prewarm_agent(next, tools, approvals, launch).await;
                });
            }
        }
    });
    Ok(())
}
fn runs_team_maintenance(state: &AppState, session_id: &str) -> Result<bool> {
    let agents = state.agents.lock().map_err(|e| e.to_string())?;
    Ok(agents.get(session_id).is_some_and(|agent| agent.team_maintenance))
}
#[tauri::command]
async fn stop_session(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<()> {
    if remote::mirror::stop(&app, &state, &session_id).await?.is_some() {
        return Ok(());
    }
    remote::orchestrate::task_stopped(&app, &session_id);
    let is_team = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        // Saved before the run hears of it: a quit right after Stop must not leave the
        // task looking interrupted by the restart (which a machine-thread wake resumes).
        store.request_stop(&session_id)?;
        architect::load(&store, &session_id)?.is_some()
    };
    if is_team && !runs_team_maintenance(&state, &session_id)? {
        architect::architect_control(app, state, session_id, "stop".into()).await?;
        return Ok(());
    }
    if cloud_agents::transport::is_cloud(&session_id) {
        cloud_agents::tasks::stop_run(&app, &session_id);
    }
    if let Some(tx) = state
        .agents
        .lock()
        .map_err(|e| e.to_string())?
        .get(&session_id)
    {
        tx.send(RunInput::Stop)
            .map_err(|_| "Agent has stopped.".to_string())?;
    }
    Ok(())
}
#[tauri::command]
async fn respond_approval(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    request_id: String,
    approved: bool,
) -> Result<()> {
    respond_approval_from(app, state, session_id, request_id, approved, window.label() == "main").await
}

/// Remote peers, browser bridge, and bot-wide replies cannot approve a
/// native desktop Worker; an ordinary task retains its existing approval path.
pub(crate) async fn respond_nonlocal_approval(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    request_id: String,
    approved: bool,
) -> Result<()> {
    respond_approval_from(app, state, session_id, request_id, approved, false).await
}

async fn respond_approval_from(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    request_id: String,
    approved: bool,
    local_native: bool,
) -> Result<()> {
    if remote::route(&app, &state, &session_id, "approval.respond", serde_json::json!({"requestId": request_id, "approve": approved})).await?.is_some() {
        return Ok(());
    }
    let agents = state.agents.lock().map_err(|e| e.to_string())?;
    let tx = agents
        .get(&session_id)
        .ok_or("This agent is no longer running.")?;
    tx.respond_approval_from(&state.store, &session_id, request_id, approved, local_native)
}
#[tauri::command]
async fn list_providers(app: tauri::AppHandle, force: Option<bool>, device_id: Option<String>) -> Result<serde_json::Value> {
    let force = force.unwrap_or(false);
    if let Some(remote) = remote::catalog::providers(&app, device_id, force).await? {
        return Ok(remote);
    }
    serde_json::to_value(listed_providers(force).await).map_err(|e| e.to_string())
}
/// This computer's harnesses for the app, from path lookups only: each version is the
/// remembered one, else "". Versions unknown or due for a check are probed in the background and
/// arrive as the `provider-versions` event, `{ versions: { [providerId]: string }, done: bool }`
/// ('' for a failed or timed-out probe; `done` once no round is pending), announced by
/// `announce_provider_versions`.
async fn listed_providers(force: bool) -> Vec<providers::ProviderInfo> {
    forget_provider_details(force);
    tauri::async_runtime::spawn_blocking(providers::discover_now).await.unwrap_or_default()
}
/// This computer's harnesses with every version answered (joins the background probe and waits
/// up to 8 s for versions never asked; the saved cache usually answers). For callers that show
/// versions but cannot hear `provider-versions`.
pub(crate) async fn local_providers(force: bool) -> Vec<providers::ProviderInfo> {
    forget_provider_details(force);
    tauri::async_runtime::spawn_blocking(providers::discover)
        .await
        .unwrap_or_default()
}
/// Sends every CLI version round's report to the webview as `provider-versions`.
fn announce_provider_versions(app: tauri::AppHandle) {
    providers::set_version_announcer(move |report| {
        // Called by the probe thread with no lock held.
        if let Err(error) = app.emit("provider-versions", &report) {
            eprintln!("PandaCode: could not announce CLI versions: {error}");
        }
    });
}
/// `force` drops the cached ACP catalogs and CLI versions (failures included).
fn forget_provider_details(force: bool) {
    if force {
        providers::acp_catalog::invalidate("antigravity");
        providers::acp_catalog::invalidate("grok");
        providers::acp_catalog::invalidate("devin");
        providers::acp_catalog::invalidate("zcode");
        providers::acp_catalog::invalidate("hermes");
        providers::acp_catalog::invalidate("cursor");
        providers::forget_versions();
    }
}
#[tauri::command]
async fn list_provider_models(app: tauri::AppHandle, provider: String, force: Option<bool>, device_id: Option<String>) -> Result<serde_json::Value> {
    let force = force.unwrap_or(false);
    if let Some(remote) = remote::catalog::models(&app, device_id, &provider, force).await? {
        return Ok(remote);
    }
    serde_json::to_value(local_provider_models(&provider, force).await?).map_err(|e| e.to_string())
}
pub(crate) async fn local_provider_models(provider: &str, force: bool) -> Result<Vec<providers::ModelInfo>> {
    if force { providers::acp_catalog::invalidate(provider); }
    providers::list_models(provider).await
}

#[tauri::command]
async fn respond_user_input(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    request_id: String,
    response: serde_json::Value,
) -> Result<()> {
    if response.to_string().len() > 32 * 1024 {
        return Err("Response is too large.".into());
    }
    if remote::route(&app, &state, &session_id, "input.respond", serde_json::json!({"requestId": request_id, "response": response})).await?.is_some() {
        return Ok(());
    }
    let reply = {
        let agents = state.agents.lock().map_err(|e| e.to_string())?;
        let agent = agents
            .get(&session_id)
            .ok_or("This agent is no longer running.")?;
        let pending = agent.approvals.lock().map_err(|e| e.to_string())?;
        if agent.stopped.load(Ordering::SeqCst) || !pending.contains(&request_id) {
            return Err("This question is no longer pending.".into());
        }
        let original_id = request_id
            .strip_prefix(&format!("{}:", agent.run_id))
            .ok_or("This question belongs to an earlier run.")?
            .to_owned();
        let (tx, rx) = tokio::sync::oneshot::channel();
        agent
            .send(RunInput::UserInput {
                request_id: original_id,
                response,
                reply: Some(tx),
            })
            .map_err(|_| "Agent has stopped.".to_string())?;
        rx
    };
    // Keep the form pending until the protocol validates the answer. An enqueue
    // acknowledgement alone could discard a rejected answer during streaming.
    let accepted = tokio::time::timeout(std::time::Duration::from_secs(15), reply)
        .await
        .map_err(|_| "The agent did not acknowledge the answer. Try again.".to_owned())?
        .map_err(|_| "The agent stopped before accepting the answer.".to_owned())?;
    accepted?;
    let agents = state.agents.lock().map_err(|e| e.to_string())?;
    if let Some(agent) = agents.get(&session_id) {
        let mut approvals = agent.approvals.lock().map_err(|e| e.to_string())?;
        let mut pending_requests = agent.pending_requests.lock().map_err(|e| e.to_string())?;
        remove_pending_request(&mut approvals, Some(&mut pending_requests), &request_id);
        state.store.lock().map_err(|e| e.to_string())?.status(
            &session_id,
            if approvals.is_empty() { "running" } else { "waiting" },
        )?;
    }
    Ok(())
}

#[tauri::command]
async fn list_agent_integrations(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
) -> Result<integrations::Catalog> {
    integrations::discover(state.root(&project_id, session_id.as_deref())?).await
}

#[tauri::command]
fn list_app_tools() -> serde_json::Value {
    serde_json::json!(agent_tools::catalog()
        .into_iter()
        .chain(agent_tools::enabled_jev_catalog())
        .chain(cloud::colab_tools::enabled_catalog())
        .map(|t| serde_json::json!({"name":t["name"],"description":t["description"]}))
        .collect::<Vec<_>>())
}

#[tauri::command]
async fn open_external_url(url: String) -> Result<()> {
    let parsed = tauri::Url::parse(&url).map_err(|_| "Invalid URL.")?;
    if url.len() > 8192
        || !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("Use an HTTP or HTTPS URL without embedded credentials.".into());
    }
    #[cfg(target_os = "macos")]
    let mut command = tokio::process::Command::new("/usr/bin/open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = tokio::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = tokio::process::Command::new("xdg-open");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    child_env::sanitize(&mut command);
    command
        .arg(parsed.as_str())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let status = tokio::time::timeout(std::time::Duration::from_secs(5), command.status())
        .await
        .map_err(|_| "Opening the link timed out.")?
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Could not open the browser.".into())
    }
}

/// Settings → About → Third-party notices: opens the copy bundled with the app (a fixed
/// resource path, never webview input) as plain text in the system's text viewer.
#[tauri::command]
async fn open_third_party_notices(app: tauri::AppHandle) -> Result<()> {
    let path = app
        .path()
        .resource_dir()
        .map_err(|_| "Could not find the app's bundled files.")?
        .join("THIRD_PARTY_NOTICES.md");
    if !path.is_file() {
        return Err("The third-party notices are missing from this installation.".into());
    }
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = tokio::process::Command::new("/usr/bin/open");
        command.arg("-t");
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = tokio::process::Command::new("notepad.exe");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = {
        let mut command = tokio::process::Command::new("xdg-open");
        child_env::sanitize(&mut command);
        command
    };
    command
        .arg(&path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn().map_err(|_| "Could not open the third-party notices.")?;
    // Notepad stays open until closed (it is left running), so only an early failure counts.
    match tokio::time::timeout(std::time::Duration::from_secs(5), child.wait()).await {
        Err(_) => Ok(()),
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(_)) => Err("Could not open the third-party notices.".into()),
        Ok(Err(e)) => Err(e.to_string()),
    }
}

/// A sent attachment outside the task's workspace, shown in the file manager. It is only
/// revealed (selected), never opened, so nothing in it runs.
#[tauri::command]
async fn reveal_path(path: String) -> Result<()> {
    let path = PathBuf::from(path);
    if !path.is_absolute() || std::fs::symlink_metadata(&path).is_err() {
        return Err("This attachment is no longer on this computer.".into());
    }
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = tokio::process::Command::new("/usr/bin/open");
        command.arg("-R").arg(&path);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = tokio::process::Command::new("explorer");
        command.arg(format!("/select,{}", path.display()));
        command
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = {
        let folder = if path.is_dir() { path.clone() } else { path.parent().map(PathBuf::from).unwrap_or_else(|| path.clone()) };
        let mut command = tokio::process::Command::new("xdg-open");
        child_env::sanitize(&mut command);
        command.arg(folder);
        command
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    // Explorer reports failure even when it showed the item, so only a launch error counts.
    tokio::time::timeout(std::time::Duration::from_secs(5), command.status())
        .await
        .map_err(|_| "Showing the attachment timed out.")?
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// A sent image or screenshot from the shared capture registry, for the transcript's chips.
#[tauri::command]
async fn prompt_image(app: tauri::AppHandle, id: String) -> Result<Option<String>> {
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?.join("browser-captures");
    blocking(move || prompt_attachments::image_data_url(&dir, &id)).await
}

#[tauri::command]
async fn jj_status(state: State<'_, AppState>, project_id: String, session_id: Option<String>) -> Result<jj::JjStatus> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || jj::status(&root)).await
}
#[tauri::command]
async fn jj_diff(state: State<'_, AppState>, project_id: String, session_id: Option<String>, path: Option<String>) -> Result<String> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || jj::diff(&root, path.as_deref())).await
}
#[tauri::command]
async fn jj_describe(state: State<'_, AppState>, project_id: String, session_id: Option<String>, message: String) -> Result<jj::JjStatus> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || jj::describe(&root, &message)).await
}
#[tauri::command]
async fn jj_new(state: State<'_, AppState>, project_id: String, session_id: Option<String>) -> Result<jj::JjStatus> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || jj::new_change(&root)).await
}
#[tauri::command]
async fn jj_commit(state: State<'_, AppState>, project_id: String, session_id: Option<String>, message: String) -> Result<jj::JjStatus> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || jj::commit(&root, &message)).await
}
#[tauri::command]
async fn jj_log(state: State<'_, AppState>, project_id: String, session_id: Option<String>, limit: Option<usize>) -> Result<Vec<jj::Change>> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || jj::log(&root, limit.unwrap_or(20))).await
}

#[tauri::command]
async fn git_status(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
) -> Result<workspace::GitStatus> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_status(&root)).await
}
#[tauri::command]
async fn git_diff(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    path: Option<String>,
    staged: Option<bool>,
) -> Result<String> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_diff(&root, path, staged.unwrap_or(false))).await
}
#[tauri::command]
async fn git_compare(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    base: String,
    commit: Option<String>,
) -> Result<workspace::GitCompare> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_compare(&root, &base, commit.as_deref())).await
}
#[tauri::command]
async fn git_compare_diff(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    base: String,
    commit: Option<String>,
    path: String,
) -> Result<String> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_compare_diff(&root, &base, commit.as_deref(), &path)).await
}
#[tauri::command]
async fn git_stage(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    paths: Vec<String>,
    staged: bool,
) -> Result<()> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_stage(&root, paths, staged)).await
}
#[tauri::command]
async fn git_commit(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    message: String,
) -> Result<String> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_commit(&root, message)).await
}
/// The native desktop message writer does not approve assignments or commit anything.
/// Restrict it to a local, ordinary task; its provider is outside the team run boundary.
#[tauri::command]
async fn commit_message_generate(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    provider: String,
    model: String,
    staged: Option<bool>,
) -> Result<String> {
    let id = session_id.ok_or("Select a local task to write a commit message.")?;
    let root = {
        let agents = state.agents.lock().map_err(|e| e.to_string())?;
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let session = store.session(&id)?;
        if session.project_id != project_id || session.remote_device.is_some() || session.cloud.is_some() {
            return Err("Commit message generation requires a local task in this project.".into());
        }
        architect::check_manual(&store, &id)?;
        if superagent::read_only_policy(&store, &id)?.is_some() {
            return Err("Commit message generation is unavailable for managed SuperAgent assignments.".into());
        }
        let running = agents.keys().cloned().collect::<Vec<_>>();
        superagent::guard_run_admission(&store, &id, &running)?;
        if agents.contains_key(&id) {
            return Err("Wait for this task to finish before writing a commit message.".into());
        }
        store.workspace_root(&project_id, Some(&id))?
    };
    blocking(move || commit_message::generate(&root, &provider, &model, staged.unwrap_or(true))).await
}

fn create_worktree_task(
    store: &Arc<Mutex<Store>>,
    session_id: &str,
    branch: String,
) -> Result<Session> {
    create_worktree_task_with_defaults(store, session_id, branch, None, false, false)
}
fn create_worktree_task_with_defaults(
    store: &Arc<Mutex<Store>>,
    session_id: &str,
    branch: String,
    base: Option<String>,
    existing: bool,
    inherit_defaults: bool,
) -> Result<Session> {
    let (source, root) = {
        let store = store.lock().map_err(|e| e.to_string())?;
        let source = store.session(session_id)?;
        let root = store.workspace_root(&source.project_id, Some(session_id))?;
        (source, root)
    };
    let worktree = workspace::create_worktree_with(&root, &branch, base.as_deref(), existing)?;
    let store = store.lock().map_err(|e| e.to_string())?;
    let transaction = store
        .db
        .unchecked_transaction()
        .map_err(|e| e.to_string())?;
    let created = (|| {
        let mut source = source.clone();
        if inherit_defaults {
            source.mode = storage::DEFAULT_PERMISSION_MODE.into();
        }
        let task = store.create_worktree_session_on(&source, &worktree.path, Some(&worktree.branch))?;
        if inherit_defaults {
            architect::profiles::apply_default(&store, &task.id)?;
        }
        store.session(&task.id)
    })()
    .map_err(|error| {
        format!(
            "Worktree created at {}, but the task could not be saved: {error}",
            worktree.path.display()
        )
    })?;
    transaction.commit().map_err(|e| e.to_string())?;
    skill_manager::projects_changed();
    Ok(created)
}

#[tauri::command]
async fn create_worktree(
    state: State<'_, AppState>,
    session_id: String,
    branch: String,
    base: Option<String>,
    existing: Option<bool>,
) -> Result<Session> {
    let store = state.store.clone();
    blocking(move || {
        create_worktree_task_with_defaults(&store, &session_id, branch, base, existing.unwrap_or(false), true)
    })
    .await
}

/// Give the current, unstarted task its own checkout instead of a second task.
#[tauri::command]
async fn attach_worktree(
    state: State<'_, AppState>,
    session_id: String,
    branch: String,
    base: Option<String>,
    existing: Option<bool>,
) -> Result<Session> {
    if state.agents.lock().map_err(|e| e.to_string())?.contains_key(&session_id) {
        return Err("Stop the agent before moving this task into a worktree.".into());
    }
    let store = state.store.clone();
    blocking(move || {
        let (source, root) = {
            let store = store.lock().map_err(|e| e.to_string())?;
            if !store.worktree_attachable(&session_id)? {
                return Err("This conversation already started. Create a new task in a worktree instead.".into());
            }
            let source = store.session(&session_id)?;
            let root = store.workspace_root(&source.project_id, Some(&session_id))?;
            (source, root)
        };
        let worktree = workspace::create_worktree_with(&root, &branch, base.as_deref(), existing.unwrap_or(false))?;
        let store = store.lock().map_err(|e| e.to_string())?;
        let attached = store.attach_worktree(&source.id, &worktree.path, &worktree.branch).map_err(|error| {
            format!("Worktree created at {}, but the task could not be updated: {error}", worktree.path.display())
        });
        skill_manager::projects_changed();
        attached
    })
    .await
}

/// The main checkout and this task's worktree, or an error when it has none.
fn worktree_paths(store: &Arc<Mutex<Store>>, session_id: &str) -> Result<(PathBuf, PathBuf, Option<String>)> {
    let store = store.lock().map_err(|e| e.to_string())?;
    let task = store.session(session_id)?;
    if let Some(device) = task.remote_device {
        return Err(format!("This task runs on {}.", device.name));
    }
    let worktree = task.worktree_path.ok_or("This task uses the main checkout.")?;
    let main = store.workspace_root(&task.project_id, None)?;
    Ok((main, PathBuf::from(worktree), task.worktree_branch))
}

#[tauri::command]
async fn worktree_status(state: State<'_, AppState>, session_id: String) -> Result<workspace::WorktreeStatus> {
    let store = state.store.clone();
    blocking(move || {
        let (main, path, branch) = worktree_paths(&store, &session_id)?;
        workspace::worktree_status(&main, &path, branch.as_deref())
    })
    .await
}

#[tauri::command]
async fn merge_worktree(state: State<'_, AppState>, session_id: String) -> Result<workspace::WorktreeMerge> {
    if state.agents.lock().map_err(|e| e.to_string())?.contains_key(&session_id) {
        return Err("Wait for the agent to finish before merging its worktree.".into());
    }
    let store = state.store.clone();
    blocking(move || {
        let (main, path, _) = worktree_paths(&store, &session_id)?;
        workspace::merge_worktree(&main, &path)
    })
    .await
}

#[tauri::command]
async fn remove_worktree(
    state: State<'_, AppState>,
    session_id: String,
    delete_branch: Option<bool>,
) -> Result<workspace::WorktreeRemoval> {
    if state.agents.lock().map_err(|e| e.to_string())?.contains_key(&session_id) {
        return Err("Stop the agent before removing its worktree.".into());
    }
    let (main, path, branch) = worktree_paths(&state.store, &session_id)?;
    // A lingering agent's working directory would block the removal on Windows.
    providers::end_lingering_in(&path).await;
    let removed = blocking(move || workspace::remove_worktree(&main, &path, branch.as_deref(), delete_branch.unwrap_or(false))).await;
    skill_manager::projects_changed();
    removed
}

#[tauri::command]
async fn recreate_worktree(state: State<'_, AppState>, session_id: String) -> Result<Session> {
    let store = state.store.clone();
    blocking(move || {
        let (main, path, branch) = worktree_paths(&store, &session_id)?;
        workspace::recreate_worktree(&main, &path, branch.as_deref())?;
        skill_manager::projects_changed();
        store.lock().map_err(|e| e.to_string())?.session(&session_id)
    })
    .await
}

#[tauri::command]
async fn git_branches(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
) -> Result<workspace::BranchList> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_branches(&root)).await
}

/// Check out another local branch in the task's own checkout; worktree tasks keep their branch.
#[tauri::command]
async fn git_switch_branch(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    branch: String,
) -> Result<workspace::BranchList> {
    if let Some(id) = session_id.as_deref() {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        if store.session(id)?.worktree_path.is_some() {
            return Err("This task works in its own worktree; its branch stays as it is.".into());
        }
    }
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_switch(&root, &branch)).await
}

#[tauri::command]
async fn git_push(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
) -> Result<String> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::git_push(&root)).await
}

/// Images from the picker, a drop or a paste join the same PNG registry as browser
/// screenshots, so `send_message` accepts their IDs unchanged.
#[tauri::command]
async fn import_prompt_image(
    app: tauri::AppHandle,
    path: Option<String>,
    data_url: Option<String>,
    name: Option<String>,
) -> Result<prompt_attachments::ImportedImage> {
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("browser-captures");
    let source = match (path, data_url) {
        (Some(path), _) => prompt_attachments::ImageSource::Path(PathBuf::from(path)),
        (None, Some(data_url)) => prompt_attachments::ImageSource::Data {
            name: name.unwrap_or_default(),
            data_url,
        },
        (None, None) => return Err("Choose an image to attach.".into()),
    };
    blocking(move || prompt_attachments::import_image(&dir, source)).await
}

/// The clipboard image for the composer's paste fallback (WebKitGTK never exposes
/// OS clipboard images as pasted files), or None when the clipboard holds no image.
#[tauri::command]
async fn read_clipboard_image() -> Result<Option<String>> {
    blocking(prompt_attachments::clipboard_image).await
}

#[tauri::command]
async fn read_document(path: String) -> Result<prompt_attachments::DocumentText> {
    blocking(move || prompt_attachments::read_document(std::path::Path::new(&path))).await
}

/// Synchronous on purpose: AppKit's drag pasteboard is read on the main thread.
#[tauri::command]
fn dragged_file_paths() -> Vec<String> {
    prompt_attachments::dragged_file_paths()
}

#[tauri::command]
async fn describe_folder(path: String) -> Result<prompt_attachments::FolderSummary> {
    blocking(move || prompt_attachments::describe_folder(std::path::Path::new(&path))).await
}

/// The project's own app icon for its sidebar rows, as a `data:` URL; None shows the default.
#[tauri::command]
async fn project_icon(state: State<'_, AppState>, project_id: String) -> Result<Option<String>> {
    let path = state.store.lock().map_err(|e| e.to_string())?.projects()?.into_iter().find(|project| project.id == project_id).map(|project| project.path).ok_or("This project no longer exists.")?;
    blocking(move || Ok(project_icon::find(std::path::Path::new(&path)))).await
}
#[tauri::command]
async fn github_repos() -> Result<Vec<github_hub::HubRepo>> {
    blocking(github_hub::repos).await
}
#[tauri::command]
async fn github_repo_pulls(repo: String) -> Result<Vec<github_hub::HubPull>> {
    blocking(move || github_hub::pulls(&repo)).await
}
#[tauri::command]
async fn github_repo_issues(repo: String) -> Result<Vec<github_hub::HubIssue>> {
    blocking(move || github_hub::issues(&repo)).await
}
#[tauri::command]
async fn github_repo_runs(repo: String) -> Result<Vec<github_hub::HubRun>> {
    blocking(move || github_hub::runs(&repo)).await
}
#[tauri::command]
async fn github_run_details(repo: String, id: i64) -> Result<github_hub::RunDetails> {
    blocking(move || github_hub::run_details(&repo, id)).await
}
/// Which local projects check out which GitHub repositories, by their `origin` remote.
#[tauri::command]
async fn github_project_repos(state: State<'_, AppState>) -> Result<Vec<github_hub::ProjectRepo>> {
    let projects = state.store.lock().map_err(|e| e.to_string())?.projects()?;
    blocking(move || Ok(projects.into_iter().filter_map(|project| github_hub::project_repo(std::path::Path::new(&project.path)).map(|repo| github_hub::ProjectRepo { project_id: project.id, repo })).collect())).await
}
/// Clones a repository into a folder the user chose and opens it as a project.
#[tauri::command]
async fn github_clone_repo(state: State<'_, AppState>, repo: String, parent: String) -> Result<Project> {
    let destination = blocking(move || github_hub::clone(&repo, std::path::Path::new(&parent))).await?;
    let project = state.store.lock().map_err(|e| e.to_string())?.add_project(&destination);
    skill_manager::projects_changed();
    project
}

#[tauri::command]
async fn github_status(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
) -> Result<github::GithubStatus> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || Ok(github::status(&root))).await
}

#[tauri::command]
async fn github_search(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    query: String,
) -> Result<Vec<github::Item>> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || github::search(&root, &query, 10)).await
}

#[tauri::command]
async fn github_issues(
    state: State<'_, AppState>,
    project_id: String,
    filter: Option<github::IssueFilter>,
) -> Result<Vec<github::Issue>> {
    let root = state.root(&project_id, None)?;
    blocking(move || github::issues(&root, &filter.unwrap_or_default())).await
}

#[tauri::command]
async fn github_resolve(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    numbers: Vec<i64>,
) -> Result<Vec<github::Reference>> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || github::resolve(&root, &numbers)).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkedTask {
    session_id: String,
    link: storage::TaskLink,
}

/// Refresh every linked issue and pull request of a project in one batch.
#[tauri::command]
async fn github_refresh_links(state: State<'_, AppState>, project_id: String) -> Result<Vec<LinkedTask>> {
    let root = state.root(&project_id, None)?;
    let store = state.store.clone();
    blocking(move || {
        let links = store.lock().map_err(|e| e.to_string())?.project_links(&project_id)?;
        if !links.is_empty() {
            let repo = github::repository(&root).map_err(|error| if error.is_empty() { "This project has no GitHub remote.".to_string() } else { error })?;
            let wanted: Vec<(String, i64)> = links.iter().map(|(_, link)| (link.kind.clone(), link.number)).collect();
            let states: Vec<(String, i64, String, String)> = github::link_states(&root, &repo, &wanted)?
                .into_iter()
                .map(|state| (state.kind, state.number, state.state, state.title))
                .collect();
            store.lock().map_err(|e| e.to_string())?.update_link_states(&project_id, &states)?;
        }
        Ok(store
            .lock()
            .map_err(|e| e.to_string())?
            .project_links(&project_id)?
            .into_iter()
            .map(|(session_id, link)| LinkedTask { session_id, link })
            .collect())
    })
    .await
}

#[tauri::command]
async fn set_task_link(
    state: State<'_, AppState>,
    session_id: String,
    kind: String,
    link: Option<storage::TaskLink>,
) -> Result<Session> {
    state
        .store
        .lock()
        .map_err(|e| e.to_string())?
        .set_task_link(&session_id, &kind, link.as_ref())
}

/// Push the task's branch and open a pull request for it, linking the result.
#[tauri::command]
async fn github_create_pull_request(
    state: State<'_, AppState>,
    session_id: String,
    title: String,
    body: String,
    base: String,
) -> Result<Session> {
    let root = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let task = store.session(&session_id)?;
        store.workspace_root(&task.project_id, Some(&session_id))?
    };
    let store = state.store.clone();
    blocking(move || {
        let status = workspace::git_status(&root)?;
        if !status.is_repo {
            return Err("Open a Git repository to create a pull request.".into());
        }
        if !status.files.is_empty() {
            return Err("Commit or stash your changes before opening a pull request. The Changes tab can commit them.".into());
        }
        if status.branch.is_empty() || status.branch == base {
            return Err(format!("Create a branch other than {base} before opening a pull request."));
        }
        workspace::git_push(&root)?;
        let pull = github::create_pull_request(&root, &title, &body, &base, &status.branch)?;
        let link = storage::TaskLink { kind: "pull".into(), number: pull.number, url: pull.url, title: pull.title, state: pull.state, checked_at: 0 };
        store.lock().map_err(|e| e.to_string())?.set_task_link(&session_id, "pull", Some(&link))
    })
    .await
}
/// The task's checkout and its linked pull request number.
fn linked_pull(state: &AppState, session_id: &str) -> Result<(PathBuf, i64)> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    let task = store.session(session_id)?;
    let number = task.pull_request.as_ref().map(|link| link.number).ok_or("This task has no linked pull request.")?;
    Ok((store.workspace_root(&task.project_id, Some(session_id))?, number))
}

#[tauri::command]
async fn github_pull_request(state: State<'_, AppState>, session_id: String) -> Result<github_pull::PullDetail> {
    let (root, number) = linked_pull(&state, &session_id)?;
    blocking(move || github_pull::detail(&root, number)).await
}

#[tauri::command]
async fn github_pull_request_diff(state: State<'_, AppState>, session_id: String) -> Result<github_pull::PullDiff> {
    let (root, number) = linked_pull(&state, &session_id)?;
    blocking(move || github_pull::diff(&root, number)).await
}

/// Merge the task's linked pull request with the chosen method; returns the task with its link updated.
#[tauri::command]
async fn github_merge_pull_request(state: State<'_, AppState>, session_id: String, method: String) -> Result<Session> {
    let (root, number) = linked_pull(&state, &session_id)?;
    github_pull::merge_flag(&method)?;
    let store = state.store.clone();
    blocking(move || {
        let link = github_pull::merge(&root, number, &method)?;
        store.lock().map_err(|e| e.to_string())?.set_task_link(&session_id, "pull", Some(&link))
    })
    .await
}

/// After a turn, link the pull request the agent opened, if any. Returns the task only when it changed.
#[tauri::command]
async fn github_detect_pull_request(state: State<'_, AppState>, session_id: String) -> Result<Option<Session>> {
    let (root, turn, started) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let task = store.session(&session_id)?;
        // An open link stays: the user or an earlier turn chose it.
        if task.pull_request.as_ref().is_some_and(|link| ["open", "draft"].contains(&link.state.as_str())) {
            return Ok(None);
        }
        let mut turn = Vec::new();
        let mut started = 0;
        for message in store.messages(&session_id, None)? {
            if message.role == "user" {
                started = message.created_at;
                break;
            }
            turn.push(message.content);
        }
        if !turn.iter().any(|text| text.contains("/pull/")) {
            return Ok(None);
        }
        (store.workspace_root(&task.project_id, Some(&session_id))?, turn, started)
    };
    let store = state.store.clone();
    blocking(move || {
        let repo = match github::repository(&root) {
            Ok(repo) => repo,
            Err(error) if error.is_empty() => return Ok(None),
            Err(error) => return Err(error),
        };
        let branch = workspace::git_status(&root).map(|status| status.branch).unwrap_or_default();
        let Some(link) = github_pull::detect(&root, &repo, &turn, &branch, started)? else { return Ok(None) };
        let store = store.lock().map_err(|e| e.to_string())?;
        if store.session(&session_id)?.pull_request.is_some_and(|current| current.number == link.number) {
            return Ok(None);
        }
        store.set_task_link(&session_id, "pull", Some(&link)).map(Some)
    })
    .await
}

/// Link an existing pull request, given as a number or URL, to the task.
#[tauri::command]
async fn github_link_pull_request(state: State<'_, AppState>, session_id: String, reference: String) -> Result<Session> {
    if reference.len() > 512 {
        return Err("Enter a pull request number or its GitHub URL.".into());
    }
    let root = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let task = store.session(&session_id)?;
        store.workspace_root(&task.project_id, Some(&session_id))?
    };
    let store = state.store.clone();
    blocking(move || {
        let repo = github::repository(&root).map_err(|error| if error.is_empty() { "This project has no GitHub remote.".to_string() } else { error })?;
        let link = github_pull::lookup(&root, github_pull::parse_reference(&reference, &repo.name_with_owner)?)?;
        store.lock().map_err(|e| e.to_string())?.set_task_link(&session_id, "pull", Some(&link))
    })
    .await
}
#[tauri::command]
async fn manage_workspace_entry(
    state: State<'_, AppState>, project_id: String, session_id: Option<String>,
    action: String, path: String, name: Option<String>,
) -> Result<String> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::manage_entry(&root, &action, &path, name.as_deref())).await
}


#[tauri::command]
async fn write_workspace_file(
    state: State<'_, AppState>, project_id: String, session_id: Option<String>,
    path: String, content: String, expected: String,
) -> Result<()> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::write_file(&root, &path, &content, &expected)).await
}


#[tauri::command]
async fn workspace_file_stamp(
    state: State<'_, AppState>, project_id: String, session_id: Option<String>, path: String,
) -> Result<String> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::file_stamp(&root, &path)).await
}


#[tauri::command]
async fn open_workspace_file(state: State<'_, AppState>, project_id: String, session_id: Option<String>, path: String) -> Result<()> {
    let root = state.root(&project_id, session_id.as_deref())?;
    // Canonical regular file inside the project. A symlink is opened only when its
    // target stays in the checkout, and the path handed to the OS is that target.
    let target = workspace::openable_file(&root, &path)?;
    #[cfg(target_os = "macos")]
    let mut command = tokio::process::Command::new("/usr/bin/open");
    #[cfg(target_os = "windows")]
    let mut command = tokio::process::Command::new("explorer");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut command = tokio::process::Command::new("xdg-open");
    child_env::sanitize(&mut command);
    command.arg(target).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    tokio::time::timeout(std::time::Duration::from_secs(5), command.status()).await.map_err(|_| "Opening the file timed out.")?.map_err(|e| e.to_string())?;
    Ok(())
}


#[tauri::command]
async fn list_files(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    path: Option<String>,
) -> Result<Vec<workspace::FileEntry>> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::list_files(&root, path)).await
}
#[tauri::command]
async fn search_files(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<workspace::FileEntry>> {
    let mirror = match session_id.as_deref() {
        Some(id) => state.store.lock().map_err(|e| e.to_string())?.session(id)?.remote_device.is_some(),
        None => false,
    };
    let root = state.root(&project_id, if mirror { None } else { session_id.as_deref() })?;
    blocking(move || workspace::search_files(&root, query, limit)).await
}
#[tauri::command]
async fn search_text(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    query: String,
    match_case: bool,
    whole_word: bool,
    regex: bool,
) -> Result<workspace::TextSearchResult> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::search_text(&root, &query, match_case, whole_word, regex)).await
}
#[tauri::command]
async fn read_file(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    path: String,
) -> Result<String> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::read_file(&root, path)).await
}
/// A PDF, Word, spreadsheet or image file for the file viewer, sent as raw bytes rather than JSON.
#[tauri::command]
async fn read_document_file(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    path: String,
) -> Result<tauri::ipc::Response> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::read_document_bytes(&root, &path)).await.map(tauri::ipc::Response::new)
}
#[tauri::command]
async fn workspace_image(
    state: State<'_, AppState>,
    project_id: Option<String>,
    session_id: Option<String>,
    path: String,
) -> Result<String> {
    // A question belongs to one task: its images come from that task's checkout only.
    // The file viewer passes the same project and task it read the document with.
    let project_id = match project_id {
        Some(id) => id,
        None => {
            let session_id = session_id.as_deref().ok_or_else(|| "A task is required to show images".to_string())?;
            state.store.lock().map_err(|e| e.to_string())?.session(session_id)?.project_id
        }
    };
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || workspace::image_data_url(&root, &path)).await
}

/// Only recorded image-bearing tool paths for the local session may be served.
#[tauri::command]
async fn tool_image(state: State<'_, AppState>, session_id: String, path: String, max_edge: Option<u32>) -> Result<String> {
    let store = state.store.clone();
    blocking(move || {
        tool_images_auth::ensure_on_this_machine(&store, &session_id)?;
        let key = path.trim().to_owned();
        let root = || {
            let store = store.lock().map_err(|e| e.to_string())?;
            let project_id = store.session(&session_id)?.project_id;
            store.workspace_root(&project_id, Some(&session_id))
        };
        tool_images::load_sized(
            &path,
            root,
            |spellings| tool_images_auth::session_viewed(&store, &session_id, &key, spellings),
            tool_images::TOOL_IMAGE_LIMIT,
            max_edge,
        )
    })
    .await
}

#[tauri::command]
async fn remote_resubscribe(app: tauri::AppHandle) -> Result<()> {
    remote::mirror::subscribe_soon(&app);
    Ok(())
}

#[tauri::command]
async fn remote_workspace_image(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> Result<String> {
    use base64::Engine as _;
    const MAX_IMAGE: usize = 8 * 1024 * 1024;
    let engine = &base64::engine::general_purpose::STANDARD;
    let mut offset = 0_u64;
    let mut mime: Option<String> = None;
    let mut bytes = Vec::new();
    loop {
        let reply = remote::route(&app, &state, &session_id, "task.workspaceImage", serde_json::json!({"path": path, "variant": "full", "offset": offset}))
            .await?
            .ok_or_else(|| "This task does not run on another computer.".to_string())?;
        let chunk_mime = reply["mime"].as_str().ok_or("Invalid workspace image reply.")?;
        if mime.as_deref().is_some_and(|current| current != chunk_mime) {
            return Err("Workspace image type changed while loading.".into());
        }
        mime = Some(chunk_mime.to_owned());
        let total = usize::try_from(reply["total"].as_u64().ok_or("Invalid workspace image size.")?).map_err(|_| "Invalid workspace image size.".to_string())?;
        if total > MAX_IMAGE {
            return Err("Workspace images must be under 8 MiB.".into());
        }
        let chunk_offset = reply["offset"].as_u64().ok_or("Invalid workspace image offset.")?;
        if chunk_offset != offset || chunk_offset != bytes.len() as u64 {
            return Err("Invalid workspace image offset.".into());
        }
        let encoded = reply["data"].as_str().ok_or("Invalid workspace image data.")?;
        let chunk = engine.decode(encoded).map_err(|error| error.to_string())?;
        let done = reply["done"].as_bool().ok_or("Invalid workspace image reply.")?;
        if chunk.is_empty() && !done {
            return Err("Workspace image download made no progress.".into());
        }
        bytes.extend_from_slice(&chunk);
        if bytes.len() > total || (done && bytes.len() != total) {
            return Err("Invalid workspace image length.".into());
        }
        if done {
            break;
        }
        offset = bytes.len() as u64;
    }
    Ok(format!("data:{};base64,{}", mime.ok_or("Invalid workspace image reply.")?, engine.encode(bytes)))
}

#[tauri::command]
async fn resolve_workspace_files(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    paths: Vec<String>,
) -> Result<Vec<file_preview::ResolvedFile>> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || file_preview::resolve_files(&root, paths)).await
}
#[tauri::command]
async fn prepare_file_preview(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    path: String,
) -> Result<file_preview::FilePreview> {
    if state.shutdown.load(Ordering::SeqCst) != 0 {
        return Err("PandaCode is shutting down.".into());
    }
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || app.state::<file_preview::FilePreviews>().prepare(&root, &path)).await
}
#[tauri::command]
async fn get_run_script(
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
) -> Result<Option<run_script::RunScript>> {
    let root = state.root(&project_id, session_id.as_deref())?;
    blocking(move || run_script::inspect(&root)).await
}
/// The task checkout's own fast check, run once at the user's request after a
/// clean turn. Bounded; no plan is a result, not an error.
#[tauri::command]
async fn run_turn_checks(state: State<'_, AppState>, session_id: String) -> Result<serde_json::Value> {
    let (project_id, denial) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let project_id = store.session(&session_id)?.project_id;
        // Ordinary turn checks execute a project-controlled program. A task
        // session must never inherit this ambient process capability from UI
        // preferences, including after Stop or a completed Worker attempt.
        let denial = superagent::ordinary_turn_check_denial(&store, &session_id)?;
        (project_id, denial)
    };
    if let Some(reason) = denial {
        return Ok(serde_json::json!({"checked": false, "reason": reason}));
    }
    let root = state.root(&project_id, Some(&session_id))?;
    blocking(move || Ok(checks::turn_report(&root))).await
}
#[tauri::command]
async fn get_run_script_preview(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
) -> Result<Option<String>> {
    let root = state.root(&project_id, session_id.as_deref())?;
    let inspect_root = root.clone();
    let Some(script) = blocking(move || run_script::inspect(&inspect_root)).await? else {
        return Ok(None);
    };
    if let Some(url) = script.preview_url {
        return Ok(run_script::url_ready(&url).await.then_some(url));
    }
    if let Some(path) = script.preview_path {
        return blocking(move || {
            // Builds may not have produced the file yet. FilePreviews performs
            // containment and type checks before creating an authenticated URL.
            if !root.join(&path).exists() { return Ok(None); }
            app.state::<file_preview::FilePreviews>().prepare(&root, &path).map(|preview| Some(preview.url))
        }).await;
    }
    Ok(None)
}
#[tauri::command]
async fn start_run_script_terminal(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    request_id: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<String> {
    if state.shutdown.load(Ordering::SeqCst) != 0 { return Err("PandaCode is shutting down.".into()); }
    let root = state.root(&project_id, session_id.as_deref())?;
    let terms = state.terminals.clone();
    blocking(move || {
        let state = app.state::<AppState>();
        let _admission = state.agents.lock().map_err(|_| "Agent state is unavailable.")?;
        agent_updates::ensure_not_installing()?;
        if request_id.is_some_and(|id| !agent_tools::agent_ui_request_active(app.state(), id)) {
            return Err("Run request was cancelled before the script could start.".into());
        }
        terminal::start_script(app.clone(), terms, &root, cols, rows)
    }).await
}
#[tauri::command]
async fn start_terminal(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    session_id: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<String> {
    if state.shutdown.load(Ordering::SeqCst) != 0 {
        return Err("PandaCode is shutting down.".into());
    }
    let root = state.root(&project_id, session_id.as_deref())?;
    let terms = state.terminals.clone();
    let start_app = app.clone();
    let terminal_id = blocking(move || {
        let app = start_app;
        let state = app.state::<AppState>();
        let _admission = state
            .agents
            .lock()
            .map_err(|_| "Agent state is unavailable.")?;
        agent_updates::ensure_not_installing()?;
        terminal::start(app.clone(), terms, &root, cols, rows)
    })
    .await?;
    // terminal.list on a phone groups shells by task; the webview adopts the ones it did not
    // open itself (a phone's terminal.open comes through here too).
    if let Some(session_id) = &session_id {
        terminal::tag_output(&terminal_id, session_id);
    }
    let _ = app.emit(
        "terminal-opened",
        TerminalOpened { terminal_id: &terminal_id, project_id: &project_id, session_id: session_id.as_deref() },
    );
    Ok(terminal_id)
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TerminalOpened<'a> {
    terminal_id: &'a str,
    project_id: &'a str,
    session_id: Option<&'a str>,
}
/// One page of a terminal's recorded output, for a webview tab attaching to a running shell.
const TERMINAL_REPLAY_PAGE: usize = 64 * 1024;
#[tauri::command]
async fn read_terminal_output(terminal_id: String, after: u64) -> Result<terminal::OutputChunk> {
    terminal::read_output(&terminal_id, after, TERMINAL_REPLAY_PAGE)
}
#[tauri::command]
async fn write_terminal(
    state: State<'_, AppState>,
    terminal_id: String,
    data: String,
) -> Result<()> {
    let terms = state.terminals.clone();
    blocking(move || terminal::write(&terms, &terminal_id, &data)).await
}
#[tauri::command]
async fn resize_terminal(
    state: State<'_, AppState>,
    terminal_id: String,
    cols: u16,
    rows: u16,
) -> Result<()> {
    terminal::resize(&state.terminals, &terminal_id, cols, rows)
}
#[tauri::command]
async fn get_terminal_preferences() -> Result<terminal_preferences::TerminalPreferences> {
    blocking(move || Ok(terminal_preferences::discover())).await
}
#[tauri::command]
async fn get_terminal_activity(
    state: State<'_, AppState>,
    terminal_id: String,
) -> Result<terminal::TerminalActivity> {
    let terms = state.terminals.clone();
    blocking(move || terminal::activity(&terms, &terminal_id)).await
}
#[tauri::command]
async fn close_terminal(state: State<'_, AppState>, terminal_id: String) -> Result<()> {
    terminal::close(&state.terminals, &terminal_id)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metrics {
    core_rss_bytes: u64,
    active_agents: usize,
    active_terminals: usize,
    database_bytes: u64,
}
#[tauri::command]
async fn get_metrics(state: State<'_, AppState>) -> Result<Metrics> {
    let agents = state.agents.lock().map_err(|e| e.to_string())?.len();
    let terms = state.terminals.lock().map_err(|e| e.to_string())?.len();
    let db = state.store.lock().map_err(|e| e.to_string())?.path.clone();
    blocking(move || {
        #[cfg(unix)]
        let rss = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0)
            * 1024;
        #[cfg(windows)]
        let rss = {
            use windows::Win32::System::{ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS}, Threading::GetCurrentProcess};
            let mut counters = PROCESS_MEMORY_COUNTERS::default();
            let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            counters.cb = size;
            if unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) }.is_ok() {
                counters.WorkingSetSize as u64
            } else { 0 }
        };
        #[cfg(not(any(unix, windows)))]
        let rss = 0;
        let db_bytes = std::fs::metadata(&db).map(|m| m.len()).unwrap_or(0)
            + std::fs::metadata(format!("{}-wal", db.display()))
                .map(|m| m.len())
                .unwrap_or(0);
        Ok(Metrics {
            core_rss_bytes: rss,
            active_agents: agents,
            active_terminals: terms,
            database_bytes: db_bytes,
        })
    })
    .await
}

#[tauri::command]
async fn list_local_servers() -> Result<Vec<local_servers::LocalServer>> {
    local_servers::list().await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Process-wide setup that must happen before any thread or child process starts.
pub fn prepare_environment() {
    providers::widen_process_path();
}

/// Open-file soft limits to try, highest first. Finder gives an app 256, about 45 workers' worth.
/// macOS refuses a value over `kern.maxfilesperproc` (older systems: over `OPEN_MAX`, 10240)
/// even when the hard limit is unlimited, so each refusal halves the ask.
#[cfg(unix)]
fn open_file_targets(soft: libc::rlim_t, hard: libc::rlim_t) -> Vec<libc::rlim_t> {
    std::iter::successors(Some(hard.min(65_536)), |target| Some(target / 2)).take_while(|target| *target > soft).collect()
}

/// Raises this process's soft open-file limit; agents and tools it spawns inherit it. A failure
/// only logs: the app still runs at the old limit.
pub fn raise_open_file_limit() {
    #[cfg(unix)]
    {
        let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: `limit` is a valid rlimit for the call to fill in.
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
            eprintln!("Could not read the open-file limit: {}", std::io::Error::last_os_error());
            return;
        }
        let targets = open_file_targets(limit.rlim_cur, limit.rlim_max);
        let raised = targets.iter().any(|target| {
            let wanted = libc::rlimit { rlim_cur: *target, rlim_max: limit.rlim_max };
            // SAFETY: `wanted` is a valid rlimit that the call only reads.
            unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &wanted) == 0 }
        });
        if !raised && !targets.is_empty() {
            eprintln!("Could not raise the open-file limit from {}: {}", limit.rlim_cur, std::io::Error::last_os_error());
        }
    }
}

#[cfg(all(test, unix))]
mod open_file_limit_tests {
    use super::*;

    #[test]
    fn targets_stop_at_the_hard_limit_and_never_lower_the_soft_one() {
        assert_eq!(open_file_targets(256, libc::RLIM_INFINITY)[..2], [65_536, 32_768]);
        assert_eq!(open_file_targets(256, 1024), [1024, 512]);
        assert!(open_file_targets(65_536, libc::RLIM_INFINITY).is_empty());
        assert!(open_file_targets(70_000, 80_000).is_empty());
    }

    #[test]
    fn the_raised_limit_is_set_and_children_inherit_it() {
        raise_open_file_limit();
        let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) }, 0);
        assert!(limit.rlim_cur > 256);
        let child = std::process::Command::new("sh").args(["-c", "ulimit -n"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&child.stdout).trim(), limit.rlim_cur.to_string());
    }
}

/// Re-signs the app bundle with the local identity (after an update installs, and before,
/// to wait out the startup pass); a no-op outside a macOS app bundle.
#[tauri::command]
async fn local_sign_app() -> Result<()> {
    tauri::async_runtime::spawn_blocking(local_signing::sign_running_app)
        .await
        .map_err(|e| e.to_string())?
}

/// State and services shared by the desktop app and `pandacode serve` (docs/headless.md):
/// storage, credentials, the cloud-run resume loop, Connect hosting, bots and archiving.
/// Returns the app data dir. GUI-only startup (overlay, tray, appearance, VM idle watch)
/// stays with the desktop's `run()`.
fn setup_common(app: &tauri::App) -> crate::Result<PathBuf> {
    if let Ok(cache) = app.path().app_cache_dir() {
        turn_changes::cleanup_cache(&cache.join("turn-captures"));
    }
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Single-writer ownership precedes database migration and restart recovery.
    let owner = headless::acquire_store_owner(&dir)?;
    if !app.manage(owner) {
        return Err("Could not retain ownership of the PandaCode data directory.".into());
    }
    #[cfg(target_os = "linux")]
    if let Ok(webview_data) = app.path().app_local_data_dir() {
        crash_guard::narrow_webview_data(&webview_data);
    }
    secret_store::setup(&dir);
    feature_controls::setup();
    providers::load_version_cache(&dir);
    announce_provider_versions(app.handle().clone());
    providers::sweep_cline_mcp_settings(&dir);
    provider_settings::setup(&dir)?;
    connections::setup(&dir)?;
    account_pool::setup(&dir);
    model_routing::setup(&dir);
    model_health::setup(&dir);
    // Optional integration storage must never prevent the workspace from opening.
    if jev::setup(&dir).is_err() {
        eprintln!("Jev settings are unavailable; browser testing remains disabled.");
    }
    // Retain the database filename and bundle identifier so upgrades reuse existing data.
    let store = Store::open(&dir.join("kingcode.sqlite3"))?;
    crash_guard::store_opened(store.restart_interrupted);
    if let Err(error) = store.discard_empty_drafts() {
        eprintln!("Could not clear unsent new tasks: {error}");
    }
    app.manage(AppState {
        store: Arc::new(Mutex::new(store)),
        agents: Arc::new(Mutex::new(HashMap::new())),
        terminals: Arc::new(Mutex::new(HashMap::new())),
        shutdown: AtomicU8::new(0),
    });
    cloud_agents::init(app.handle());
    remote::setup(app.handle(), &dir);
    app.manage(browser::BrowserState::default());
    app.manage(simulator::Simulators::default());
    app.manage(vm::Vms::default());
    app.manage(file_preview::FilePreviews::default());
    app.manage(agent_tools::UiRequests::default());
    app.manage(architect::Runtime::default());
    architect::watchdog::watch(app.handle().clone());
    bots::start(app.handle());
    skills::begin_startup_sync(app.handle().clone());
    // Machine threads that settled while PandaCode was closed wake their idle tasks.
    remote::orchestrate::reconcile(app.handle());
    schedules::start(app.handle().clone());
    Ok(dir)
}

/// Run-loop events shared by the desktop and serve: an exit request stops local agents
/// (cloud runs keep going on their machines) within a deadline, then the process exits.
fn on_run_event(app: &tauri::AppHandle, event: tauri::RunEvent) {
    if let tauri::RunEvent::WindowEvent { label, event: window_event, .. } = &event {
        match window_event {
            tauri::WindowEvent::Focused(focused) => crash_guard::window_focused(label, *focused),
            tauri::WindowEvent::Destroyed => crash_guard::window_focused(label, false),
            _ => {}
        }
    }
    // A Dock click: other PandaCode windows can be up while the main one is hidden, so always show it.
    #[cfg(target_os = "macos")]
    if matches!(event, tauri::RunEvent::Reopen { .. }) {
        tray::show(app);
        return;
    }
    if let tauri::RunEvent::ExitRequested { code, api, .. } = event {
        // A headless host outlives its (immediately closed) window; only an explicit exit stops it.
        if headless::active() && code.is_none() {
            api.prevent_exit();
            return;
        }
        let state = app.state::<AppState>();
        if state.shutdown.load(Ordering::SeqCst) == 2 {
            return;
        }
        api.prevent_exit();
        if state.shutdown.swap(1, Ordering::SeqCst) == 1 {
            return;
        }
        crash_guard::notify_exit();
        if let Err(error) = app.emit_to("main", "app-quitting", ()) {
            eprintln!("Could not tell the window PandaCode is quitting: {error}");
        }
        if let Some(voice) = app.try_state::<voice::Voice>() { voice.shutdown(); }
        jev::shutdown();
        app.state::<file_preview::FilePreviews>().shutdown();
        // Cloud runs keep going on their machines; their bridges are killed below.
        let cloud: HashSet<String> = state.store.lock().ok().and_then(|store| cloud_agents::active_runs(&store).ok()).unwrap_or_default().into_iter().collect();
        if let Ok(agents) = state.agents.lock() {
            for (_, tx) in agents.iter().filter(|(id, _)| !cloud.contains(*id)) {
                let _ = tx.send(RunInput::Stop);
            }
        }
        if let Ok(mut terms) = state.terminals.lock() {
            terms.clear();
        };
        let handle = app.clone();
        let agents = state.agents.clone();
        tauri::async_runtime::spawn(async move {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(12);
            while tokio::time::Instant::now() < deadline {
                if agents.lock().map(|a| a.keys().all(|id| cloud.contains(id))).unwrap_or(true) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            providers::shutdown_all();
            // Let pending pipe EOFs finish persistence after a forced cleanup.
            for _ in 0..20 {
                if agents.lock().map(|a| a.is_empty()).unwrap_or(true) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            handle
                .state::<AppState>()
                .shutdown
                .store(2, Ordering::SeqCst);
            handle.exit(0);
        });
    } else if matches!(event, tauri::RunEvent::Exit) {
        tray::mark_main_exiting();
        crash_guard::notify_exit();
        if let Err(error) = app.emit_to("main", "app-quitting", ()) {
            eprintln!("Could not tell the window PandaCode is quitting: {error}");
        }
        if let Some(voice) = app.try_state::<voice::Voice>() { voice.shutdown(); }
        app.state::<file_preview::FilePreviews>().shutdown();
        // VMs PandaCode started release their memory when it quits.
        app.state::<vm::Vms>().shutdown();
        cloud::aws_screen::close(None);
        providers::shutdown_all();
    }
}

/// The app context, expanded once: each `generate_context!` embeds an Info.plist static,
/// and a second expansion (serve mode) would define the same symbol twice.
fn app_context() -> tauri::Context<tauri::Wry> {
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    // On macOS the webview takes drags as HTML5 events, so text can be dropped at the
    // caret and thread and moodboard drags work; `dragged_file_paths` keeps real paths.
    // Tauri's handler swallows every drag on macOS and Windows; Windows keeps it, since
    // it is the only source of paths there.
    #[cfg(target_os = "macos")]
    for window in &mut context.config_mut().app.windows {
        window.drag_drop_enabled = false;
    }
    context
}

/// The workspace window's own setup: native appearance, the close listeners that hide it instead of
/// destroying it, and dictation's stop. `tray::show` runs it again for a window it builds back.
pub(crate) fn install_main_window(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    if let Err(error) = appearance::setup(window) {
        eprintln!("Native appearance setup failed: {error}");
    }
    let handle = app.clone();
    window.on_window_event(move |event| {
        // A close that only hides the window (macOS, Windows with a menu bar item)
        // stops recording and keeps downloads. A close that quits (tray::hide_on_close)
        // cancels everything at once: transcribing would upload audio only for the
        // exit to throw the result away.
        let Some(voice) = handle.try_state::<voice::Voice>() else { return };
        match event {
            tauri::WindowEvent::CloseRequested { .. } if tray::main_close_quits(&handle) => voice.shutdown(),
            tauri::WindowEvent::CloseRequested { .. } => voice.stop_recording(&handle),
            tauri::WindowEvent::Destroyed => voice.shutdown(),
            _ => {}
        }
    });
    tray::hide_on_close(window);
}

/// Main-window application commands. The window check remains at this IPC boundary;
/// auxiliary and embedded browser webviews must never reach the main command table.
pub(crate) fn main_invoke_handler(invoke: tauri::ipc::Invoke<tauri::Wry>) -> bool {
    if invoke.message.webview_ref().label() != "main" {
        invoke
            .resolver
            .reject("Browser content has no application access.");
        return true;
    }
    let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
        voice::voice_configuration,
        voice::voice_save_profile,
        voice::voice_select_profile,
        voice::voice_delete_profile,
        voice::voice_start,
        voice::voice_stop,
        voice::voice_retry,
        voice::voice_cancel,
        voice::local::voice_local_catalog,
        voice::local::voice_local_download,
        voice::local::voice_local_cancel_download,
        voice::local::voice_local_delete,
        voice::local::voice_local_select,
        voice::local::test_recordings::voice_local_test_model,
        voice::local::test_recordings::voice_mic_devices,
        voice::local::test_recordings::voice_mic_test_start,
        voice::local::test_recordings::voice_mic_test_stop,
        voice::local::test_recordings::voice_mic_test_cancel,
        voice::local::voice_preferences,
        voice::local::voice_update_preferences,
        agents_dock::agents_dock_snapshot,
        agents_dock::agents_dock_preferences,
        agents_dock::agents_dock_save_preferences,
        agents_dock::agents_dock_pin,
        support::open_support,
        support::support_details,
        model_routing::model_routing_status_command,
        model_routing::model_routing_exclusions,
        model_routing::model_routing_set_exclusions,
        model_routing::model_routing_configure_command,
        model_routing::model_routing_prepare,
        model_routing::model_routing_route,
        model_routing::model_routing_tiers,
        model_routing::model_routing_set_tiers,
        model_routing::model_routing_tier_models,
        model_health::model_health_list,
        model_health::model_health_clear,
        local_sign_app,
        crash_guard::commands::crash_recovery_take,
        crash_guard::commands::crash_recovery_shown,
        crash_guard::commands::crash_restart_enabled,
        crash_guard::commands::set_crash_restart_enabled,
        crash_guard::commands::crash_report_reveal,
        sessions_missing,
        app_updates::app_update_install_supported,
        agent_updates::check_agent_updates,
        agent_updates::update_agent,
        feature_controls::feature_controls_get,
        feature_controls::feature_controls_set,
        moodboards::list_moodboards,
        moodboards::create_moodboard,
        moodboards::read_moodboard,
        moodboards::rename_moodboard,
        moodboards::delete_moodboard,
        moodboards::add_moodboard_image,
        moodboards::import_moodboard_images,
        moodboards::update_moodboard_image,
        moodboards::remove_moodboard_image,
        moodboards::moodboard_image,
        overlay::overlay_preferences,
        overlay::overlay_save_preferences,
        overlay::overlay_recording,
        overlay::overlay_sync_context,
        overlay::overlay_toggle,
        overlay::overlay_hide,
        overlay::overlay_snapshot,
        overlay::overlay_thread,
        overlay::overlay_launch,
        overlay::overlay_select_model,
        overlay::overlay_open_task,
        notifications::notifications_show,
        remote::remote_status,
        remote::remote_sign_in_start,
        remote::remote_sign_in_finish,
        remote::remote_sign_in_cancel,
        remote::remote_sign_out,
        remote::remote_set_host_enabled,
        remote::remote_set_connection_enabled,
        remote::remote_set_notify_enabled,
        remote::remote_devices,
        remote::remote_revoke_device,
        remote::remote_targets,
        remote::mirror::remote_start_task,
        remote::orchestrate::links::orchestration_status,
        remote::orchestrate::links::orchestration_set_enabled,
        remote::orchestrate::links::orchestration_set_link,
        remote::orchestrate::links::orchestration_pending,
        remote::orchestrate::links::orchestration_link_respond,
        remote::orchestrate::orchestration_children,
        remote::orchestrate::orchestration_threads,
        remote::mirror::remote_team,
        remote::mirror::remote_worker_messages,
        remote::mirror::remote_cancel_start,
        remote::routes::remote_reconnect,
        remote::routes::remote_direct_routes_status,
        remote::routes::remote_set_direct_routes,
        remote::grants::remote_device_grants,
        remote::grants::remote_set_device_grant,
        remote::grants::remote_pair_code,
        remote::grants::remote_pair_code_cancel,
        remote::grants::remote_pair_redeem,
        remote::diagnostics::remote_diagnostics,
        remote::diagnostics::remote_diagnostics_export,
        remote_resubscribe,
        remote_workspace_image,
        cloud_agents::tasks::cloud_agent_targets,
        cloud_agents::tasks::cloud_agent_start,
        cloud_agents::tasks::cloud_agent_action,
        cloud_agents::tasks::cloud_agent_set_claude_token,
        remote::mirror::remote_repo_check,
        provider_settings::provider_configuration,
        connections::connections_list,
        connections::connection_save,
        connections::connection_delete,
        connections::connection_assign,
        connections::connection_pool_set,
        connections::connection_new_account,
        connections::connection_pool_member_set,
        account_pool::account_pool_status,
        account_pool::account_pool_clear,
        account_sign_in::account_sign_in_start,
        account_sign_in::account_sign_in_code,
        account_sign_in::account_sign_in_cancel,
        agent_usage::agent_usage,
        agent_usage::agent_usage_asking_claude,
        tray::tray_seen,
        usage_ledger::usage_ledger,
        capabilities::capabilities_inventory,
        capabilities::cache_alignment,
        prompt_activity,
        set_resume_at_reset,
        clear_usage_limit,
        discard_draft,
        message_queue::queue_list,
        message_queue::queue_add,
        message_queue::queue_update,
        message_queue::queue_remove,
        message_queue::queue_take_steered,
        message_queue::queue_reorder,
        message_queue::queue_take,
        message_queue::queue_restore,
        message_queue::steer_task,
        extended_bot_manifest::bot_manifest_import,
        extended_bot_manifest::bot_manifest_export,
        extended_bot_manifest::bot_manifest_export_file,
        extended_bot_manifest::bot_manifest_export_folder,
        extended_bot_git::bot_manifest_sources_list,
        extended_bot_git::bot_manifest_sources_save,
        extended_bot_git::bot_manifest_sources_check,
        extended_bot_git::bot_manifest_sources_sync,
        bots::bots_list,
        bots::bot_desktop_thread,
        bots::bot_detail,
        bots::bot_create,
        bots::bot_update,
        bots::extended::bot_set_fresh_context,
        bots::extended::bot_set_channel_history,
        bots::extended::bot_set_shared_channel_history_override,
        bots::bot_set_mode,
        bots::bot_set_paused,
        bots::bot_reset,
        bots::bot_delete,
        bots::bot_remember,
        bots::bot_forget,
        bots::bot_activity,
        bots::bot_project_ids,
        bots::bot_message,
        superagent::superagent_create,
        superagent::superagent_duplicate,
        superagent::events::superagent_source_create,
        superagent::events::superagent_source_list,
        superagent::events::superagent_source_decisions,
        superagent::events::superagent_source_integrity,
        superagent::events::superagent_source_set_mode,
        superagent::events::superagent_source_observe,
        superagent::events::superagent_source_poll_authenticated,
        superagent::events::superagent_source_observe_check_run,
        superagent::events::superagent_source_fetch_thread,
        superagent::events::superagent_source_link_thread,
        superagent::events::superagent_source_link_issue_pull,
        superagent::events::superagent_source_unlink_thread,
        superagent::events::superagent_source_thread_links,
        superagent::events::superagent_source_thread_activity,
        superagent::superagent_list,
        superagent::superagent_set_enabled,
        superagent::superagent_update,
        superagent::superagent_delete,
        superagent::superagent_ticket,
        superagent::superagent_mandate,
        superagent::superagent_tickets,
        superagent::superagent_all_demands,
        superagent::superagent_review_inbox,
        superagent::superagent_effect_receipts,
        superagent::superagent_graph,
        superagent::superagent_preflight,
        superagent::roster::superagent_roster,
        superagent::roster::superagent_roster_update,
        superagent::roster::superagent_effective_team,
        superagent::strategy::superagent_strategy_get,
        superagent::strategy::superagent_strategy_update,
        superagent::delivery::superagent_delivery_inspect,
        superagent::children::superagent_observed_child_tree,
        superagent::scheduler::superagent_demand_plan,
        superagent::scheduler::superagent_plan_demand,
        superagent::scheduler::superagent_authorize_work_item_write,
        superagent::scheduler::superagent_authorize_demand_work_item_writes,
        superagent::scheduler::superagent_start_demand,
        superagent::auto::superagent_auto_status,
        superagent::auto::superagent_auto_authorize,
        superagent::auto::superagent_auto_revoke,
        bots::discovery::superagent_capability_candidates,
        bots::discovery::bot_capability_profile,
        bots::discovery::bot_capability_question,
        bots::discovery::bot_capability_preferences_set,
        superagent::subagents::superagent_subagents,
        superagent::subagents::superagent_enable_subagents,
        superagent::superagent_assignments,
        superagent::superagent_activity,
        superagent::superagent_snapshot,
        superagent_council_task_request,
        superagent_council_evidence_read,
        superagent::superagent_submit,
        superagent::superagent_submit_coordinated,
        superagent::superagent_dispatch_worker,
        superagent::superagent_dispatch_worker_with_write_grant,
        superagent::superagent_revoke_worker_write_grant,
        superagent::superagent_retry,
        superagent::superagent_accept,
        superagent::superagent_accept_council,
        superagent::superagent_reject,
        superagent::superagent_verify_draft_pull_request_target,
        superagent::superagent_issue_comment,
        superagent::manifest::superagent_manifest_export,
        superagent::manifest::superagent_manifest_preview,
        superagent::manifest::superagent_manifest_import,
        superagent::superagent_stop,
        superagent::superagent_archive_demand,
        superagent::superagent_restore_demand,
        bots::shared_channels::bot_shared_channels,
        bots::shared_channels::bot_shared_channel_detail,
        bots::shared_channels::bot_shared_channel_create,
        bots::shared_channels::bot_shared_channel_update,
        bots::shared_channels::bot_shared_channel_archive,
        bots::shared_channels::bot_shared_channel_post,
    bots::shared_channels::bot_shared_channel_council_accept,
        bots::shared_channels::bot_shared_channel_stop,
        bots::shared_channels::bot_shared_channel_continue,
        bots::shared_channels::bot_shared_channel_reassign,
        bots::shared_channels::bot_message_markers,
        bots::failover::bot_failover_decide,
        bots::failover::bot_failover_pending,
        bots::failover::bot_model_switches,
        bots::bot_set_capabilities, bots::bot_assign_task, bots::bot_task_links, bots::bot_task_brief,
        bots::schedule::bot_schedule_create,
        bots::schedule::bot_schedule_set_enabled,
        bots::schedule::bot_schedule_delete,
        bots::schedule::bot_run_schedule_now,
        schedules::schedules_list,
        schedules::schedule_create,
        schedules::schedule_update,
        schedules::schedule_set_enabled,
        schedules::schedule_delete,
        schedules::schedule_run_now,
        schedules::schedule_snooze,
        schedules::schedule_runs,
        schedules::scheduler_settings,
        schedules::scheduler_set_settings,
        bots::channels::bot_channel_add,
        bots::channels::bot_channel_test,
        bots::channels::bot_channel_configure,
        bots::channels::bot_channel_set_enabled,
        bots::channels::bot_channel_remove,
        bots::channels::bot_pairing_decide,
        bots::channels::bot_web_link,
        bots::channels::bot_web_new_link,
        bots::guard::bot_rule_add,
        bots::guard::bot_rule_delete,
        conversation_import::list_importable_conversations,
        conversation_import::import_conversations,
        provider_settings::provider_set_claude_connection_mode,
        provider_settings::provider_set_claude_cli_refresh,
        providers::privacy::harness_privacy,
        providers::privacy::harness_privacy_set,
        providers::claude_auth::provider_claude_status,
        provider_settings::list_opencode_models,
        provider_settings::save_opencode_models,
        provider_settings::provider_set_executable,
        provider_settings::provider_set_environment_variable,
        provider_settings::provider_remove_environment_variable,
        provider_settings::provider_set_global_environment_variable,
        provider_settings::provider_remove_global_environment_variable,
        provider_settings::provider_set_use_global_environment,
        provider_settings::provider_save_glm_key,
        provider_settings::provider_remove_glm_key,
        provider_settings::provider_save_mimo_key,
        provider_settings::provider_remove_mimo_key,
        provider_settings::provider_save_alibaba_key,
        provider_settings::provider_remove_alibaba_key,
        provider_settings::provider_save_deepseek_key,
        provider_settings::provider_remove_deepseek_key,
        provider_settings::provider_save_commandcode_key,
        provider_settings::provider_remove_commandcode_key,
        provider_settings::provider_set_mimo_endpoint,
        architect::profiles::architect_profiles,
        architect::profiles::architect_set_lead_guidance,
        architect::profiles::architect_save_profile,
        architect::profiles::architect_delete_profile,
        architect::architect_get,
        architect::architect_council_inspect,
        architect::architect_configure,
        architect::architect_set_council,
        architect::architect_council_reviewer_options,
        architect::architect_council_accept,
        architect::architect_council_waive_finding,
        architect::architect_start,
        architect::architect_control,
        architect::architect_worker_messages,
        architect::coordination::architect_team_messages,
        task_controls::task_goal,
        task_controls::codex_command,
        task_controls::codex_jobs,
        task_controls::set_task_preference,
        task_controls::fork_codex_task,
        task_controls::fork_session_at_message,
        task_controls::get_message_content,
        task_controls::archive_codex_task,
        task_controls::export_task,
        task_controls::save_task_export,
        task_controls::export_debug_bundle,
        task_controls::save_debug_bundle,
        task_controls::start_harness_terminal,
        list_projects,
        add_project,
        remove_project,
        relink_project,
        list_sessions,
        pin_session,
        dismiss_error_messages,
        reorder_sessions,
        get_task,
        configure_window_appearance,
        create_session,
        create_board_task,
        update_task_details,
        set_task_stage,
        start_task,
        configure_session,
        set_reasoning_effort,
        update_session,
        delete_session_with_attachment_cleanup,
        chats::chat_create,
        chats::chat_cleanup,
        get_messages,
        turn_changes::turn_change_diff,
        turn_changes::turn_change_summary,
        list_subagents,
        get_subagent,
        send_message,
        retry_last_turn,
        list_slash_commands,
        recipes_list,
        recipes_save,
        recipes_delete,
        recipes_dry_run,
        providers::acp::provider_check_connection,
        resolve_slash_command,
        stop_session,
        respond_approval,
        respond_user_input,
        list_agent_integrations,
        list_app_tools,
        open_external_url,
        agent_tools::agent_ui_request_active,
        agent_tools::resolve_agent_ui_action,
        browser::browser_inspect,
        list_providers,
        list_provider_models,
        git_status,
        git_diff,
        git_compare,
        git_compare_diff,
        jj_status,
        jj_diff,
        jj_describe,
        jj_new,
        jj_commit,
        jj_log,
        git_stage,
        git_commit,
        commit_message_generate,
        git_branches,
        git_switch_branch,
        git_push,
        create_worktree,
        attach_worktree,
        worktree_status,
        remove_worktree,
        merge_worktree,
        recreate_worktree,
        github_status,
        github_repos,
        project_icon,
        github_repo_pulls,
        github_repo_issues,
        github_repo_runs,
        github_run_details,
        github_project_repos,
        github_clone_repo,
        github_search,
        github_issues,
        github_resolve,
        github_refresh_links,
        github_create_pull_request,
        github_pull_request,
        github_pull_request_diff,
        github_merge_pull_request,
        github_detect_pull_request,
        github_link_pull_request,
        simulator::commands::simulator_status,
        simulator::commands::simulator_select,
        simulator::commands::simulator_create_duo,
        simulator::commands::simulator_pose,
        simulator::commands::simulator_power,
        simulator::commands::simulator_frame,
        simulator::commands::simulator_input,
        simulator::commands::simulator_appearance,
        simulator::commands::simulator_capture,
        simulator::android_setup::android_setup,
        vm::commands::vm_status,
        vm::commands::vm_show,
        vm::commands::vm_create,
        vm::commands::vm_power,
        vm::commands::vm_frame,
        vm::commands::vm_input,
        vm::commands::vm_desktop,
        vm::setup::vm_setup,
        cloud::commands::cloud_connections,
        cloud::commands::cloud_connect,
        cloud::commands::cloud_disconnect,
        cloud::commands::cloud_set_inherit_environment,
        cloud::commands::cloud_setup_sandboxes,
        cloud::commands::cloud_instabox_images,
        cloud::commands::cloud_instabox_set_image,
        cloud::commands::cloud_digitalocean_catalog,
        cloud::commands::cloud_digitalocean_set_options,
        cloud::commands::cloud_colab_sign_in_start,
        cloud::commands::cloud_colab_sign_in_status,
        cloud::commands::cloud_colab_usage,
        cloud::commands::cloud_colab_sign_in_cancel,
        cloud::commands::cloud_colab_config,
        cloud::commands::cloud_colab_set_config,
        cloud::commands::cloud_colab_install_cli,
        cloud::commands::cloud_colab_thread_runtimes,
        cloud::commands::cloud_colab_runtime_action,
        cloud::commands::cloud_machines,
        cloud::commands::cloud_create,
        cloud::commands::cloud_power,
        cloud::commands::cloud_frame,
        cloud::commands::cloud_input,
        vsix_themes::themes_list,
        vsix_themes::theme_import,
        vsix_themes::theme_install,
        vsix_themes::theme_remove,
        token_saver::token_saver_tools,
        token_saver::token_saver_install,
        task_usage::task_token_usage,
        skill_manager::skill_manager_list,
        skill_manager::skill_manager_set,
        skill_manager::skill_manager_reset,
        skill_manager::skill_manager_restore,
        skill_manager::skill_manager_uninstall,
        skill_manager::skill_manager_undo_uninstall,
        skill_manager::skill_manager_preview,
        skill_manager::skill_manager_add,
        skill_manager::skill_manager_add_library,
        skills::skills_list,
        skills::skills_icons,
        skills::skills_import_folder,
        skills::skills_import_github,
        skills::skills_activate,
        skills::skills_deactivate,
        skills::skills_deactivate_all,
        skills::skills_matrix,
        skills::skills_scan,
        skills::skills_remove,
        skills::skills_catalogs,
        skills::skills_catalog_add,
        skills::skills_catalog_refresh,
        skills::skills_catalog_state,
        skills::skills_catalog_import,
        skills::skills_discover,
        skills::skills_source_preview,
        skills::skills_source_list,
        skills::skills_source_import,
        skills::skills_source_import_tracked,
        skills::skills_source_remove,
        skills::skills_source_set_selection,
        skills::skills_import_zip,
        skills::skills_import_zip_tracked,
        skills::skills_sync_tracked,
        skills::skills_preview_file,
        skills::skills_github_preview_file,
        skills::skills_sync_saved_source,
        skills::skills_sync_item,
        skills::skills_sync_all,
        skills::skills_sync_source,
        skills::skills_sync_policy,
        skills::skills_sync_set_global,
        skills::skills_sync_trust,
        skills::skills_sync_override,
        skills::skills_sync_set_ref,
        skills::skills_sync_report,
        set_task_link,
        import_prompt_image,
        read_clipboard_image,
        prompt_image,
        reveal_path,
        open_third_party_notices,
        open_workspace_file,
        read_document,
        dragged_file_paths,
        describe_folder,
        list_files,
        manage_workspace_entry,
        write_workspace_file,
        workspace_file_stamp,
        search_files,
        search_text,
        read_file,
        read_document_file,
        design::design_list,
        design::design_read,
        design::design_comments,
        design::design_save_comments,
        progress::progress_list,
        progress::progress_media,
        progress::progress_thumb,
        progress::progress_clear,
        workspace_image,
        tool_image,
        resolve_workspace_files,
        prepare_file_preview,
        get_run_script,
        get_run_script_preview,
        run_turn_checks,
        start_run_script_terminal,
        start_terminal,
        write_terminal,
        resize_terminal,
        close_terminal,
        get_terminal_activity,
        read_terminal_output,
        get_terminal_preferences,
        get_metrics,
        list_local_servers,
        jev::jev_configuration,
        jev::jev_save_configuration,
        jev::jev_decision_models,
        jev::jev_doctor,
        jev::jev_install_runtime,
        jev::jev_start,
        jev::jev_watch_run,
        jev::jev_cancel,
        jev::jev_list_runs,
        jev::jev_read_run,
        jev_decisions::jev_assist_prepare,
        jev_decisions::jev_assist_run,
        jev_decisions::jev_assist_list,
        jev_decisions::jev_assist_save_rules,
        browser::browser_open,
        browser::browser_bounds,
        browser::browser_action,
        browser::browser_pick,
        browser::browser_capture,
        browser::browser_close
    ];
    handler(invoke)
}

pub fn run() {
    // The npx installer signs the fresh bundle this way, before any window exists.
    if std::env::args().skip(1).any(|arg| arg == "--local-sign") {
        std::process::exit(local_signing::cli());
    }
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.on_web_content_process_terminate(crash_guard::on_web_content_process_terminate)
        .menu(app_menu::build).on_menu_event(app_menu::on_menu_event);
    let app = builder
        // First, as its docs require: a second launch focuses this window instead of opening another.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            tray::show(app)
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // Updates come only from GitHub Releases, verified against the public key in tauri.conf.json.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            crash_guard::start(crash_guard::Mode::Desktop);
            // Covers DMG installs and earlier failures; only ad hoc bundles change, on disk only.
            std::thread::spawn(|| {
                if let Err(error) = local_signing::sign_running_app() {
                    eprintln!("Local signing failed: {error}");
                }
            });
            let ready = (|| -> Result<()> {
                let dir = setup_common(app)?;
                app.manage(voice::Voice::new(dir.clone()));
                agents_dock::setup(app.handle(), &dir)?;
                overlay::setup(app.handle(), &dir).map_err(|error| error.to_string())?;
                notifications::setup(app.handle());
                Ok(())
            })();
            let desktop_ready = ready.is_ok();
            if let Err(error) = ready {
                crash_guard::desktop_startup_failed(&error);
            }
            vm::watch_idle(app.handle().clone());
            if let Err(error) = tray::setup(app.handle()) {
                eprintln!("Menu bar item is unavailable: {error}");
            }
            if let Some(window) = app.get_webview_window("main") {
                install_main_window(app.handle(), &window);
                if desktop_ready {
                    superagent::scheduler::start_native(app.handle().clone());
                    superagent::auto::start_native(app.handle().clone());
                    superagent::start_desktop_watchdog(app.handle().clone());
                }
            }
            Ok(())
        })
        .invoke_handler(|invoke: tauri::ipc::Invoke<tauri::Wry>| {
            if invoke.message.webview_ref().label() == "launcher" {
                let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
                    overlay::overlay_snapshot,
                    overlay::overlay_thread,
                    overlay::overlay_launch,
                    overlay::overlay_select_model,
                    overlay::overlay_hide,
                    overlay::overlay_open_task,
                    task_controls::fork_session_at_message,
                    task_controls::get_message_content,
                    dismiss_error_messages,
                    list_providers,
                    list_provider_models,
                    search_files,
                    open_external_url,
                    tool_image,
                ];
                return handler(invoke);
            }
            if invoke.message.webview_ref().label() == "tray" {
                let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
                    tray::tray_snapshot,
                    tray::tray_open,
                    tray::tray_refresh_usage,
                    tray::tray_show_app,
                    tray::tray_hide,
                    tray::tray_quit,
                    tray::tray_resize,
                ];
                return handler(invoke);
            }
            if invoke.message.webview_ref().label() == "agents-dock" {
                let handler: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
                    agents_dock::agents_dock_snapshot,
                    agents_dock::agents_dock_unpin,
                    agents_dock::agents_dock_set_expanded,
                    agents_dock::agents_dock_open_task,
                ];
                return handler(invoke);
            }
            main_invoke_handler(invoke)
        })
        .build(app_context())
        .expect("Failed to launch PandaCode");
    app.run(on_run_event);
}
