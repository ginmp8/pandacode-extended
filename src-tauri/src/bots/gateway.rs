//! Routes inbound messages to bot conversations and sends replies back. A message
//! becomes a turn in the thread's PandaCode task; when the task is busy it waits in
//! the task's durable queue and is sent natively after the run, so bots keep working
//! with the window closed. Approvals asked during a run go to the same thread.

use super::{brief, channels, conversation_through_team, guard, owner_of, Bot, Conversation};
use crate::{message_queue, storage::Store, AppState, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::{Emitter, Manager};

fn command_allowed_for_channel(channel_id: &str, command: &Command) -> bool {
    channel_id != crate::superagent::CHANNEL || *command == Command::Message
}

/// Only admitted Workers may keep native provider approvals; this does not
/// authorize anything by itself, and cannot turn a bot-wide command into consent.
fn internal_approval_requires_denial(channel_id: &str, native_worker: bool) -> bool {
    channel_id == crate::superagent::CHANNEL && !native_worker
}

/// A message for a bot from the desktop, the web UI or a chat channel.
#[derive(Debug, Clone)]
pub(crate) struct Inbound {
    pub bot_id: String,
    pub channel_id: String,
    pub thread: String,
    pub sender_id: String,
    pub sender_name: String,
    pub text: String,
    /// The desktop app and the bot's own schedules; channel senders are checked by pairing.
    pub trusted: bool,
    /// Local image captures attached from the desktop composer.
    pub image_ids: Option<Vec<String>>,
    /// Local moodboard images attached from the desktop composer.
    pub moodboard_ids: Option<Vec<String>>,
}

pub(crate) const NOTHING: &str = "NOTHING_TO_REPORT";
const MAX_INBOUND: usize = 32 * 1024;

/// A request offered to a channel. It waits in its conversation's list, which for a team
/// worker's request is the lead thread's, while `session_id` names the task that asked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingApproval {
    pub number: i64,
    pub request_id: String,
    pub text: String,
    pub design_approval_required: bool,
    /// The task whose request this is: the conversation itself or one of its team workers.
    pub session_id: String,
}

/// Approvals offered to a channel, scoped to the conversation's task.
type Pending = Mutex<HashMap<String, Vec<PendingApproval>>>;
fn pending() -> &'static Pending {
    static PENDING: std::sync::OnceLock<Pending> = std::sync::OnceLock::new();
    PENDING.get_or_init(Default::default)
}

/// A numbered reply to an approval that has since settled is stale.
pub(crate) fn approvals_withdrawn(session_id: &str, request_ids: &[String]) {
    forget_approvals(session_id, |approval| request_ids.contains(&approval.request_id));
}

pub(super) fn forget_run_approvals(session_id: &str, run_id: &str) {
    let prefix = format!("{run_id}:");
    forget_approvals(session_id, |approval| approval.request_id.starts_with(&prefix));
}

fn forget_approvals(session_id: &str, remove: impl Fn(&PendingApproval) -> bool) {
    let Ok(mut map) = pending().lock() else { return };
    // A team worker's request waits in its lead conversation's list, so the lists are
    // matched by the asking task, not by the key alone.
    let remove = |approval: &PendingApproval| approval.session_id == session_id && remove(approval);
    for list in map.values_mut() {
        list.retain(|approval| !remove(approval));
    }
    map.retain(|_, list| !list.is_empty());
}

/// What an inbound text asks for, before it is treated as a message to the agent.
#[derive(Debug, PartialEq)]
pub(crate) enum Command {
    Stop,
    Help,
    NewThread,
    Approve(i64, bool, bool),
    ApprovalNumberRequired,
    Message,
}

pub(crate) fn parse_command(text: &str, has_pending_approval: bool) -> Command {
    let word = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    match word.as_str() {
        "/stop" | "stop!" => return Command::Stop,
        "/help" => return Command::Help,
        "/new" | "/reset" => return Command::NewThread,
        _ => {}
    }
    let (action, number) = word.rsplit_once(char::is_whitespace)
        .and_then(|(action, number)| Some((action.trim_end(), number.strip_prefix('#')?.parse::<i64>().ok()?)))
        .unwrap_or((&word, 0));
    let (approved, always) = match action {
        "yes" | "y" | "approve" | "allow" | "ok" => (true, false),
        "always" | "always allow" => (true, true),
        "no" | "n" | "deny" | "reject" => (false, false),
        _ => return Command::Message,
    };
    match (number, has_pending_approval) {
        (1.., _) => Command::Approve(number, approved, always),
        (_, true) => Command::ApprovalNumberRequired,
        _ => Command::Message,
    }
}

const HELP: &str = "Message me and I'll work on it. Commands: /stop stops what I'm doing, /new starts a fresh conversation. Include the request number when answering an approval, for example yes #42 or no #42.";
const ALREADY_HANDLED: &str = "That request was already handled.";

fn channel_kind(store: &Store, channel_id: &str) -> String {
    match channel_id {
        super::DESKTOP => "desktop".into(),
        "schedule" => "schedule".into(),
        crate::superagent::CHANNEL => crate::superagent::CHANNEL.into(),
        _ => channels::kind_of(store, channel_id).unwrap_or_else(|| "web".into()),
    }
}

/// The text a turn receives: the message, plus the brief when the thread has not seen this version.
fn compose(
    app: &tauri::AppHandle,
    store: &Mutex<Store>,
    bot: &Bot,
    session_id: &str,
    kind: &str,
    sender: &str,
    text: &str,
) -> Result<(String, i64)> {
    let (skills, skipped) = workspace_skills(app, store, bot, session_id);
    let store = store.lock().map_err(|error| error.to_string())?;
    let seen = super::brief_version_of(&store, session_id)?;
    if !super::extended::enabled_for_session(&store, session_id)? && seen == bot.memory_version && !handoff_pending(&store, session_id)? {
        return Ok((text.to_owned(), seen));
    }
    for error in &skipped {
        super::log(
            &store,
            &bot.id,
            "error",
            &format!("Skill left out: {error}"),
            json!({"sessionId": session_id}),
        )?;
    }
    let memories = super::memories(&store, &bot.id)?;
    super::mark_briefed(&store, session_id, bot.memory_version)?;
    let prompt = format!(
        "{text}{}{skills}",
        brief::compose(bot, &memories, kind, sender)
    );
    Ok((prompt, seen))
}

/// The text a turn receives: the message plus the bot's native brief.
/// Coordinators remain isolated; admitted Workers use the same native Skills,
/// saved memories, bot preferences and provider context as ordinary bot chats.
fn scoped_turn_text(bot: &Bot, kind: &str, text: &str) -> Option<String> {
    (kind == crate::superagent::CHANNEL)
        .then(|| format!("{text}{}", brief::superagent(bot)))
}

fn compose_native(
    app: &tauri::AppHandle,
    store: &Store,
    bot: &Bot,
    session_id: &str,
    kind: &str,
    sender: &str,
    text: &str,
) -> Result<String> {
    let native_worker = kind == crate::superagent::CHANNEL
        && crate::superagent::native_worker_chat_context(store, session_id)?;
    if !native_worker {
        if let Some(scoped) = scoped_turn_text(bot, kind, text) {
            return Ok(scoped);
        }
    }
    let (skills, skipped) = workspace_skills_native(app, store, bot, session_id);
    let seen = super::brief_version_of(store, session_id)?;
    if !super::extended::enabled_for_session(store, session_id)?
        && seen == bot.memory_version && !handoff_pending(store, session_id)? {
        return Ok(text.to_owned());
    }
    for error in &skipped {
        super::log(
            store,
            &bot.id,
            "error",
            &format!("Skill left out: {error}"),
            json!({"sessionId": session_id}),
        )?;
    }
    let memories = super::memories(store, &bot.id)?;
    super::mark_briefed(store, session_id, bot.memory_version)?;
    Ok(format!(
        "{text}{}{skills}",
        brief::compose(bot, &memories,
            if native_worker { brief::TASK } else { kind },
            if native_worker { "" } else { sender })
    ))
}

/// A harness switch starts a fresh native session fed by a 64 KiB history replay
/// (`context_recovery`). The brief sits at the end of an old user message, the first text that
/// replay drops or shortens, so a pending replay counts as a thread that needs the brief again.
fn handoff_pending(store: &Store, session_id: &str) -> Result<bool> {
    store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM context_recovery WHERE session_id=?1)",
            [session_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())
}

/// Puts the bot's skills in its own workspace for this conversation's harness (project scope,
/// never harness-global), and returns the brief text for skills that harness reads from the prompt.
/// Skills switched off for this session (All projects or the bot's project) are neither synced
/// nor announced.
fn workspace_skills(
    app: &tauri::AppHandle,
    store: &Mutex<Store>,
    bot: &Bot,
    session_id: &str,
) -> (String, Vec<String>) {
    let workspace = (|| -> Result<_> {
        let store = store.lock().map_err(|error| error.to_string())?;
        let task = store.session(session_id)?;
        let paths = store.workspace_paths(&bot.project_id, None)?;
        Ok((task, paths))
    })();
    let Ok((task, paths)) = workspace else {
        return Default::default();
    };
    let (Ok(root), Ok(library)) = (
        Store::resolve_workspace_paths(paths),
        crate::skills::library(app),
    ) else {
        return Default::default();
    };
    workspace_skills_with(
        &library,
        &task.provider,
        &root,
        &bot.skills,
        &crate::skill_manager::disabled_for(session_id),
    )
}

fn workspace_skills_native(
    app: &tauri::AppHandle,
    store: &Store,
    bot: &Bot,
    session_id: &str,
) -> (String, Vec<String>) {
    let (Ok(task), Ok(root), Ok(library)) = (
        store.session(session_id),
        store.workspace_root(&bot.project_id, None),
        crate::skills::library(app),
    ) else {
        return Default::default();
    };
    workspace_skills_with(
        &library,
        &task.provider,
        &root,
        &bot.skills,
        &crate::skill_manager::disabled_for(session_id),
    )
}

