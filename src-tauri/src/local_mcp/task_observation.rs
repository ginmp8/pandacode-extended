//! Read bounded results only from a task owned by the authenticated MCP client.
//! The cursor is the durable message ID, not an offset into a moving transcript.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

const PREVIEW_BYTES: usize = 2048;
const MAX_PAGE: usize = 4;

pub(super) fn results(db: &Connection, client_id: &str, args: &Value) -> Result<Value, String> {
    let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?;
    super::authorization::authorize(db, client_id, "read", None, false)?;
    let project: Option<String> = db.query_row(
        "SELECT s.project_id FROM sessions s JOIN local_mcp_tasks t ON t.session_id=s.id
         WHERE s.id=?1 AND t.client_id=?2",
        params![task_id, client_id], |row| row.get(0),
    ).optional().map_err(|error| error.to_string())?;
    let project = project.ok_or("task_not_owned: results are available only for tasks created by this client.")?;
    super::authorization::authorize(db, client_id, "read", Some(&project), false)?;
    let after = match args.get("cursor").and_then(Value::as_str) {
        Some(cursor) => cursor.parse::<i64>().ok().filter(|id| *id >= 0)
            .ok_or("invalid_cursor: expected a nonnegative message ID.")?,
        None => 0,
    };
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(MAX_PAGE as u64);
    if !(1..=MAX_PAGE as u64).contains(&limit) {
        return Err("invalid_arguments: result limit must be between one and four.".into());
    }
    let mut statement = db.prepare(
        "SELECT id,substr(CAST(content AS BLOB),1,?3),length(CAST(content AS BLOB)),created_at
         FROM messages WHERE session_id=?1 AND role='assistant' AND id>?2 ORDER BY id LIMIT ?4"
    ).map_err(|error| error.to_string())?;
    let rows = statement.query_map(params![task_id, after, PREVIEW_BYTES as i64 + 3, limit as i64 + 1], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?, row.get::<_, i64>(2)?, row.get::<_, i64>(3)?))
    }).map_err(|error| error.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())?;
    let has_more = rows.len() > limit as usize;
    let mut last = after;
    let mut items = Vec::new();
    for (id, bytes, length, created_at) in rows.into_iter().take(limit as usize) {
        last = id;
        let content = String::from_utf8_lossy(&bytes);
        let mut end = PREVIEW_BYTES.min(content.len());
        while !content.is_char_boundary(end) { end -= 1; }
        let preview = super::protocol::redacted_text(&content[..end], PREVIEW_BYTES);
        items.push(json!({"messageId":id.to_string(),"createdAt":created_at,
            "content":preview,"truncated":length>PREVIEW_BYTES as i64}));
    }
    Ok(json!({"taskId":task_id,"items":items,"hasMore":has_more,
        "nextCursor":has_more.then(|| last.to_string()),"afterCursor":last.to_string()}))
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
        assert_eq!(next["hasMore"], false);
        assert!(results(db, &first, &json!({"task_id":task.id,"cursor":"-1"})).is_err());
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1", [&first]).unwrap();
        assert!(results(db, &first, &args).is_err());
    }
}
