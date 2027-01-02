//! Local group conversations shared by bots. Channel records stay in the bot database;
//! assignments use each member's ordinary desktop task and the existing gateway queue.

use super::{collaboration, gateway, Bot, DESKTOP};
use crate::{message_queue, storage::{RollbackGuard, Store}, AppState, Result};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use tauri::{Emitter, Manager, State};

const MAX_NAME: usize = 48;
const MAX_TEXT: usize = 16 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedChannel {
    pub id: String,
    pub name: String,
    pub member_ids: Vec<String>,
    pub lead_bot_id: Option<String>,
    pub archived: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedChannelMessage {
    pub id: String,
    pub kind: String,
    pub author_bot_id: Option<String>,
    pub text: String,
    pub status: Option<String>,
    pub created_at: i64,
    pub recipient_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub council: Option<ChannelCouncilView>,
}

/// A channel-visible, attributed verdict; private reviewer transcripts and
/// credentials are deliberately excluded from this value.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCouncilView {
    pub cycle_id: String,
    /// Bot-owned task for the scoped native Council report.
    pub session_id: String,
    pub state: String,
    pub round: usize,
    pub target: f64,
    pub lowest: Option<f64>,
    pub artifact_revision: String,
    pub notice: Option<String>,
    pub reviewers: Vec<ChannelCouncilReviewer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followup_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followup_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub followup_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_by: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCouncilReviewer {
    pub bot_id: Option<String>,
    pub name: String,
    pub lens: String,
    pub round: usize,
    pub score: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<ChannelCouncilSkill>,
}

/// Safe, task-scoped provenance only. Never expose local staging paths,
/// native tool grants, credentials, or the reviewer's private transcript.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCouncilSkill {
    pub id: String,
    pub status: String,
    pub sha256: Option<String>,
    pub source_kind: Option<String>,
    pub source_ref: Option<String>,
    pub source_commit: Option<String>,
    pub required: bool,
    pub native_retrieval: bool,
    pub native_check_verified: bool,
    pub corrective_action: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedChannelDetail {
    #[serde(flatten)]
    pub channel: SharedChannel,
    pub messages: Vec<SharedChannelMessage>,
    pub active_bot_ids: Vec<String>,
    /// Older rows exist beyond the `limit` returned.
    pub has_more: bool,
}

/// Channel history rows returned per page; the window asks for more as the user scrolls back.
pub(crate) const HISTORY_PAGE: usize = 100;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotMessageMarker {
    pub id: String,
    /// `sent`, `received`, or `update`.
    pub kind: String,
    pub bot_id: String,
    pub bot_name: String,
    pub avatar: String,
    pub color: String,
    pub text: String,
    pub result: Option<String>,
    pub status: String,
    pub created_at: i64,
}

fn clean_name(value: &str) -> Result<String> {
    let name = value.trim().trim_start_matches('#').trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err("Use a channel name up to 48 characters.".into());
    }
    Ok(name.to_owned())
}

fn validate_members(store: &Store, members: &[String]) -> Result<Vec<String>> {
    if members.len() > 64 { return Err("A channel can have up to 64 bots.".into()); }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in members {
        if !seen.insert(id.as_str()) { continue; }
        super::get(store, id)?;
        out.push(id.clone());
    }
    Ok(out)
}

/// Deterministic member routing. Explicit mentions win; otherwise the lead receives the post.
pub(crate) fn route_recipients(members: &[String], lead: Option<&str>, requested: &[String]) -> Result<Vec<String>> {
    let chosen = if requested.is_empty() {
        vec![lead.ok_or("Add a bot in channel settings before posting.")?.to_owned()]
    } else {
        requested.to_vec()
    };
    if chosen.len() > 2 { return Err("Mention up to two bots in one post.".into()); }
    let mut seen = HashSet::new();
    let mut recipients = Vec::new();
    for id in chosen {
        if !members.contains(&id) { return Err("Choose bots that belong to this channel.".into()); }
        if seen.insert(id.clone()) { recipients.push(id); }
    }
    if recipients.is_empty() { return Err("Choose a channel member to assign this post.".into()); }
    Ok(recipients)
}

fn member_ids(store: &Store, channel_id: &str) -> Result<Vec<String>> {
    let mut statement = store.db.prepare_cached("SELECT bot_id FROM bot_shared_channel_members WHERE channel_id=?1 ORDER BY position,bot_id").map_err(|e| e.to_string())?;
    let rows = statement.query_map([channel_id], |row| row.get(0)).map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e| e.to_string())
}

pub(crate) fn shared_channel(store: &Store, id: &str) -> Result<SharedChannel> {
    let row: (String, String, Option<String>, bool, i64) = store.db
        .prepare_cached("SELECT id,name,lead_bot_id,archived,updated_at FROM bot_shared_channels WHERE id=?1")
        .and_then(|mut statement| statement.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional())
        .map_err(|e| e.to_string())?.ok_or("This channel no longer exists.")?;
    Ok(SharedChannel { id: row.0.clone(), name: row.1, lead_bot_id: row.2, archived: row.3, updated_at: row.4, member_ids: member_ids(store, &row.0)? })
}

/// Every channel with its members: one query for the channels and one for all members.
pub(crate) fn list(store: &Store) -> Result<Vec<SharedChannel>> {
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    {
        let mut statement = store.db.prepare_cached("SELECT channel_id,bot_id FROM bot_shared_channel_members ORDER BY channel_id,position,bot_id").map_err(|e| e.to_string())?;
        let rows = statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
        for row in rows {
            let (channel_id, bot_id) = row.map_err(|e| e.to_string())?;
            members.entry(channel_id).or_default().push(bot_id);
        }
    }
    let mut statement = store.db.prepare_cached("SELECT id,name,lead_bot_id,archived,updated_at FROM bot_shared_channels ORDER BY archived,name COLLATE NOCASE").map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, bool>(3)?, r.get::<_, i64>(4)?)))
        .map_err(|e| e.to_string())?;
    rows.map(|row| {
        let (id, name, lead_bot_id, archived, updated_at) = row.map_err(|e| e.to_string())?;
        let member_ids = members.remove(&id).unwrap_or_default();
        Ok(SharedChannel { id, name, member_ids, lead_bot_id, archived, updated_at })
    })
    .collect()
}

pub(crate) fn create(store: &Store, raw_name: &str, requested: &[String]) -> Result<SharedChannel> {
    let name = clean_name(raw_name)?;
    let members = validate_members(store, requested)?;
    let id = crate::storage::id();
    let now = crate::storage::now();
    let lead = members.first().cloned();
    store.in_transaction(|| {
        store.db.prepare_cached("INSERT INTO bot_shared_channels(id,name,lead_bot_id,created_at,updated_at) VALUES(?1,?2,?3,?4,?4)").and_then(|mut statement| statement.execute(params![id,name,lead,now])).map_err(|e| e.to_string())?;
        insert_members(store, &id, &members)
    })?;
    shared_channel(store, &id)
}