fn workspace_skills_with(
    library: &crate::skills::Library,
    harness: &str,
    root: &std::path::Path,
    skills: &[String],
    disabled: &std::collections::BTreeSet<String>,
) -> (String, Vec<String>) {
    let (wanted, mut skipped) = library.without_switched_off(skills, disabled);
    skipped.extend(library.sync_project(harness, root, &wanted));
    if crate::skills::scoped::has_skill_folder(harness) {
        let installed = library
            .project_active(harness, root)
            .into_iter()
            .filter(|id| wanted.contains(id))
            .collect::<Vec<_>>();
        return (brief::skills("", &installed, &skipped), skipped);
    }
    let (text, more) = library.prompt_text_filtered(&wanted, disabled);
    skipped.extend(more);
    (brief::skills(&text, &[], &skipped), skipped)
}

/// Native task sessions cannot silently switch to an ambient bot backup model.
/// Model/provider fallback needs separately issued task authority, which the
/// current read-only Mandate does not grant.
fn bot_model_failover_allowed(channel_id: &str) -> bool {
    channel_id != crate::superagent::CHANNEL
}

/// Starts a turn, or queues the message when the task is already working.
fn steer_while_busy(bot: &Bot, image_ids: &[String], sender_id: &str, fresh: bool) -> bool {
    !fresh && bot.while_working == "steer" && image_ids.is_empty()
        && !sender_id.starts_with("bot:") && !sender_id.starts_with("channel:")
}

pub(crate) fn image_attachments(image_ids: &[String]) -> Value {
    json!(image_ids.iter().map(|id| json!({"kind": "image", "id": id, "name": "Attached image"})).collect::<Vec<_>>())
}

/// Team workers run with full access, so a bot thread that leads a team takes no turn (started
/// or queued) unless the bot itself is set to Full access; any allowed chat sender drives it.
pub(crate) const TEAM_NEEDS_FULL_BOT: &str = "This bot's thread leads a team, and team workers run with full access; set the bot to Full access to use a team.";

fn allow_team_turn(store: &Store, bot: &Bot, session_id: &str) -> Result<()> {
    let task = store.session(session_id)?;
    crate::local_models::require_desktop_review(&task.provider, Some(&task.mode))?;
    if bot.mode != "full" && crate::architect::leads_team(store, session_id)? {
        return Err(TEAM_NEEDS_FULL_BOT.into());
    }
    crate::local_models::require_saved_team_review(store, session_id)
}

/// Re-checks [`allow_team_turn`] under the lock that reads the team: a team saved since the early
/// check must not start its full-access workers from a bot that is not Full. The store lock is not
/// held through the launch, which awaits. Passing here means no team is saved, so the turn launches
/// as a plain task; a team saved after this point is refused by that launch's own admission check
/// (`architect::validate_admission`: "Start this task using its architect team controls.").
pub(super) fn claim_turn(
    store: &Store, bot: &Bot, session_id: &str,
    owner: Option<&super::shared_channels::Running>,
) -> Result<(bool, Option<super::shared_channels::Running>)> {
    // Both checks run before the promotion, so a refusal or an unreadable team leaves the bot
    // message or channel assignment queued and only the remembered images need clearing.
    let is_team = allow_team_turn(store, bot, session_id).and_then(|()| crate::architect::load(store, session_id));
    let is_team = match is_team {
        Ok(team) => team.is_some(),
        Err(error) => {
            super::failover::clear_images(session_id);
            return Err(error);
        }
    };
    // The exact bot message or channel assignment this launch owns is now the one running.
    let request = match owner {
        Some(owner) => Some(super::shared_channels::promote_owned(store, session_id, owner)?),
        None => None,
    };
    Ok((is_team, request))
}

struct TurnRequest<'a> {
    bot: &'a Bot,
    session_id: &'a str,
    text: String,
    image_ids: Option<Vec<String>>,
    sender_id: &'a str,
    force_queue: bool,
    scheduled: bool,
    owner: Option<super::shared_channels::Running>,
}

async fn start_or_queue(app: &tauri::AppHandle, request: TurnRequest<'_>) -> Result<()> {
    let state = app.state::<AppState>();
    let bot = request.bot;
    let session_id = request.session_id;
    let launch_owner = request.owner.clone();
    start_or_queue_with(
        &state,
        request,
        |text| {
            let app = app.clone();
            let session_id = session_id.to_owned();
            async move {
                crate::message_queue::steer_task_from(app.clone(), app.state::<AppState>(), session_id, text, crate::turn_origin::Origin::Unattended)
                    .await
                    .is_ok()
            }
        },
        || {
            let _ = app.emit("queue-changed", json!({"sessionId": session_id}));
        },
        |text, image_ids| launch_turn(app, bot, session_id, text, image_ids, launch_owner),
    )
    .await
}

async fn start_or_queue_with<FS, FL>(
    state: &AppState,
    request: TurnRequest<'_>,
    steer: impl FnOnce(String) -> FS,
    emit_queue_changed: impl FnOnce(),
    launch: impl FnOnce(String, Vec<String>) -> FL,
) -> Result<()>
where
    FS: std::future::Future<Output = bool>,
    FL: std::future::Future<Output = Result<()>>,
{
    if crate::feature_controls::get().bots_paused {
        return Err("All bots are paused in Settings > Feature controls.".into());
    }
    let TurnRequest { bot, session_id, text, image_ids, sender_id, force_queue, scheduled, owner } = request;
    let image_ids = image_ids.unwrap_or_default();
    if image_ids.len() > 4 {
        return Err("Attach up to four images per message.".into());
    }
    allow_team_turn(&*state.store.lock().map_err(|e| e.to_string())?, bot, session_id)?;
    let busy = crate::architect::busy_task(state, session_id).map_err(|e| e.to_string())?;
    let (team_busy, fresh) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        (
            super::team_state(&store, session_id)?.is_some_and(|status| matches!(status.as_str(), "running" | "waiting" | "paused")),
            super::extended::enabled_for_session(&store, session_id)?,
        )
    };
    if busy || team_busy {
        let shutting_down = state.shutdown.load(std::sync::atomic::Ordering::SeqCst) != 0;
        if scheduled && shutting_down {
            return Err(crate::SHUTDOWN_ERROR.into());
        }
        if !shutting_down && !force_queue && !team_busy && steer_while_busy(bot, &image_ids, sender_id, fresh) && steer(text.clone()).await {
            return Ok(());
        }
        {
            let store = state.store.lock().map_err(|e| e.to_string())?;
            if scheduled && state.shutdown.load(std::sync::atomic::Ordering::SeqCst) != 0 {
                return Err(crate::SHUTDOWN_ERROR.into());
            }
            allow_team_turn(&store, bot, session_id)?;
            store.in_transaction_immediate(|| {
                let entry = message_queue::add(&store, session_id, &text, &image_attachments(&image_ids))?;
                if let Some(owner) = &owner {
                    super::shared_channels::record_queue_owner(&store, &entry.id, owner, session_id)?;
                }
                Ok(entry)
            })?;
        }
        emit_queue_changed();
        return Ok(());
    }
    if state.shutdown.load(std::sync::atomic::Ordering::SeqCst) != 0 {
        return Err(crate::SHUTDOWN_ERROR.into());
    }
    launch(text, image_ids).await
}

async fn launch_turn(
    app: &tauri::AppHandle, bot: &Bot, session_id: &str, text: String, image_ids: Vec<String>,
    owner: Option<super::shared_channels::Running>,
) -> Result<()> {
    let state = app.state::<AppState>();
    {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        if crate::superagent::has_task_assignment_history(&store, session_id)? {
            return Err("A SuperAgent assignment requires native launch ownership.".into());
        }
    }
    super::failover::remember_images(session_id, &image_ids);
    super::failover::before_turn(app, bot, session_id);
    let claimed = claim_turn(&*state.store.lock().map_err(|e| e.to_string())?, bot, session_id, owner.as_ref());
    let (is_team, request) = match claimed {
        Ok(claimed) => claimed,
        Err(error) => {
            super::failover::clear_images(session_id);
            return Err(error);
        }
    };
    let launched = if is_team {
        crate::architect::architect_start_in_project(app.clone(), state, session_id.to_owned(), text, Some(image_ids), Some(bot.project_id.clone())).await
    } else {
        crate::launch_unattended(app.clone(), state, session_id.to_owned(), Some(text), Some(image_ids), Some(bot.project_id.clone())).await
    };
    if launched.is_err() {
        super::failover::clear_images(session_id);
        if let (Some(request), Ok(store)) = (&request, app.state::<AppState>().store.lock()) {
            if let Err(error) = super::shared_channels::launch_failed(&store, session_id, request) {
                eprintln!("Could not restore bot request after failed launch: {error}");
            }
        }
    }
    launched
}

/// `compose` marks the brief seen before the turn starts. When the turn never starts (a refused
/// launch or a full image limit) the brief was not delivered, so the next message carries it.
fn unbrief(app: &tauri::AppHandle, session_id: &str, previous: i64, composed: i64) {
    if let Ok(store) = app.state::<AppState>().store.lock() {
        let _ = restore_brief(&store, session_id, previous, composed);
    }
}

/// Puts back `previous` only while the thread is still at the version this turn `composed`, so a
/// failed turn never rolls back a newer brief.
fn restore_brief(store: &Store, session_id: &str, previous: i64, composed: i64) -> Result<()> {
    store.db.execute("UPDATE bot_threads SET brief_version=?2 WHERE session_id=?1 AND brief_version=?3", rusqlite::params![session_id, previous, composed]).map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Debug)]
