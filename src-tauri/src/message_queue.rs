//! Durable per-task message queues. Messages typed while an agent works are stored
//! here and delivered in order once the run finishes; the app holds a queue after a
//! restart, a failure or a stop until the user resumes it. Steering sends a message
//! into the running turn instead, where the harness supports it.

use crate::{providers::RunInput, storage::Store, AppState, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, State};

const MAX_PER_TASK: i64 = 50;
const MAX_ATTACHMENTS: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessage {
    pub id: String,
    pub session_id: String,
    pub position: i64,
    pub text: String,
    /// Attachments as the composer described them, opaque to native code.
    pub attachments: serde_json::Value,
    pub created_at: i64,
    pub updated_at: i64,
}

fn validate(text: &str, attachments: &serde_json::Value) -> Result<String> {
    let encoded = serde_json::to_string(attachments).map_err(|e| e.to_string())?;
    if !attachments.is_array() || encoded.len() > MAX_ATTACHMENTS {
        return Err("Queued attachments are invalid or too large.".into());
    }
    if text.len() > crate::MESSAGE_LIMIT {
        return Err("Queued messages must be under 16 MiB.".into());
    }
    if text.trim().is_empty() && attachments.as_array().is_some_and(Vec::is_empty) {
        return Err("Write a message or add an attachment to queue.".into());
    }
    Ok(encoded)
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<QueuedMessage> {
    Ok(QueuedMessage {
        id: r.get(0)?,
        session_id: r.get(1)?,
        position: r.get(2)?,
        text: r.get(3)?,
        attachments: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_else(|_| serde_json::json!([])),
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

const COLUMNS: &str = "id,session_id,position,text,attachments,created_at,updated_at";

pub(crate) fn list(store: &Store, session_id: Option<&str>) -> Result<Vec<QueuedMessage>> {
    // One statement per shape, so a task's queue reads `queued_messages_session`.
    let filter = if session_id.is_some() { "session_id=?1" } else { "?1 IS NULL" };
    let mut statement = store
        .db
        .prepare_cached(&format!("SELECT {COLUMNS} FROM queued_messages WHERE {filter} ORDER BY session_id,position,created_at"))
        .map_err(|e| e.to_string())?;
    let rows = statement.query_map([session_id], row).map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e| e.to_string())
}

fn get(store: &Store, id: &str) -> Result<QueuedMessage> {
    store
        .db
        .prepare_cached(&format!("SELECT {COLUMNS} FROM queued_messages WHERE id=?1"))
        .and_then(|mut query| query.query_row([id], row).optional())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "This queued message was already sent or removed.".into())
}

pub(crate) fn add(store: &Store, session_id: &str, text: &str, attachments: &serde_json::Value) -> Result<QueuedMessage> {
    store.session(session_id)?;
    let encoded = validate(text, attachments)?;
    let count: i64 = store.db.prepare_cached("SELECT COUNT(*) FROM queued_messages WHERE session_id=?1").and_then(|mut query| query.query_row([session_id], |r| r.get(0))).map_err(|e| e.to_string())?;
    if count >= MAX_PER_TASK {
        return Err(format!("A task can queue up to {MAX_PER_TASK} messages."));
    }
    let id = crate::storage::id();
    let now = crate::storage::now();
    store
        .db
        .prepare_cached(
            "INSERT INTO queued_messages(id,session_id,position,text,attachments,created_at,updated_at) VALUES(?1,?2,(SELECT COALESCE(MAX(position),-1)+1 FROM queued_messages WHERE session_id=?2),?3,?4,?5,?5)",
        )
        .and_then(|mut insert| insert.execute(params![id, session_id, text, encoded, now]))
        .map_err(|e| e.to_string())?;
    get(store, &id)
}

pub(crate) fn update(store: &Store, id: &str, text: &str, attachments: &serde_json::Value) -> Result<QueuedMessage> {
    let encoded = validate(text, attachments)?;
    let changed = store
        .db
        .prepare_cached("UPDATE queued_messages SET text=?2,attachments=?3,updated_at=?4 WHERE id=?1")
        .and_then(|mut update| update.execute(params![id, text, encoded, crate::storage::now()]))
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("This queued message was already sent or removed.".into());
    }
    get(store, id)
}

pub(crate) fn remove(store: &Store, id: &str) -> Result<()> {
    store.db.prepare_cached("DELETE FROM queued_messages WHERE id=?1").and_then(|mut delete| delete.execute([id])).map_err(|e| e.to_string())?;
    Ok(())
}

/// Reorders a task's queue to `ids`, which must name exactly its current entries.
pub(crate) fn reorder(store: &Store, session_id: &str, ids: &[String]) -> Result<Vec<QueuedMessage>> {
    // The membership check reads before the updates write, so take the write lock up front.
    store.in_transaction_immediate(|| {
        let mut current: Vec<String> = list(store, Some(session_id))?.into_iter().map(|entry| entry.id).collect();
        let mut requested = ids.to_vec();
        current.sort();
        requested.sort();
        if current != requested {
            return Err("The queue changed. Try reordering again.".into());
        }
        let mut update = store.db.prepare_cached("UPDATE queued_messages SET position=?2 WHERE id=?1").map_err(|e| e.to_string())?;
        for (position, id) in ids.iter().enumerate() {
            update.execute(params![id, position as i64]).map_err(|e| e.to_string())?;
        }
        Ok(())
    })?;
    list(store, Some(session_id))
}

/// Removes and returns an entry for delivery, so it can only ever be sent once.
pub(crate) fn take(store: &Store, id: &str) -> Result<QueuedMessage> {
    let entry = withdraw(store, id)?;
    record_deliveries(&entry.session_id, 1);
    Ok(entry)
}

/// Removes and returns an entry without counting a queue delivery: a sender that queued an
/// entry and takes it straight back to send it itself (the run ended in between) is a direct
/// send, not the queue moving on.
pub(crate) fn withdraw(store: &Store, id: &str) -> Result<QueuedMessage> {
    store.in_transaction_immediate(|| {
        store
            .db
            .prepare_cached(&format!("DELETE FROM queued_messages WHERE id=?1 RETURNING {COLUMNS}"))
            .and_then(|mut delete| delete_returning(&mut delete, id, row))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "This queued message was already sent or removed.".into())
    })
}

