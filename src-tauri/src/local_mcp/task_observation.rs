//! Read bounded results only from a task owned by the authenticated MCP client.
//! The cursor is the durable message ID, not an offset into a moving transcript.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

const PREVIEW_BYTES: usize = 2048;
const MAX_PAGE: usize = 4;
const MAX_MESSAGE_BYTES: usize = 64 * 1024;

pub(super) fn owned_project(db: &Connection, client_id: &str, task_id: &str) -> Result<String, String> {
    super::authorization::authorize(db, client_id, "read", None, false)?;
    let project: Option<String> = db.query_row(
        "SELECT s.project_id FROM sessions s JOIN local_mcp_tasks t ON t.session_id=s.id
         WHERE s.id=?1 AND t.client_id=?2",
        params![task_id, client_id], |row| row.get(0),
    ).optional().map_err(|error| error.to_string())?;
    let project = project.ok_or("task_not_owned: results are available only for tasks created by this client.")?;
    super::authorization::authorize(db, client_id, "read", Some(&project), false)?;
    Ok(project)
}

fn parse_cursor(cursor: Option<&str>) -> Result<(i64, Option<usize>), String> {
    let Some(cursor) = cursor else { return Ok((0, None)); };
    let (id, offset) = match cursor.split_once(':') {
        Some((id, offset)) => (id, Some(offset)),
        None => (cursor, None),
    };
    let id = id.parse::<i64>().ok().filter(|id| *id >= 0)
        .ok_or("invalid_cursor: expected a nonnegative message ID.")?;
    let offset = offset.map(|offset| {
        offset.parse::<usize>().ok().filter(|n| *n > 0 && id > 0 && *n <= MAX_MESSAGE_BYTES * 3)
            .ok_or("invalid_cursor: invalid message continuation offset.")
    }).transpose()?;
    Ok((id, offset))
}