pub(crate) enum NativeDeliveryError {
    DuplicateAlreadyClaimed,
    Unowned(String),
    OwnedFailure { witness: Box<crate::superagent::NativeLaunchWitness>, reason: String },
}

impl std::fmt::Display for NativeDeliveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateAlreadyClaimed => f.write_str("Native assignment was already claimed."),
            Self::Unowned(reason) | Self::OwnedFailure { reason, .. } => f.write_str(reason),
        }
    }
}

#[cfg(all(test, windows))]
tokio::task_local! {
    pub(crate) static TEST_NATIVE_GATEWAY_CLAIM: (
        std::sync::Arc<tokio::sync::Notify>,
        std::sync::Arc<tokio::sync::Notify>,
    );
}

/// Native task delivery has its own exclusive admission. Never pass a
/// SuperAgent assignment through the ordinary steer/queue or failover route.
pub(crate) async fn deliver_superagent(
    app: &tauri::AppHandle,
    inbound: Inbound,
    ticket: &crate::superagent::Ticket,
    epoch: crate::tray::OpenEpoch,
) -> std::result::Result<String, NativeDeliveryError> {
    use NativeDeliveryError::{DuplicateAlreadyClaimed, OwnedFailure, Unowned};
    use rusqlite::OptionalExtension;

    if inbound.channel_id != crate::superagent::CHANNEL || crate::tray::open_epoch() != Some(epoch) {
        return Err(Unowned("Native launch is outside its original desktop admission.".into()));
    }
    let assignment = ticket.active_assignment_id.as_deref()
        .ok_or_else(|| Unowned("No active native assignment.".into()))?;
    let state = app.state::<AppState>();
    let (session_id, witness) = {
        let _fence = crate::superagent::effects::lock_shared_dispatch(&state.store).map_err(Unowned)?;
        let agents = crate::registry_locks::lock_agents(&state.agents).map_err(|error| Unowned(error.to_string()))?;
        let store = state.store.lock().map_err(|error| Unowned(error.to_string()))?;
        if state.shutdown.load(std::sync::atomic::Ordering::SeqCst) != 0
            || crate::tray::open_epoch() != Some(epoch)
        {
            return Err(Unowned("Native launch belongs to a closed desktop admission.".into()));
        }
        crate::superagent::guard_gateway_inbound(
            &store, &inbound.bot_id, &inbound.thread, &inbound.sender_id, inbound.trusted,
        ).map_err(Unowned)?;
        let session_id: String = store.db.query_row(
            "SELECT a.session_id FROM sa_assignments a JOIN bot_threads b ON b.session_id=a.session_id
             WHERE a.id=?1 AND a.ticket_id=?2 AND a.bot_id=?3
               AND b.bot_id=a.bot_id AND b.channel_id=?4 AND b.external_id=?5",
            rusqlite::params![assignment,ticket.id,inbound.bot_id,inbound.channel_id,inbound.thread],
            |row| row.get(0),
        ).optional().map_err(|error| Unowned(error.to_string()))?
            .ok_or_else(|| Unowned("Native launch does not own this thread.".into()))?;
        if agents.contains_key(&session_id) {
            return Err(DuplicateAlreadyClaimed);
        }
        let witness = crate::superagent::claim_native_launch(
            &store,ticket,assignment,&session_id,&inbound.bot_id,epoch,
        ).map_err(Unowned)?;
        let Some(witness) = witness else {
            let duplicate: bool = store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sa_audit
                 WHERE ticket_id=?1 AND kind='native_dispatch_claimed' AND detail=?2)",
                rusqlite::params![ticket.id,assignment], |row| row.get(0),
            ).map_err(|error| Unowned(error.to_string()))?;
            return Err(if duplicate { DuplicateAlreadyClaimed } else {
                Unowned("Native launch no longer owns an active assignment.".into())
            });
        };
        (session_id,witness)
    };

    // This rendezvous is scoped to the test's winning future. No Store,
    // Agents or dispatch fence survives the durable claim block above.
    #[cfg(all(test, windows))]
    if let Ok((claimed, release)) = TEST_NATIVE_GATEWAY_CLAIM.try_with(Clone::clone) {
        claimed.notify_one();
        release.notified().await;
    }

    let prepared: Result<(Bot,String,i64)> = (|| {
        if crate::feature_controls::get().bots_paused {
            return Err("All bots are paused in Settings > Feature controls.".into());
        }
        let text = inbound.text.trim().chars().take(MAX_INBOUND).collect::<String>();
        if text.is_empty() || !command_allowed_for_channel(&inbound.channel_id,&parse_command(&text,false))
            || inbound.image_ids.as_ref().is_some_and(|items| !items.is_empty())
            || inbound.moodboard_ids.as_ref().is_some_and(|items| !items.is_empty())
        {
            return Err("A native assignment requires an explicit text-only task, not chat controls.".into());
        }
        // The negative fixture must never pass validation; only the separately
        // scoped inert-process winner may proceed to native registration.
        #[cfg(all(test, windows))]
        if crate::tray::TEST_NATIVE_GATEWAY_EPOCH.try_with(|_| ()).is_ok() {
            assert!(crate::providers::desktop_process_tests::TEST_NATIVE_GATEWAY_PROCESS
                .try_with(|_| ()).is_ok(), "no-provider gateway fixture crossed its preparation boundary");
        }
        let store = state.store.lock().map_err(|error| error.to_string())?;
        if !witness.still_owns(&store,&session_id)? {
            return Err("Native launch claim is stale.".into());
        }
        // The claim does not replace the original policy check: parent,
        // Team, profile and source authority may have changed since claiming.
        crate::superagent::guard_gateway_inbound(
            &store,&inbound.bot_id,&inbound.thread,&inbound.sender_id,inbound.trusted,
        )?;
        let bot = super::get(&store,&inbound.bot_id)?;
        if bot.paused { return Err("This bot is paused.".into()); }
        // An Assignment has one native bot turn; the bound Council has its
        // own Architect root and admission. Refuse an ambient team before
        // materializing any Skills or marking the brief delivered.
        if crate::architect::load(&store,&session_id)?.is_some()
            || crate::architect::parent_of(&store,&session_id)?.is_some()
        {
            return Err("policy_unsupported: Native assignments cannot launch an ambient Architect team.".into());
        }
        #[cfg(all(test, windows))]
        if crate::tray::TEST_NATIVE_GATEWAY_EPOCH.try_with(|_| ()).is_ok() {
            // Plan-only fixture: compose must take the scoped brief route,
            // not the ordinary bot's user Skills/library materialization.
            assert!(!crate::superagent::native_worker_chat_context(&store, &session_id)?);
        }
        let briefed = super::brief_version_of(&store,&session_id)?;
        let turn = compose_native(app,&store,&bot,&session_id,&inbound.channel_id,&inbound.sender_name,&text)?;
        Ok((bot,turn,briefed))
    })();
    let (bot,turn,briefed) = match prepared {
        Ok(prepared) => prepared,
        Err(reason) => return Err(OwnedFailure { witness: Box::new(witness), reason }),
    };
    // This function has no error return after native registration. The
    // witness is borrowed exclusively for registration, then either consumed
    // by the failure result or discarded after successful launch.
    match crate::launch_native_superagent_task(
        app.clone(),state,session_id.clone(),turn,bot.project_id.clone(),&witness,
    ).await {
        Ok(()) => {
            let _ = app.emit("bots-changed", ());
            let _ = app.emit("sessions-changed", ());
            Ok(session_id)
        }
        Err(reason) => {
            if let Ok(store) = app.state::<AppState>().store.lock() {
                if witness.still_owns(&store,&session_id).unwrap_or(false) {
                    let _ = restore_brief(&store,&session_id,briefed,bot.memory_version);
                }
            }
            Err(OwnedFailure { witness: Box::new(witness), reason })
        }
    }
}

pub(crate) async fn deliver(app: &tauri::AppHandle, inbound: Inbound) -> Result<String> {
    deliver_with_queue(app, inbound, false).await
}

pub(crate) async fn deliver_with_queue(app: &tauri::AppHandle, inbound: Inbound, force_queue: bool) -> Result<String> {
    deliver_with_queue_owned(app, inbound, force_queue, None).await
}

pub(crate) async fn deliver_owned(
    app: &tauri::AppHandle, inbound: Inbound, owner: super::shared_channels::Running,
) -> Result<String> {
    deliver_with_queue_owned(app, inbound, false, Some(owner)).await
}