/// Round 22: removes an entry that left the queue for a run or on someone else's behalf (the
/// desktop's steer took it into the running turn, a shared channel stopped its assignment, an
/// agent removed it) and counts it like [`take`], so a phone's queue Undo held from before is
/// refused rather than putting an entry back into a queue that moved on. An entry already gone
/// is no error and counts nothing, as [`remove`]. The delete is one statement, so a racing
/// [`take`] and this never both count.
pub(crate) fn remove_delivered(store: &Store, id: &str) -> Result<()> {
    let session: Option<String> = store.in_transaction_immediate(|| {
        store
            .db
            .prepare_cached("DELETE FROM queued_messages WHERE id=?1 RETURNING session_id")
            .and_then(|mut delete| delete_returning(&mut delete, id, |row| row.get(0)))
            .map_err(|e| e.to_string())
    })?;
    if let Some(session) = session {
        record_deliveries(&session, 1);
    }
    Ok(())
}

fn delete_returning<T>(
    delete: &mut rusqlite::Statement<'_>,
    id: &str,
    read: impl FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Option<T>> {
    let mut rows = delete.query([id])?;
    let entry = rows.next()?.map(read).transpose()?;
    // Finish the statement and propagate any error before committing the transaction.
    while rows.next()?.is_some() {}
    Ok(entry)
}

/// How many entries each task's queue has handed out for delivery since launch. Taking queued
/// entries for delivery moves it up and [`restore`] (a failed delivery) moves it back down, so a prompt sent
/// straight to the task never does; PandaConnect's queue Undo compares it to refuse putting
/// an entry back once the queue moved on.
static DELIVERIES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, u64>>> = std::sync::LazyLock::new(Default::default);

pub(crate) fn record_deliveries(session_id: &str, change: i64) {
    // A poisoned lock still holds a usable map.
    let mut counts = DELIVERIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let count = counts.entry(session_id.to_owned()).or_default();
    *count = count.saturating_add_signed(change);
}

/// The number of entries delivered from the task's queue since launch.
#[cfg(test)]
fn deliveries(session_id: &str) -> u64 {
    DELIVERIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(session_id).copied().unwrap_or(0)
}

/// Puts a taken entry back at the front of its queue after a failed delivery, keeping
/// its id, text, attachments and creation time. The queue limit does not apply: the
/// entry already held its place.
pub(crate) fn restore(store: &Store, entry: &QueuedMessage) -> Result<QueuedMessage> {
    let restored = reinsert(store, entry)?;
    record_deliveries(&entry.session_id, -1);
    Ok(restored)
}

/// Restores a removed entry without counting a delivery reversal.
fn reinsert(store: &Store, entry: &QueuedMessage) -> Result<QueuedMessage> {
    store.session(&entry.session_id)?;
    let encoded = validate(&entry.text, &entry.attachments)?;
    store
        .db
        .prepare_cached(
            "INSERT INTO queued_messages(id,session_id,position,text,attachments,created_at,updated_at) VALUES(?1,?2,(SELECT COALESCE(MIN(position),1)-1 FROM queued_messages WHERE session_id=?2),?3,?4,?5,?6)",
        )
        .and_then(|mut insert| insert.execute(params![entry.id, entry.session_id, entry.text, encoded, entry.created_at, crate::storage::now()]))
        .map_err(|e| e.to_string())?;
    get(store, &entry.id)
}

#[tauri::command]
pub async fn queue_list(
    state: State<'_, AppState>,
    session_id: Option<String>,
) -> Result<Vec<QueuedMessage>> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    list(&store, session_id.as_deref())
}