pub(super) fn results(db: &Connection, client_id: &str, args: &Value) -> Result<Value, String> {
    let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?;
    let project = owned_project(db, client_id, task_id)?;
    let worker_id = args.get("worker_id").and_then(Value::as_str);
    let session_id = if let Some(worker_id) = worker_id {
        db.query_row(
            "SELECT w.session_id FROM architect_workers w JOIN sessions s ON s.id=w.session_id
             WHERE w.parent_session_id=?1 AND w.worker_id=?2 AND s.project_id=?3",
            params![task_id, worker_id, project], |row| row.get::<_, String>(0),
        ).optional().map_err(|error| error.to_string())?
            .ok_or("task_not_owned: the worker does not belong to this task.")?
    } else {
        task_id.to_owned()
    };
    let (after, within) = parse_cursor(args.get("cursor").and_then(Value::as_str))?;
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(MAX_PAGE as u64);
    if !(1..=MAX_PAGE as u64).contains(&limit) {
        return Err("invalid_arguments: result limit must be between one and four.".into());
    }
    // Never split a secret before redaction. Oversized messages are explicitly
    // withheld rather than returning unsafe, independently redacted raw chunks.
    let mut statement = db.prepare(
        "SELECT id,CASE WHEN length(CAST(content AS BLOB))<=?3 THEN content ELSE NULL END,created_at
         FROM messages WHERE session_id=?1 AND role='assistant'
         AND (id>?2 OR (?5 AND id=?2)) ORDER BY id LIMIT ?4"
    ).map_err(|error| error.to_string())?;
    let rows = statement.query_map(params![session_id, after, MAX_MESSAGE_BYTES as i64, limit as i64 + 1, within.is_some()], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, i64>(2)?))
    }).map_err(|error| error.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())?;
    if within.is_some() && rows.first().map(|row| row.0) != Some(after) {
        return Err("invalid_cursor: continuation does not belong to this result stream.".into());
    }
    let mut has_more = rows.len() > limit as usize;
    let mut last = after.to_string();
    let mut items = Vec::new();
    for (id, content, created_at) in rows.into_iter().take(limit as usize) {
        let offset = if id == after { within.unwrap_or(0) } else { 0 };
        last = id.to_string();
        let Some(content) = content else {
            if offset != 0 { return Err("invalid_cursor: message is unavailable for continuation.".into()); }
            items.push(json!({"messageId":id.to_string(),"createdAt":created_at,
                "content":"","truncated":true,"messageComplete":false,"reason":"message_size_limit"}));
            continue;
        };
        let sanitized = super::protocol::redacted_text(&content, usize::MAX);
        if offset > sanitized.len() || !sanitized.is_char_boundary(offset)
            || (offset != 0 && offset == sanitized.len()) {
            return Err("invalid_cursor: continuation is outside the redacted message.".into());
        }
        let mut end = (offset + PREVIEW_BYTES).min(sanitized.len());
        while !sanitized.is_char_boundary(end) { end -= 1; }
        let complete = end == sanitized.len();
        items.push(json!({"messageId":id.to_string(),"createdAt":created_at,
            "content":&sanitized[offset..end],"offset":offset,"truncated":offset!=0 || !complete,
            "messageComplete":complete}));
        if !complete {
            last = format!("{id}:{end}");
            has_more = true;
            break;
        }
    }
    Ok(json!({"taskId":task_id,"workerId":worker_id,"items":items,"hasMore":has_more,
        "nextCursor":has_more.then(|| last.clone()),"afterCursor":last}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;

    #[test]
    fn results_are_owned_paged_redacted_and_bounded() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (first, _) = super::super::pairing::store::issue_pending(&mut store.db, "First", 1).unwrap();
        let (second, _) = super::super::pairing::store::issue_pending(&mut store.db, "Second", 2).unwrap();
        let db = &store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')", []).unwrap();
        for client in [&first, &second] {
            db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1", [client]).unwrap();
            db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')", [client]).unwrap();
        }
        let task = store.create_session("p","codex","model","ask").unwrap();
        db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)", params![task.id, first]).unwrap();
        store.message(&task.id, "user", "private user prompt").unwrap();
        store.message(&task.id, "assistant", "password: secret-value first").unwrap();
        store.message(&task.id, "tool", "private tool output").unwrap();
        store.message(&task.id, "assistant", &"é".repeat(3000)).unwrap();
        let args = json!({"task_id":task.id,"limit":1});
        assert!(results(db, &second, &args).is_err_and(|e| e.starts_with("task_not_owned:")));
        let page = results(db, &first, &args).unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["content"], "password: [redacted] first");
        assert_eq!(page["hasMore"], true);
        let next = results(db, &first, &json!({"task_id":task.id,"cursor":page["nextCursor"]})).unwrap();
        assert_eq!(next["items"].as_array().unwrap().len(), 1);
        assert_eq!(next["items"][0]["truncated"], true);
        assert_eq!(next["items"][0]["content"].as_str().unwrap().len(), PREVIEW_BYTES);
        assert_eq!(next["hasMore"], true);
        let mut cursor = next["nextCursor"].clone();
        let mut joined = next["items"][0]["content"].as_str().unwrap().to_owned();
        while !cursor.is_null() {
            let part = results(db, &first, &json!({"task_id":task.id,"cursor":cursor})).unwrap();
            for item in part["items"].as_array().unwrap() {
                joined.push_str(item["content"].as_str().unwrap());
            }
            cursor = part["nextCursor"].clone();
        }
        assert_eq!(joined, "é".repeat(3000));
        let worker = store.create_session("p","codex","model","ask").unwrap();
        db.execute("INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'worker-one',?2)", params![task.id, worker.id]).unwrap();
        store.message(&worker.id, "assistant", &format!("{}password: hidden-across-page suffix", "x".repeat(PREVIEW_BYTES - 4))).unwrap();
        let a = results(db, &first, &json!({"task_id":task.id,"worker_id":"worker-one"})).unwrap();
        let b = results(db, &first, &json!({"task_id":task.id,"worker_id":"worker-one","cursor":a["nextCursor"]})).unwrap();
        let sanitized = format!("{}{}", a["items"][0]["content"].as_str().unwrap(), b["items"][0]["content"].as_str().unwrap());
        assert!(sanitized.ends_with("password: [redacted] suffix"));
        assert!(!sanitized.contains("hidden-across-page"));
        assert!(results(db, &first, &json!({"task_id":task.id,"worker_id":"not-a-worker"})).is_err());
        assert!(results(db, &second, &json!({"task_id":task.id,"worker_id":"worker-one"})).is_err());
        assert!(results(db, &first, &json!({"task_id":task.id,"cursor":a["nextCursor"]})).is_err());
        store.message(&task.id, "assistant", &"x".repeat(MAX_MESSAGE_BYTES + 1)).unwrap();
        let oversized = results(db, &first, &json!({"task_id":task.id,"cursor":next["items"][0]["messageId"]})).unwrap();
        assert_eq!(oversized["items"][0]["reason"], "message_size_limit");
        assert_eq!(oversized["items"][0]["content"], "");
        assert_eq!(oversized["hasMore"], false);
        assert!(results(db, &first, &json!({"task_id":task.id,"cursor":"-1"})).is_err());
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1", [&first]).unwrap();
        assert!(results(db, &first, &args).is_err());
    }
}

#[cfg(all(not(test), target_os = "windows"))]
pub(super) fn workers(store: &crate::storage::Store, client_id: &str, args: &Value) -> Result<Value, String> {
    let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?;
    let project = owned_project(&store.db, client_id, task_id)?;
    let team = crate::architect::load(store,task_id)?.ok_or("task_not_pending: task has no configured Team.")?;
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(10) as usize;
    if !(1..=10).contains(&limit) || offset>10000 {
        return Err("invalid_arguments: invalid worker page.".into());
    }
    let mut items = Vec::new();
    for worker in team.workers.iter().skip(offset).take(limit) {
        let session = store.session(&worker.session_id)?;
        if session.project_id != project { return Err("project_not_granted: worker project differs from its task.".into()); }
        items.push(json!({"workerId":worker.id,"profileId":worker.profile_id,
            "status":worker.status,"attempt":worker.attempt,"parentWorker":worker.parent_worker,
            "abandoned":worker.abandoned,"readOnly":worker.read_only,
            "configuration":{"provider":session.provider,"model":session.model,
                "reasoningEffort":session.reasoning_effort,"mode":session.mode,"source":"native_saved_settings"},
            "launchEvidence":false}));
    }
    let next = offset + items.len();
    Ok(json!({"taskId":task_id,"generation":team.generation,"revision":team.dispatch_revision,
        "teamStatus":team.status,"items":items,"hasMore":next<team.workers.len(),
        "nextOffset":(next<team.workers.len()).then_some(next)}))
}