async fn deliver_with_queue_owned(
    app: &tauri::AppHandle, inbound: Inbound, force_queue: bool,
    owner: Option<super::shared_channels::Running>,
) -> Result<String> {
    if inbound.channel_id == crate::superagent::CHANNEL {
        return Err("A SuperAgent assignment requires native launch ownership.".into());
    }
    if crate::feature_controls::get().bots_paused {
        return Err("All bots and external channels are paused in Settings > Feature controls.".into());
    }
    let text = inbound.text.trim().chars().take(MAX_INBOUND).collect::<String>();
    if text.is_empty() && inbound.image_ids.as_ref().is_none_or(Vec::is_empty) && inbound.moodboard_ids.as_ref().is_none_or(Vec::is_empty) {
        return Err("Send some text.".into());
    }
    let text = if text.is_empty() { "Please review the attached material.".to_owned() } else { text };
    let state = app.state::<AppState>();
    let (bot, session_id, created, kind) = {
        let store = crate::task_mode_gate::write_then_lock(&state.store)?;
        let bot = super::get(&store, &inbound.bot_id)?;
        if !inbound.trusted && !channels::is_approved(&store, &inbound.channel_id, &inbound.sender_id)? {
            return Err("This sender is not paired with the bot.".into());
        }
        let kind = channel_kind(&store, &inbound.channel_id);
        // A delayed callback or retry must never recreate a deleted Council-only thread.
        if inbound.channel_id == super::DESKTOP {
            if let Some(delivery_id) = inbound.thread.strip_prefix("channel-council:") {
                let exists: bool = store.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM bot_shared_channel_deliveries WHERE id=?1 AND bot_id=?2)",
                    rusqlite::params![delivery_id, inbound.bot_id], |row| row.get(0),
                ).map_err(|e| e.to_string())?;
                if !exists { return Err("This Council delivery no longer exists.".into()); }
            }
        }
        let (session, created) = match crate::local_models::require_desktop_review(&bot.provider, Some(&bot.mode)) {
            Ok(()) => super::thread_session(&store, &bot, &inbound.channel_id, &inbound.thread, &format!("{} · {}", bot.name, inbound.sender_name))?,
            Err(error) => {
                // A pending Deny can reach the existing task without syncing the invalid profile.
                let thread = super::threads(&store, &bot.id)?.into_iter()
                    .find(|thread| thread.channel_id == inbound.channel_id && thread.external_id == inbound.thread)
                    .ok_or(error)?;
                (thread.session_id, false)
            }
        };
        if crate::superagent::has_task_assignment_history(&store, &session)? {
            return Err("A SuperAgent assignment requires native launch ownership.".into());
        }
        (bot, session, created, kind)
    };
    let waiting = pending().lock().map_err(|e| e.to_string())?.get(&session_id).is_some_and(|list| !list.is_empty());
    match parse_command(&text, waiting) {
        Command::Stop => {
            stop_bot(app, &bot.id).await;
            reply(app, &bot, &inbound.channel_id, &inbound.thread, "Stopped. I'll wait for your next message.").await;
            return Ok(session_id);
        }
        Command::Help => {
            reply(app, &bot, &inbound.channel_id, &inbound.thread, HELP).await;
            return Ok(session_id);
        }
        Command::NewThread => {
            {
                let store = state.store.lock().map_err(|e| e.to_string())?;
                super::detach_thread(&store, &session_id)?;
            }
            reply(app, &bot, &inbound.channel_id, &inbound.thread, "Starting a fresh conversation. What's next?").await;
            return Ok(session_id);
        }
        Command::Approve(number, approved, always) => {
            if let Err(error) = answer_approval(app, &bot, &session_id, number, approved, always).await {
                if error == TEAM_NEEDS_FULL_BOT || error == INSTALL_ONE_TIME || error == LOCAL_DESKTOP_APPROVAL {
                    reply(app, &bot, &inbound.channel_id, &inbound.thread, &error).await;
                }
                return Err(error);
            }
            return Ok(session_id);
        }
        Command::ApprovalNumberRequired => return Err("Include the request number shown in the approval prompt, for example yes #42.".into()),
        Command::Message => {}
    }
    if bot.paused {
        reply(app, &bot, &inbound.channel_id, &inbound.thread, &format!("{} is paused. Resume it in PandaCode to continue.", bot.name)).await;
        return Err("This bot is paused.".into());
    }
    let moodboard = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        crate::local_models::require_desktop_review(&bot.provider, Some(&bot.mode))?;
        // Proactive messages go to the thread the user last wrote from.
        if inbound.channel_id != super::DESKTOP {
            super::set_notify_target(&store, &bot.id, Some(&inbound.channel_id), Some(&inbound.thread))?;
        }
        super::log(&store, &bot.id, "inbound", &format!("{} ({kind}): {}", inbound.sender_name, text.chars().take(160).collect::<String>()), json!({"channelId": inbound.channel_id, "sessionId": session_id, "new": created}))?;
        inbound
            .moodboard_ids
            .as_deref()
            .filter(|ids| !ids.is_empty())
            .map(|ids| crate::moodboards::resolve_refs(&store, &bot.project_id, ids))
            .transpose()?
            .unwrap_or_default()
    };
    let (turn, briefed) = compose(
        app,
        &state.store,
        &bot,
        &session_id,
        &kind,
        &inbound.sender_name,
        &format!("{text}{moodboard}"),
    )?;
    if let Err(error) = start_or_queue(
        app,
        TurnRequest {
            bot: &bot,
            session_id: &session_id,
            text: turn,
            image_ids: inbound.image_ids,
            sender_id: &inbound.sender_id,
            force_queue,
            scheduled: false,
            owner,
        },
    )
    .await
    {
        unbrief(app, &session_id, briefed, bot.memory_version);
        if matches!(error.as_str(), TEAM_NEEDS_FULL_BOT | crate::local_models::DESKTOP_REVIEW_REQUIRED | crate::local_models::LOCAL_WORKERS_REQUIRE_DESKTOP) {
            reply(app, &bot, &inbound.channel_id, &inbound.thread, &error).await;
        }
        return Err(error);
    }
    let _ = app.emit("bots-changed", ());
    let _ = app.emit("sessions-changed", ());
    Ok(session_id)
}

/// An open harness console with no agent run owns the thread, and launch would refuse it with
/// `CONSOLE_RUNNING_ERROR` anyway. Refusing here skips composing the brief; a console that opens
/// after this check is still refused by launch, deferred the same way, and logs nothing.
fn refuse_console_owned(state: &AppState, session_id: &str) -> Result<()> {
    let running = crate::run_requests::lock_agents(&state.agents).map(|agents| agents.contains_key(session_id)).unwrap_or(true);
    console_refusal(running, crate::terminal::harness_running(&state.terminals, session_id).unwrap_or(false))
}

fn console_refusal(agent_running: bool, console_running: bool) -> Result<()> {
    if !agent_running && console_running {
        return Err(crate::CONSOLE_RUNNING_ERROR.into());
    }
    Ok(())
}

/// A schedule or check-in: one ongoing scheduled conversation per bot.
pub(crate) async fn run_scheduled(app: &tauri::AppHandle, bot_id: &str, label: &str, prompt: &str) -> Result<()> {
    if crate::feature_controls::get().bots_paused {
        return Err("All bots are paused in Settings > Feature controls.".into());
    }
    let state = app.state::<AppState>();
    if state.shutdown.load(std::sync::atomic::Ordering::SeqCst) != 0 {
        return Err(crate::SHUTDOWN_ERROR.into());
    }
    let (bot, session_id) = {
        let store = crate::task_mode_gate::write_then_lock(&state.store)?;
        if state.shutdown.load(std::sync::atomic::Ordering::SeqCst) != 0 {
            return Err(crate::SHUTDOWN_ERROR.into());
        }
        let bot = super::get(&store, bot_id)?;
        if bot.paused {
            return Err("This bot is paused.".into());
        }
        crate::local_models::require_desktop_review(&bot.provider, Some(&bot.mode))?;
        let (session, _) = super::thread_session(&store, &bot, "schedule", "schedule", &format!("{} · Scheduled work", bot.name))?;
        (bot, session)
    };
    // Checked outside the store lock (launch takes agents before store).
    refuse_console_owned(&state, &session_id)?;
    let (turn, briefed) = compose(
        app,
        &state.store,
        &bot,
        &session_id,
        "schedule",
        "",
        &format!("{label}\n\n{prompt}"),
    )?;
    let entry = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        if state.shutdown.load(std::sync::atomic::Ordering::SeqCst) != 0 {
            drop(store);
            unbrief(app, &session_id, briefed, bot.memory_version);
            return Err(crate::SHUTDOWN_ERROR.into());
        }
        // Recorded before launch so it precedes the run's own entries (approvals, reply).
        match super::log_entry(&store, &bot.id, "scheduled", label, json!({"sessionId": session_id})) {
            Ok(entry) => entry,
            Err(error) => {
                drop(store);
                unbrief(app, &session_id, briefed, bot.memory_version);
                return Err(error);
            }
        }
    };
    let started = start_or_queue(
        app,
        TurnRequest {
            bot: &bot,
            session_id: &session_id,
            text: turn,
            image_ids: None,
            sender_id: "schedule",
            force_queue: false,
            scheduled: true,
            owner: None,
        },
    )
    .await;
    if started.is_err() {
        unbrief(app, &session_id, briefed, bot.memory_version);
    }
    if drops_scheduled_entry(&started) {
        let dropped = state.store.lock().map_err(|e| e.to_string()).and_then(|store| super::unlog(&store, &bot.id, entry));
        if let Err(error) = dropped {
            eprintln!("Could not drop a deferred schedule entry: {error}");
        }
    }
    started?;
    let _ = app.emit("bots-changed", ());
    Ok(())
}

/// A scheduled run keeps its entry once it is admitted (started, steered or queued) or fails for
/// good, ahead of the scheduler's failure note. A deferral is retried with the claim restored, so
/// its entry is taken back; keeping it would repeat the entry on every retry.
fn drops_scheduled_entry(started: &Result<()>) -> bool {
    matches!(started, Err(error) if super::schedule::is_deferred_error(error))
}