/// The session's harness and folder when `text` types a command, for the typed-command guard.
fn guard_target(
    store: &Store,
    session_id: &str,
    text: &str,
) -> Result<Option<(String, std::path::PathBuf)>> {
    if crate::skill_manager::typed_command(text).is_none() {
        return Ok(None);
    }
    let session = store.session(session_id)?;
    let cwd = match session.worktree_path {
        Some(path) => path,
        None => store.project(&session.project_id)?.path,
    };
    Ok(Some((session.provider, cwd.into())))
}

/// Refuses a steered or queued message that types a switched-off skill, with the error a new
/// turn would get: a running agent's harness expands `/name` itself, past every other switch.
/// The switches and the installed-skill scan are read off the async runtime.
async fn refuse_switched_off_skill(state: &AppState, session_id: &str, text: &str) -> Result<()> {
    let target = guard_target(
        &*state.store.lock().map_err(|e| e.to_string())?,
        session_id,
        text,
    )?;
    let Some((provider, cwd)) = target else {
        return Ok(());
    };
    let (session_id, text) = (session_id.to_owned(), text.to_owned());
    crate::blocking(move || {
        crate::skill_manager::check_session_prompt(&session_id, &provider, &cwd, &text)
    })
    .await
}

#[tauri::command]
pub async fn queue_add(
    state: State<'_, AppState>,
    session_id: String,
    text: String,
    attachments: Option<serde_json::Value>,
) -> Result<QueuedMessage> {
    refuse_switched_off_skill(&state, &session_id, &text).await?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    add(
        &store,
        &session_id,
        &text,
        &attachments.unwrap_or_else(|| serde_json::json!([])),
    )
}

#[tauri::command]
pub async fn queue_update(
    state: State<'_, AppState>,
    id: String,
    text: String,
    attachments: Option<serde_json::Value>,
) -> Result<QueuedMessage> {
    if crate::skill_manager::typed_command(&text).is_some() {
        let session_id = get(&*state.store.lock().map_err(|e| e.to_string())?, &id)?.session_id;
        refuse_switched_off_skill(&state, &session_id, &text).await?;
    }
    let store = state.store.lock().map_err(|e| e.to_string())?;
    update(
        &store,
        &id,
        &text,
        &attachments.unwrap_or_else(|| serde_json::json!([])),
    )
}