fn insert_members(store: &Store, channel_id: &str, members: &[String]) -> Result<()> {
    let mut statement = store.db.prepare_cached("INSERT INTO bot_shared_channel_members(channel_id,bot_id,position) VALUES(?1,?2,?3)").map_err(|e| e.to_string())?;
    for (position, bot_id) in members.iter().enumerate() {
        statement.execute(params![channel_id,bot_id,position as i64]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) fn update(store: &Store, id: &str, raw_name: &str, requested: &[String], requested_lead: Option<&str>) -> Result<SharedChannel> {
    if shared_channel(store, id)?.archived { return Err("This channel is deleted. Restore it to change it.".into()); }
    let name = clean_name(raw_name)?;
    let members = validate_members(store, requested)?;
    if requested_lead.is_some_and(|lead| !members.iter().any(|id| id == lead)) {
        return Err("Choose a lead from the channel members.".into());
    }
    let lead = requested_lead.map(str::to_owned).or_else(|| members.first().cloned());
    let tx = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute("UPDATE bot_shared_channels SET name=?2,lead_bot_id=?3,updated_at=?4 WHERE id=?1", params![id,name,lead,crate::storage::now()]).map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM bot_shared_channel_members WHERE channel_id=?1", [id]).map_err(|e| e.to_string())?;
    insert_members(store, id, &members)?;
    // Channel membership edits replace the join rows; preserve only continuing members' choices.
    tx.execute(
        "DELETE FROM extended_bot_channel_history_overrides
         WHERE channel_id=?1 AND bot_id NOT IN
         (SELECT bot_id FROM bot_shared_channel_members WHERE channel_id=?1)",
        [id],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    shared_channel(store, id)
}

pub(crate) fn set_archived(store: &Store, id: &str, archived: bool) -> Result<()> {
    let tx = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
    let changed = tx.execute("UPDATE bot_shared_channels SET archived=?2,updated_at=?3 WHERE id=?1", params![id,archived,crate::storage::now()]).map_err(|e| e.to_string())?;
    if changed == 0 { return Err("This channel no longer exists.".into()); }
    if archived {
        tx.execute("DELETE FROM extended_bot_channel_history_overrides WHERE channel_id=?1", [id])
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// Direct bot work linked to a channel, including recursive delegates reached through the
/// request parent chain. The scoped closure is computed before any deletion so active work
/// rejects the whole operation without partial cleanup.
const CHANNEL_DIRECT_CLOSURE_CTE: &str = "
WITH RECURSIVE linked(message_id) AS (
    SELECT r.message_id FROM extended_bot_direct_routes r
    WHERE r.source_delivery_id IN (SELECT id FROM bot_shared_channel_deliveries WHERE channel_id=?1)
       OR r.parent_request_id IN (SELECT id FROM bot_shared_channel_messages WHERE channel_id=?1)
    UNION
    SELECT child.message_id FROM extended_bot_direct_routes child
    JOIN linked ON child.parent_request_id=linked.message_id
)";

fn direct_prompt_matches(content: &str, source_name: &str, text: &str) -> bool {
    let Some((header, body)) = content.split_once("\n\n") else { return false };
    if header != format!("Message from {source_name}:") { return false; }
    body == text || body.strip_prefix(text).is_some_and(|suffix| suffix.starts_with("\n\n"))
}

impl Running {
    fn owner_identity(&self) -> (&'static str, &str) {
        match self {
            Running::Message(id) => ("message", id),
            Running::Delivery(id) => ("delivery", id),
        }
    }
}

const AMBIGUOUS_QUEUE_OWNERSHIP: &str =
    "Queued bot work has ambiguous ownership and cannot be changed safely.";
const STILL_QUEUED_ENTRY: &str =
    "This queued message is still in the queue and cannot be promoted.";
const MISSING_TAKEN_RECEIPT: &str =
    "This queued message has no matching native take receipt.";

fn running_from_owner_columns(kind: &str, request_id: &str) -> Result<Running> {
    match kind {
        "message" => Ok(Running::Message(request_id.to_owned())),
        "delivery" => Ok(Running::Delivery(request_id.to_owned())),
        _ => Err(AMBIGUOUS_QUEUE_OWNERSHIP.into()),
    }
}

pub(crate) fn record_queue_owner(
    store: &Store, queue_message_id: &str, owner: &Running, session_id: &str,
) -> Result<()> {
    let (kind, request_id) = owner.owner_identity();
    store.db.execute(
        "INSERT INTO extended_bot_queue_owners
         (queue_message_id,request_kind,request_id,session_id,created_at)
         VALUES(?1,?2,?3,?4,?5)",
        params![queue_message_id, kind, request_id, session_id, crate::storage::now()],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

fn forget_queue_owner(store: &Store, queue_message_id: &str) -> Result<()> {
    store.db.execute(
        "DELETE FROM extended_bot_queue_owners WHERE queue_message_id=?1",
        [queue_message_id],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Debug, Clone)]
struct QueuedOwnerId { id: String }

/// Resolve queued entries by durable producer identity. Without an exact identity row a
/// content match is ambiguous and must fail closed before any mutation.
fn owned_queue_entry_ids(
    store: &Store, owner: &Running, session_id: &str, matches: impl Fn(&str) -> bool,
) -> Result<Vec<QueuedOwnerId>> {
    let (kind, request_id) = owner.owner_identity();
    let queued: Vec<(String, String)> = {
        let mut statement = store.db
            .prepare_cached("SELECT id,text FROM queued_messages WHERE session_id=?1 ORDER BY position,created_at")
            .map_err(|e| e.to_string())?;
        let rows = statement.query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    let owned: Vec<QueuedOwnerId> = {
        let mut statement = store.db
            .prepare_cached(
                "SELECT o.queue_message_id FROM extended_bot_queue_owners o
                 JOIN queued_messages q ON q.id=o.queue_message_id AND q.session_id=o.session_id
                 WHERE o.request_kind=?1 AND o.request_id=?2 AND o.session_id=?3
                 ORDER BY q.position,q.created_at",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement.query_map(params![kind, request_id, session_id], |row| {
            Ok(QueuedOwnerId { id: row.get(0)? })
        })
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    if !owned.is_empty() { return Ok(owned); }
    if queued.iter().any(|(_, content)| matches(content)) {
        return Err(AMBIGUOUS_QUEUE_OWNERSHIP.into());
    }
    Ok(Vec::new())
}

/// Exact producer binding for one queue row. A missing binding is allowed only when the
/// content cannot match any queued bot work; otherwise legacy ambiguity fails closed.
pub(crate) fn queue_entry_owner(
    store: &Store, session_id: &str, queue_message_id: &str, text: &str,
) -> Result<Option<Running>> {
    let row: Option<(String, String, String)> = store.db
        .prepare_cached(
            "SELECT request_kind,request_id,session_id FROM extended_bot_queue_owners
             WHERE queue_message_id=?1",
        )
        .and_then(|mut statement| statement.query_row([queue_message_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        }).optional())
        .map_err(|e| e.to_string())?;
    if let Some((kind, request_id, owner_session)) = row {
        if owner_session != session_id { return Err(AMBIGUOUS_QUEUE_OWNERSHIP.into()); }
        return running_from_owner_columns(&kind, &request_id).map(Some);
    }
    let direct: Vec<(String, String)> = {
        let mut statement = store.db
            .prepare_cached("SELECT id,text FROM bot_messages WHERE target_session_id=?1 AND status='queued' ORDER BY created_at,id")
            .map_err(|e| e.to_string())?;
        let rows = statement.query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    if direct.iter().any(|(_, body)| prompt_matches(text, "Message from ", body)) {
        return Err(AMBIGUOUS_QUEUE_OWNERSHIP.into());
    }
    let deliveries: Vec<(String, String, String)> = {
        let mut statement = store.db
            .prepare_cached(
                "SELECT d.id,c.name,m.text FROM bot_shared_channel_deliveries d
                 JOIN bot_shared_channel_messages m ON m.id=d.message_id
                 JOIN bot_shared_channels c ON c.id=d.channel_id
                 WHERE d.session_id=?1 AND d.status='queued' ORDER BY d.created_at,d.id",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement.query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    if deliveries.iter().any(|(_, name, body)| prompt_matches(text, &format!("Work requested in #{name}:"), body)) {
        return Err(AMBIGUOUS_QUEUE_OWNERSHIP.into());
    }
    Ok(None)
}

/// Whether generic folded wakes must leave this queue row alone because it belongs to bot work
/// (exact sidecar binding) or has legacy ambiguous bot content. Ordinary queue rows return false.
pub(crate) fn queue_entry_is_bot_owned_or_ambiguous(
    store: &Store, session_id: &str, queue_message_id: &str, text: &str,
) -> Result<bool> {
    // Generic queue-only databases may not have the bot ownership schema yet.
    let present: bool = store.db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='extended_bot_queue_owners')")
        .and_then(|mut statement| statement.query_row([], |row| row.get(0)))
        .map_err(|e| e.to_string())?;
    if !present { return Ok(false); }
    match queue_entry_owner(store, session_id, queue_message_id, text) {
        Ok(Some(_)) => Ok(true),
        Ok(None) => Ok(false),
        Err(error) if error == AMBIGUOUS_QUEUE_OWNERSHIP => Ok(true),
        Err(error) => Err(error),
    }
}

const AMBIGUOUS_COUNCIL_SESSION: &str =
    "This channel's Council session is shared with other work and cannot be deleted permanently.";

/// Council-only sessions proven by an exact bot + channel-council:<delivery> thread and
/// worker sessions under that isolated team. Any extra reference to a candidate session is
/// ambiguous ownership and rejects the whole deletion before mutation.
fn owned_council_sessions(store: &Store, channel_id: &str) -> Result<Vec<(String, String)>> {
    let count = |sql: &str, key: &str| -> Result<i64> {
        store.db.query_row(sql, [key], |row| row.get(0)).map_err(|e| e.to_string())
    };
    let roots: Vec<(String, String)> = {
        let mut statement = store.db
            .prepare(
                "SELECT d.id,d.session_id FROM bot_shared_channel_deliveries d
                 JOIN bot_threads t ON t.session_id=d.session_id AND t.bot_id=d.bot_id
                    AND t.channel_id='desktop' AND t.external_id='channel-council:' || d.id
                 WHERE d.channel_id=?1 ORDER BY d.id",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement.query_map([channel_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    let mut visited = HashSet::new();
    let mut pending = Vec::new();
    for (delivery_id, session_id) in roots {
        if !visited.insert(session_id.clone()) { return Err(AMBIGUOUS_COUNCIL_SESSION.into()); }
        let other_deliveries: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM bot_shared_channel_deliveries WHERE session_id=?1 AND id<>?2",
            params![session_id, delivery_id], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        if other_deliveries > 0
            || count("SELECT COUNT(*) FROM bot_threads WHERE session_id=?1", &session_id)? != 1
            || count("SELECT COUNT(*) FROM bot_tasks WHERE session_id=?1", &session_id)? > 0
            || count("SELECT COUNT(*) FROM bot_detached_threads WHERE session_id=?1", &session_id)? > 0
            || count("SELECT COUNT(*) FROM architect_workers WHERE session_id=?1", &session_id)? > 0
        {
            return Err(AMBIGUOUS_COUNCIL_SESSION.into());
        }
        pending.push(session_id);
    }
    let mut ordered = Vec::new();
    let mut index = 0;
    while index < pending.len() {
        let session_id = pending[index].clone();
        index += 1;
        ordered.push(session_id.clone());
        let children: Vec<String> = {
            let mut statement = store.db
                .prepare("SELECT session_id FROM architect_workers WHERE parent_session_id=?1 ORDER BY session_id")
                .map_err(|e| e.to_string())?;
            let rows = statement.query_map([&session_id], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
        };
        for child in children {
            let parents: Vec<String> = {
                let mut statement = store.db
                    .prepare("SELECT parent_session_id FROM architect_workers WHERE session_id=?1")
                    .map_err(|e| e.to_string())?;
                let rows = statement.query_map([&child], |row| row.get(0))
                    .map_err(|e| e.to_string())?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
            };
            if parents.len() != 1 || parents[0] != session_id || !visited.insert(child.clone())
                || count("SELECT COUNT(*) FROM bot_threads WHERE session_id=?1", &child)? > 0
                || count("SELECT COUNT(*) FROM bot_tasks WHERE session_id=?1", &child)? > 0
                || count("SELECT COUNT(*) FROM bot_detached_threads WHERE session_id=?1", &child)? > 0
                || count("SELECT COUNT(*) FROM bot_shared_channel_deliveries WHERE session_id=?1", &child)? > 0
            {
                return Err(AMBIGUOUS_COUNCIL_SESSION.into());
            }
            pending.push(child);
        }
    }
    let mut out = Vec::new();
    for session_id in ordered {
        let status: Option<String> = store.db
            .query_row("SELECT status FROM sessions WHERE id=?1", [&session_id], |row| row.get(0))
            .optional().map_err(|e| e.to_string())?;
        let status = status.ok_or(AMBIGUOUS_COUNCIL_SESSION)?;
        out.push((session_id, status));
    }
    Ok(out)
}

/// Permanently deletes an already archived channel and every channel-owned record.
/// Proven isolated Council-only sessions are removed with it; member bots, ordinary desktop
/// and delegation conversations, and unrelated channels are untouched.
pub(crate) fn delete_permanently(store: &Store, id: &str) -> Result<()> {
    store.in_transaction_immediate(|| {
        let archived: Option<bool> = store.db
            .query_row("SELECT archived FROM bot_shared_channels WHERE id=?1", [id], |row| row.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        match archived {
            None => return Err("This channel no longer exists.".into()),
            Some(false) => return Err("Archive this channel before deleting it permanently.".into()),
            Some(true) => {}
        }
        let pending: bool = store.db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_shared_channel_deliveries
                 WHERE channel_id=?1 AND status IN ('queued','in_progress'))",
                [id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if pending { return Err("Stop pending channel work before deleting it permanently.".into()); }
        let active_direct: bool = store.db
            .query_row(
                &format!("{CHANNEL_DIRECT_CLOSURE_CTE}
                 SELECT EXISTS(SELECT 1 FROM linked JOIN bot_messages m ON m.id=linked.message_id
                 WHERE m.status IN ('queued','in_progress'))"),
                [id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if active_direct { return Err("Stop pending channel work before deleting it permanently.".into()); }
        let owned_sessions = owned_council_sessions(store, id)?;
        if owned_sessions.iter().any(|(_, status)| matches!(status.as_str(), "running" | "waiting")) {
            return Err("Stop pending channel work before deleting it permanently.".into());
        }
        let closed_direct: Vec<(String, String, String, String)> = {
            let mut statement = store.db
                .prepare(&format!("{CHANNEL_DIRECT_CLOSURE_CTE}
                    SELECT m.id,m.target_session_id,m.text,b.name
                    FROM linked JOIN bot_messages m ON m.id=linked.message_id
                    JOIN bots b ON b.id=m.source_bot_id
                    ORDER BY m.created_at,m.id"))
                .map_err(|e| e.to_string())?;
            let rows = statement.query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .map_err(|e| e.to_string())?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
        };
        // Resolve every owned queue entry by durable identity before any mutation; ambiguity fails closed.
        let mut owned_queue = Vec::new();
        for (message_id, session_id, text, source_name) in &closed_direct {
            let ids = owned_queue_entry_ids(
                store, &Running::Message(message_id.clone()), session_id,
                |content| direct_prompt_matches(content, source_name, text),
            )?;
            owned_queue.extend(ids);
        }
        for queued in &owned_queue {
            forget_queue_owner(store, &queued.id)?;
            store.db.execute("DELETE FROM queued_messages WHERE id=?1", [&queued.id])
                .map_err(|e| e.to_string())?;
        }
        let direct_cleanup = format!("{CHANNEL_DIRECT_CLOSURE_CTE}
            DELETE FROM extended_bot_direct_routes WHERE message_id IN (SELECT message_id FROM linked)");
        let cleanups = [
            "DELETE FROM extended_bot_channel_actions
             WHERE message_id IN (SELECT id FROM bot_shared_channel_messages WHERE channel_id=?1)",
            "DELETE FROM extended_bot_channel_results
             WHERE delivery_id IN (SELECT id FROM bot_shared_channel_deliveries WHERE channel_id=?1)",
            direct_cleanup.as_str(),
            "DELETE FROM extended_channel_council_terminal_receipts
             WHERE delivery_id IN (SELECT id FROM bot_shared_channel_deliveries WHERE channel_id=?1)
                OR reply_message_id IN (SELECT id FROM bot_shared_channel_messages WHERE channel_id=?1)",
            "DELETE FROM extended_channel_council_requests
             WHERE message_id IN (SELECT id FROM bot_shared_channel_messages WHERE channel_id=?1)",
            "DELETE FROM extended_channel_council_deliveries
             WHERE channel_id=?1
                OR delivery_id IN (SELECT id FROM bot_shared_channel_deliveries WHERE channel_id=?1)
                OR source_message_id IN (SELECT id FROM bot_shared_channel_messages WHERE channel_id=?1)",
            "DELETE FROM extended_channel_council_acceptances
             WHERE delivery_id IN (SELECT id FROM bot_shared_channel_deliveries WHERE channel_id=?1)",
            "DELETE FROM extended_channel_council_followups
             WHERE delivery_id IN (SELECT id FROM bot_shared_channel_deliveries WHERE channel_id=?1)",
            "DELETE FROM extended_channel_council_required_posts
             WHERE message_id IN (SELECT id FROM bot_shared_channel_messages WHERE channel_id=?1)",
            "DELETE FROM extended_channel_council_required_deliveries
             WHERE delivery_id IN (SELECT id FROM bot_shared_channel_deliveries WHERE channel_id=?1)",
            "DELETE FROM extended_bot_channel_history_overrides WHERE channel_id=?1",
            "DELETE FROM bot_shared_channel_deliveries WHERE channel_id=?1",
            "DELETE FROM bot_shared_channel_messages WHERE channel_id=?1",
            "DELETE FROM bot_shared_channel_members WHERE channel_id=?1",
        ];
        for sql in cleanups {
            store.db.execute(sql, [id]).map_err(|e| e.to_string())?;
        }
        let changed = store.db
            .execute("DELETE FROM bot_shared_channels WHERE id=?1 AND archived=1", [id])
            .map_err(|e| e.to_string())?;
        if changed != 1 { return Err("This channel no longer exists.".into()); }
        for (session_id, _) in &owned_sessions {
            store.db.execute("DELETE FROM sessions WHERE id=?1", [session_id])
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    })
}

#[derive(Debug, Clone)]
pub(super) struct ChannelCouncilRequest {
    pub(super) council: crate::architect::CouncilConfig,
    pub(super) executors: Vec<String>,
}

/// Council-off shares the existing desktop conversation, preserving its
/// routing, queue and history. Council-on uses a unique context per delivery.
pub(super) fn channel_delivery_thread(delivery_id: &str, enabled: bool) -> String {
    if enabled { format!("channel-council:{delivery_id}") } else { DESKTOP.to_owned() }
}

pub(super) fn council_request(store: &Store, message_id: &str) -> Result<Option<ChannelCouncilRequest>> {
    let row: Option<(String, String)> = store.db.query_row(
        "SELECT council_json,executor_ids FROM extended_channel_council_requests WHERE message_id=?1",
        [message_id], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().map_err(|e| e.to_string())?;
    row.map(|(config, executors)| {
        Ok(ChannelCouncilRequest {
            council: serde_json::from_str(&config).map_err(|_| "channel_council_invalid: saved Council config is invalid.".to_string())?,
            executors: serde_json::from_str(&executors).map_err(|_| "channel_council_invalid: saved executor roster is invalid.".to_string())?,
        })
    }).transpose()
}

fn active_delivery_requires_council(store: &Store, session_id: &str) -> Result<bool> {
    store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_shared_channel_deliveries d
         JOIN extended_channel_council_required_deliveries r ON r.delivery_id=d.id
         WHERE d.session_id=?1 AND d.status IN ('queued','in_progress'))",
        [session_id], |row| row.get(0),
    ).map_err(|error| error.to_string())
}

/// Bind the native Council's first cycle to the isolated channel delivery.
/// A later cycle in that session may never authorize the original assignment.
pub(crate) fn bind_delivery_cycle(store: &Store, session_id: &str, since: i64) -> Result<()> {
    let linked: Option<(String,String)> = store.db.query_row(
        "SELECT c.delivery_id,c.artifact_revision FROM extended_channel_council_deliveries c
         JOIN bot_shared_channel_deliveries d ON d.id=c.delivery_id
             AND c.channel_id=d.channel_id AND c.source_message_id=d.message_id
             AND c.executor_bot_id=d.bot_id
             AND EXISTS(SELECT 1 FROM bot_threads t
                 WHERE t.session_id=d.session_id AND t.bot_id=d.bot_id AND t.channel_id='desktop'
                   AND t.external_id='channel-council:' || d.id)
         WHERE d.session_id=?1 AND d.status IN ('queued','in_progress')",
        [session_id], |r| Ok((r.get(0)?,r.get(1)?)),
    ).optional().map_err(|e|e.to_string())?;
    let Some((id,existing)) = linked else {
        if active_delivery_requires_council(store, session_id)? {
            return Err("channel_council_scope_missing: admitted delivery lost its native cycle.".into());
        }
        return Ok(());
    };
    let frozen = format!("cycle:{since}");
    if existing == frozen { return Ok(()); }
    if existing != "0" {
        return Err("channel_council_scope_mismatch: a later Council cycle cannot approve an earlier delivery.".into());
    }
    let updated = store.db.execute(
        "UPDATE extended_channel_council_deliveries SET artifact_revision=?2
         WHERE delivery_id=?1 AND artifact_revision='0'",
        params![id,frozen],
    ).map_err(|e|e.to_string())?;
    if updated != 1 { return Err("channel_council_scope_mismatch: could not pin the original Council cycle.".into()); }
    Ok(())
}

/** Recheck frozen per-message authority against current channel members and
 * all message executors on every selected seat, including resumed rounds. */
pub(crate) fn validate_delivery_reviewers(store: &Store, session_id: &str, selected: &[String]) -> Result<()> {
    let thread: Option<String> = store.db.query_row(
        "SELECT external_id FROM bot_threads WHERE session_id=?1 AND external_id LIKE 'channel-council:%'",
        [session_id], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let Some(thread) = thread else {
        if active_delivery_requires_council(store, session_id)? {
            return Err("channel_council_scope_missing: admitted delivery lost its isolated reviewer context.".into());
        }
        return Ok(()); // Native/direct Council is unchanged.
    };
    let delivery: Option<(String, String, String, String, String, String)> = store.db.query_row(
        "SELECT c.delivery_id,c.channel_id,c.source_message_id,c.executor_bot_id,d.bot_id,d.status
         FROM extended_channel_council_deliveries c
         JOIN bot_shared_channel_deliveries d ON d.id=c.delivery_id
             AND c.channel_id=d.channel_id AND c.source_message_id=d.message_id
         WHERE d.session_id=?1",
        [session_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((delivery_id, channel_id, message_id, executor, assigned_bot, status)) = delivery else {
        return Err("channel_council_scope_missing: isolated reviewer delivery has no durable authorization.".into());
    };
    if thread != format!("channel-council:{delivery_id}") || executor != assigned_bot {
        return Err("channel_council_scope_mismatch: reviewer delivery identity changed.".into());
    }
    if !matches!(status.as_str(), "queued" | "in_progress") {
        return Err("channel_council_unavailable: delivery is no longer active.".into());
    }
    let channel = shared_channel(store, &channel_id)?;
    if channel.archived || !channel.member_ids.contains(&executor) {
        return Err("reviewer_unavailable: originating channel or executor is no longer eligible.".into());
    }
    let request = council_request(store, &message_id)?
        .ok_or("channel_council_scope_missing: original Council opt-in is absent.")?;
    if request.council.reviewer_bot_ids.as_slice() != selected {
        return Err("channel_council_scope_mismatch: original message reviewer roster changed.".into());
    }
    let mut executors = request.executors;
    let mut stmt = store.db.prepare("SELECT bot_id FROM bot_shared_channel_deliveries WHERE message_id=?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt.query_map([&message_id], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    executors.extend(rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?);
    for id in selected {
        if !channel.member_ids.contains(id) {
            return Err("reviewer_unavailable: selected reviewer is no longer a channel member.".into());
        }
        if executors.contains(id) {
            return Err("reviewer_unavailable: a message executor cannot review its channel delivery.".into());
        }
    }
    Ok(())
}

/// Preserve the native failure type rather than showing every optional
/// skill provisioning error as an indistinguishable skipped receipt.
pub(super) fn skipped_skill_status(reason: &str) -> &'static str {
    if reason.starts_with("reviewer_skill_truncated:") { "truncated" }
    else if reason.starts_with("reviewer_skill_untrusted:") { "untrusted" }
    else if reason.starts_with("reviewer_skill_drift:") { "outdated" }
    else if reason.starts_with("reviewer_skill_cycle:")
        || reason.starts_with("reviewer_skill_incompatible:") { "incompatible" }
    else if reason.starts_with("reviewer_skill_unavailable:") { "unavailable" }
    else { "skipped" }
}

/// A composed Council status is an observation, not authorization.
/// Legacy Council displays retain their previous behavior, while composed
/// tasks must have the exact native terminal evidence before showing Passed.
pub(crate) fn display_verified_council_pass(
    store: &Store, team: &crate::architect::TeamSnapshot, original_matches: bool,
) -> bool {
    if !original_matches
        || !team.council_status.as_ref().is_some_and(|status| {
            status.state == "passed" && !status.stale
        })
    {
        return false;
    }
    match team.config.council.as_ref() {
        Some(config) if config.composition.is_some() =>
            team.status == "completed" && crate::architect::verified_council_pass(store, team),
        Some(_) => true,
        None => false,
    }
}

fn council_view(store: &Store, delivery_id: &str, session_id: &str, delivery_status: &str) -> Result<Option<ChannelCouncilView>> {
    let cycle: Option<(String, String, String)> = store.db.query_row(
        "SELECT cycle_id,artifact_revision,source_message_id FROM extended_channel_council_deliveries WHERE delivery_id=?1",
        [delivery_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((cycle_id, original_revision, source_message_id)) = cycle else { return Ok(None) };
    let original = council_request(store, &source_message_id)?.map(|request| request.council);
    let team = crate::architect::load(store, session_id)?;
    let proof: Option<(i64, i64, i64, String)> = store.db.query_row(
        "SELECT council_since,dispatch_revision,changed_at,reason
         FROM extended_channel_council_acceptances
         WHERE delivery_id=?1 AND cycle_id=?2 AND actor='local_user'",
        params![delivery_id,cycle_id],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)),
    ).optional().map_err(|e| e.to_string())?;
    let (state, round, target, lowest, revision, notice, reviewers, acceptance_reason) = if let Some(team) = team {
        let status = team.council_status.as_ref();
        let original_matches = original.as_ref() == team.config.council.as_ref()
            && original_revision == format!("cycle:{}",team.council_since);
        let verified_display_pass = display_verified_council_pass(store, &team, original_matches);
        let authorized_exception = original_matches && proof.as_ref().is_some_and(|(since,dispatch,changed,_)| {
            team.council_accepted == Some(*since) && team.council_since == *since
                && team.dispatch_revision as i64 == *dispatch && team.changed_at == *changed
                && status.is_some_and(|s| s.state == "accepted" && !s.stale)
        });
        let state = match team.status.as_str() {
            "stopped" => "Stopped",
            "failed" => "Failed",
            "interrupted" => "Paused",
            _ => match status.map(|s| s.state.as_str()) {
                Some("passed") if verified_display_pass => "Passed",
                Some("passed") => "Inconclusive",
                Some("accepted") if authorized_exception => "Accepted by user",
                Some("accepted") => "Inconclusive",
                Some("limit") if original_matches => "Limit reached",
                Some("limit") => "Inconclusive",
                Some("fixing" | "asking") => "Needs correction",
                Some("waiting" | "reviewing" | "dispatch") => "Reviewing",
                _ => "Inconclusive",
            },
        };
        let reviewers = team.workers.iter().filter_map(|worker| {
            worker.council.as_ref().map(|seat| {
                let mut skills_out = Vec::new();
                if let Some(binding) = worker.reviewer_binding.as_ref() {
                    if let Some(skills) = binding.snapshot.skills.as_ref() {
                        let intact = skills.verify().is_ok();
                        for pin in &skills.pins {
                            let observed = binding.skill_evidence.get(&pin.id);
                            let retrieved = observed.is_some_and(|e| e.invoked && e.content_sha256 == pin.content_sha256
                                && e.artifact_revision == binding.artifact_revision);
                            let checked = observed.is_some_and(|e| e.valid_for(pin, &binding.artifact_revision));
                            let status = if !pin.eligible || !pin.supplied {
                                "unavailable"
                            } else if !intact {
                                "outdated"
                            } else if pin.check_required && !checked {
                                "not_verified"
                            } else { "available" };
                            let corrective_action = (status != "available").then(|| {
                                "Recheck the assigned skill in Customize and dispatch a new authorized Council round.".to_owned()
                            });
                            skills_out.push(ChannelCouncilSkill {
                                id: pin.id.clone(), status: status.into(),
                                sha256: Some(pin.content_sha256.clone()),
                                source_kind: Some(pin.source_kind.clone()),
                                source_ref: pin.source_ref.clone(), source_commit: pin.source_commit.clone(),
                                required: pin.required_for_acceptance, native_retrieval: retrieved,
                                native_check_verified: checked, corrective_action,
                            });
                        }
                        for skipped in &skills.skipped {
                            skills_out.push(ChannelCouncilSkill {
                                id: skipped.id.clone(), status: skipped_skill_status(&skipped.reason).into(),
                                sha256: None, source_kind: None, source_ref: None, source_commit: None,
                                required: false, native_retrieval: false, native_check_verified: false,
                                corrective_action: Some("Review this missing or unsafe skill in Customize and start a new Council round.".into()),
                            });
                        }
                    }
                }
                ChannelCouncilReviewer {
                    bot_id: worker.reviewer_binding.as_ref().and_then(|binding| binding.reviewer_bot_id.clone()),
                    name: worker.name.clone(), lens: seat.lens.clone(),
                    round: seat.round, score: seat.score, skills: skills_out,
                }
            })
        }).collect();
        let note = (!original_matches)
            .then(|| "Council settings or cycle differ from this channel delivery; approval is unavailable.".to_string())
            .or_else(|| (team.status == "interrupted")
                .then(|| "PandaCode restarted during Council review. Open the Council report and resume this task; no result has been approved.".to_string()))
            .or_else(|| (original_matches
                && team.config.council.as_ref().is_some_and(|config| config.composition.is_some())
                && status.is_some_and(|status| status.state == "passed")
                && !verified_display_pass)
                .then(|| "Council approval is pending independently verified native terminal receipts and a settled root task.".to_owned()))
            .or_else(|| status.and_then(|s| s.notice.as_ref()).map(|s| s.chars().take(300).collect()))
            .or_else(|| (status.is_some_and(|s| s.state == "accepted") && !authorized_exception)
                .then(|| "Council acceptance requires a reasoned user action in this channel.".into()));
        (state.to_owned(), status.map_or(0, |s| s.round),
            status.map_or(9.0, |s| s.target), status.and_then(|s| s.lowest),
            format!("{}:{}", team.council_since, team.dispatch_revision),
            note, reviewers,
            if authorized_exception { proof.as_ref().map(|(_,_,_,reason)| reason.clone()) } else { None })
    } else {
        ("Inconclusive".into(), 0, 9.0, None, original_revision, None, Vec::new(), None)
    };
    // The native delivery is authoritative for Stop and failure even when an
    // interrupted Architect snapshot still says a reviewer is working.
    let state = match delivery_status {
        "stopped" => "Stopped".into(),
        "failed" if state != "Limit reached" => "Failed".into(),
        _ => state,
    };
    let followup: Option<(String, Option<String>, Option<String>)> = store.db.query_row(
        "SELECT state,issue_url,error FROM extended_channel_council_followups WHERE delivery_id=?1",
        [delivery_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
    ).optional().map_err(|e| e.to_string())?;
    let (followup_status, followup_url, followup_error) =
        followup.map_or((None,None,None), |(s,u,e)| (Some(s),u,e));
    let notice = if delivery_status == "failed" && notice.is_none() {
        Some("Council delivery ended without approval. Review the report before retrying.".into())
    } else { notice };
    let accepted_by = acceptance_reason.as_ref().map(|_| "local_user".to_string());
    Ok(Some(ChannelCouncilView { cycle_id, session_id: session_id.to_owned(), state, round, target, lowest, artifact_revision: revision, notice, reviewers, followup_status, followup_url, followup_error, acceptance_reason, accepted_by }))
}

/// A channel's latest assignments, newest first (index `bot_shared_channel_deliveries_channel`).
pub(crate) const CHANNEL_DELIVERIES_SQL: &str = "SELECT d.id,d.bot_id,b.name,d.status,d.created_at,d.session_id FROM bot_shared_channel_deliveries d JOIN bots b ON b.id=d.bot_id WHERE d.channel_id=?1 ORDER BY d.created_at DESC,d.id DESC LIMIT ?2";
/// A post's deliveries, oldest first (index `bot_shared_channel_deliveries_message`).
pub(crate) const MESSAGE_DELIVERIES_SQL: &str = "SELECT status,created_at,updated_at FROM bot_shared_channel_deliveries WHERE message_id=?1 ORDER BY created_at,id";
/// Posts with unfinished work for a bot (index `bot_shared_channel_deliveries_bot_status`).
pub(crate) const OPEN_POSTS_SQL: &str = "SELECT DISTINCT message_id FROM bot_shared_channel_deliveries WHERE bot_id=?1 AND status IN ('queued','in_progress')";

/// The channel and its latest `limit` history rows (posts, replies and assignments), oldest first.
pub(crate) fn detail(store: &Store, id: &str, limit: usize) -> Result<SharedChannelDetail> {
    let limit = limit.clamp(1, 10_000);
    let channel = shared_channel(store, id)?;
    let mut messages = Vec::new();
    {
        let mut statement = store.db.prepare("SELECT m.id,CASE a.kind WHEN 'post' THEN 'bot_post' WHEN 'assignment' THEN 'bot_request' ELSE m.kind END,m.author_bot_id,m.text,m.status,m.created_at,COALESCE(a.recipients,'[]') FROM bot_shared_channel_messages m LEFT JOIN extended_bot_channel_actions a ON a.message_id=m.id WHERE m.channel_id=?1 ORDER BY m.created_at DESC,m.id DESC LIMIT ?2").map_err(|e| e.to_string())?;
        let rows = statement.query_map(params![id,limit as i64+1], |r| Ok(SharedChannelMessage { id:r.get(0)?, kind:r.get(1)?, author_bot_id:r.get(2)?, text:r.get(3)?, status:r.get::<_,Option<String>>(4)?.map(status_label), created_at:r.get(5)?, recipient_ids:serde_json::from_str(&r.get::<_,String>(6)?).unwrap_or_default(), council:None })).map_err(|e| e.to_string())?;
        messages.extend(rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?);
    }
    {
        let mut statement = store.db.prepare_cached(CHANNEL_DELIVERIES_SQL).map_err(|e| e.to_string())?;
        let rows = statement.query_map(params![id,limit as i64+1], |r| {
            let bot_id: String = r.get(1)?; let bot_name: String = r.get(2)?;
            let delivery_id: String = r.get(0)?;
            Ok((delivery_id, bot_id, bot_name, r.get::<_,String>(3)?, r.get::<_,i64>(4)?, r.get::<_,String>(5)?))
        }).map_err(|e| e.to_string())?;
        for row in rows {
            let (delivery_id, bot_id, bot_name, status, created_at, session_id) = row.map_err(|e| e.to_string())?;
            messages.push(SharedChannelMessage {
                council: council_view(store, &delivery_id, &session_id, &status)?,
                id: delivery_id, kind: "assigned".into(), author_bot_id: Some(bot_id),
                text: format!("Assigned to {bot_name}"), status: Some(status_label(status)),
                created_at, recipient_ids: Vec::new(),
            });
        }
    }
    // Direct delegations started by a channel assignee appear as compact status rows only;
    // the private bot-to-bot request body and response never enter the channel transcript.
    {
        let mut statement = store.db.prepare("SELECT m.id,m.source_bot_id,b.name,m.status,m.created_at,m.target_bot_id FROM bot_messages m JOIN extended_bot_direct_routes r ON r.message_id=m.id JOIN bot_shared_channel_deliveries d ON d.id=r.source_delivery_id JOIN bots b ON b.id=m.target_bot_id WHERE d.channel_id=?1 ORDER BY m.created_at DESC,m.id DESC LIMIT ?2").map_err(|e| e.to_string())?;
        let rows = statement.query_map(params![id,limit as i64+1], |r| Ok(SharedChannelMessage {
            id:r.get(0)?, kind:"direct_delegation".into(), author_bot_id:Some(r.get(1)?),
            text:format!("Direct request to {}",r.get::<_,String>(2)?),
            status:Some(status_label(r.get(3)?)),created_at:r.get(4)?,
            recipient_ids:vec![r.get(5)?], council:None,
        })).map_err(|e| e.to_string())?;
        messages.extend(rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?);
    }
    messages.sort_by(|a,b| a.created_at.cmp(&b.created_at).then_with(|| {
        let rank = |kind: &str| match kind { "user" | "bot_request" => 0, "assigned" => 1, "reply" | "bot_post" => 2, _ => 3 };
        rank(&a.kind).cmp(&rank(&b.kind))
    }).then_with(|| a.id.cmp(&b.id)));
    let has_more = messages.len() > limit;
    let messages = messages.split_off(messages.len().saturating_sub(limit));
    let active_bot_ids = {
        let mut statement=store.db.prepare("SELECT DISTINCT bot_id FROM bot_shared_channel_deliveries WHERE channel_id=?1 AND status='in_progress' ORDER BY bot_id").map_err(|e|e.to_string())?;
        let rows=statement.query_map([id],|r|r.get(0)).map_err(|e|e.to_string())?;
        rows.collect::<rusqlite::Result<_>>().map_err(|e|e.to_string())?
    };
    Ok(SharedChannelDetail { channel, messages, active_bot_ids, has_more })
}

fn status_label(status: String) -> String {
    match status.as_str() { "queued" => "Queued", "in_progress" => "In progress", "completed" => "Completed", "failed" => "Failed", "stopped" => "Stopped", _ => "Failed" }.into()
}

/// A post's status from its deliveries. A stop or failure is superseded by any attempt made
/// after it (Continue or Reassign), and a post left with no deliveries (its bot was deleted) is
/// stopped, so it can be continued.
pub(crate) fn message_status(store: &Store, message_id: &str) -> Result<String> {
    message_status_raw(store, message_id).map(str::to_owned).map_err(|error| error.to_string())
}

fn message_status_raw(store: &Store, message_id: &str) -> rusqlite::Result<&'static str> {
    let rows: Vec<(String, i64, i64)> = {
        let mut statement = store.db.prepare_cached(MESSAGE_DELIVERIES_SQL)?;
        let rows = statement.query_map([message_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if rows.is_empty() { return Ok("stopped"); }
    let statuses: Vec<&str> = rows.iter()
        .filter(|(status, _, ended_at)| !matches!(status.as_str(), "stopped" | "failed") || !rows.iter().any(|(_, created, _)| created > ended_at))
        .map(|(status, _, _)| status.as_str()).collect();
    let status = if statuses.contains(&"in_progress") { "in_progress" }
        else if statuses.contains(&"queued") { "queued" }
        else if statuses.contains(&"failed") { "failed" }
        else if statuses.contains(&"stopped") { "stopped" }
        else { "completed" };
    Ok(status)
}

pub(crate) fn update_message_status(store: &Store, message_id: &str) -> Result<()> {
    settle_post(store, message_id).map_err(|error| error.to_string())
}

fn settle_post(store: &Store, message_id: &str) -> rusqlite::Result<()> {
    let status = message_status_raw(store, message_id)?;
    store.db.prepare_cached("UPDATE bot_shared_channel_messages SET status=?2 WHERE id=?1")?
        .execute(params![message_id, status])?;
    Ok(())
}

/// Posts with unfinished work for `bot_id`, read before a reset or delete cascades its deliveries away.
pub(crate) fn open_posts(store: &Store, bot_id: &str) -> Result<Vec<String>> {
    let mut statement = store.db.prepare_cached(OPEN_POSTS_SQL).map_err(|e| e.to_string())?;
    let rows = statement.query_map([bot_id], |row| row.get::<_, String>(0)).map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e| e.to_string())
}

/// Recomputes those posts once the cascade is done, so none stays In progress with nothing behind it.
pub(crate) fn settle_posts(store: &Store, message_ids: &[String]) -> Result<()> {
    for id in message_ids { update_message_status(store, id)?; }
    Ok(())
}

/// A frozen Council authorization has no effect after a channel is archived,
/// its executor is removed, or its executor is paused. Do not infer membership
/// from a still-existing delivery row (the channel member list is authoritative).
pub(super) fn council_scope_active(store: &Store, delivery_id: &str) -> Result<bool> {
    store.db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM bot_shared_channel_deliveries d
            JOIN bot_shared_channels c ON c.id=d.channel_id AND c.archived=0
            JOIN bot_shared_channel_members m ON m.channel_id=d.channel_id AND m.bot_id=d.bot_id
            JOIN bots b ON b.id=d.bot_id AND b.paused=0
            WHERE d.id=?1
        )",
        [delivery_id], |row| row.get(0),
    ).map_err(|error| error.to_string())
}

/// Runs are not restored for bot deliveries, so a process restart must not leave
/// old assignments permanently marked as active.
pub(crate) fn reconcile_in_progress(store: &Store) -> Result<()> {
    let direct = store.in_transaction_immediate(|| {
        // An external GitHub issue might already have been created before a crash.
        // The 'sending' claim is never retried automatically; retain a truthful
        // uncertain status so the same authorized delivery cannot publish twice.
        store.db.execute(
            "UPDATE extended_channel_council_followups
             SET state='unknown',error='GitHub issue creation was interrupted; the result is unknown. Check the repository before retrying manually.',updated_at=?1
             WHERE state='sending'",
            [crate::storage::now()],
        ).map_err(|e| e.to_string())?;
        store.db.execute("UPDATE bot_messages SET status='failed',result='Interrupted when PandaCode closed.',updated_at=?1 WHERE status='in_progress'", [crate::storage::now()]).map_err(|e| e.to_string())
    });
    // Commit interrupted deliveries and their posts before decoding any queued messages.
    let interrupted = store.in_transaction_immediate(|| reconcile_interrupted_deliveries(store));
    let queued = store.in_transaction_immediate(|| reconcile_queued_deliveries(store));
    let recovery_error = |result: Result<Vec<String>>| match result {
        Ok(errors) if errors.is_empty() => None,
        Ok(errors) => Some(errors.join("; ")),
        Err(error) => Some(error),
    };
    let errors: Vec<_> = [
        ("direct bot messages", direct.err()),
        ("interrupted shared-channel deliveries", recovery_error(interrupted)),
        ("queued shared-channel deliveries", recovery_error(queued)),
    ].into_iter().filter_map(|(phase, error)| error.map(|error| (phase, error))).collect();
    match errors.as_slice() {
        [] => Ok(()),
        [(_, error)] => Err(error.clone()),
        _ => Err(errors.into_iter().map(|(phase, error)| format!("{phase}: {error}")).collect::<Vec<_>>().join("; ")),
    }
}

fn reconcile_interrupted_deliveries(store: &Store) -> Result<Vec<String>> {
    let rollback = RollbackGuard::new(&store.db);
    let mut errors = Vec::new();
    let posts = recovery_posts(
        store,
        "SELECT id FROM bot_shared_channel_messages WHERE kind='user'
         AND (status='in_progress' OR id IN (
             SELECT message_id FROM bot_shared_channel_deliveries WHERE status='in_progress'
         ))",
        &rollback,
        &mut errors,
    )?;
    // The Architect persists its Council before callback admission. Recover
    // those deliveries from that *native* verdict, not from a missing process:
    // an active/at-limit review stays pending, a verified terminal review wins
    // once, and a denied review settles without inventing a successful reply.
    let council_deliveries: Vec<(String,String,String,String,String)> = {
        let mut query = store.db.prepare(
            "SELECT d.id,d.session_id,d.channel_id,d.message_id,d.bot_id
             FROM bot_shared_channel_deliveries d
             JOIN extended_channel_council_required_deliveries r ON r.delivery_id=d.id
             WHERE d.status='in_progress' ORDER BY d.created_at,d.id",
        ).map_err(|e| e.to_string())?;
        let rows = query.query_map([], |row| Ok((
            row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,
        ))).map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    for (id, session_id, channel_id, message_id, bot_id) in council_deliveries {
        let outcome = super::channel_council_outcome_for_delivery(store, &session_id, &id)?;
        match outcome {
            super::ChannelCouncilOutcome::Waiting => {} // Continue the same frozen native review.
            super::ChannelCouncilOutcome::Approved => {
                let reply = latest_reply(store, &session_id)?;
                let _ = settle_channel_delivery(
                    store, &session_id, (&id,&channel_id,&message_id,&bot_id), true, &reply,
                )?;
            }
            super::ChannelCouncilOutcome::Denied(_) | super::ChannelCouncilOutcome::Ordinary => {
                let _ = settle_channel_delivery(
                    store, &session_id, (&id,&channel_id,&message_id,&bot_id), false, "",
                )?;
            }
        }
    }
    store.db.execute("UPDATE bot_shared_channel_deliveries SET status='failed',updated_at=?1
         WHERE status='in_progress' AND id NOT IN (SELECT delivery_id FROM extended_channel_council_required_deliveries)", [crate::storage::now()]).map_err(|e| e.to_string())?;
    settle_recovery_posts(store, posts, errors)
}

fn reconcile_queued_deliveries(store: &Store) -> Result<Vec<String>> {
    let rollback = RollbackGuard::new(&store.db);
    let mut session_errors = Vec::new();
    // A queued assignment whose queue entry is gone was taken just before PandaCode closed.
    let queued: Vec<(String,String,String,String)> = {
        let mut statement = store.db.prepare("SELECT d.id,d.session_id,c.name,m.text FROM bot_shared_channel_deliveries d JOIN bot_shared_channel_messages m ON m.id=d.message_id JOIN bot_shared_channels c ON c.id=d.channel_id WHERE d.status='queued'").map_err(|e| e.to_string())?;
        let rows = statement.query_map([], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(|e| e.to_string())?;
        collect_recovery_rows(rows, &rollback, &mut session_errors)?
    };
    for (id, session_id, name, text) in queued {
        let bound: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM extended_bot_queue_owners
             WHERE request_kind='delivery' AND request_id=?1 AND session_id=?2)",
            params![id, session_id], |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        let present = if bound {
            store.db.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM extended_bot_queue_owners o
                    JOIN queued_messages q ON q.id=o.queue_message_id AND q.session_id=o.session_id
                    WHERE o.request_kind='delivery' AND o.request_id=?1 AND o.session_id=?2
                )",
                params![id, session_id], |row| row.get(0),
            ).map_err(|e| e.to_string())?
        } else {
            let queue = match message_queue::list(store, Some(&session_id)) {
                Ok(queue) => queue,
                // list returns strings. Only rusqlite row-decoding errors are safe to skip.
                Err(error) if !rollback.rolled_back()
                    && (error.starts_with("Invalid column type ")
                        || error.starts_with("Conversion error from type ")) =>
                {
                    session_errors.push(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            let prefix = format!("Work requested in #{name}:");
            queue.iter().any(|item| prompt_matches(&item.text, &prefix, &text))
        };
        if !present {
            store.db.prepare_cached("UPDATE bot_shared_channel_deliveries SET status='failed',updated_at=?2 WHERE id=?1").and_then(|mut statement| statement.execute(params![id,crate::storage::now()])).map_err(|e| e.to_string())?;
        }
    }
    let posts = recovery_posts(
        store,
        "SELECT id FROM bot_shared_channel_messages WHERE kind='user' AND status IN ('queued','in_progress')",
        &rollback,
        &mut session_errors,
    )?;
    settle_recovery_posts(store, posts, session_errors)
}

fn settle_recovery_posts(store: &Store, posts: Vec<String>, mut errors: Vec<String>) -> Result<Vec<String>> {
    // Keep SQLite failures distinct from malformed delivery fields.
    for id in posts {
        match settle_post(store, &id) {
            Ok(()) => {}
            Err(error @ (rusqlite::Error::InvalidColumnType(..) | rusqlite::Error::FromSqlConversionFailure(..)))
                if !store.db.is_autocommit() => errors.push(format!("Post {id}: {error}")),
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(errors)
}

fn recovery_posts(store: &Store, sql: &str, rollback: &RollbackGuard<'_>, errors: &mut Vec<String>) -> Result<Vec<String>> {
    let mut statement = store.db.prepare(sql).map_err(|error| error.to_string())?;
    let rows = statement.query_map([], |row| row.get(0)).map_err(|error| error.to_string())?;
    collect_recovery_rows(rows, rollback, errors)
}

fn collect_recovery_rows<T>(
    rows: impl Iterator<Item = rusqlite::Result<T>>,
    rollback: &RollbackGuard<'_>,
    errors: &mut Vec<String>,
) -> Result<Vec<T>> {
    let mut decoded = Vec::new();
    for row in rows {
        match row {
            Ok(row) => decoded.push(row),
            Err(error @ (rusqlite::Error::InvalidColumnType(..) | rusqlite::Error::FromSqlConversionFailure(..)))
                if !rollback.rolled_back() => errors.push(error.to_string()),
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(decoded)
}

#[cfg(test)]
#[path = "shared_channels_tests.rs"]
mod tests;

#[cfg(test)]
mod startup_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn deferred_bot_start_preserves_deliveries_created_after_startup_recovery() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('bot','Scout',?1,'claude','default','ask',1,1)", [&project.id],
        ).unwrap();
        let channel = create(&store, "launch", &["bot".into()]).unwrap();
        let start_delivery = |id: &str| {
            store.db.execute(
                "INSERT INTO bot_shared_channel_messages(id,channel_id,kind,text,status,created_at)
                 VALUES(?1,?2,'user','draft it','in_progress',1)", params![id, channel.id],
            ).unwrap();
            store.db.execute(
                "INSERT INTO bot_shared_channel_deliveries(id,channel_id,message_id,bot_id,session_id,status,created_at,updated_at)
                 VALUES(?1,?2,?1,'bot',?3,'in_progress',1,1)", params![id, channel.id, session.id],
            ).unwrap();
        };
        let status = |id: &str| store.db.query_row(
            "SELECT status FROM bot_shared_channel_deliveries WHERE id=?1", [id], |r| r.get::<_, String>(0),
        ).unwrap();

        start_delivery("previous");
        super::super::recover_at_startup(&store).unwrap();
        assert_eq!(status("previous"), "failed");
        start_delivery("current");
        // The deferred scheduler startup checks recovery through the same entry point.
        super::super::recover_at_startup(&store).unwrap();
        assert_eq!(status("current"), "in_progress");
    }
}
/// The post, then the channel's latest other posts and replies, so the assigned bot can build on
/// what the user and other members already said.
fn text_for_assignment(channel: &SharedChannel, text: &str, history: &str) -> String {
    if history.is_empty() { return format!("Work requested in #{}:\n\n{}", channel.name, text); }
    format!("Work requested in #{}:\n\n{}\n\nRecent messages in #{} (context, oldest first):\n{}", channel.name, text, channel.name, history)
}

/// Apply the recipient's Extended-only effective history policy at the shared-channel boundary.
/// The channel transcript is never deleted; ordinary recipients keep upstream context.
pub(crate) fn assignment_text(
    store: &Store, channel: &SharedChannel, bot_id: &str, message_id: &str, text: &str,
) -> Result<String> {
    let history = if super::extended::channel_history_effective(store, bot_id, &channel.id)? {
        recent_history(store, &channel.id, message_id)?
    } else {
        String::new()
    };
    Ok(text_for_assignment(channel, text, &history))
}

const HISTORY_CONTEXT: usize = 8;
const HISTORY_CHARS: usize = 600;

/// The channel's latest posts and replies other than `message_id`, oldest first, one per line.
pub(crate) fn recent_history(store: &Store, channel_id: &str, message_id: &str) -> Result<String> {
    let mut statement = store.db.prepare("SELECT b.name,m.text FROM bot_shared_channel_messages m LEFT JOIN bots b ON b.id=m.author_bot_id WHERE m.channel_id=?1 AND m.id<>?2 AND m.kind IN ('user','reply') ORDER BY m.created_at DESC,m.id DESC LIMIT ?3").map_err(|e| e.to_string())?;
    let rows = statement.query_map(params![channel_id,message_id,HISTORY_CONTEXT as i64], |r| Ok((r.get::<_,Option<String>>(0)?, r.get::<_,String>(1)?))).map_err(|e| e.to_string())?;
    let mut lines = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?.into_iter().map(|(author, text)| {
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let clipped: String = text.chars().take(HISTORY_CHARS).collect();
        format!("- {}: {}{}", author.unwrap_or_else(|| "You".into()), clipped, if clipped.len() < text.len() { "…" } else { "" })
    }).collect::<Vec<_>>();
    lines.reverse();
    Ok(lines.join("\n"))
}

fn prompt_matches(content: &str, sender_prefix: &str, text: &str) -> bool {
    let Some((header, body)) = content.split_once("\n\n") else { return false };
    if !header.starts_with(sender_prefix) { return false; }
    body == text || body.strip_prefix(text).is_some_and(|suffix| suffix.starts_with("\n\n"))
}

/// Durable admission for one channel delivery, shared by native dispatch and
/// isolated-context regression tests. No model/harness execution occurs here.
pub(super) struct ChannelDeliveryAdmission {
    pub(super) created_at: i64,
    pub(super) depth: u8,
}

pub(super) fn provision_channel_delivery(
    store: &Store, channel_id: &str, message_id: &str, bot_id: &str,
    text: &str, admission: ChannelDeliveryAdmission, delivery_id: &str,
) -> Result<(SharedChannel, Bot, String, String)> {
    let ChannelDeliveryAdmission { created_at, depth } = admission;
        let channel = shared_channel(store, channel_id)?;
        if channel.archived { return Err("This channel is deleted.".into()); }
        if !channel.member_ids.iter().any(|id| id == bot_id) { return Err("Choose a bot that belongs to this channel.".into()); }
        let origin: Option<String> = store.db.query_row(
            "SELECT origin_bot_id FROM extended_bot_channel_actions WHERE message_id=?1",
            [message_id], |r| r.get(0),
        ).optional().map_err(|e| e.to_string())?;
        if origin.is_some_and(|origin| !channel.member_ids.contains(&origin)) {
            return Err("The sending bot is no longer a channel member.".into());
        }
        let bot = super::get(store, bot_id)?;
        if bot.paused { return Err(format!("{} is paused.", bot.name)); }
        let requested = council_request(store, message_id)?;
        if requested.is_none() {
            let required: bool = store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM extended_channel_council_required_posts WHERE message_id=?1)",
                [message_id], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            if required {
                return Err("channel_council_scope_missing: original Council opt-in is absent.".into());
            }
        }
        if let Some(request) = &requested {
            let mut executors = request.executors.clone();
            if !executors.iter().any(|id| id == bot_id) { executors.push(bot_id.to_owned()); }
            crate::architect::validate_channel_reviewers(store, &request.council, &channel.member_ids, &executors)?;
        }
        let thread = channel_delivery_thread(delivery_id, requested.is_some());
        let title = if requested.is_some() { format!("{} · Channel Council", bot.name) }
            else { format!("{} · You", bot.name) };
        // One SQLite transaction protects the new task, native Council team and
        // linked delivery. Failure must not leave a detached bot conversation.
        let transaction = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
        let (session_id, _) = super::thread_session(store, &bot, DESKTOP, &thread, &title)?;
        if let Some(request) = &requested {
            crate::architect::configure_channel_delivery(store, &session_id, request.council.clone())?;
        }
        let prompt = assignment_text(store, &channel, &bot.id, message_id, text)?;
        store.db.execute("INSERT INTO bot_shared_channel_deliveries(id,channel_id,message_id,bot_id,session_id,status,depth,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,'queued',?6,?7,?7)", params![delivery_id,channel_id,message_id,bot_id,session_id,depth as i64,created_at]).map_err(|e| e.to_string())?;
        if requested.is_some() {
            store.db.execute("INSERT INTO extended_channel_council_deliveries(delivery_id,channel_id,source_message_id,executor_bot_id,cycle_id,objective,artifact_revision,created_at) VALUES(?1,?2,?3,?4,?5,?6,'0',?7)", params![delivery_id,channel_id,message_id,bot_id,crate::storage::id(),text,created_at]).map_err(|e| e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())?;
        Ok((channel, bot, prompt, thread))
}

/// `created_at` is shared by every delivery of one post or retry, so a failure early in a
/// post's fan-out never counts as superseded by its sibling (see `message_status`).
pub(crate) async fn send_channel_assignment(app: &tauri::AppHandle, channel_id: &str, message_id: &str, bot_id: &str, text: &str, created_at: i64, depth: u8) -> Result<()> {
    let state = app.state::<AppState>();
    // The delivery starts queued; the gateway marks it in progress when its turn launches
    // (`promote_taken`), so a finished run is credited only to the work it actually ran.
    let delivery_id = crate::storage::id();
    let (channel, bot, prompt, thread) = {
        let store = crate::task_mode_gate::write_then_lock(&state.store)?;
        provision_channel_delivery(&store, channel_id, message_id, bot_id, text, ChannelDeliveryAdmission { created_at, depth }, &delivery_id)?
    };
    let handover_thread = thread.clone();
    let channel_name = channel.name.clone();
    let inbound = gateway::Inbound { bot_id: bot.id.clone(), channel_id: DESKTOP.into(), thread, sender_id: format!("channel:{channel_id}"), sender_name: format!("#{}", channel.name), text: prompt, trusted: true, image_ids: None, moodboard_ids: None };
    if let Err(error) = gateway::deliver_owned(app, inbound, Running::Delivery(delivery_id.clone())).await {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        store.db.execute("UPDATE bot_shared_channel_deliveries SET status='failed',updated_at=?2 WHERE id=?1 AND status IN ('queued','in_progress')", params![delivery_id,crate::storage::now()]).map_err(|e|e.to_string())?;
        update_message_status(&store, message_id)?;
        return Err(error);
    }
    // A Stop, archive or member removal that landed while this was being handed over found no
    // queue entry or run yet; stop what the hand-over just queued or started.
    // If the hand-over already launched the turn, stop that run directly: its queue entry is gone,
    // so re-queuing the row would let `stop_pending` miss the live session.
    let delivery_state: Option<(String, String)> = state.store.lock().map_err(|e| e.to_string())
        .and_then(|store| store.db.query_row(
            "SELECT status,session_id FROM bot_shared_channel_deliveries WHERE id=?1",
            [&delivery_id], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().map_err(|e| e.to_string()))?;
    let stopped_session = delivery_state.as_ref()
        .filter(|(status, _)| status == "stopped")
        .map(|(_, session_id)| session_id.clone());
    if let Some(session_id) = stopped_session {
        let running = state.agents.lock().map_err(|e| e.to_string())?.contains_key(&session_id);
        if running {
            let _ = crate::stop_session(app.clone(), app.state::<AppState>(), session_id).await;
        } else {
            state.store.lock().map_err(|e| e.to_string())
                .and_then(|store| store.db.execute("UPDATE bot_shared_channel_deliveries SET status='queued' WHERE id=?1 AND status='stopped'", [&delivery_id]).map_err(|e| e.to_string()))?;
            stop_pending(app, channel_id, Some(&[bot_id.to_owned()])).await?;
        }
    } else if delivery_state.is_none() {
        let session_id: Option<String> = state.store.lock().map_err(|e| e.to_string())
            .and_then(|store| store.db.query_row(
                "SELECT session_id FROM bot_threads WHERE bot_id=?1 AND channel_id=?2 AND external_id=?3",
                params![bot.id, DESKTOP, handover_thread], |r| r.get(0),
            ).optional().map_err(|e| e.to_string()))?;
        if let Some(session_id) = session_id {
            cancel_channel_handover(app, &delivery_id, &session_id, &channel_name, text).await?;
        }
    }
    let _ = app.emit("bot-shared-channel-changed", serde_json::json!({"channelId":channel_id}));
    Ok(())
}

async fn cancel_channel_handover(
    app: &tauri::AppHandle, delivery_id: &str, session_id: &str, channel_name: &str, text: &str,
) -> Result<()> {
    let state = app.state::<AppState>();
    let prefix = format!("Work requested in #{channel_name}:");
    let running = state.agents.lock().map_err(|e| e.to_string())?.contains_key(session_id);
    let request = Running::Delivery(delivery_id.to_owned());
    let (stop_session, cancelled_hold) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let (mut stop_session, mut cancelled_hold) = (false, false);
        store.in_transaction_immediate(|| {
            let durable: bool = store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_shared_channel_deliveries
                 WHERE id=?1 AND session_id=?2 AND status='in_progress')",
                params![delivery_id, session_id], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            let queued_ids = owned_queue_entry_ids(
                &store, &request, session_id,
                |content| prompt_matches(content, &prefix, text),
            )?;
            for queued in queued_ids {
                forget_queue_owner(&store, &queued.id)?;
                message_queue::remove_delivered(&store, &queued.id)?;
            }
            if request_is_active(session_id, &request, durable) {
                if running {
                    stop_session = true;
                } else {
                    store.set_resume_at_reset(session_id, false)?;
                    forget_request_after_commit(&store, session_id, &request);
                    cancelled_hold = true;
                }
            }
            Ok(())
        })?;
        (stop_session, cancelled_hold)
    };
    if stop_session {
        if let Err(error) = crate::stop_session(app.clone(), app.state::<AppState>(), session_id.to_owned()).await {
            eprintln!("Could not stop channel hand-over session {session_id}: {error}");
        }
    }
    if cancelled_hold { let _ = app.emit("bot-messages-changed", ()); let _ = app.emit("sessions-changed", ()); }
    Ok(())
}

/// An opt-in delegation gets its own bot conversation; the ordinary desktop task
/// (including its native harness history and durable queue) is never reset.
pub(crate) fn bot_message_target(store: &Store, source: &Bot, target: &Bot, message_id: &str, fresh_context: bool) -> Result<(String, String)> {
    let thread = if fresh_context { format!("delegation:{message_id}") } else { DESKTOP.to_owned() };
    let title = if fresh_context { format!("{} · From {}", target.name, source.name) } else { format!("{} · You", target.name) };
    let (session_id, _) = super::thread_session(store, target, DESKTOP, &thread, &title)?;
    Ok((session_id, thread))
}

pub(crate) async fn deliver_bot_message(app: &tauri::AppHandle, source: &Bot, source_thread: &super::Thread, target: &Bot, text: &str, fresh_context: bool, route: &collaboration::Route) -> Result<String> {
    let text = text.trim();
    if text.is_empty() { return Err("Write a message for the other bot.".into()); }
    if text.chars().count() > MAX_TEXT { return Err("Keep bot messages under 16,384 characters.".into()); }
    let state = app.state::<AppState>();
    let id = crate::storage::id();
    let (session_id, target_thread) = {
        let store = crate::task_mode_gate::write_then_lock(&state.store)?;
        bot_message_target(&store, source, target, &id, fresh_context)?
    };
    // Queued until the gateway launches its turn (`promote_taken`).
    {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        store.db.execute("INSERT INTO bot_messages(id,source_bot_id,target_bot_id,source_session_id,target_session_id,source_channel_id,source_external_id,text,status,depth,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'queued',?9,?10,?10)", params![id,source.id,target.id,source_thread.session_id,session_id,source_thread.channel_id,source_thread.external_id,text,route.depth as i64,crate::storage::now()]).map_err(|e| e.to_string())?;
        collaboration::record_direct_route(&store, &id, &source_thread.session_id, route)?;
    }
    let inbound = gateway::Inbound { bot_id: target.id.clone(), channel_id: DESKTOP.into(), thread: target_thread, sender_id: format!("bot:{}", source.id), sender_name: format!("Message from {}", source.name), text: format!("Message from {}:\n\n{}", source.name, text), trusted: true, image_ids: None, moodboard_ids: None };
    if let Err(error) = gateway::deliver_owned(app, inbound, Running::Message(id.clone())).await {
        if let Ok(store) = state.store.lock() {
            let _ = store.db.execute(
                "UPDATE bot_messages SET status='failed',updated_at=?2 WHERE id=?1 AND status IN ('queued','in_progress')",
                params![id,crate::storage::now()],
            );
        }
        let _=app.emit("bot-messages-changed", ());
        return Err(error);
    }
    let handed_status: Option<String> = state.store.lock().ok().and_then(|store| {
        store.db.query_row("SELECT status FROM bot_messages WHERE id=?1", [&id], |row| row.get(0))
            .optional().ok().flatten()
    });
    // A Stop or permanent delete that landed during hand-over must invalidate what it queued
    // or launched instead of leaving work that can continue through removed routing.
    if handed_status.as_deref().is_none_or(|status| status == "stopped") {
        cancel_direct_handover(&app, &id, &session_id, &source.name, text).await?;
    }
    let _ = app.emit("bot-messages-changed", ());
    let _ = app.emit("bots-changed", ());
    Ok(id)
}

/// A Stop or permanent delete that landed while a direct message was handed to the gateway
/// invalidates what it queued or launched without touching unrelated direct work.
async fn cancel_direct_handover(
    app: &tauri::AppHandle, id: &str, session_id: &str, source_name: &str, text: &str,
) -> Result<()> {
    let state = app.state::<AppState>();
    let running = state.agents.lock().map_err(|e| e.to_string())?.contains_key(session_id);
    let request = Running::Message(id.to_owned());
    let (stop_session, cancelled_hold) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let (mut stop_session, mut cancelled_hold) = (false, false);
        store.in_transaction_immediate(|| {
            let durable: bool = store.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_messages
                 WHERE id=?1 AND target_session_id=?2 AND status='in_progress')",
                params![id, session_id], |row| row.get(0),
            ).map_err(|e| e.to_string())?;
            let queued_ids = owned_queue_entry_ids(
                &store, &request, session_id,
                |content| direct_prompt_matches(content, source_name, text),
            )?;
            for queued in queued_ids {
                forget_queue_owner(&store, &queued.id)?;
                message_queue::remove_delivered(&store, &queued.id)?;
            }
            if request_is_active(session_id, &request, durable) {
                if running {
                    stop_session = true;
                } else {
                    store.set_resume_at_reset(session_id, false)?;
                    forget_request_after_commit(&store, session_id, &request);
                    cancelled_hold = true;
                }
            }
            Ok(())
        })?;
        (stop_session, cancelled_hold)
    };
    if stop_session {
        if let Err(error) = crate::stop_session(app.clone(), app.state::<AppState>(), session_id.to_owned()).await {
            eprintln!("Could not stop direct hand-over session {session_id}: {error}");
        }
    }
    if cancelled_hold { let _ = app.emit("bot-messages-changed", ()); let _ = app.emit("sessions-changed", ()); }
    Ok(())
}

pub(crate) fn current_hop_depth(store: &Store, session_id: &str) -> Result<u8> {
    let direct: i64 = store.db.query_row("SELECT COALESCE(MAX(depth),0) FROM bot_messages WHERE target_session_id=?1 AND status='in_progress'", [session_id], |r| r.get(0)).map_err(|e| e.to_string())?;
    let channel: i64 = store.db.query_row("SELECT COALESCE(MAX(d.depth),0) FROM bot_shared_channel_deliveries d WHERE d.session_id=?1 AND d.status='in_progress'", [session_id], |r| r.get(0)).map_err(|e| e.to_string())?;
    // A delegated bot's result becomes a new user message in the sender's ordinary task.
    // Recover that request's depth from the matching "Update from …" message so a queued
    // follow-up cannot reset the three-hop guard when a reply starts another turn.
    let latest_user: Option<String> = store.db.query_row("SELECT content FROM messages WHERE session_id=?1 AND role='user' ORDER BY id DESC LIMIT 1", [session_id], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    let update_depth = if let Some(content) = latest_user {
        let mut statement = store.db.prepare("SELECT b.name,m.result,m.depth FROM bot_messages m JOIN bots b ON b.id=m.target_bot_id WHERE m.source_session_id=?1 AND m.result IS NOT NULL ORDER BY m.updated_at DESC").map_err(|e| e.to_string())?;
        let rows = statement.query_map([session_id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?))).map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?.into_iter().find_map(|(name,result,depth)| {
            content.starts_with(&format!("Update from {name}:\n\n{result}")).then_some(depth)
        }).unwrap_or(0)
    } else { 0 };
    Ok(direct.max(channel).max(update_depth).clamp(0, 3) as u8)
}

pub(crate) fn markers(store: &Store, session_id: &str) -> Result<Vec<BotMessageMarker>> {
    let sql = "SELECT m.id,'sent',b.id,b.name,b.avatar,b.color,m.text,m.result,m.status,m.created_at FROM bot_messages m JOIN bots b ON b.id=m.target_bot_id WHERE m.source_session_id=?1 \
      UNION ALL SELECT m.id,'received',b.id,b.name,b.avatar,b.color,m.text,NULL,m.status,m.created_at FROM bot_messages m JOIN bots b ON b.id=m.source_bot_id WHERE m.target_session_id=?1 \
      UNION ALL SELECT m.id,'update',b.id,b.name,b.avatar,b.color,m.result,m.result,m.status,m.updated_at FROM bot_messages m JOIN bots b ON b.id=m.target_bot_id WHERE m.source_session_id=?1 AND m.result IS NOT NULL AND trim(m.result)<>'' \
      ORDER BY 10,1,2";
    let mut statement=store.db.prepare(sql).map_err(|e|e.to_string())?;
    let rows=statement.query_map([session_id],|r|Ok(BotMessageMarker{id:r.get(0)?,kind:r.get(1)?,bot_id:r.get(2)?,bot_name:r.get(3)?,avatar:r.get(4)?,color:r.get(5)?,text:r.get(6)?,result:r.get(7)?,status:status_label(r.get(8)?),created_at:r.get(9)?})).map_err(|e|e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e|e.to_string())
}

pub(crate) fn latest_reply(store: &Store, session_id: &str) -> Result<String> {
    let mut statement=store.db.prepare("SELECT content FROM messages WHERE session_id=?1 AND role='assistant' AND id>COALESCE((SELECT MAX(id) FROM messages WHERE session_id=?1 AND role='user'),0) ORDER BY id").map_err(|e|e.to_string())?;
    let rows=statement.query_map([session_id],|r|r.get::<_,String>(0)).map_err(|e|e.to_string())?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e|e.to_string())?.join("\n\n").trim().to_owned())
}

pub(crate) const COUNCIL_TERMINAL_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS extended_channel_council_terminal_receipts(
  delivery_id TEXT PRIMARY KEY REFERENCES bot_shared_channel_deliveries(id) ON DELETE CASCADE,
  reply_message_id TEXT NOT NULL,
  revision TEXT NOT NULL,
  visible_sha256 TEXT NOT NULL CHECK(length(visible_sha256)=64),
  followup_sha256 TEXT CHECK(followup_sha256 IS NULL OR length(followup_sha256)=64)
);
CREATE TRIGGER IF NOT EXISTS extended_channel_council_terminal_immutable
 BEFORE UPDATE ON extended_channel_council_terminal_receipts
 BEGIN SELECT RAISE(ABORT,'Council terminal receipt is immutable'); END;
";

fn terminal_digest(domain: &str, fields: &[&str]) -> String {
    let mut hash = Sha256::new();
    hash.update(domain.as_bytes());
    for field in fields {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

/// Returns the persisted winning reply, not a current draft or replay input.
pub(super) fn verified_terminal_reply(store: &Store, delivery_id: &str) -> Result<Option<String>> {
    type ReceiptRow = (String, String, String, String, String, String, String);
    let row: Option<ReceiptRow> = store.db.query_row(
        "SELECT r.revision,r.visible_sha256,d.session_id,d.message_id,d.bot_id,c.cycle_id,m.text
         FROM extended_channel_council_terminal_receipts r
         JOIN bot_shared_channel_deliveries d ON d.id=r.delivery_id AND d.status='completed'
         JOIN extended_channel_council_deliveries c ON c.delivery_id=d.id
              AND c.source_message_id=d.message_id AND c.executor_bot_id=d.bot_id
         JOIN bot_shared_channel_messages m ON m.id=r.reply_message_id
              AND m.channel_id=d.channel_id AND m.author_bot_id=d.bot_id AND m.kind='reply'
         WHERE r.delivery_id=?1",
        [delivery_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((revision,expected,session,message,bot,cycle,reply))=row else { return Ok(None) };
    let Some(team)=crate::architect::load(store,&session)? else { return Ok(None) };
    if revision != format!("{}:{}:{}",cycle,team.council_since,team.changed_at)
        || expected != terminal_digest("council-terminal-reply-v1",&[
            delivery_id,&session,&message,&bot,&revision,&reply,
        ])
    {
        return Ok(None);
    }
    Ok(Some(reply))
}

/// Authorize callbacks at their final durable admission boundary, including
/// replay/restart/Stop callers that bypass the live run-finished gate.
/// Ordinary (Council-off) collaboration retains its original callback behavior.
pub(crate) fn council_callback_allowed(store: &Store, delivery_id: &str) -> Result<bool> {
    type CallbackScope = (String, String, String, bool, Option<String>);
    let delivery: Option<CallbackScope> = store.db.query_row(
        "SELECT d.session_id,d.status,d.message_id,r.delivery_id IS NOT NULL,c.artifact_revision
         FROM bot_shared_channel_deliveries d
         LEFT JOIN extended_channel_council_required_deliveries r ON r.delivery_id=d.id
         LEFT JOIN extended_channel_council_deliveries c ON c.delivery_id=d.id
             AND c.channel_id=d.channel_id AND c.source_message_id=d.message_id
             AND c.executor_bot_id=d.bot_id
             AND EXISTS(SELECT 1 FROM bot_threads t
                 WHERE t.session_id=d.session_id AND t.bot_id=d.bot_id AND t.channel_id='desktop'
                   AND t.external_id='channel-council:' || d.id)
         WHERE d.id=?1",
        [delivery_id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((session_id,status,message_id,required,frozen_cycle)) = delivery else { return Ok(false) };
    let Some(frozen_cycle) = frozen_cycle else { return Ok(!required) };
    if status != "completed" || !council_scope_active(store, delivery_id)? {
        return Ok(false);
    }
    let Some(team) = crate::architect::load(store, &session_id)? else { return Ok(false) };
    if team.status != "completed" || team.config.council.is_none()
        || frozen_cycle != format!("cycle:{}",team.council_since)
    { return Ok(false); }
    let requested = council_request(store, &message_id)?;
    if requested.is_none_or(|original| team.config.council.as_ref() != Some(&original.council)) {
        return Ok(false);
    }
    if !crate::architect::council_evidence_is_current(store, &team) { return Ok(false); }
    if verified_terminal_reply(store, delivery_id)?.is_none() { return Ok(false); }
    let Some(verdict) = team.council_status.as_ref() else { return Ok(false) };
    if verdict.stale { return Ok(false); }
    if verdict.state == "passed" { return Ok(crate::architect::verified_council_pass(store, &team)); }
    if verdict.state != "accepted" { return Ok(false); }
    let proof: Option<(String,i64,i64,i64)> = store.db.query_row(
        "SELECT a.cycle_id,a.council_since,a.dispatch_revision,a.changed_at
         FROM extended_channel_council_acceptances a
         JOIN extended_channel_council_deliveries c ON c.delivery_id=a.delivery_id
         WHERE a.delivery_id=?1 AND a.cycle_id=c.cycle_id AND a.actor='local_user'",
        [delivery_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
    ).optional().map_err(|e|e.to_string())?;
    Ok(proof.is_some_and(|(_,since,revision,changed)| {
        team.council_accepted == Some(since) && team.council_since == since
            && team.dispatch_revision as i64 == revision && team.changed_at == changed
    }))
}

/// Atomically claim one terminal delivery and its channel message. A duplicate
/// callback, stale Council verdict or Stop that already won cannot publish again.
/// The returned bool permits an ordinary collaboration callback; None means no
/// terminal transition was made.
pub(super) fn settle_channel_delivery(
    store: &Store, session_id: &str,
    delivery: (&str, &str, &str, &str),
    successful: bool, reply: &str,
) -> Result<Option<bool>> {
    let (delivery_id, channel_id, message_id, bot_id) = delivery;
    store.in_transaction_immediate(|| {
    // Re-read under the same SQLite transaction as the terminal claim:
    // a changed review/revision must not pass on a stale pre-gateway decision.
    let current: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM bot_shared_channel_deliveries
         WHERE id=?1 AND session_id=?2 AND channel_id=?3 AND message_id=?4
           AND bot_id=?5 AND status='in_progress')",
        params![delivery_id,session_id,channel_id,message_id,bot_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !current { return Ok(None); }
    let gate = super::channel_council_outcome_for_delivery(store, session_id, delivery_id)?;
    if gate == super::ChannelCouncilOutcome::Waiting { return Ok(None); }
    let denied = matches!(gate, super::ChannelCouncilOutcome::Denied(_));
    let approved = successful && !denied;
    let changed = store.db.execute(
        "UPDATE bot_shared_channel_deliveries SET status=?2,updated_at=?3
         WHERE id=?1 AND session_id=?4 AND status='in_progress'",
        params![delivery_id,if approved {"completed"} else {"failed"},crate::storage::now(),session_id],
    ).map_err(|e| e.to_string())?;
    if changed == 0 { return Ok(None); }
    // The legacy message schema accepts only user/reply, not synthetic
    // Council notices. A denied delivery is visible through its native
    // per-delivery status/notice, never as a fabricated bot response.
    // A Council approval must produce exactly one visible final channel result,
    // including when the lead completed with no text. Preserve Council-off
    // behavior and never fabricate accepted findings for GitHub publishing.
    let mut winning_reply = None;
    if approved && (!reply.trim().is_empty() || !matches!(gate, super::ChannelCouncilOutcome::Ordinary)) {
        let visible = if reply.trim().is_empty() {
            "The assigned bot finished without a text reply."
        } else {
            reply.trim()
        };
        let reply_id = crate::storage::id();
        store.db.execute(
            "INSERT INTO bot_shared_channel_messages(id,channel_id,kind,author_bot_id,text,created_at)
             VALUES(?1,?2,'reply',?3,?4,?5)",
            params![reply_id,channel_id,bot_id,visible,crate::storage::now()],
        ).map_err(|e| e.to_string())?;
        winning_reply = Some((reply_id, visible));
    }
    let mut followup_sha256 = None;
    // Keep authorization, target, accepted report and revision immutable before
    // any external GitHub action; a user opt-in is scoped to this delivery only.
    if approved {
        if let Some(grant) = council_request(store, message_id)?
            .and_then(|request| request.council.post_acceptance_issue)
        {
            let cycle: String = store.db.query_row(
                "SELECT cycle_id FROM extended_channel_council_deliveries WHERE delivery_id=?1",
                [delivery_id], |r| r.get(0),
            ).map_err(|e| e.to_string())?;
            let team = crate::architect::load(store, session_id)?
                .ok_or("Council approval has no persisted team.")?;
            let revision = format!("{}:{}:{}", cycle,team.council_since,team.changed_at);
            let objective: String = store.db.query_row(
                "SELECT objective FROM extended_channel_council_deliveries WHERE delivery_id=?1",
                [delivery_id], |r| r.get(0),
            ).map_err(|e| e.to_string())?;
            let excerpt = objective.split_whitespace().collect::<Vec<_>>().join(" ");
            let title = format!("Council accepted: {}",excerpt.chars().take(100).collect::<String>());
            let findings = reply.trim();
            let ready = !findings.is_empty() && findings.chars().count() <= 16_384;
            let body = if ready {
                format!("Council-approved findings from delivery {} (revision {}):\n\n{}",delivery_id,revision,findings)
            } else { String::new() };
            if ready {
                followup_sha256=Some(terminal_digest("council-terminal-followup-v1",&[
                    delivery_id,&grant.authorization_id,&grant.repository,&revision,&title,&body,
                ]));
            }
            store.db.execute(
                "INSERT OR IGNORE INTO extended_channel_council_followups
                 (delivery_id,authorization_id,repository,revision,title,body,state,error,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![delivery_id,grant.authorization_id,grant.repository,revision,title,body,
                    if ready {"pending"} else {"failed"},
                    if ready {None} else {Some("No complete accepted findings are available for GitHub publishing.")},
                    crate::storage::now()],
            ).map_err(|e| e.to_string())?;
        }
    }
    if approved && !matches!(gate, super::ChannelCouncilOutcome::Ordinary) {
        let (reply_id,visible) = winning_reply.ok_or("Native Council settlement lacks its visible reply.")?;
        let cycle: String = store.db.query_row(
            "SELECT cycle_id FROM extended_channel_council_deliveries
             WHERE delivery_id=?1 AND executor_bot_id=?2 AND source_message_id=?3 AND channel_id=?4",
            params![delivery_id,bot_id,message_id,channel_id],|r|r.get(0),
        ).map_err(|e| e.to_string())?;
        let team=crate::architect::load(store,session_id)?.ok_or("Native Council settlement lacks its team.")?;
        let revision=format!("{}:{}:{}",cycle,team.council_since,team.changed_at);
        let reply_digest=terminal_digest("council-terminal-reply-v1",&[
            delivery_id,session_id,message_id,bot_id,&revision,visible,
        ]);
        store.db.execute(
            "INSERT INTO extended_channel_council_terminal_receipts
             (delivery_id,reply_message_id,revision,visible_sha256,followup_sha256) VALUES(?1,?2,?3,?4,?5)",
            params![delivery_id,reply_id,revision,reply_digest,followup_sha256],
        ).map_err(|e| e.to_string())?;
    }
    update_message_status(store, message_id)?;
    // Ordinary collaboration reports failures to its origin; Council-enabled
    // deliveries only forward an approved, successful terminal result.
    Ok(Some(matches!(gate, super::ChannelCouncilOutcome::Ordinary) || approved))
    })
}

/// Claim one post-acceptance GitHub issue attempt. A crash after 'sending'
/// leaves an explicitly uncertain result; it must never silently create twice.
pub(super) fn claim_post_acceptance_issue(store: &Store, delivery_id: &str) -> Result<Option<(String,String,String)>> {
    let tx = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
    let item: Option<(String,String,String)> = store.db.query_row(
        "SELECT repository,title,body FROM extended_channel_council_followups
         WHERE delivery_id=?1 AND state='pending'",
        [delivery_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some(item) = item else { return Ok(None) };
    // A persisted pending row is not a tool grant: recheck the final native
    // verdict and the exact per-message authorization at the write boundary.
    if !council_callback_allowed(store, delivery_id)? { return Ok(None); }
    let scope: Option<(String, String, String, String, String)> = store.db.query_row(
        "SELECT c.source_message_id, f.authorization_id, f.revision,
                c.cycle_id, d.session_id
         FROM extended_channel_council_deliveries c
         JOIN extended_channel_council_followups f ON f.delivery_id=c.delivery_id
         JOIN bot_shared_channel_deliveries d ON d.id=c.delivery_id
         WHERE c.delivery_id=?1 AND c.source_message_id=d.message_id
           AND c.executor_bot_id=d.bot_id AND d.status='completed'
           AND f.state='pending'",
        [delivery_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((message_id, authorization_id, revision, cycle, session_id)) = scope else {
        return Ok(None);
    };
    let Some(team) = crate::architect::load(store, &session_id)? else { return Ok(None) };
    if revision != format!("{}:{}:{}", cycle, team.council_since, team.changed_at) {
        return Ok(None);
    }
    let grant = council_request(store, &message_id)?
        .and_then(|request| request.council.post_acceptance_issue);
    if grant.is_none_or(|grant| grant.authorization_id != authorization_id
        || grant.repository != item.0)
    {
        return Ok(None);
    }
    let expected: Option<String> = store.db.query_row(
        "SELECT followup_sha256 FROM extended_channel_council_terminal_receipts WHERE delivery_id=?1",
        [delivery_id], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if expected.as_deref() != Some(terminal_digest("council-terminal-followup-v1",&[
        delivery_id,&authorization_id,&item.0,&revision,&item.1,&item.2,
    ]).as_str()) {
        return Ok(None);
    }
    let changed = store.db.execute(
        "UPDATE extended_channel_council_followups SET state='sending',updated_at=?2
         WHERE delivery_id=?1 AND state='pending'",
        params![delivery_id,crate::storage::now()],
    ).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok((changed==1).then_some(item))
}

pub(super) fn github_result_uncertain(error: &str) -> bool {
    error.contains("uncertain") || error.contains("timed out") || error.contains("truncated")
}

/// Only never-attempted 'pending' actions may resume after a restart.
/// A claimed 'sending' action is already converted to 'unknown' and is never
/// retried automatically, because GitHub may have committed its side effect.
pub(crate) async fn resume_post_acceptance_issues(app: &tauri::AppHandle) {
    let ids: Result<Vec<String>> = app.state::<AppState>().store.lock()
        .map_err(|error| error.to_string()).and_then(|store| {
            let mut query = store.db.prepare(
                "SELECT delivery_id FROM extended_channel_council_followups
                 WHERE state='pending' ORDER BY updated_at,delivery_id",
            ).map_err(|error| error.to_string())?;
            let rows = query.query_map([], |row| row.get::<_,String>(0))
                .map_err(|error| error.to_string())?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|error| error.to_string())
        });
    match ids {
        Ok(ids) => {
            for id in ids { publish_post_acceptance_issue(app, &id).await; }
        }
        Err(error) => eprintln!("Could not resume Council GitHub follow-ups: {error}"),
    }
}

/// Post on behalf of this delivery's configured executor, using the user's
/// existing gh CLI session. Only exact user-authorized owner/repo is allowed.
pub(super) async fn publish_post_acceptance_issue(app: &tauri::AppHandle, delivery_id: &str) {
    let state = app.state::<AppState>();
    let item = state.store.lock().map_err(|e|e.to_string())
        .and_then(|store| claim_post_acceptance_issue(&store,delivery_id));
    let Ok(Some((repo,title,body))) = item else { return };
    let repository = repo.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<String> {
        let args = [
            "issue".to_string(), "create".to_string(),
            format!("--repo={repo}"),format!("--title={title}"),format!("--body={body}"),
        ];
        let argv = args.iter().map(String::as_str).collect::<Vec<_>>();
        let captured = crate::github::run_gh(std::path::Path::new("."), &argv, crate::github::TIMEOUT)?;
        if captured.truncated { return Err("GitHub response was truncated; the result is uncertain.".into()); }
        let output = String::from_utf8_lossy(&captured.bytes);
        let expected = format!("https://github.com/{repository}/issues/");
        let url = output.trim();
        if url.strip_prefix(&expected).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            Ok(url.to_string())
        } else {
            Err("GitHub issue creation result is uncertain; do not retry automatically.".into())
        }
    }).await.unwrap_or_else(|_| Err("GitHub issue creation result is uncertain; do not retry automatically.".into()));
    let (status,url,error) = match result {
        Ok(url) => ("succeeded",Some(url),None),
        // A timed-out CLI may have created the issue but lost the response.
        Err(error) if github_result_uncertain(&error) => ("unknown",None,Some("The GitHub result is unknown; check the repository before trying again.".to_string())),
        Err(_) => ("failed",None,Some("The authorized GitHub issue could not be created; check the GitHub CLI and repository access.".to_string())),
    };
    if let Ok(store) = state.store.lock() {
        let _ = store.db.execute(
            "UPDATE extended_channel_council_followups SET state=?2,issue_url=?3,error=?4,updated_at=?5
             WHERE delivery_id=?1 AND state='sending'",
            params![delivery_id,status,url,error,crate::storage::now()],
        );
    }
    let _=app.emit("bot-shared-channel-changed",serde_json::json!({}));
}

/// Atomically settle one direct bot request only while that exact record is in progress.
pub(super) fn settle_direct_message(
    store: &Store, id: &str, successful: bool, reply: &str,
) -> Result<(bool, String)> {
    let result = if !successful {
        "I couldn't finish that message. Check PandaCode for details.".to_owned()
    } else if reply.trim().is_empty() {
        "The bot finished without a text reply.".to_owned()
    } else {
        reply.trim().to_owned()
    };
    let status = if successful { "completed" } else { "failed" };
    let changed = store.db.execute(
        "UPDATE bot_messages SET status=?2,result=?3,updated_at=?4 WHERE id=?1 AND status='in_progress'",
        params![id, status, result, crate::storage::now()],
    ).map_err(|e| e.to_string())?;
    let routed: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM extended_bot_direct_routes WHERE message_id=?1)",
        [id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    Ok((changed == 1 && routed, result))
}

/// Finalize the assignment whose turn just ended, copy its result into the channel or sender
/// thread, then promote the next queued collaboration request if the ordinary gateway started it.
pub(crate) async fn run_finished(app: &tauri::AppHandle, session_id: &str, successful: bool, reply: &str) {
    let state=app.state::<AppState>();
    // The request this run carried; with none recorded (an older run), the oldest active one.
    let tracked = take_running(session_id);
    let (message_id, delivery_id) = match &tracked { Some(Running::Message(id)) => (Some(id.as_str()),None), Some(Running::Delivery(id)) => (None,Some(id.as_str())), None => (None,None) };
    let direct = if delivery_id.is_some() { None } else {
        let Ok(store)=state.store.lock() else { return };
        store.db.query_row("SELECT id,source_bot_id,target_bot_id,source_channel_id,source_external_id FROM bot_messages WHERE target_session_id=?1 AND status='in_progress' AND (?2 IS NULL OR id=?2) ORDER BY created_at,id LIMIT 1", params![session_id,message_id], |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?))).optional().ok().flatten()
    };
    let channel = if message_id.is_some() { None } else {
        let Ok(store)=state.store.lock() else { return };
        store.db.query_row("SELECT id,channel_id,message_id,bot_id FROM bot_shared_channel_deliveries WHERE session_id=?1 AND status='in_progress' AND (?2 IS NULL OR id=?2) ORDER BY created_at,id LIMIT 1", params![session_id,delivery_id], |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?))).optional().ok().flatten()
    };
    if let Some((id,source_bot_id,target_bot_id,source_channel_id,source_external_id)) = direct {
        let settled_result = match state.store.lock() {
            Ok(store) => match settle_direct_message(&store, &id, successful, reply) {
                Ok((settled, result)) => Some((settled, result)),
                Err(error) => {
                    eprintln!("Direct bot settlement failed: {error}");
                    None
                }
            },
            Err(_) => None,
        };
        if let Some((true, result)) = settled_result {
            let source_bot = state.store.lock().ok().and_then(|store| super::get(&store,&source_bot_id).ok());
            let target_bot = state.store.lock().ok().and_then(|store| super::get(&store,&target_bot_id).ok());
            if let (Some(source),Some(target))=(source_bot,target_bot) {
                let text=format!("Update from {}:\n\n{}",target.name,result);
                let _=gateway::deliver(app,gateway::Inbound{bot_id:source.id,channel_id:source_channel_id,thread:source_external_id,sender_id:format!("bot-update:{id}"),sender_name:format!("Update from {}",target.name),text,trusted:true,image_ids:None,moodboard_ids:None}).await;
            }
        }
        let _=app.emit("bot-messages-changed",());
    }
    if let Some((delivery_id,channel_id,message_id,bot_id)) = channel {
        let callback = {
            let store = match state.store.lock() { Ok(store)=>store, Err(_)=>return };
            match settle_channel_delivery(&store, session_id, (&delivery_id, &channel_id, &message_id, &bot_id), successful, reply) {
                Ok(Some(callback)) => callback,
                Ok(None) => return,
                Err(error) => {
                    eprintln!("Channel delivery settlement failed: {error}");
                    return;
                }
            }
        };
        let _=app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel_id}));
        if callback { collaboration::finish_delivery(app, &delivery_id, reply).await; }
        publish_post_acceptance_issue(app, &delivery_id).await;
    }
    let _=app.emit("bot-messages-changed",());
}

/// Accept below-target Council work only from an explicit local user action.
/// A model message, ordinary Council acceptance or a stale cycle cannot issue
/// the durable channel approval proof needed by the callback gate.
#[tauri::command]
pub async fn bot_shared_channel_council_accept(
    app: tauri::AppHandle, state: State<'_,AppState>, delivery_id: String, reason: String,
) -> Result<()> {
    let reason = reason.trim();
    if !(8..=1024).contains(&reason.chars().count()) || reason.chars().any(char::is_control) {
        return Err("Enter an acceptance reason between 8 and 1024 printable characters.".into());
    }
    let (channel_id, session_id, cycle_id, expected_since, expected_dispatch, expected_changed) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let (channel_id, session_id, cycle_id): (String, String, String) = store.db.query_row(
            "SELECT c.channel_id,d.session_id,c.cycle_id
             FROM extended_channel_council_deliveries c
             JOIN bot_shared_channel_deliveries d ON d.id=c.delivery_id
             WHERE d.id=?1 AND d.status='in_progress'",
            [&delivery_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
        ).map_err(|_| "Council delivery is not active or does not exist.".to_string())?;
        let channel = shared_channel(&store, &channel_id)?;
        if channel.archived { return Err("This channel is archived.".into()); }
        let team = crate::architect::load(&store, &session_id)?
            .ok_or("Council delivery has no native team.")?;
        if !crate::architect::council_evidence_is_current(&store, &team) {
            return Err("Council evidence changed after the last native review.".into());
        }
        let config = team.config.council.as_ref().ok_or("Council is disabled.")?;
        validate_delivery_reviewers(&store, &session_id, &config.reviewer_bot_ids)?;
        let status = team.council_status.as_ref().ok_or("Council has no review.")?;
        if status.round == 0 || status.lowest.is_none() || status.stale
            || !matches!(team.status.as_str(), "running" | "waiting" | "ready" | "completed")
        {
            return Err("A current Council review with recorded scores is required before exceptional acceptance.".into());
        }
        (channel_id, session_id, cycle_id, team.council_since, team.dispatch_revision, team.changed_at)
    };
    let team = crate::architect::accept_channel_delivery(&app, &state, &session_id)?;
    // Do not let a concurrent reassignment, stop or newer reviewer revision
    // rebind a local user's approval to a different delivery.
    {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let transaction = store.db.unchecked_transaction().map_err(|e| e.to_string())?;
        let current_cycle: String = store.db.query_row(
            "SELECT c.cycle_id FROM extended_channel_council_deliveries c
             JOIN bot_shared_channel_deliveries d ON d.id=c.delivery_id
             WHERE d.id=?1 AND d.session_id=?2 AND d.status='in_progress'",
            params![delivery_id,session_id], |r| r.get(0),
        ).map_err(|_| "Council delivery changed during acceptance.".to_string())?;
        if !crate::architect::council_evidence_is_current(&store, &team)
            || current_cycle != cycle_id || team.council_accepted != Some(team.council_since)
            || team.council_since != expected_since || team.dispatch_revision != expected_dispatch
            || team.changed_at != expected_changed
            || team.council_status.as_ref().is_none_or(|s| s.state != "accepted" || s.stale)
        {
            return Err("Council approval no longer matches the current review.".into());
        }
        let selected = &team.config.council.as_ref()
            .ok_or("Council is disabled.")?.reviewer_bot_ids;
        validate_delivery_reviewers(&store, &session_id, selected)?;
        store.db.execute(
            "INSERT OR IGNORE INTO extended_channel_council_acceptances
             (delivery_id,cycle_id,council_since,dispatch_revision,changed_at,actor,reason,accepted_at)
             VALUES(?1,?2,?3,?4,?5,'local_user',?6,?7)",
            params![delivery_id,cycle_id,team.council_since,team.dispatch_revision as i64,
                team.changed_at,reason,crate::storage::now()],
        ).map_err(|e| e.to_string())?;
        transaction.commit().map_err(|e| e.to_string())?;
    }
    let _ = app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel_id}));
    if team.status == "completed" {
        // A completed at-limit lead has no future harness turn to call back.
        super::run_finished(&app, &session_id, true);
    } else {
        crate::architect::wake(app.clone());
    }
    Ok(())
}

#[tauri::command]
pub async fn bot_shared_channels(state: State<'_,AppState>) -> Result<Vec<SharedChannel>> {
    let store = state.store.lock().map_err(|e|e.to_string())?;
    list(&store)
}

#[tauri::command]
pub async fn bot_shared_channel_detail(state: State<'_,AppState>, channel_id:String, limit:Option<usize>) -> Result<SharedChannelDetail> {
    let store = state.store.lock().map_err(|e|e.to_string())?;
    detail(&store,&channel_id,limit.unwrap_or(HISTORY_PAGE))
}

#[tauri::command]
pub async fn bot_shared_channel_create(app:tauri::AppHandle,state:State<'_,AppState>,name:String,member_ids:Vec<String>) -> Result<SharedChannel> {
    let store = state.store.lock().map_err(|e|e.to_string())?;
    let channel=create(&store,&name,&member_ids)?;
    drop(store);
    let _=app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel.id}));
    Ok(channel)
}

#[tauri::command]
pub async fn bot_shared_channel_update(app:tauri::AppHandle,state:State<'_,AppState>,channel_id:String,name:String,member_ids:Vec<String>,lead_bot_id:Option<String>) -> Result<SharedChannel> {
    let (channel,removed)={
        let store = state.store.lock().map_err(|e|e.to_string())?;
        let before=shared_channel(&store,&channel_id)?.member_ids;
        let channel=update(&store,&channel_id,&name,&member_ids,lead_bot_id.as_deref())?;
        let removed:Vec<String>=before.into_iter().filter(|id| !channel.member_ids.contains(id)).collect();
        (channel,removed)
    };
    // A removed member's pending work stops; its posts can be continued by the others.
    if !removed.is_empty() { stop_pending(&app,&channel_id,Some(&removed)).await?; }
    let _=app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel.id}));
    Ok(channel)
}

#[tauri::command]
pub async fn bot_shared_channel_archive(app:tauri::AppHandle,state:State<'_,AppState>,channel_id:String,archived:bool) -> Result<()> {
    // Archive first, so no post is admitted while its pending work stops.
    set_archived(&*state.store.lock().map_err(|e|e.to_string())?,&channel_id,archived)?;
    if archived { stop_pending(&app,&channel_id,None).await?; }
    let _=app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel_id}));
    Ok(())
}

#[tauri::command]
pub async fn bot_shared_channel_delete_permanently(app:tauri::AppHandle,state:State<'_,AppState>,channel_id:String) -> Result<()> {
    {
        let store = state.store.lock().map_err(|e|e.to_string())?;
        let channel = shared_channel(&store, &channel_id)?;
        if !channel.archived { return Err("Archive this channel before deleting it permanently.".into()); }
    }
    stop_pending(&app, &channel_id, None).await?;
    stop_channel_direct_work(&app, &channel_id).await?;
    {
        let store = state.store.lock().map_err(|e|e.to_string())?;
        let channel = shared_channel(&store, &channel_id)?;
        if !channel.archived { return Err("Archive this channel before deleting it permanently.".into()); }
        delete_permanently(&store, &channel_id)?;
    }
    let _ = app.emit("bot-shared-channel-changed", serde_json::json!({"channelId": channel_id}));
    Ok(())
}

/// Stops only direct bot work whose route closure belongs to this channel, including queued
/// entries and failover holds, without touching unrelated direct work in shared sessions.
fn stop_channel_direct_work_in_store(
    store: &Store, channel_id: &str, running: &HashSet<String>,
) -> Result<(HashSet<String>, bool, bool)> {
    store.in_transaction_immediate(|| {
        let rows: Vec<(String, String, String, String, String)> = {
            let mut statement = store.db
                .prepare(&format!("{CHANNEL_DIRECT_CLOSURE_CTE}
                    SELECT m.id,m.target_session_id,b.name,m.text,m.status
                    FROM linked JOIN bot_messages m ON m.id=linked.message_id
                    JOIN bots b ON b.id=m.source_bot_id
                    WHERE m.status IN ('queued','in_progress')
                    ORDER BY m.created_at,m.id"))
                .map_err(|e| e.to_string())?;
            let rows = statement.query_map([channel_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
            }).map_err(|e| e.to_string())?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
        };
        // Resolve every queue entry by durable identity before mutating any request.
        let mut planned = Vec::new();
        for (id, session_id, source_name, text, status) in rows {
            let queued_ids = if status == "queued" {
                owned_queue_entry_ids(
                    store, &Running::Message(id.clone()), &session_id,
                    |content| direct_prompt_matches(content, &source_name, &text),
                )?
            } else { Vec::new() };
            planned.push((id, session_id, status, queued_ids));
        }
        let mut stop_sessions = HashSet::new();
        let mut cancelled_holds = false;
        let mut stopped_any = false;
        for (id, session_id, status, queued_ids) in planned {
            for queued in queued_ids {
                forget_queue_owner(store, &queued.id)?;
                message_queue::remove_delivered(store, &queued.id)?;
            }
            if status != "queued" {
                stop_matching_request(
                    store, &session_id, &Running::Message(id.clone()),
                    status == "in_progress", running, &mut stop_sessions, &mut cancelled_holds,
                )?;
            }
            let changed = store.db.execute(
                "UPDATE bot_messages SET status='stopped',updated_at=?2 WHERE id=?1 AND status IN ('queued','in_progress')",
                params![id, crate::storage::now()],
            ).map_err(|e| e.to_string())?;
            if changed > 0 { stopped_any = true; }
        }
        Ok((stop_sessions, cancelled_holds, stopped_any))
    })
}

async fn stop_channel_direct_work(app: &tauri::AppHandle, channel_id: &str) -> Result<()> {
    let state = app.state::<AppState>();
    let running: HashSet<String> = state.agents.lock().map_err(|e| e.to_string())?.keys().cloned().collect();
    let (stop_sessions, cancelled_holds, stopped_any) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        stop_channel_direct_work_in_store(&store, channel_id, &running)?
    };
    for id in stop_sessions {
        let _ = crate::stop_session(app.clone(), app.state::<AppState>(), id).await;
    }
    if cancelled_holds {
        let _ = app.emit("bot-messages-changed", ());
        let _ = app.emit("sessions-changed", ());
    }
    if stopped_any { let _ = app.emit("bot-messages-changed", ()); }
    Ok(())
}

#[tauri::command]
pub async fn bot_shared_channel_post(app:tauri::AppHandle,state:State<'_,AppState>,channel_id:String,text:String,recipients:Option<Vec<String>>,council:Option<crate::architect::CouncilConfig>) -> Result<()> {
    post_with_check(app, state, channel_id, text, recipients, council, |_, _, _| Ok(())).await
}

/// Same native post path for a paired remote caller, with its authorization rechecked
/// against the actual room and recipients before the transaction persists any assignment.
pub(crate) async fn post_with_check(
    app: tauri::AppHandle, state: State<'_, AppState>, channel_id: String, text: String,
    recipients: Option<Vec<String>>, council: Option<crate::architect::CouncilConfig>,
    check: impl Fn(&Store, &SharedChannel, &[String]) -> Result<()> + Send + Sync,
) -> Result<()> {
    let text=text.trim().to_owned();
    if text.is_empty() || text.chars().count()>MAX_TEXT { return Err("Write a channel message under 16,384 characters.".into()); }
    let (channel,message_id,recipients)={
        let store=state.store.lock().map_err(|e|e.to_string())?;
        let channel=shared_channel(&store,&channel_id)?;
        if channel.archived { return Err("This channel is deleted.".into()); }
        let recipients=route_recipients(&channel.member_ids,channel.lead_bot_id.as_deref(),recipients.as_deref().unwrap_or_default())?;
        check(&store, &channel, &recipients)?;
        if let Some(config) = &council {
            crate::architect::validate_channel_reviewers(&store, config, &channel.member_ids, &recipients)?;
        }
        let message_id=crate::storage::id();
        let transaction=store.db.unchecked_transaction().map_err(|e|e.to_string())?;
        store.db.execute("INSERT INTO bot_shared_channel_messages(id,channel_id,kind,text,status,created_at) VALUES(?1,?2,'user',?3,'in_progress',?4)",params![message_id,channel_id,text,crate::storage::now()]).map_err(|e|e.to_string())?;
        if let Some(config) = &council {
            store.db.execute("INSERT INTO extended_channel_council_requests(message_id,council_json,executor_ids,created_at) VALUES(?1,?2,?3,?4)",params![message_id,serde_json::to_string(config).map_err(|e|e.to_string())?,serde_json::to_string(&recipients).map_err(|e|e.to_string())?,crate::storage::now()]).map_err(|e|e.to_string())?;
        }
        transaction.commit().map_err(|e|e.to_string())?;
        (channel,message_id,recipients)
    };
    let posted_at=crate::storage::now();
    for bot_id in recipients {
        if let Err(error)=send_channel_assignment(&app,&channel_id,&message_id,&bot_id,&text,posted_at,0).await {
            if let Ok(store)=state.store.lock() {
                // send_channel_assignment already recorded the failure once it had a delivery row.
                let _=store.db.execute("INSERT INTO bot_shared_channel_deliveries(id,channel_id,message_id,bot_id,session_id,status,created_at,updated_at) SELECT ?1,?2,?3,?4,session_id,'failed',?5,?5 FROM bot_threads WHERE bot_id=?4 AND channel_id=?6 AND NOT EXISTS (SELECT 1 FROM bot_shared_channel_deliveries WHERE message_id=?3 AND bot_id=?4) LIMIT 1",params![crate::storage::id(),channel_id,message_id,bot_id,posted_at,DESKTOP]);
                let _=update_message_status(&store,&message_id);
            }
            super::note(&app,&bot_id,"error",&format!("Channel assignment failed: {}",error.chars().take(160).collect::<String>()),serde_json::json!({"channelId":channel.id,"messageId":message_id}));
        }
    }
    {
        let store=state.store.lock().map_err(|e|e.to_string())?;
        update_message_status(&store,&message_id)?;
    }
    let _=app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel_id}));
    Ok(())
}

/// Stops a channel's unfinished deliveries (only `bots`' ones, when given). A queued assignment
/// leaves its bot's queue; one already taken from the queue or running stops that bot's turn
/// when the turn is this assignment. The records stay, marked stopped.
async fn stop_pending(app:&tauri::AppHandle,channel_id:&str,bots:Option<&[String]>) -> Result<()> {
    let state=app.state::<AppState>();
    let mut cancelled_holds=false;
    let (stop_sessions, stopped_deliveries): (HashSet<String>, Vec<String>)={
        let running: HashSet<String> = state.agents.lock().map_err(|e|e.to_string())?.keys().cloned().collect();
        let store=state.store.lock().map_err(|e|e.to_string())?;
        let channel=shared_channel(&store,channel_id)?;
        store.in_transaction_immediate(|| {
            let deliveries: Vec<(String,String,String,String,String,String)> = {
                let mut statement=store.db.prepare("SELECT d.id,d.message_id,d.session_id,d.status,m.text,d.bot_id FROM bot_shared_channel_deliveries d JOIN bot_shared_channel_messages m ON m.id=d.message_id WHERE d.channel_id=?1 AND d.status IN ('queued','in_progress') ORDER BY d.created_at,d.id").map_err(|e|e.to_string())?;
                let rows=statement.query_map([channel_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).map_err(|e|e.to_string())?;
                rows.collect::<rusqlite::Result<_>>().map_err(|e|e.to_string())?
            };
            let assignment_prefix=format!("Work requested in #{}:",channel.name);
            let mut planned=Vec::new();
            for (delivery_id,message_id,session_id,status,text,bot_id) in deliveries {
                if bots.is_some_and(|bots| !bots.contains(&bot_id)) { continue; }
                let queued_ids = if status == "queued" {
                    owned_queue_entry_ids(&store,&Running::Delivery(delivery_id.clone()),&session_id,
                        |content| prompt_matches(content,&assignment_prefix,&text))?
                } else { Vec::new() };
                planned.push((delivery_id,message_id,session_id,status,queued_ids));
            }
            let mut stop_sessions=HashSet::new();
            let mut stopped_deliveries=Vec::new();
            let mut stopped_messages=HashSet::new();
            for (delivery_id,message_id,session_id,status,queued_ids) in planned {
                for queued in queued_ids {
                    forget_queue_owner(&store,&queued.id)?;
                    message_queue::remove_delivered(&store,&queued.id)?;
                }
                if status == "in_progress" {
                    stop_matching_request(
                        &store, &session_id, &Running::Delivery(delivery_id.clone()),
                        true, &running, &mut stop_sessions, &mut cancelled_holds,
                    )?;
                }
                store.db.execute("UPDATE bot_shared_channel_deliveries SET status='stopped',updated_at=?2 WHERE id=?1",params![delivery_id,crate::storage::now()]).map_err(|e|e.to_string())?;
                stopped_messages.insert(message_id);
                stopped_deliveries.push(delivery_id);
            }
            for message_id in &stopped_messages { update_message_status(&store,message_id)?; }
            Ok((stop_sessions, stopped_deliveries))
        })?
    };
    for id in stop_sessions {
        if let Err(error)=crate::stop_session(app.clone(),app.state::<AppState>(),id).await {
            eprintln!("Could not stop channel delivery session: {error}");
        }
    }
    for id in stopped_deliveries { collaboration::finish_delivery(app, &id, "").await; }
    if cancelled_holds { let _=app.emit("bot-messages-changed",()); let _=app.emit("sessions-changed",()); }
    Ok(())
}

/// A bot request a turn carries: a `bot_messages` id or a channel delivery id.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Running { Message(String), Delivery(String) }

/// Requests promoted per session, oldest first; each finished run settles the first one.
fn running() -> &'static Mutex<HashMap<String, Vec<Running>>> {
    static RUNNING: std::sync::OnceLock<Mutex<HashMap<String, Vec<Running>>>> = std::sync::OnceLock::new();
    RUNNING.get_or_init(Default::default)
}

fn remember_running(session_id: &str, request: &Running) {
    if let Ok(mut map) = running().lock() {
        map.entry(session_id.to_owned()).or_default().push(request.clone());
    }
}

fn forget(session_id: &str, request: &Running) {
    if let Ok(mut map) = running().lock() {
        if let Some(list) = map.get_mut(session_id) { list.retain(|item| item != request); if list.is_empty() { map.remove(session_id); } }
    }
}

fn take_running(session_id: &str) -> Option<Running> {
    let mut map = running().lock().ok()?;
    let list = map.get_mut(session_id)?;
    let first = (!list.is_empty()).then(|| list.remove(0));
    if list.is_empty() { map.remove(session_id); }
    first
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum TrackedRequest { Absent, Matching, Other }

fn tracked_request(session_id: &str, request: &Running) -> TrackedRequest {
    match running().lock() {
        Ok(map) => match map.get(session_id) {
            None => TrackedRequest::Absent,
            // The newest promotion is the turn that currently owns the session; older
            // entries can await settlement without owning another live run.
            Some(list) if list.last() == Some(request) => TrackedRequest::Matching,
            Some(_) => TrackedRequest::Other,
        },
        Err(_) => TrackedRequest::Other,
    }
}

/// Exact ownership for a stop: a tracked matching request always wins; a durable
/// in-progress record is trusted only when no other tracked request owns the session.
fn request_is_active(session_id: &str, request: &Running, durable_in_progress: bool) -> bool {
    match tracked_request(session_id, request) {
        TrackedRequest::Matching => true,
        TrackedRequest::Absent => durable_in_progress,
        TrackedRequest::Other => false,
    }
}

fn forget_request_after_commit(store: &Store, session_id: &str, request: &Running) {
    let (session_id, request) = (session_id.to_owned(), request.clone());
    store.after_commit(move || {
        forget(&session_id, &request);
        super::failover::cancel(&session_id);
    });
}

fn stop_matching_request(
    store: &Store, session_id: &str, request: &Running, durable_in_progress: bool,
    running: &HashSet<String>, stop_sessions: &mut HashSet<String>, cancelled_holds: &mut bool,
) -> Result<()> {
    if !request_is_active(session_id, request, durable_in_progress) { return Ok(()); }
    if running.contains(session_id) {
        stop_sessions.insert(session_id.to_owned());
    } else {
        store.set_resume_at_reset(session_id, false)?;
        forget_request_after_commit(store, session_id, request);
        *cancelled_holds = true;
    }
    Ok(())
}

fn promote_request_in_tx(store: &Store, session_id: &str, request: &Running) -> Result<()> {
    let now = crate::storage::now();
    match request {
        Running::Message(id) => {
            let changed = store.db.execute(
                "UPDATE bot_messages SET status='in_progress',updated_at=?3
                 WHERE id=?1 AND target_session_id=?2 AND status='queued'",
                params![id, session_id, now],
            ).map_err(|e| e.to_string())?;
            if changed != 1 { return Err(AMBIGUOUS_QUEUE_OWNERSHIP.into()); }
        }
        Running::Delivery(id) => {
            let changed = store.db.execute(
                "UPDATE bot_shared_channel_deliveries SET status='in_progress',updated_at=?3
                 WHERE id=?1 AND session_id=?2 AND status='queued'",
                params![id, session_id, now],
            ).map_err(|e| e.to_string())?;
            if changed != 1 { return Err(AMBIGUOUS_QUEUE_OWNERSHIP.into()); }
            let message_id: Option<String> = store.db.query_row(
                "SELECT message_id FROM bot_shared_channel_deliveries WHERE id=?1 AND session_id=?2",
                params![id, session_id], |r| r.get(0),
            ).optional().map_err(|e| e.to_string())?;
            if let Some(message_id) = message_id { update_message_status(store, &message_id)?; }
        }
    }
    Ok(())
}

/// Exact request ownership supplied by an immediate bot launch (no queue row exists).
pub(crate) fn promote_owned(store: &Store, session_id: &str, request: &Running) -> Result<Running> {
    store.in_transaction_immediate(|| promote_request_in_tx(store, session_id, request))?;
    let session = session_id.to_owned();
    let running = request.clone();
    store.after_commit(move || remember_running(&session, &running));
    Ok(request.clone())
}

fn native_queue_workspace_root(store: &Store, session_id: &str) -> Option<std::path::PathBuf> {
    let session = store.session(session_id).ok()?;
    let paths = if session.remote_device.is_some() {
        // A mirrored task's files are read from this computer's project checkout.
        store.workspace_paths(&session.project_id, None).ok()?
    } else {
        store.workspace_paths(&session.project_id, Some(session_id)).ok()?
    };
    Store::resolve_workspace_paths(paths).ok()
}

fn promote_queued_entry_with_receipt(
    store: &Store,
    session_id: &str,
    queue_message_id: &str,
    text: &str,
    digest: crate::turn_origin::Digest,
    webview_payload: Option<(&[String], &[String])>,
) -> Result<Option<Running>> {
    // Validate owner identity from the exact native taken payload, never from client-supplied
    // delivery enrichment, before changing the request row or its consumed sidecar.
    let native_text = crate::turn_origin::taken_payload_text(queue_message_id).unwrap_or_default();
    let owner = queue_entry_owner(store, session_id, queue_message_id, &native_text)?;
    let still_queued: bool = store.db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM queued_messages WHERE id=?1)")
        .and_then(|mut statement| statement.query_row([queue_message_id], |row| row.get(0)))
        .map_err(|e| e.to_string())?;
    if still_queued { return Err(STILL_QUEUED_ENTRY.into()); }
    let receipt_matches = match webview_payload {
        Some((images, moodboards)) => {
            let mut root: Option<Option<std::path::PathBuf>> = None;
            let mut read_path_content = |path: &str| -> Option<String> {
                let root = root.get_or_insert_with(|| native_queue_workspace_root(store, session_id));
                let root = root.as_ref()?;
                crate::workspace::read_file(root, path.to_owned()).ok()
            };
            let side_context = if owner.is_some() {
                crate::turn_origin::QueuedSideContext::ChannelOwned
            } else {
                crate::turn_origin::QueuedSideContext::Ordinary
            };
            crate::turn_origin::taken_receipt_matches_with_context(
                session_id, queue_message_id, digest, text, images, moodboards, side_context,
                &mut read_path_content,
            )
        }
        None => crate::turn_origin::native_taken_receipt_matches(
            session_id, queue_message_id, digest, text,
        ),
    };
    if !receipt_matches {
        return Err(MISSING_TAKEN_RECEIPT.into());
    }
    let Some(request) = owner else { return Ok(None); };
    promote_request_in_tx(store, session_id, &request)?;
    forget_queue_owner(store, queue_message_id)?;
    Ok(Some(request))
}

fn promote_with_receipt(
    store: &Store,
    session_id: &str,
    queue_message_id: &str,
    text: &str,
    digest: crate::turn_origin::Digest,
    webview_payload: Option<(&[String], &[String])>,
) -> Result<Option<Running>> {
    let promoted = store.in_transaction_immediate(|| {
        promote_queued_entry_with_receipt(store, session_id, queue_message_id, text, digest, webview_payload)
    })?;
    let id = queue_message_id.to_owned();
    store.after_commit(move || crate::turn_origin::mark_promoted(&id));
    if let Some(request) = &promoted {
        let session = session_id.to_owned();
        let running = request.clone();
        store.after_commit(move || remember_running(&session, &running));
    }
    Ok(promoted)
}

/// Promote the exact request bound to a webview-delivered taken queue entry. The caller's
/// payload digest, delivered text, image ids and moodboard ids must match the native
/// `queue_take` receipt including its exact taken payload; still-queued, replayed, substituted
/// and ambiguous entries fail without mutating the request or sidecar. Missing binding is not
/// inferred from text: ordinary queue work validates its receipt and promotes nothing.
pub(crate) fn promote_webview_taken_entry(
    store: &Store,
    session_id: &str,
    queue_message_id: &str,
    text: &str,
    digest: crate::turn_origin::Digest,
    image_ids: &[String],
    moodboard_ids: &[String],
) -> Result<Option<Running>> {
    promote_with_receipt(
        store, session_id, queue_message_id, text, digest, Some((image_ids, moodboard_ids)),
    )
}

/// No-image webview-fixture promotion helper kept for existing queue ownership tests.
#[cfg(test)]
pub(crate) fn promote_queued_entry(
    store: &Store,
    session_id: &str,
    queue_message_id: &str,
    text: &str,
    digest: crate::turn_origin::Digest,
) -> Result<Option<Running>> {
    promote_with_receipt(store, session_id, queue_message_id, text, digest, Some((&[], &[])))
}

/// Native gateway internal take: the caller owns the exact `QueuedMessage` returned by
/// `message_queue::take`, so its payload digest is derived natively rather than supplied by
/// the webview. It still requires the matching exact take receipt recorded by that take.
pub(crate) fn promote_native_taken_entry(
    store: &Store,
    session_id: &str,
    entry: &message_queue::QueuedMessage,
) -> Result<Option<Running>> {
    let digest = crate::turn_origin::entry_digest(&entry.text, &entry.attachments);
    promote_with_receipt(store, session_id, &entry.id, &entry.text, digest, None)
}

/// Undo a promoted request that did not launch, restoring its queue owner row when the queue
/// entry is being put back, so Stop and the next drain keep the exact binding.
pub(crate) fn rollback_promotion(
    store: &Store, session_id: &str, queue_message_id: Option<&str>, request: &Running,
) -> Result<()> {
    store.in_transaction_immediate(|| {
        let now = crate::storage::now();
        let reset = match request {
            Running::Message(id) => {
                store.db.execute(
                    "UPDATE bot_messages SET status='queued',updated_at=?3
                     WHERE id=?1 AND target_session_id=?2 AND status='in_progress'",
                    params![id, session_id, now],
                ).map_err(|e| e.to_string())?
            }
            Running::Delivery(id) => {
                let changed = store.db.execute(
                    "UPDATE bot_shared_channel_deliveries SET status='queued',updated_at=?3
                     WHERE id=?1 AND session_id=?2 AND status='in_progress'",
                    params![id, session_id, now],
                ).map_err(|e| e.to_string())?;
                let message_id: Option<String> = store.db.query_row(
                    "SELECT message_id FROM bot_shared_channel_deliveries WHERE id=?1 AND session_id=?2",
                    params![id, session_id], |r| r.get(0),
                ).optional().map_err(|e| e.to_string())?;
                if let Some(message_id) = message_id { update_message_status(store, &message_id)?; }
                changed
            }
        };
        if let Some(queue_message_id) = queue_message_id {
            if reset == 1 {
                record_queue_owner(store, queue_message_id, request, session_id)?;
            } else {
                forget_queue_owner(store, queue_message_id)?;
            }
        }
        Ok(())
    })?;
    let session = session_id.to_owned();
    let request = request.clone();
    let queue_owned = queue_message_id.map(str::to_owned);
    store.after_commit(move || {
        forget(&session, &request);
        if let Some(queue_message_id) = queue_owned {
            crate::turn_origin::release_promoted(&queue_message_id);
        }
    });
    Ok(())
}

/// A promoted request whose turn did not launch goes back to queued (its queue entry is
/// restored or its sender settles it), so Stop finds it and no later run is credited with it.
pub(crate) fn launch_failed(store: &Store, session_id: &str, request: &Running) -> Result<()> {
    rollback_promotion(store, session_id, None, request)
}

/// Whether a channel delivery was stopped, e.g. between its queue entry being taken and its turn starting.
pub(crate) fn delivery_stopped(store: &Store, request: &Running) -> bool {
    let Running::Delivery(id) = request else { return false };
    store.db.query_row("SELECT status='stopped' FROM bot_shared_channel_deliveries WHERE id=?1",[id],|r|r.get(0)).unwrap_or(false)
}

#[tauri::command]
pub async fn bot_shared_channel_stop(app:tauri::AppHandle,channel_id:String) -> Result<()> {
    stop_pending(&app,&channel_id,None).await?;
    let _=app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel_id}));
    Ok(())
}

async fn continue_message(app:&tauri::AppHandle,state:&tauri::State<'_,AppState>,channel_id:&str,message_id:&str,requested_bot:Option<&str>) -> Result<()> {
    let (channel,text,bot_id)={
        let store=state.store.lock().map_err(|e|e.to_string())?;
        let channel=shared_channel(&store,channel_id)?;
        if channel.archived { return Err("This channel is deleted.".into()); }
        let (text,status):(String,String)=store.db.query_row("SELECT text,status FROM bot_shared_channel_messages WHERE id=?1 AND channel_id=?2 AND kind='user'",params![message_id,channel_id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|e|e.to_string())?.ok_or("This channel message no longer exists.")?;
        if status!="stopped" && status!="failed" { return Err("This message is no longer stopped.".into()); }
        let bot_id=requested_bot.map(str::to_owned).or(channel.lead_bot_id.clone()).or_else(||channel.member_ids.first().cloned()).ok_or("Add a bot in channel settings to continue.")?;
        if !channel.member_ids.contains(&bot_id) { return Err("Choose a bot that belongs to this channel.".into()); }
        store.db.execute("UPDATE bot_shared_channel_messages SET status='in_progress' WHERE id=?1",[message_id]).map_err(|e|e.to_string())?;
        (channel,text,bot_id)
    };
    if let Err(error)=send_channel_assignment(app,channel_id,message_id,&bot_id,&text,crate::storage::now(),0).await {
        // Recompute, so a retry that failed before its delivery existed keeps the post recoverable.
        if let Ok(store)=state.store.lock() { let _=update_message_status(&store,message_id); }
        let _=app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel_id}));
        return Err(error);
    }
    update_message_status(&*state.store.lock().map_err(|e|e.to_string())?,message_id)?;
    let _=app.emit("bot-shared-channel-changed",serde_json::json!({"channelId":channel.id}));
    Ok(())
}

#[tauri::command]
pub async fn bot_shared_channel_continue(app:tauri::AppHandle,state:State<'_,AppState>,channel_id:String,message_id:String) -> Result<()> {
    continue_message(&app,&state,&channel_id,&message_id,None).await
}

#[tauri::command]
pub async fn bot_shared_channel_reassign(app:tauri::AppHandle,state:State<'_,AppState>,channel_id:String,message_id:String,bot_id:String) -> Result<()> {
    continue_message(&app,&state,&channel_id,&message_id,Some(&bot_id)).await
}

#[tauri::command]
pub async fn bot_message_markers(state:State<'_,AppState>,session_id:String) -> Result<Vec<BotMessageMarker>> {
    let store = state.store.lock().map_err(|e|e.to_string())?;
    markers(&store,&session_id)
}