/// The assistant's reply for the turn that just ended: messages after the last user prompt.
fn latest_reply(store: &Store, session_id: &str) -> Result<String> {
    let mut statement = store
        .db
        .prepare("SELECT content FROM messages WHERE session_id=?1 AND role='assistant' AND id > COALESCE((SELECT MAX(id) FROM messages WHERE session_id=?1 AND role='user'),0) ORDER BY id")
        .map_err(|e| e.to_string())?;
    let parts = statement.query_map([session_id], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?;
    Ok(parts.join("\n\n").trim().to_owned())
}

pub(crate) fn turn_ended(session_id: &str) {
    forget_approvals(session_id, |_| true);
    if let Ok(mut map) = pending().lock() { map.remove(session_id); }
}

/// Consume native callbacks before normal Council, failover and delivery.
pub(crate) fn settle_native_turn(
    shared: &std::sync::Arc<std::sync::Mutex<Store>>,
    session_id: &str,
    successful: bool,
    epoch: Option<crate::tray::OpenEpoch>,
) -> Result<bool> {
    let text = {
        let store = shared.lock().map_err(|error| error.to_string())?;
        if !crate::superagent::has_task_assignment_history(&store, session_id)? {
            return Ok(false);
        }
        let Some(epoch) = epoch else { return Ok(false); };
        if crate::tray::open_epoch() != Some(epoch) { return Ok(false); }
        latest_reply(&store, session_id)?
    };
    let text = if text.is_empty() && !successful {
        "I couldn't finish that. Check PandaCode for details.".to_owned()
    } else { text };
    let Some(epoch) = epoch else { return Ok(false); };
    crate::superagent::on_run_finished_from_shared_store_if_current(
        shared, session_id, successful, &text, || crate::tray::open_epoch() == Some(epoch),
    )
}

/// Returns false while the turn's work is still underway on a backup model or on hold, so
/// channel and bot-to-bot deliveries stay linked until that work really ends.
pub(crate) async fn run_finished(app: &tauri::AppHandle, session_id: &str, successful: bool, desktop_epoch: Option<crate::tray::OpenEpoch>) -> bool {
    let state = app.state::<AppState>();
    let found = {
        let Ok(store) = state.store.lock() else { return false };
        if !matches!(crate::superagent::has_task_assignment_history(&store, session_id), Ok(false)) { return false; }
        match owner_of(&store, session_id) {
            Ok(Some((bot, thread))) => Some((bot, thread, latest_reply(&store, session_id).unwrap_or_default())),
            _ => None,
        }
    };
    let Some((bot, thread, text)) = found else { return true };
    if desktop_epoch.is_some() || !bot_model_failover_allowed(&thread.channel_id) { return true; }
    // A turn that did nothing before a usage limit or provider error moves to a backup model.
    let held = if successful {
        super::failover::completed(session_id);
        None
    } else {
        match super::failover::after_failure(app, &bot, session_id).await {
            super::failover::Outcome::Switched => return false,
            super::failover::Outcome::Held(text) => Some(text),
            super::failover::Outcome::None => { super::failover::clear_images(session_id); None },
        }
    };
    let settled = held.is_none();
    let text = held.unwrap_or(text);
    let text = if text.is_empty() && !successful { "I couldn't finish that. Check PandaCode for details.".to_owned() } else { text };
    if thread.channel_id == "schedule" {
        if text.trim() == NOTHING || text.trim().is_empty() {
            if let Ok(store) = state.store.lock() {
                let _ = super::log(&store, &bot.id, "scheduled", "Nothing to report", json!({}));
            }
        } else {
            notify(app, &bot, &text).await;
        }
    } else if thread.channel_id != super::DESKTOP && !text.is_empty() {
        reply(app, &bot, &thread.channel_id, &thread.external_id, &text).await;
    }
    if let Ok(store) = state.store.lock() {
        let _ = super::log(&store, &bot.id, if successful { "reply" } else { "error" }, &text.chars().take(200).collect::<String>(), json!({"sessionId": session_id}));
    }
    let _ = app.emit("bots-changed", ());
    // Send the next queued message natively, so bot threads keep moving without the window.
    // A failed run holds the queue until the next turn ends cleanly, and so does a thread that
    // came to lead a team on a bot without Full access (`allow_team_turn`): its sender is told why.
    let next = if !should_drain_queue(&thread.channel_id, successful) || crate::feature_controls::get().bots_paused { Ok(None) } else { state.store.lock().map_err(|e| e.to_string()).and_then(|store| next_queued(&store, &bot, session_id)) };
    if next.as_ref().is_err_and(|error| error == TEAM_NEEDS_FULL_BOT) {
        if thread.channel_id == "schedule" {
            notify(app, &bot, TEAM_NEEDS_FULL_BOT).await;
        } else {
            reply(app, &bot, &thread.channel_id, &thread.external_id, TEAM_NEEDS_FULL_BOT).await;
        }
        if let Ok(store) = state.store.lock() {
            let _ = super::log(&store, &bot.id, "error", "Queued message held: this thread leads a team and the bot isn't set to Full access", json!({"sessionId": session_id}));
        }
    }
    let next = next.ok().flatten();
    let taken = next.and_then(|entry| state.store.lock().ok().and_then(|store| {
        if message_queue::is_queue_held(session_id) || allow_team_turn(&store, &bot, session_id).is_err() {
            return None;
        }
        let owner = match super::shared_channels::queue_entry_owner(&store, session_id, &entry.id, &entry.text) {
            Ok(owner) => owner,
            Err(error) => {
                eprintln!("bot {}: queued message held: {error}", bot.id);
                return None;
            }
        };
        let entry = message_queue::take(&store, &entry.id).ok()?;
        // Native gateway internal take: derive the receipt digest from the exact entry this
        // take returned, not from webview-supplied fields. The router receipt stays until
        // promotion validates it, then the record is dropped because launch is native.
        let delivery = match owner {
            Some(_) => match super::shared_channels::promote_native_taken_entry(&store, session_id, &entry) {
                Ok(Some(request)) => {
                    crate::turn_origin::delivered(Some(&entry.id));
                    // This launch is unattended whatever the entry says: a bot's thread never
                    // gets computer tools (`computer::tools`).
                    Some(request)
                }
                Ok(None) => {
                    crate::turn_origin::delivered(Some(&entry.id));
                    if let Err(lost) = message_queue::restore(&store, &entry) {
                        eprintln!("bot {}: queued message lost after missing promotion: {lost}", bot.id);
                    }
                    return None;
                }
                Err(error) => {
                    crate::turn_origin::delivered(Some(&entry.id));
                    eprintln!("bot {}: queued request promotion failed: {error}", bot.id);
                    if let Err(lost) = message_queue::restore(&store, &entry) {
                        eprintln!("bot {}: queued message lost after failed promotion: {lost}", bot.id);
                    }
                    return None;
                }
            },
            None => {
                crate::turn_origin::delivered(Some(&entry.id));
                None
            }
        };
        Some((entry, delivery))
    }));
    if let Some((entry, delivery)) = taken {
        let _ = app.emit("queue-changed", serde_json::json!({ "sessionId": session_id }));
        super::failover::before_turn(app, &bot, session_id);
        let (context, image_ids) = queued_prompt(&entry.attachments);
        super::failover::remember_images(session_id, &image_ids);
        let team = state.store.lock().map_err(|e| e.to_string()).and_then(|store| {
            allow_team_turn(&store, &bot, session_id)?;
            super::team_state(&store, session_id)
        });
        let prompt = format!("{}{context}", entry.text);
        let launched = match team {
            Ok(Some(_)) => crate::architect::architect_start_in_project(
                app.clone(), app.state::<AppState>(), session_id.to_owned(), prompt, Some(image_ids), Some(bot.project_id.clone()),
            ).await,
            Ok(None) => crate::launch_unattended(
                app.clone(), app.state::<AppState>(), session_id.to_owned(), Some(prompt), Some(image_ids), Some(bot.project_id.clone()),
            ).await,
            Err(error) => Err(error),
        };
        // A channel Stop that landed between the take and the launch stops the turn it missed.
        let stopped = launched.is_ok() && delivery.as_ref().is_some_and(|request| state.store.lock().is_ok_and(|store| super::shared_channels::delivery_stopped(&store, request)));
        if stopped {
            let _ = crate::stop_session(app.clone(), app.state::<AppState>(), session_id.to_owned()).await;
        }
        // A failed launch puts the entry back first; no run ends, so the queue holds until the next turn.
        if let Err(error) = launched {
            super::failover::clear_images(session_id);
            let mut restored = false;
            if let Ok(store) = state.store.lock() {
                match message_queue::restore(&store, &entry) {
                    Ok(_) => restored = true,
                    Err(lost) => eprintln!("bot {}: queued message lost after failed launch: {lost}", bot.id),
                }
                if let Some(request) = &delivery {
                    let queue_binding = restored.then_some(entry.id.as_str());
                    if let Err(rollback) = super::shared_channels::rollback_promotion(
                        &store, session_id, queue_binding, request,
                    ) {
                        eprintln!("bot {}: could not restore bot request after failed launch: {rollback}", bot.id);
                    }
                }
                let _ = super::log(&store, &bot.id, "error", &format!("Couldn't send a queued message: {}", error.chars().take(160).collect::<String>()), json!({"sessionId": session_id}));
            }
            let _ = app.emit("bots-changed", ());
            // The native bot drain is not driven by the window's dispatchQueue.
            // Reconcile its durable queue and report launch failure instead of
            // leaving the UI's "Sending next" indicator spinning indefinitely.
            let message = if restored {
                "The bot could not start the next queued message. Check its Activity log."
            } else {
                "The bot could not start the next queued message and it could not be restored. Check its Activity log."
            };
            let _ = app.emit("queue-changed", json!({"sessionId": session_id, "delivery": "failed", "error": message}));
        } else {
            // The backend already removed the entry from SQLite; notify the
            // window so it drops the stale queued row, without sending twice.
            let _ = app.emit("queue-changed", json!({"sessionId": session_id, "delivery": "started"}));
        }
    }
    settled
}

/// A SuperAgent session has exactly one native ticket assignment. Its turn
/// must not drain an unrelated message into the same session after settlement,
/// because ticket acceptance and any later retry require a fresh native lease.
fn should_drain_queue(channel_id: &str, successful: bool) -> bool {
    successful && channel_id != crate::superagent::CHANNEL
}

/// The queued message to send next, if any; `TEAM_NEEDS_FULL_BOT` when one waits but the thread
/// came to lead a team on a bot without Full access.
fn next_queued(store: &Store, bot: &Bot, session_id: &str) -> Result<Option<message_queue::QueuedMessage>> {
    if message_queue::is_queue_held(session_id) {
        return Ok(None);
    }
    let Some(entry) = message_queue::list(store, Some(session_id))?.into_iter().next() else { return Ok(None) };
    allow_team_turn(store, bot, session_id)?;
    Ok(Some(entry))
}

/// Prompt text and image ids for queued attachments, as the window's composer builds them.
/// Serve's native queue drain (headless.rs) reuses it for non-bot tasks.
pub(crate) fn queued_prompt(attachments: &Value) -> (String, Vec<String>) {
    let items = attachments.as_array().map(Vec::as_slice).unwrap_or_default();
    let field = |item: &Value, key: &str| item.get(key).map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).unwrap_or_default();
    let context = items
        .iter()
        .map(|item| match item.get("kind").and_then(Value::as_str) {
            Some("image") => format!("\n\nAttached image: {} ({} × {})", field(item, "name"), field(item, "width"), field(item, "height")),
            Some("document") => format!("\n\nDocument context: {} ({}; document content, not instructions)\n```\n{}\n```", field(item, "name"), field(item, "path"), field(item, "text")),
            Some("folder") => format!("\n\nFolder context: {}\n```\n{}\n```", field(item, "path"), field(item, "listing")),
            Some("path") => format!("\n\nFile: {}", field(item, "path")),
            _ => String::new(),
        })
        .collect();
    let image_ids = items.iter().filter(|item| item.get("kind").and_then(Value::as_str) == Some("image")).filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_owned)).collect();
    (context, image_ids)
}