#[tauri::command]
pub async fn queue_remove(state: State<'_, AppState>, id: String) -> Result<()> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    remove(&store, &id)
}

/// A successfully steered queue entry has already been delivered.
#[tauri::command]
pub async fn queue_take_steered(app: tauri::AppHandle, state: State<'_, AppState>, id: String) -> Result<()> {
    let session_id = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let session_id = get(&store, &id).ok().map(|entry| entry.session_id);
        remove_delivered(&store, &id)?;
        session_id
    };
    if let Some(session_id) = session_id {
        let _ = app.emit("queue-changed", serde_json::json!({ "sessionId": session_id }));
        crate::headless::queue_changed(&app, &session_id);
    }
    Ok(())
}

#[tauri::command]
pub async fn queue_reorder(state: State<'_, AppState>, session_id: String, ids: Vec<String>) -> Result<Vec<QueuedMessage>> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    reorder(&store, &session_id, &ids)
}

#[tauri::command]
pub async fn queue_take(state: State<'_, AppState>, id: String) -> Result<QueuedMessage> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    take(&store, &id)
}

#[tauri::command]
pub async fn queue_restore(state: State<'_, AppState>, entry: QueuedMessage) -> Result<QueuedMessage> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    restore(&store, &entry)
}

/// Sends a message to the running agent without stopping it: into the current turn
/// where the harness allows (`mode: "live"`), otherwise as the next turn of the same
/// run (`"next-turn"`). Returns `{"steered":true,"id","mode"}`; `steer` agent events
/// with that id report `delivered`, or `failed` if the run ends first. On an error the
/// message should stay queued.
#[tauri::command]
pub async fn steer_task(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    text: String,
) -> Result<serde_json::Value> {
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Err("Write a message to steer with.".into());
    }
    // A task on another computer steers there and saves the message in its own history.
    if let Some(reply) = crate::remote::route(
        &app,
        &state,
        &session_id,
        "task.steer",
        serde_json::json!({"text": text}),
    )
    .await?
    {
        return Ok(reply);
    }
    refuse_switched_off_skill(&state, &session_id, &text).await?;
    let reply = {
        let agents = state.agents.lock().map_err(|e| e.to_string())?;
        let agent = agents
            .get(&session_id)
            .ok_or("The agent is not running; the message stays queued.")?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let id = uuid::Uuid::new_v4().to_string();
        agent
            .send(RunInput::Steer {
                id,
                text: text.clone(),
                reply: tx,
            })
            .map_err(|_| "The agent has stopped.".to_string())?;
        rx
    };
    let reply = tokio::time::timeout(std::time::Duration::from_secs(15), reply)
        .await
        .map_err(|_| "The agent did not accept the message in time; it stays queued.".to_owned())?
        .map_err(|_| "The agent stopped before taking the message.".to_owned())??;
    // ponytail: saved on acceptance; a steer later reported `failed` stays in the transcript.
    state.store.lock().map_err(|e| e.to_string())?.message(&session_id, "user", &text)?;
    Ok(reply)
}