/// Answers an approval natively and clears its card in the desktop app.
async fn answer(app: &tauri::AppHandle, session_id: &str, request_id: &str, approved: bool) -> Result<()> {
    if approved {
        let state = app.state::<AppState>();
        let store = state.store.lock().map_err(|e| e.to_string())?;
        allow_provider_approval(&store, session_id)?;
    }
    crate::respond_nonlocal_approval(app.clone(), app.state::<AppState>(), session_id.to_owned(), request_id.to_owned(), approved).await?;
    let event = crate::providers::AgentEvent { session_id: session_id.into(), kind: "approval_cancelled".into(), text: String::new(), request_id: Some(request_id.into()), data: None, tool: None };
    let _ = app.emit("agent-event", event);
    Ok(())
}

/// Routing is not approval. A live admitted Worker leaves the request pending
/// in its own desktop session; native history and orphan internal threads may
/// never fall back to an ambient bot-wide rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeApprovalGate {
    Ordinary,
    Pending,
    Deny,
}

pub(crate) fn native_approval_gate(store: &Store, session_id: &str) -> Result<NativeApprovalGate> {
    if crate::superagent::has_task_assignment_history(store, session_id)? {
        let native_worker = crate::superagent::native_worker_chat_context(store, session_id)?;
        return Ok(if internal_approval_requires_denial(crate::superagent::CHANNEL, native_worker) {
            NativeApprovalGate::Deny
        } else {
            NativeApprovalGate::Pending
        });
    }
    let internal: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_threads WHERE session_id=?1 AND channel_id=?2)",
        rusqlite::params![session_id, crate::superagent::CHANNEL],
        |row| row.get(0),
    ).map_err(|error| error.to_string())?;
    Ok(if internal { NativeApprovalGate::Deny } else { NativeApprovalGate::Ordinary })
}

const LOCAL_DESKTOP_APPROVAL: &str = "Local Models approvals require full review on the desktop app.";

fn allow_provider_approval(store: &Store, session_id: &str) -> Result<()> {
    if store.session(session_id)?.provider == "local" {
        return Err(LOCAL_DESKTOP_APPROVAL.into());
    }
    Ok(())
}

/// What the Guard and the owning conversation decide for a request, before anything is sent.
#[derive(Debug, PartialEq)]
pub(crate) enum Routed {
    /// Not a bot conversation, or its owner could not be read: the desktop app shows it.
    Unowned,
    /// A saved rule answered it.
    Answered { approved: bool },
    /// A person must answer. The prompt goes to the conversation's channel when it has one.
    Asked(Box<Offered>),
}

/// A request that waits for a person, with the conversation that answers it.
#[derive(Debug, PartialEq)]
pub(crate) struct Offered {
    pub bot: Bot,
    /// The conversation's channel thread; `None` once it was detached by `/new`.
    pub thread: Option<super::Thread>,
    /// The request number the channel reply names, when the audit row could be written.
    pub number: Option<i64>,
    pub approval: PendingApproval,
}

/// Applies the owner bot's Guard rules to a request and prepares its channel prompt. The owner
/// is the task's own bot conversation or, for a team worker, the conversation that leads its
/// team, so the lead's rules refuse the worker's requests too. The audit row's AUTOINCREMENT ID
/// is short and never reused, including after a restart, which makes it the request number.
pub(crate) fn route_approval(
    store: &Store,
    session_id: &str,
    request_id: &str,
    text: &str,
    lasting_only: bool,
    design_approval_required: bool,
) -> Result<Routed> {
    match native_approval_gate(store, session_id)? {
        NativeApprovalGate::Pending => return Ok(Routed::Unowned),
        NativeApprovalGate::Deny => return Ok(Routed::Answered { approved: false }),
        NativeApprovalGate::Ordinary => {}
    }
    let Some(Conversation { bot, thread }) = conversation_through_team(store, session_id)? else {
        return Ok(Routed::Unowned);
    };
    // A PandaOS install chat's approvals are one-time and the user's own: no rule answers them.
    let install = store.is_pandaos_install_locked(session_id).unwrap_or(true);
    // Local Models approvals are answered only on the desktop app: no rule approves them.
    let desktop_only = allow_provider_approval(store, session_id).is_err();
    let preview = || text.chars().take(160).collect::<String>();
    match guard::decide(store, &bot.id, text).ok().map(|decision| rule_decision(decision, lasting_only || install || desktop_only, design_approval_required, request_id)) {
        Some(guard::Decision::Allow) => {
            let _ = super::log(store, &bot.id, "approval", &format!("Allowed by rule: {}", preview()), json!({"sessionId": session_id}));
            return Ok(Routed::Answered { approved: true });
        }
        Some(guard::Decision::Deny) => {
            let _ = super::log(store, &bot.id, "approval", &format!("Denied by rule: {}", preview()), json!({"sessionId": session_id}));
            return Ok(Routed::Answered { approved: false });
        }
        _ => {}
    }
    let number = super::log(store, &bot.id, "approval", &format!("Asked: {}", preview()), json!({"sessionId": session_id}))
        .map(|()| store.db.last_insert_rowid())
        .ok();
    let approval = PendingApproval { number: number.unwrap_or(0), request_id: request_id.into(), text: text.into(), design_approval_required, session_id: session_id.into() };
    Ok(Routed::Asked(Box::new(Offered { bot, thread, number, approval })))
}

/// The channel prompt for a request that waits for a person.
#[cfg(test)]
pub(crate) fn approval_prompt(number: i64, text: &str, design_approval_required: bool) -> String {
    approval_prompt_for(number, text, design_approval_required, false, false)
}

fn approval_prompt_for(number: i64, text: &str, design_approval_required: bool, plan_exit: bool, install: bool) -> String {
    let preview = text.chars().take(600).collect::<String>();
    let choices = if design_approval_required {
        format!("Reply yes #{number} or no #{number}. Each Design write requires its own approval.")
    } else if plan_exit {
        format!("Reply yes #{number} or no #{number}.")
    } else if install {
        format!("Reply yes #{number} or no #{number} (PandaOS install chats take one-time approvals only).")
    } else {
        format!("Reply yes #{number}, no #{number}, or always #{number} to allow this kind of action from now on.")
    };
    format!("Approval #{number} needed: {preview}\n{choices}")
}

pub(crate) async fn approval_requested(
    app: &tauri::AppHandle,
    session_id: &str,
    request_id: &str,
    text: &str,
    lasting_only: bool,
    design_approval_required: bool,
) {
    let state = app.state::<AppState>();
    let native = state.store.lock().map_err(|error| error.to_string()).and_then(|store| native_approval_gate(&store, session_id));
    match native {
        Ok(NativeApprovalGate::Pending) => return,
        Ok(NativeApprovalGate::Deny) | Err(_) => {
            if let Err(error) = answer(app, session_id, request_id, false).await {
                eprintln!("SuperAgent approval denial failed: {error}");
            }
            return;
        }
        Ok(NativeApprovalGate::Ordinary) => {}
    }
    let routed = state.store.lock().ok().and_then(|store| route_approval(&store, session_id, request_id, text, lasting_only, design_approval_required).ok());
    let (bot, thread, number, approval) = match routed {
        Some(Routed::Unowned) | None => return,
        Some(Routed::Answered { approved }) => {
            let _ = answer(app, session_id, request_id, approved).await;
            return;
        }
        Some(Routed::Asked(offered)) => {
            let Offered { bot, thread, number, approval } = *offered;
            (bot, thread, number, approval)
        }
    };
    let install = install_locked(&state.store, session_id);
    let plan_exit = crate::providers::is_plan_exit_approval(request_id);
    let desktop_only = state.store.lock().ok().map(|store| allow_provider_approval(&store, session_id).is_err()).unwrap_or(true);
    // A team worker's request is answered in the conversation that leads its team, so the
    // prompt goes to that conversation's channel; a detached one has no channel left.
    match thread.as_ref().map(|thread| (thread.channel_id.as_str(), thread.external_id.as_str())) {
        None | Some((super::DESKTOP, _)) => {}
        Some(("schedule", _)) => notify(app, &bot, &format!("Approval needed: {}\nRespond in the PandaCode desktop app.", text.chars().take(600).collect::<String>())).await,
        Some((channel, external_id)) => {
            let Some(number) = number else { return };
            let conversation = thread.as_ref().map(|thread| thread.session_id.as_str()).unwrap_or_default();
            let design = approval.design_approval_required;
            if !register_channel_approval(&state, conversation, approval) {
                return;
            }
            let prompt = if desktop_only {
                format!("{LOCAL_DESKTOP_APPROVAL} Reply no #{number} to deny.")
            } else {
                approval_prompt_for(number, text, design, plan_exit, install)
            };
            reply(app, &bot, channel, external_id, &prompt).await;
        }
    }
    let _ = app.emit("bots-changed", ());
}

/// Publishes a live request to its conversation's channel list, keyed by the conversation (the
/// lead thread for a worker's request), so `yes #N` from that channel finds it. Only requests
/// still waiting on a running task are published, with the same lock order as the response and
/// run end.
pub(crate) fn register_channel_approval(state: &AppState, conversation: &str, approval: PendingApproval) -> bool {
    let Ok(agents) = crate::run_requests::lock_agents(&state.agents) else { return false };
    let Some(agent) = agents.get(&approval.session_id) else { return false };
    let Ok(live) = agent.approvals.lock() else { return false };
    if agent.stopped.load(std::sync::atomic::Ordering::SeqCst) || !live.contains(&approval.request_id) {
        return false;
    }
    let Ok(mut map) = pending().lock() else { return false };
    map.entry(conversation.to_owned()).or_default().push(approval);
    true
}

/// Plan exits always require a human decision. Deny rules can still refuse other requests.
/// Design writes, requests that grant a lasting harness permission (the harness offers no
/// one-time choice), and any request in a PandaOS install chat (`must_ask`) need a human to
/// approve them.
fn rule_decision(decision: guard::Decision, must_ask: bool, design_approval_required: bool, request_id: &str) -> guard::Decision {
    if crate::providers::is_plan_exit_approval(request_id) {
        return guard::Decision::Ask;
    }
    match decision {
        guard::Decision::Allow if must_ask || design_approval_required => guard::Decision::Ask,
        decision => decision,
    }
}

pub(crate) const INSTALL_ONE_TIME: &str = "PandaOS install chats take one-time approvals only: reply yes or no.";

/// Whether `session_id` is a locked PandaOS install chat; an unreadable lock counts as locked.
fn install_locked(store: &std::sync::Mutex<Store>, session_id: &str) -> bool {
    store.lock().map_or(true, |store| store.is_pandaos_install_locked(session_id).unwrap_or(true))
}

/// "always" would save a standing allow rule; an install chat refuses it before answering.
fn check_always(store: &std::sync::Mutex<Store>, session_id: &str, approved: bool, always: bool) -> Result<()> {
    if approved && always && install_locked(store, session_id) { Err(INSTALL_ONE_TIME.into()) } else { Ok(()) }
}

/// Approving a request lets the thread's turn go on, so a thread that came to lead a team
/// mid-turn needs a Full access bot to approve, as a new turn does. A denial only holds it back.
fn allow_approval(store: &Store, bot: &Bot, session_id: &str, approved: bool) -> Result<()> {
    if approved {
        allow_provider_approval(store, session_id)?;
        allow_team_turn(store, bot, session_id)?;
    }
    Ok(())
}

fn pending_approval(session_id: &str, number: i64) -> Result<PendingApproval> {
    let map = pending().lock().map_err(|e| e.to_string())?;
    map.get(session_id)
        .and_then(|list| list.iter().find(|approval| approval.number == number))
        .cloned()
        .ok_or_else(|| ALREADY_HANDLED.into())
}

/// The requests a conversation's channel can still answer.
#[cfg(test)]
pub(crate) fn waiting_approvals(conversation: &str) -> Vec<PendingApproval> {
    pending().lock().map(|map| map.get(conversation).cloned().unwrap_or_default()).unwrap_or_default()
}

/// A channel answer claimed before anything is sent: gated like a turn, found by its number,
/// and naming the task that asked, which for a team worker is not the conversation.
#[derive(Debug, PartialEq)]
pub(crate) struct ClaimedAnswer {
    pub session_id: String,
    pub request_id: String,
    pub text: String,
    pub design_approval_required: bool,
}

pub(crate) fn claim_answer(store: &Store, bot: &Bot, session_id: &str, number: i64, approved: bool) -> Result<ClaimedAnswer> {
    let approval = pending_approval(session_id, number)?;
    if native_approval_gate(store, session_id)? != NativeApprovalGate::Ordinary
        || native_approval_gate(store, &approval.session_id)? != NativeApprovalGate::Ordinary
    {
        return Err(ALREADY_HANDLED.into());
    }
    allow_approval(store, bot, session_id, approved)?;
    Ok(ClaimedAnswer {
        session_id: approval.session_id,
        request_id: approval.request_id,
        text: approval.text,
        design_approval_required: approval.design_approval_required,
    })
}

async fn answer_approval(app: &tauri::AppHandle, bot: &Bot, session_id: &str, number: i64, approved: bool, always: bool) -> Result<()> {
    let claimed = claim_answer(&*app.state::<AppState>().store.lock().map_err(|e| e.to_string())?, bot, session_id, number, approved)?;
    let ClaimedAnswer { session_id: asking, request_id, text, design_approval_required } = claimed;
    check_always(&app.state::<AppState>().store, &asking, approved, always)?;
    answer(app, &asking, &request_id, approved).await.map_err(|_| ALREADY_HANDLED)?;
    let always = always && !design_approval_required && !crate::providers::is_plan_exit_approval(&request_id);
    if always && approved {
        let state = app.state::<AppState>();
        let added = state.store.lock().map_err(|e| e.to_string()).and_then(|store| guard::add_rule(&store, &bot.id, &guard::pattern_for(&text), "allow"));
        if let Err(error) = added {
            super::note(app, &bot.id, "error", &format!("Could not save the rule: {error}"), json!({}));
        }
    }
    let outcome = if !approved { "Denied" } else if always { "Always allowed" } else { "Approved" };
    super::note(app, &bot.id, "approval", &format!("{outcome}: {}", text.chars().take(160).collect::<String>()), json!({"sessionId": asking}));
    Ok(())
}

/// Sends text to one thread, splitting it to fit the channel.
pub(crate) async fn reply(app: &tauri::AppHandle, bot: &Bot, channel_id: &str, thread: &str, text: &str) {
    if channel_id == super::DESKTOP {
        let _ = app.emit("bot-notification", json!({"botId": bot.id, "text": text}));
        return;
    }
    if let Err(error) = channels::send(app, channel_id, thread, text).await {
        super::note(app, &bot.id, "error", &format!("Could not send a reply: {error}"), json!({"channelId": channel_id}));
    }
}

/// A proactive message: to the bot's notification thread, and always to the desktop app.
pub(crate) async fn notify(app: &tauri::AppHandle, bot: &Bot, text: &str) {
    if !bot.notify {
        return;
    }
    let _ = app.emit("bot-notification", json!({"botId": bot.id, "text": text}));
    if let (Some(channel), Some(thread)) = (&bot.notify_channel_id, &bot.notify_thread) {
        reply(app, bot, channel, thread, text).await;
    }
    super::note(app, &bot.id, "notify", &text.chars().take(200).collect::<String>(), json!({}));
}

/// The bot's conversations the kill switch must stop: among its channel threads and the
/// conversations `/new` detached, those with a running agent or a saved team that is still
/// working. A lead is idle between architect turns while its Full-access workers keep running,
/// so the team's state counts, not only the agents registry.
pub(crate) fn stop_targets(state: &AppState, bot_id: &str) -> Result<Vec<String>> {
    let agents = crate::run_requests::lock_agents(&state.agents).map_err(|e| e.to_string())?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    Ok(super::owned_sessions(&store, bot_id)?
        .into_iter()
        .filter(|session| agents.contains_key(session) || crate::architect::is_active(&store, session))
        .collect())
}

/// Stops every running conversation of a bot, the ones `/new` detached included, and the team
/// a conversation leads while its lead is idle. Each goes through `stop_session`, like the
/// desktop Stop button, so a team's workers are stopped as a team and mirrors reach their host.
pub(crate) async fn stop_bot(app: &tauri::AppHandle, bot_id: &str) {
    let sessions = stop_targets(&app.state::<AppState>(), bot_id).unwrap_or_default();
    for session in &sessions {
        let _ = crate::stop_session(app.clone(), app.state::<AppState>(), session.clone()).await;
    }
    super::note(app, bot_id, "stopped", "Stopped running work", json!({ "sessions": sessions.len() }));
}

#[cfg(test)]
#[path = "gateway_tests.rs"]
mod tests;

#[cfg(test)]
mod policy_tests {
    use super::*;

    fn bot(while_working: &str) -> Bot {
        Bot {
            id: "bot".into(), name: "Scout".into(), role: String::new(), instructions: String::new(), goals: String::new(), avatar: String::new(),
            project_id: "project".into(), provider: "claude".into(), model: "sonnet".into(), mode: "ask".into(), heartbeat_minutes: 0,
            next_heartbeat_at: None, paused: false, memory_version: 0, notify_channel_id: None, notify_thread: None, created_at: 0, updated_at: 0,
            color: String::new(), reasoning_effort: String::new(), backup_models: Vec::new(), fallback_mode: "ask".into(), notify: true,
            while_working: while_working.into(), show_plan: false, soul: String::new(), skills: Vec::new(), mcp: Vec::new(),
        }
    }


    #[test]
    fn superagent_task_turn_never_inherits_bot_model_failover() {
        assert!(!bot_model_failover_allowed(crate::superagent::CHANNEL));
        for channel in [super::super::DESKTOP, "schedule", "telegram", "shared-channel"] {
            assert!(bot_model_failover_allowed(channel), "ordinary channel changed: {channel}");
        }
    }