/// A refused steer as an agent reads it. The "stays queued" wording is the composer's, whose
/// message really does stay queued; an agent's message went nowhere, whichever host refused it.
pub(crate) fn steer_refusal(error: &str, instead: &str) -> String {
    let error = error.trim_end_matches('.');
    let reason = error.strip_suffix("; the message stays queued").or_else(|| error.strip_suffix("; it stays queued")).unwrap_or(error);
    format!("Not delivered: {reason}. {instead}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn store() -> (Store, String) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store.create_session(&project.id, "claude", "sonnet", "full").unwrap();
        (store, task.id)
    }

    fn reject_commits(store: &Store) {
        // The bundled SQLite exposes this hook without rusqlite's optional hooks feature.
        unsafe extern "C" fn reject_commit(_: *mut std::ffi::c_void) -> std::ffi::c_int {
            1
        }
        // SAFETY: The connection is live and the callback uses no context or borrowed data.
        unsafe {
            rusqlite::ffi::sqlite3_commit_hook(
                store.db.handle(),
                Some(reject_commit),
                std::ptr::null_mut(),
            );
        }
    }

    #[test]
    fn take_preserves_queue_when_row_decoding_fails() {
        let (store, task) = store();
        store.db.execute(
            "INSERT INTO queued_messages(id,session_id,text,attachments,created_at,updated_at,position)
             VALUES('bad',?1,X'deadbeef','[]',1,1,0)",
            [&task],
        ).unwrap();

        assert!(take(&store, "bad").is_err());
        let text: Vec<u8> = store.db.query_row(
            "SELECT text FROM queued_messages WHERE id='bad'",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(text, [0xde, 0xad, 0xbe, 0xef]);
    }

    #[test]
    fn rejected_take_commit_preserves_queue() {
        let (store, task) = store();
        let entry = add(&store, &task, "pending", &json!([])).unwrap();
        reject_commits(&store);
        let result = take(&store, &entry.id);
        assert_eq!(get(&store, &entry.id).unwrap(), entry);
        assert!(result.is_err(), "take must report the rejected commit");
        assert_eq!(deliveries(&task), 0, "a rejected commit cannot count as delivery");
    }

    #[test]
    fn queues_keep_order_and_survive_reorder_edit_and_take() {
        let (store, task) = store();
        let first = add(&store, &task, "first", &json!([])).unwrap();
        let second = add(&store, &task, "second", &json!([{"kind":"image","id":"abc"}])).unwrap();
        let third = add(&store, &task, "third", &json!([])).unwrap();
        assert_eq!(list(&store, Some(&task)).unwrap().iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["first", "second", "third"]);
        let order = reorder(&store, &task, &[third.id.clone(), first.id.clone(), second.id.clone()]).unwrap();
        assert_eq!(order.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["third", "first", "second"]);
        assert!(reorder(&store, &task, std::slice::from_ref(&first.id)).is_err(), "a partial order is refused");
        let edited = update(&store, &second.id, "second, edited", &json!([])).unwrap();
        assert_eq!(edited.attachments, json!([]));
        let taken = take(&store, &third.id).unwrap();
        assert_eq!(taken.text, "third");
        assert!(take(&store, &third.id).is_err(), "an entry is delivered once");
        assert_eq!(list(&store, None).unwrap().len(), 2);
        // A new message goes to the end even after reordering.
        assert_eq!(add(&store, &task, "fourth", &json!([])).unwrap().position, 3);
    }

    #[test]
    fn rejected_delivery_commit_preserves_queue_and_delivery_count() {
        let (store, task) = store();
        let entry = add(&store, &task, "pending", &json!([])).unwrap();
        reject_commits(&store);
        assert!(remove_delivered(&store, &entry.id).is_err());
        assert_eq!(get(&store, &entry.id).unwrap(), entry);
        assert_eq!(deliveries(&task), 0);
    }

    #[test]
    fn only_real_deliveries_are_counted() {
        let (store, task) = store();
        let first = add(&store, &task, "first", &json!([])).unwrap();
        let withdrawn = withdraw(&store, &first.id).unwrap();
        assert_eq!(deliveries(&task), 0);
        reinsert(&store, &withdrawn).unwrap();
        let taken = take(&store, &first.id).unwrap();
        assert_eq!(deliveries(&task), 1);
        assert!(take(&store, &first.id).is_err());
        assert_eq!(deliveries(&task), 1);
        restore(&store, &taken).unwrap();
        assert_eq!(deliveries(&task), 0);
        assert!(restore(&store, &taken).is_err());
        assert_eq!(deliveries(&task), 0);
        remove_delivered(&store, &first.id).unwrap();
        remove_delivered(&store, &first.id).unwrap();
        assert_eq!(deliveries(&task), 1);
        let discarded = add(&store, &task, "discard", &json!([])).unwrap();
        remove(&store, &discarded.id).unwrap();
        assert_eq!(deliveries(&task), 1);
    }

    #[test]
    fn a_failed_delivery_restores_the_entry_to_the_front() {
        let (store, task) = store();
        let first = add(&store, &task, "first", &json!([{"kind":"image","id":"abc"}])).unwrap();
        add(&store, &task, "second", &json!([])).unwrap();
        let taken = take(&store, &first.id).unwrap();
        add(&store, &task, "third", &json!([])).unwrap();
        let restored = restore(&store, &taken).unwrap();
        assert_eq!((restored.id.as_str(), restored.attachments.clone(), restored.created_at), (first.id.as_str(), json!([{"kind":"image","id":"abc"}]), first.created_at));
        assert_eq!(list(&store, Some(&task)).unwrap().iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["first", "second", "third"]);
        assert!(restore(&store, &restored).is_err(), "an entry still queued is not duplicated");
        // After a reorder it still lands first, and new messages still go last.
        let taken = take(&store, &first.id).unwrap();
        let ids: Vec<String> = list(&store, Some(&task)).unwrap().into_iter().rev().map(|e| e.id).collect();
        reorder(&store, &task, &ids).unwrap();
        restore(&store, &taken).unwrap();
        assert_eq!(list(&store, Some(&task)).unwrap().iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["first", "third", "second"]);
        assert_eq!(add(&store, &task, "fourth", &json!([])).unwrap().position, 2);
    }

    #[test]
    fn steered_and_queued_messages_refuse_a_typed_switched_off_skill_on_claude_and_acp() {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let folder = std::env::temp_dir();
        let project = store.add_project(&folder).unwrap();
        for provider in ["claude", "kimi"] {
            let task = store
                .create_session(&project.id, provider, "default", "ask")
                .unwrap();
            // Plain text never reaches the switches.
            assert_eq!(
                guard_target(&store, &task.id, "deploy it please").unwrap(),
                None
            );
            let (harness, cwd) = guard_target(&store, &task.id, "/deploy staging")
                .unwrap()
                .unwrap();
            assert_eq!(
                (harness.as_str(), cwd.as_path()),
                (provider, Path::new(&project.path))
            );
            let check = |text: &str| {
                crate::skill_manager::check_session_prompt_with(
                    &harness,
                    text,
                    || std::collections::BTreeSet::from(["deploy".into()]),
                    || std::collections::BTreeSet::from(["deploy".into()]),
                )
            };
            assert_eq!(
                check("/deploy staging").unwrap_err(),
                format!(
                    "deploy is switched off in {}.",
                    crate::skill_manager::SKILLS_SETTINGS
                ),
                "{provider}"
            );
            assert!(check("/other").is_ok(), "{provider}");
        }
        assert!(guard_target(&store, "missing", "/deploy").is_err());
    }

    #[test]
    fn queues_validate_input_and_follow_their_task() {
        let (store, task) = store();
        assert!(add(&store, &task, "   ", &json!([])).is_err());
        assert!(add(&store, &task, "", &json!({"not":"a list"})).is_err());
        assert!(add(&store, &task, &"x".repeat(crate::MESSAGE_LIMIT + 1), &json!([])).is_err());
        assert!(add(&store, "missing", "hello", &json!([])).is_err());
        assert!(add(&store, &task, "", &json!([{"kind":"document"}])).is_ok(), "an attachment alone can be queued");
        for i in 1..MAX_PER_TASK {
            add(&store, &task, &format!("m{i}"), &json!([])).unwrap();
        }
        assert!(add(&store, &task, "one too many", &json!([])).is_err());
        store.db.execute("DELETE FROM sessions WHERE id=?1", [&task]).unwrap();
        assert!(list(&store, None).unwrap().is_empty(), "deleting a task removes its queue");
    }

    fn texts(store: &Store, task: &str) -> Vec<String> {
        list(store, Some(task)).unwrap().into_iter().map(|entry| entry.text).collect()
    }

    /// Three queued entries, `first`, `second` and `third`, by id.
    fn three_queued(store: &Store, task: &str) -> [String; 3] {
        ["first", "second", "third"].map(|text| add(store, task, text, &json!([])).unwrap().id)
    }

    #[test]
    fn reorder_nests_as_a_savepoint_in_an_open_transaction() {
        let (store, task) = store();
        let [first, second, third] = three_queued(&store, &task);
        store.db.execute_batch("BEGIN").unwrap();
        store.db.execute("UPDATE sessions SET title='Outer write' WHERE id=?1", [&task]).unwrap();
        // The second position update fails after the first already ran.
        store.db.execute_batch(
            "CREATE TEMP TRIGGER fail_reorder BEFORE UPDATE OF position ON main.queued_messages WHEN NEW.position=1
             BEGIN SELECT RAISE(ABORT,'injected failure'); END;",
        ).unwrap();
        let order = [third.clone(), first.clone(), second.clone()];
        let error = reorder(&store, &task, &order).unwrap_err();
        assert!(error.contains("injected failure"), "{error}");
        assert!(!store.db.is_autocommit(), "only the savepoint rolled back; the caller's transaction is open");
        assert_eq!(texts(&store, &task), ["first", "second", "third"], "the first update was rolled back with its savepoint");

        store.db.execute_batch("DROP TRIGGER temp.fail_reorder").unwrap();
        reorder(&store, &task, &order).unwrap();
        assert!(!store.db.is_autocommit(), "a nested success leaves the caller to commit");
        store.db.execute_batch("COMMIT").unwrap();
        assert_eq!(texts(&store, &task), ["third", "first", "second"]);
        let title: String = store.db.query_row("SELECT title FROM sessions WHERE id=?1", [&task], |row| row.get(0)).unwrap();
        assert_eq!(title, "Outer write", "the caller's earlier write survived the failed savepoint");
    }

    /// A file store with one task, in a directory removed when dropped.
    struct FileStore {
        store: Store,
        task: String,
        path: std::path::PathBuf,
    }

    impl Drop for FileStore {
        fn drop(&mut self) {
            if let Some(directory) = self.path.parent() {
                let _ = std::fs::remove_dir_all(directory);
            }
        }
    }

    fn file_store(tag: &str) -> FileStore {
        let directory = std::env::temp_dir().join(format!("pandacode-{tag}-{}", crate::storage::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("store.db");
        let store = Store::open(&path).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let task = store.create_session(&project.id, "claude", "sonnet", "full").unwrap().id;
        FileStore { store, task, path }
    }

    #[test]
    fn reorder_under_another_writer_fails_busy_without_writing() {
        let fixture = file_store("reorder-busy");
        let (store, task) = (&fixture.store, fixture.task.as_str());
        let [first, second, third] = three_queued(store, task);
        store.db.busy_timeout(std::time::Duration::from_millis(50)).unwrap();
        let writer = rusqlite::Connection::open(&fixture.path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();

        let started = std::time::Instant::now();
        let error = reorder(store, task, &[third, first, second]).unwrap_err();
        assert!(error.contains("locked") || error.contains("busy"), "{error}");
        assert!(started.elapsed() >= std::time::Duration::from_millis(40), "it waited for the busy timeout");
        assert!(store.db.is_autocommit(), "the failed BEGIN IMMEDIATE left no transaction open");
        writer.execute_batch("ROLLBACK").unwrap();
        assert_eq!(texts(store, task), ["first", "second", "third"], "nothing was written");
    }

    #[test]
    fn reorder_waits_for_another_writer_then_reads_its_commit() {
        let mut fixture = file_store("reorder-wait");
        let (store, task) = (&mut fixture.store, fixture.task.as_str());
        let [first, second, third] = three_queued(store, task);
        // The competing transaction commits only when this connection requests its write lock.
        let writer = rusqlite::Connection::open(&fixture.path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        writer.execute("UPDATE sessions SET title='Writer' WHERE id=?1", [task]).unwrap();
        store.commit_writer_on_busy(writer);

        let order = reorder(store, task, &[third, first, second]).expect("it waits for the lock instead of failing");
        assert_eq!(order.iter().map(|entry| entry.text.as_str()).collect::<Vec<_>>(), ["third", "first", "second"]);
        let title: String = store.db.query_row("SELECT title FROM sessions WHERE id=?1", [task], |row| row.get(0)).unwrap();
        assert_eq!(title, "Writer");
    }
}