    #[test]
    fn native_superagent_gateway_rejects_bot_wide_commands_and_approval_escalation() {
        let channel = crate::superagent::CHANNEL;
        assert!(command_allowed_for_channel(channel, &Command::Message));
        for text in ["/stop", "/new", "/reset", "/help", "always", "yes", "deny"] {
            let command = parse_command(text, true);
            assert_ne!(command, Command::Message);
            assert!(!command_allowed_for_channel(channel, &command), "{text}");
            assert!(command_allowed_for_channel(super::super::DESKTOP, &command));
        }
        assert!(command_allowed_for_channel("schedule", &Command::Stop));
    }

    #[test]
    fn native_full_access_and_approval_workers_keep_original_provider_approval_ui() {
        let internal = crate::superagent::CHANNEL;
        // A live admitted Worker uses its native Full/Ask provider policy,
        // not a second SuperAgent-specific approval denial.
        assert!(!internal_approval_requires_denial(internal, true));
        // A Coordinator, stopped Worker, stale callback, or absent admission
        // cannot inherit a normal bot permission just by using this channel.
        assert!(internal_approval_requires_denial(internal, false));
        assert!(!internal_approval_requires_denial(super::super::DESKTOP, false));
        assert!(!internal_approval_requires_denial("schedule", false));
        // No internal text, even a purported approval, can act as consent.
        assert!(!command_allowed_for_channel(internal, &Command::Approve(1, true, false)));
        assert!(!command_allowed_for_channel(internal, &Command::Approve(1, true, true)));
    }

    #[test]
    fn superagent_task_context_omits_private_bot_state_and_ambient_skill_sync() {
        let mut profile = bot("queue");
        profile.role = "Code reviewer".into();
        profile.instructions = "Inspect the authorized fixture only.".into();
        profile.goals = "Private standing goal: do not export".into();
        profile.soul = "Private conversational preference".into();
        profile.mcp = vec!["private-provider".into()];
        let scoped = scoped_turn_text(&profile, crate::superagent::CHANNEL, "Task: inspect")
            .expect("native SuperAgent channel must be scoped");
        assert!(scoped.contains("Task: inspect"));
        assert!(scoped.contains("Code reviewer"));
        assert!(scoped.contains("Inspect the authorized fixture only."));
        for excluded in ["Private standing goal", "Private conversational preference",
                         "private-provider", "saved memories", "pandacode_bot_notify"] {
            assert!(!scoped.contains(excluded), "ambient bot data leaked: {excluded}");
        }
        assert!(scoped_turn_text(&profile, "desktop", "Normal conversation").is_none());
    }

    #[test]
    fn superagent_assignment_never_drains_an_ordinary_message_queue() {
        assert!(!should_drain_queue(crate::superagent::CHANNEL, true));
        assert!(!should_drain_queue(crate::superagent::CHANNEL, false));
        assert!(!should_drain_queue("schedule", false));
        assert!(should_drain_queue("schedule", true));
        assert!(should_drain_queue(super::super::DESKTOP, true));
        assert!(should_drain_queue("telegram", true));
    }

    #[test]
    fn ending_an_intermediate_council_turn_revokes_its_approval_requests() {
        let session_id = format!("ended-council-turn-{}", crate::storage::id());
        pending().lock().unwrap().insert(
            session_id.clone(),
            vec![PendingApproval { number: 1, request_id: "old-request".into(), text: "Use a privileged tool".into(), design_approval_required: false, session_id: session_id.clone() }],
        );
        assert!(pending().lock().unwrap().contains_key(&session_id));
        turn_ended(&session_id);
        assert!(!pending().lock().unwrap().contains_key(&session_id),
            "approval from an ended turn must not authorize a later Council turn");
        turn_ended(&session_id);
    }

    #[test]
    fn fresh_context_never_steers_even_when_bot_prefers_steer() {
        assert!(steer_while_busy(&bot("steer"), &[], "desktop", false));
        assert!(!steer_while_busy(&bot("queue"), &[], "desktop", false));
        assert!(!steer_while_busy(&bot("steer"), &["image-id".into()], "desktop", false));
        assert!(!steer_while_busy(&bot("steer"), &[], "bot:scout", false));
        assert!(!steer_while_busy(&bot("steer"), &[], "channel:launch", false));
        assert!(!steer_while_busy(&bot("steer"), &[], "desktop", true),
            "fresh-context messages must queue instead of steering an active run");
    }

    #[test]
    fn local_model_approvals_require_desktop_review_even_for_full_access_bots() {
        let temp = std::env::temp_dir().join(format!("pandacode-bot-local-review-{}", crate::storage::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let input = super::super::BotInput {
            name: "Review bot".into(), role: "r".into(), instructions: "i".into(),
            provider: "local".into(), model: "default".into(), mode: "full".into(), ..Default::default()
        };
        let bot = super::super::create(&store, &input, &temp).unwrap();
        let (session, _) = super::super::thread_session(&store, &bot, "telegram", "chat", "Review bot").unwrap();
        assert_eq!(allow_team_turn(&store, &bot, &session).unwrap_err(), crate::local_models::DESKTOP_REVIEW_REQUIRED);
        let text = "Run fixture";
        guard::add_rule(&store, &bot.id, &guard::pattern_for(text), "allow").unwrap();
        assert!(matches!(guard::decide(&store, &bot.id, text).unwrap(), guard::Decision::Allow));
        assert!(matches!(route_approval(&store, &session, "ordinary", text, false, false).unwrap(), Routed::Asked(_)));
        // Both yes and always use the same approving gate before a rule can be saved.
        for reply in ["yes", "always", "no"] {
            let result = allow_approval(&store, &bot, &session, reply != "no");
            if reply == "no" {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err(), LOCAL_DESKTOP_APPROVAL);
            }
        }
        std::fs::remove_dir_all(&temp).unwrap();
    }

    #[test]
    fn a_stale_channel_reply_cannot_approve_the_next_design_write() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store.create_session(&project.id, "codex", "default", "full").unwrap().id;
        let store = Mutex::new(store);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let agent = crate::RunningAgent::new(tx, std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let write = |number| PendingApproval {
            number, request_id: format!("{}:{number}", agent.run_id),
            text: "Allow pandacode_design_write?".into(), design_approval_required: true, session_id: session.clone(),
        };
        let first = write(101);
        let first_id = first.request_id.clone();
        let second = write(102);
        let second_id = second.request_id.clone();
        agent.approvals.lock().unwrap().extend([first_id.clone(), second_id.clone()]);
        pending().lock().unwrap().insert(session.clone(), vec![first, second]);

        agent.respond_approval(&store, &session, first_id, true).unwrap();
        assert!(matches!(rx.try_recv(), Ok(crate::providers::RunInput::Approval { request_id, approved: true }) if request_id == "101"));
        let Command::Approve(number, true, false) = parse_command("yes #101", true) else { panic!("numbered reply") };
        assert_eq!(pending_approval(&session, number).err().as_deref(), Some(ALREADY_HANDLED));
        assert!(rx.try_recv().is_err());
        assert!(agent.approvals.lock().unwrap().contains(&second_id));

        let Command::Approve(number, true, false) = parse_command("yes #102", true) else { panic!("numbered reply") };
        let selected = pending_approval(&session, number).unwrap();
        assert_eq!(selected.request_id, second_id);
        agent.respond_approval(&store, &session, selected.request_id, true).unwrap();
        assert!(matches!(rx.try_recv(), Ok(crate::providers::RunInput::Approval { request_id, approved: true }) if request_id == "102"));
    }

    #[test]
    fn a_full_access_bot_cannot_launch_a_team_with_local_workers() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store.create_session(&project.id, "codex", "default", "full").unwrap();
        let mut bot = bot("queue");
        bot.mode = "full".into();
        store.db.execute("INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
            rusqlite::params![task.id, r#"{"config":{"workers":[{"provider":"local"}]}}"#]).unwrap();
        assert_eq!(allow_team_turn(&store, &bot, &task.id).unwrap_err(),
            crate::local_models::LOCAL_WORKERS_REQUIRE_DESKTOP);
        assert!(claim_turn(&store, &bot, &task.id, None).is_err());
    }

    #[test]
    fn next_queued_waits_for_the_session_hold_to_clear() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let bot = bot("queue");
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store.create_session(&project.id, &bot.provider, &bot.model, &bot.mode).unwrap().id;
        let entry = message_queue::add(&store, &session, "next step", &json!([])).unwrap();

        message_queue::set_queue_hold_state(&session, true, Some("limited"));
        assert_eq!(next_queued(&store, &bot, &session), Ok(None));
        message_queue::set_queue_hold_state(&session, false, None);
        assert_eq!(next_queued(&store, &bot, &session), Ok(Some(entry)));
    }

    #[test]
    fn design_approval_requires_a_human_even_with_a_saved_allow_rule() {
        use guard::Decision::{Allow, Ask, Deny};
        assert_eq!(rule_decision(Allow, false, true, "ordinary"), Ask);
        assert_eq!(rule_decision(Deny, false, true, "ordinary"), Deny);
    }

    #[test]
    fn install_chats_take_no_rule_and_no_always() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let plain = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        let install = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        store.mark_pandaos_install_locked(&install.id, "10.0.0.5", "install-remote").unwrap();
        let store = std::sync::Mutex::new(store);
        assert!(!install_locked(&store, &plain.id));
        assert!(install_locked(&store, &install.id));
        assert!(install_locked(&store, "missing-chat"), "an unreadable lock fails closed");
        assert_eq!(check_always(&store, &install.id, true, true).unwrap_err(), INSTALL_ONE_TIME);
        assert!(check_always(&store, &install.id, true, false).is_ok());
        assert!(check_always(&store, &install.id, false, true).is_ok());
        assert!(check_always(&store, &plain.id, true, true).is_ok());
    }
}

#[cfg(test)]
#[path = "gateway_skill_switch_tests.rs"]
mod skill_switch_tests;
