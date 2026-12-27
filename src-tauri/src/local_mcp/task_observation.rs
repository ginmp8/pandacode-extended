//! Read bounded results only from a task owned by the authenticated MCP client.
//! The cursor is the durable message ID, not an offset into a moving transcript.
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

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

/// Apply a stable, bounded project page after native client-scope filtering.
/// IDs, unlike display names or offsets, remain stable when another project is added.
pub(super) fn projects_page(mut projects: Vec<(String, String)>, args: &Value) -> Result<Value, String> {
    let after = args["cursor"].as_str().unwrap_or_default();
    let limit = args["limit"].as_u64().unwrap_or(20) as usize;
    if !(1..=20).contains(&limit) || after.len()>128 || after.contains('\0') {
        return Err("invalid_arguments: invalid project page.".into());
    }
    projects.sort_by(|a,b|a.0.cmp(&b.0));
    let rows = projects.into_iter().filter(|(id,_)| id.as_str()>after)
        .take(limit+1).collect::<Vec<_>>();
    let has_more = rows.len()>limit;
    let next = if has_more { rows.get(limit-1).map(|row|row.0.clone()) } else { None };
    let projects = rows.into_iter().take(limit).map(|(id,name)| {
        let preview = super::protocol::redacted_text(&name,256);
        json!({"projectId":id,"name":preview,"namePreview":preview!=name})
    }).collect::<Vec<_>>();
    Ok(json!({"projects":projects,"hasMore":has_more,"nextCursor":next}))
}

/// New task pages use immutable creation time and the task ID as a tie-breaker.
/// Existing numeric cursors retain the pre-v5 offset ordering; a fresh listing
/// adopts the stable cursor. This is a live listing, not a frozen snapshot.
pub(super) fn tasks_page(db: &Connection, client: &str, args: &Value) -> Result<Value, String> {
    super::protocol::validate_arguments("list_tasks", args)?;
    let project = args["project_id"].as_str().expect("schema requires project_id");
    super::authorization::authorize(db, client, "read", Some(project), false)?;
    let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)", [project], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !exists { return Err("project_not_found: project is not registered.".into()); }
    let limit = args["limit"].as_u64().unwrap_or(20).min(20) as usize;
    let cursor = args["cursor"].as_str().unwrap_or_default();
    let (legacy_offset, created, after_id) = if cursor.is_empty() {
        (None, None, String::new())
    } else if let Some(encoded) = cursor.strip_prefix("v1:") {
        let (cursor_project, created, id): (String, i64, String) =
            serde_json::from_str(encoded).map_err(|_| "invalid_cursor: malformed task continuation.")?;
        if cursor_project != project || id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return Err("invalid_cursor: continuation does not match the project or task identity.".into());
        }
        (None, Some(created), id)
    } else {
        let offset = cursor.parse::<u32>().ok().filter(|n| *n <= 10_000)
            .ok_or("invalid_cursor: expected a returned task continuation or legacy numeric offset under 10000.")?;
        (Some(offset), None, String::new())
    };
    fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, i64, Value)> {
        let id = row.get::<_, String>(0)?;
        let title = row.get::<_, String>(1)?;
        let preview = super::protocol::redacted_text(&title, 256);
        let item = json!({"taskId":id,"title":preview,"titlePreview":preview!=title,
            "status":row.get::<_,String>(2)?,"stage":row.get::<_,String>(3)?,"updatedAt":row.get::<_,i64>(4)?});
        Ok((id, row.get(5)?, item))
    }
    let sql = if legacy_offset.is_some() {
        "SELECT id,title,status,task_stage,updated_at,created_at FROM sessions WHERE project_id=?1 AND archived=0 AND draft=0 AND id NOT IN (SELECT session_id FROM architect_workers) ORDER BY updated_at DESC,id DESC LIMIT ?2 OFFSET ?3"
    } else {
        "SELECT id,title,status,task_stage,updated_at,created_at FROM sessions
         WHERE project_id=?1 AND archived=0 AND draft=0 AND id NOT IN (SELECT session_id FROM architect_workers)
           AND (?2 IS NULL OR created_at < ?2 OR (created_at = ?2 AND id < ?3))
         ORDER BY created_at DESC,id DESC LIMIT ?4"
    };
    let mut statement = db.prepare(sql).map_err(|e| e.to_string())?;
    let rows = if let Some(offset) = legacy_offset {
        statement.query_map(params![project, limit as i64 + 1, offset], row)
    } else {
        statement.query_map(params![project, created, after_id, limit as i64 + 1], row)
    }.map_err(|e| e.to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?;
    let has_more = rows.len() > limit;
    let next_cursor = if has_more {
        if let Some(offset) = legacy_offset {
            Some((offset + limit as u32).to_string())
        } else {
            let (id, created, _) = &rows[limit - 1];
            Some(format!("v1:{}", serde_json::to_string(&(project, created, id)).map_err(|e| e.to_string())?))
        }
    } else { None };
    let items = rows.into_iter().take(limit).map(|r| r.2).collect::<Vec<_>>();
    Ok(json!({"items":items,"nextCursor":next_cursor,"pageLimit":limit,"hasMore":has_more,
        "paginationOrder":if legacy_offset.is_some() {"updated_at_offset_legacy"} else {"created_at_desc"}}))
}

/// List persisted associations, not arbitrary Git worktrees or raw paths.
pub(super) fn project_worktrees(db: &Connection, client: &str, args: &Value) -> Result<Value, String> {
    let project = args["project_id"].as_str().ok_or("invalid_arguments: project_id required.")?;
    super::authorization::authorize(db, client, "read", Some(project), false)?;
    let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)", [project], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !exists { return Err("project_not_found: project is not registered.".into()); }
    let cursor = args["cursor"].as_str().unwrap_or_default();
    let limit = args["limit"].as_u64().unwrap_or(10);
    if !(1..=10).contains(&limit) { return Err("invalid_arguments: invalid worktree page size.".into()); }
    let after = if cursor.is_empty() {
        String::new()
    } else if let Some(token) = cursor.strip_prefix("v1:") {
        let (id, digest) = token.rsplit_once(':').ok_or("invalid_cursor: malformed worktree continuation.")?;
        if id.is_empty() || id.len()>128 || id.chars().any(char::is_control)
            || digest.len()!=16 || !digest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || worktree_cursor(client,project,id)!=cursor {
            return Err("invalid_cursor: continuation does not match this client and project.".into());
        }
        id.to_string()
    } else {
        if cursor.split_once(':').and_then(|(prefix,_)| prefix.strip_prefix('v'))
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())) {
            return Err("invalid_cursor: unsupported worktree cursor version.".into());
        }
        if cursor.len()>128 || cursor.chars().any(char::is_control) {
            return Err("invalid_cursor: invalid legacy task ID continuation.".into());
        }
        cursor.to_string()
    };
    let mut stmt = db.prepare(
        "SELECT s.id,s.worktree_branch,s.status,s.archived
         FROM sessions s JOIN local_mcp_tasks t ON t.session_id=s.id
         WHERE t.client_id=?1 AND t.project_id=?2 AND s.project_id=?2
           AND s.id>?3 AND s.worktree_path IS NOT NULL AND s.draft=0
           AND s.remote_device IS NULL AND s.cloud IS NULL
         ORDER BY s.id LIMIT ?4").map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![client,project,after,limit as i64+1], |r| {
        let id = r.get::<_,String>(0)?;
        let branch = r.get::<_,Option<String>>(1)?;
        Ok((id.clone(),json!({"taskId":id,"branch":branch.as_deref().map(|b|super::protocol::redacted_text(b,512)),
            "status":r.get::<_,String>(2)?,"archived":r.get::<_,bool>(3)?})))
    }).map_err(|e| e.to_string())?.collect::<std::result::Result<Vec<_>,_>>().map_err(|e| e.to_string())?;
    let has_more = rows.len()>limit as usize;
    let last = rows.iter().take(limit as usize).next_back().map(|r|r.0.clone());
    let items = rows.into_iter().take(limit as usize).map(|r|r.1).collect::<Vec<_>>();
    Ok(json!({"projectId":project,"items":items,"hasMore":has_more,
        "nextCursor":if has_more { last.map(|id|worktree_cursor(client,project,&id)) } else { None },
        "source":"registered_owned_task_associations","filesystemVerified":false}))
}

fn worktree_cursor(client: &str, project: &str, task: &str) -> String {
    let fields = ["list_project_worktrees", client, project, task];
    let binding = fields.iter().map(|field|format!("{}:{field}",field.len())).collect::<String>();
    // This binds continuation to its selector; it grants no access by itself.
    let digest = format!("{:x}",Sha256::digest(binding.as_bytes()));
    format!("v1:{task}:{}",&digest[..16])
}

pub(super) fn branches_page(branches: crate::workspace::BranchList, project: &str, offset: usize, limit: usize) -> Value {
    let total=branches.branches.len();
    let items=branches.branches.iter().skip(offset).take(limit).map(|branch| {
        let safe=super::protocol::redacted_text(branch,512);
        json!({"branch":safe,"exact":safe==*branch})
    }).collect::<Vec<_>>();
    let next=offset.saturating_add(items.len());
    json!({"projectId":project,"currentBranch":super::protocol::redacted_text(&branches.current,512),
        "defaultBranch":super::protocol::redacted_text(&branches.default_branch,512),
        "items":items,"nextOffset":(next<total).then_some(next),
        "nativeCatalogLimit":200,"catalogMayBeIncomplete":total>=200,
        "source":"native_local_branch_catalog"})
}

fn result_cursor(
    client: &str,
    task: &str,
    run: Option<&str>,
    worker: Option<&str>,
    id: i64,
    offset: Option<usize>,
) -> String {
    let position = format!("{id}:{}", offset.unwrap_or(0));
    let fields = [
        "get_task_results",
        client,
        task,
        run.unwrap_or(""),
        worker.unwrap_or(""),
        position.as_str(),
    ];
    let binding = fields
        .iter()
        .map(|field| format!("{}:{field}", field.len()))
        .collect::<String>();
    let digest = format!("{:x}", Sha256::digest(binding.as_bytes()));
    format!("v1:{id}:{}:{}", offset.unwrap_or(0), &digest[..16])
}

fn parse_result_cursor(
    cursor: Option<&str>,
    client: &str,
    task: &str,
    run: Option<&str>,
    worker: Option<&str>,
) -> Result<(i64, Option<usize>), String> {
    let Some(cursor) = cursor else {
        return Ok((0, None));
    };
    if let Some(encoded) = cursor.strip_prefix("v1:") {
        let mut parts = encoded.split(':');
        let id = parts
            .next()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|v| *v >= 0)
            .ok_or("invalid_cursor: malformed result continuation.")?;
        let raw_offset = parts
            .next()
            .ok_or("invalid_cursor: malformed result continuation.")?;
        let offset = raw_offset
            .parse::<usize>()
            .ok()
            .filter(|n| *n <= MAX_MESSAGE_BYTES * 3)
            .ok_or("invalid_cursor: malformed result continuation.")?;
        if offset > 0 && id == 0 {
            return Err("invalid_cursor: malformed result continuation.".into());
        }
        let digest = parts
            .next()
            .ok_or("invalid_cursor: malformed result continuation.")?;
        if parts.next().is_some()
            || digest.len() != 16
            || !digest.bytes().all(|b| b.is_ascii_hexdigit())
            || result_cursor(
                client,
                task,
                run,
                worker,
                id,
                (offset != 0).then_some(offset),
            ) != cursor
        {
            return Err("invalid_cursor: continuation does not match this result stream.".into());
        }
        return Ok((id, (offset != 0).then_some(offset)));
    }
    // Earlier clients sent raw message IDs or message:byte-offset pairs.
    let (id, offset) = match cursor.split_once(':') {
        Some((id, offset)) => (id, Some(offset)),
        None => (cursor, None),
    };
    let id = id
        .parse::<i64>()
        .ok()
        .filter(|id| *id >= 0)
        .ok_or("invalid_cursor: expected a nonnegative message ID.")?;
    let offset = offset
        .map(|offset| {
            offset
                .parse::<usize>()
                .ok()
                .filter(|n| *n > 0 && id > 0 && *n <= MAX_MESSAGE_BYTES * 3)
                .ok_or("invalid_cursor: invalid message continuation offset.")
        })
        .transpose()?;
    Ok((id, offset))
}

pub(super) fn results(db: &Connection, client_id: &str, args: &Value) -> Result<Value, String> {
    let task_id = args["task_id"]
        .as_str()
        .ok_or("invalid_arguments: task_id is required.")?;
    let project = owned_project(db, client_id, task_id)?;
    let worker_id = args.get("worker_id").and_then(Value::as_str);
    let session_id = if let Some(worker_id) = worker_id {
        db.query_row(
            "SELECT w.session_id FROM architect_workers w JOIN sessions s ON s.id=w.session_id
             WHERE w.parent_session_id=?1 AND w.worker_id=?2 AND s.project_id=?3",
            params![task_id, worker_id, project],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| error.to_string())?
        .ok_or("task_not_owned: the worker does not belong to this task.")?
    } else {
        task_id.to_owned()
    };
    let run_id = args
        .get("run_id")
        .map(|v| {
            v.as_str()
                .filter(|id| !id.is_empty() && id.len() <= 128)
                .ok_or("invalid_arguments: invalid run ID.")
        })
        .transpose()?;
    if let Some(run) = run_id {
        let owned: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM local_mcp_runs
            WHERE task_id=?1 AND session_id=?2 AND worker_id IS ?3 AND run_id=?4)",
                params![task_id, session_id, worker_id, run],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !owned {
            return Err("task_not_owned: run does not belong to this result stream.".into());
        }
    }
    let (after, within) = parse_result_cursor(
        args.get("cursor").and_then(Value::as_str),
        client_id,
        task_id,
        run_id,
        worker_id,
    )?;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(MAX_PAGE as u64);
    if !(1..=MAX_PAGE as u64).contains(&limit) {
        return Err("invalid_arguments: result limit must be between one and four.".into());
    }
    // Never split a secret before redaction. Oversized messages are explicitly
    // withheld rather than returning unsafe, independently redacted raw chunks.
    let mut statement = db.prepare(
        "SELECT id,CASE WHEN length(CAST(content AS BLOB))<=?3 THEN content ELSE NULL END,created_at
         FROM messages WHERE session_id=?1 AND role='assistant'
         AND (?6 IS NULL OR id IN (SELECT message_id FROM local_mcp_run_results WHERE run_id=?6))
         AND (id>?2 OR (?5 AND id=?2)) ORDER BY id LIMIT ?4"
    ).map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(
            params![
                session_id,
                after,
                MAX_MESSAGE_BYTES as i64,
                limit as i64 + 1,
                within.is_some(),
                run_id
            ],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    if within.is_some() && rows.first().map(|row| row.0) != Some(after) {
        return Err("invalid_cursor: continuation does not belong to this result stream.".into());
    }
    let mut has_more = rows.len() > limit as usize;
    let mut last = result_cursor(client_id, task_id, run_id, worker_id, after, within);
    let mut items = Vec::new();
    for (id, content, created_at) in rows.into_iter().take(limit as usize) {
        let offset = if id == after { within.unwrap_or(0) } else { 0 };
        last = result_cursor(client_id, task_id, run_id, worker_id, id, None);
        let Some(content) = content else {
            if offset != 0 {
                return Err("invalid_cursor: message is unavailable for continuation.".into());
            }
            items.push(json!({"messageId":id.to_string(),"createdAt":created_at,
                "content":"","truncated":true,"messageComplete":false,"reason":"message_size_limit"}));
            continue;
        };
        let sanitized = super::protocol::redacted_text(&content, usize::MAX);
        if offset > sanitized.len()
            || !sanitized.is_char_boundary(offset)
            || (offset != 0 && offset == sanitized.len())
        {
            return Err("invalid_cursor: continuation is outside the redacted message.".into());
        }
        let mut end = (offset + PREVIEW_BYTES).min(sanitized.len());
        while !sanitized.is_char_boundary(end) {
            end -= 1;
        }
        let complete = end == sanitized.len();
        items.push(json!({"messageId":id.to_string(),"createdAt":created_at,
            "content":&sanitized[offset..end],"offset":offset,"truncated":offset!=0 || !complete,
            "messageComplete":complete}));
        if !complete {
            last = result_cursor(client_id, task_id, run_id, worker_id, id, Some(end));
            has_more = true;
            break;
        }
    }
    let mut page = json!({"taskId":task_id,"workerId":worker_id,"items":items,"hasMore":has_more,
        "nextCursor":has_more.then(|| last.clone()),"afterCursor":last});
    if let Some(run) = run_id {
        page["runId"] = json!(run);
    }
    Ok(page)
}

fn observed_string(value: &Value, key: &str, max: usize) -> Value {
    value[key].as_str().map(|s| super::protocol::redacted_text(s, usize::MAX).chars().take(max).collect::<String>())
        .map(Value::String).unwrap_or(Value::Null)
}

fn changes_cursor(task: &str, run: Option<&str>, worker: Option<&str>, client: &str, message: i64, index: i64) -> String {
    let position = format!("{message}:{index}");
    let fields = ["get_task_changes", client, task, run.unwrap_or(""), worker.unwrap_or(""), position.as_str()];
    let binding = fields.iter().map(|field| format!("{}:{}", field.len(), field)).collect::<String>();
    // This is a selector binding, not an authentication token or grant.
    let digest = format!("{:x}", Sha256::digest(binding.as_bytes()));
    format!("v1{message}:{index}:{}", &digest[..16])
}

fn parse_changes_cursor(value: &str, task: &str, run: Option<&str>, worker: Option<&str>, client: &str) -> Result<(i64, i64), String> {
    if let Some(token) = value.strip_prefix("v1") {
        let (position, digest) = token.rsplit_once(':').ok_or("invalid_cursor: malformed change continuation.")?;
        let (message, index) = position.split_once(':').ok_or("invalid_cursor: malformed change continuation.")?;
        let message = message.parse::<i64>().ok().filter(|n| *n > 0 && n.to_string() == message)
            .ok_or("invalid_cursor: invalid capture message ID.")?;
        let index = index.parse::<i64>().ok().filter(|n| *n >= -1 && n.to_string() == index)
            .ok_or("invalid_cursor: invalid file index.")?;
        if digest.len() != 16 || !digest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || changes_cursor(task, run, worker, client, message, index) != value {
            return Err("invalid_cursor: continuation does not match this change selector.".into());
        }
        return Ok((message, index));
    }
    // Legacy message_id:file_index continuations remain explicitly unbound.
    let (message, index) = value.split_once(':').ok_or("invalid_cursor: expected capture ID and file index.")?;
    let message = message.parse::<i64>().ok().filter(|n| *n > 0)
        .ok_or("invalid_cursor: invalid capture ID.")?;
    let index = index.parse::<i64>().ok().filter(|n| *n >= -1)
        .ok_or("invalid_cursor: invalid file index.")?;
    Ok((message, index))
}

/// Immutable, native turn-change capture metadata. No raw patches or command
/// output are disclosed, and attribution/concurrent-capture flags are retained.
pub(super) fn changes(db: &Connection, client_id: &str, args: &Value) -> Result<Value, String> {
    let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?;
    let project = owned_project(db, client_id, task_id)?;
    let worker_id = args["worker_id"].as_str();
    let session = match worker_id {
        Some(worker) => db.query_row(
            "SELECT w.session_id FROM architect_workers w JOIN sessions s ON s.id=w.session_id
             WHERE w.parent_session_id=?1 AND w.worker_id=?2 AND s.project_id=?3",
            params![task_id,worker,project], |r| r.get::<_,String>(0)
        ).optional().map_err(|e|e.to_string())?.ok_or("task_not_owned: worker does not belong to this task.")?,
        None => task_id.to_owned(),
    };
    let run_id = args["run_id"].as_str();
    if let Some(run_id) = run_id {
        let owned: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM local_mcp_runs r
            WHERE r.run_id=?1 AND r.task_id=?2 AND r.session_id=?3
            AND ((?4 IS NULL AND r.worker_id IS NULL) OR r.worker_id=?4))",
            params![run_id,task_id,session,worker_id], |r| r.get(0)).map_err(|e|e.to_string())?;
        if !owned { return Err("run_not_owned: run does not belong to this selected task session.".into()); }
    }
    let (after,index) = match args["cursor"].as_str() {
        None => (0i64,-1i64),
        Some(cursor) => parse_changes_cursor(cursor, task_id, run_id, worker_id, client_id)?,
    };
    let limit = args["limit"].as_u64().unwrap_or(8);
    if !(1..=8).contains(&limit) { return Err("invalid_arguments: change limit must be between one and eight.".into()); }
    let mut stmt = db.prepare("SELECT c.message_id,c.id,c.created_at,
        json_extract(c.summary,'$.additions'),json_extract(c.summary,'$.deletions'),
        COALESCE(json_extract(c.summary,'$.truncated'),0),COALESCE(json_extract(c.summary,'$.concurrent'),0),
        COALESCE(json_extract(c.summary,'$.attributed'),0),json_extract(c.summary,'$.error') IS NOT NULL,
        COALESCE(CAST(f.key AS INTEGER),-1),f.value,l.run_id
        FROM turn_changes c LEFT JOIN json_each(c.summary,'$.files') f
        LEFT JOIN local_mcp_turn_changes l ON l.change_id=c.id AND l.session_id=c.session_id
        WHERE c.session_id=?1 AND (?2 IS NULL OR l.run_id=?2)
        AND (c.message_id>?3 OR (c.message_id=?3 AND COALESCE(CAST(f.key AS INTEGER),-1)>?4))
        ORDER BY c.message_id,COALESCE(CAST(f.key AS INTEGER),-1) LIMIT ?5").map_err(|e|e.to_string())?;
    let rows = stmt.query_map(params![session,run_id,after,index,limit as i64+1], |r| {
        Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,
            r.get::<_,Option<i64>>(3)?,r.get::<_,Option<i64>>(4)?,
            r.get::<_,bool>(5)?,r.get::<_,bool>(6)?,r.get::<_,bool>(7)?,r.get::<_,bool>(8)?,
            r.get::<_,i64>(9)?,r.get::<_,Option<String>>(10)?,r.get::<_,Option<String>>(11)?))
    }).map_err(|e|e.to_string())?.collect::<Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    let has_more = rows.len()>limit as usize;
    let mut last = (after,index);
    let mut items = Vec::new();
    for (message,capture,created,adds,deletes,truncated,concurrent,attributed,error,idx,file,linked_run) in rows.into_iter().take(limit as usize) {
        let file = file.map(|value| serde_json::from_str::<Value>(&value)).transpose().map_err(|e|e.to_string())?;
        let projected = file.map(|f| json!({
            "path":observed_string(&f,"path",500),"oldPath":observed_string(&f,"oldPath",500),
            "status":observed_string(&f,"status",32),"additions":f["additions"].as_u64(),
            "deletions":f["deletions"].as_u64(),"binary":f["binary"].as_bool(),
            "truncated":f["truncated"].as_bool(),
            "pathPreview":f["path"].as_str().is_some_and(|s|s.chars().count()>500)
        }));
        items.push(json!({"captureId":capture,"messageId":message.to_string(),"createdAt":created,
            "captureAdditions":adds,"captureDeletions":deletes,"captureTruncated":truncated,
            "concurrent":concurrent,"attributed":attributed,"captureError":error,
            "runId":linked_run,"fileIndex":idx,"file":projected}));
        last = (message,idx);
    }
    Ok(json!({"taskId":task_id,"workerId":worker_id,"items":items,
        "source":"native_turn_change_capture","hasMore":has_more,
        "nextCursor":has_more.then(||changes_cursor(task_id,run_id,worker_id,client_id,last.0,last.1))}))
}

#[cfg(all(not(test), target_os = "windows"))]
pub(super) fn workspace_page(status: crate::workspace::GitStatus, task_id: &str, attached: bool,
    expected: Option<&str>, offset: usize, limit: usize) -> Value {
    let mut files = status.files;
    files.sort_by(|a,b|a.path.cmp(&b.path));
    let total = files.len();
    let items = files.into_iter().skip(offset).take(limit).map(|file| {
        let safe = super::protocol::redacted_text(&file.path, usize::MAX);
        json!({"path":safe.chars().take(500).collect::<String>(),"index":file.index,
            "working":file.working,"pathPreview":safe.chars().count()>500})
    }).collect::<Vec<_>>();
    let branch = super::protocol::redacted_text(&status.branch,usize::MAX);
    let next = offset.saturating_add(items.len());
    json!({"taskId":task_id,"attachedWorktree":attached,"isRepository":status.is_repo,
        "expectedBranch":expected.map(|b|super::protocol::redacted_text(b,512)),
        "observedBranch":branch.chars().take(512).collect::<String>(),
        "branchMatches":expected.map(|b|b==status.branch),"dirty":total>0,
        "totalChangedFiles":total,"items":items,"hasMore":next<total,
        "nextOffset":(next<total).then_some(next),
        "source":"native_git_status","attribution":"checkout_snapshot_not_task_attribution"})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;

    #[test]
    fn worker_snapshot_continuations_are_bound_to_current_team_snapshot() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) = super::super::pairing::store::issue_pending(&mut store.db, "Client", 1).unwrap();
        let (other, _) = super::super::pairing::store::issue_pending(&mut store.db, "Other", 2).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')", []).unwrap();
        store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1", [&client]).unwrap();
        store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')", [&client]).unwrap();
        store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1", [&other]).unwrap();
        store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')", [&other]).unwrap();
        let task = store.create_session("p", "codex", "model", "ask").unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)", params![task.id, client]).unwrap();
        store.db.execute("INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)", params![task.id,
            json!({"sessionId":task.id,"config":{"workers":[],"maxParallel":1,"maxRounds":1,"maxAssignments":1,"workspace":"fixture","summaryLimit":1},"status":"running","round":1,"revision":8,"workers":[],
                "error":null,"summary":null,"updatedAt":1,"generation":3,"dispatchRevision":5}).to_string()]).unwrap();
        let team = crate::architect::load(&store, &task.id).unwrap().unwrap();
        assert!(validate_worker_snapshot(&team, &json!({"generation":3,"snapshot_revision":8})).is_ok());
        assert!(validate_worker_snapshot(&team, &json!({"generation":2,"snapshot_revision":8})).unwrap_err().starts_with("stale_snapshot:"));
        assert!(validate_worker_snapshot(&team, &json!({"generation":3,"snapshot_revision":7})).unwrap_err().starts_with("stale_snapshot:"));
        assert!(validate_worker_snapshot(&team, &json!({"generation":3})).unwrap_err().starts_with("invalid_arguments:"));
        assert!(validate_worker_snapshot(&team, &json!({})).is_ok());
        assert!(owned_project(&store.db, &other, &task.id).unwrap_err().starts_with("task_not_owned:"));
    }

    #[test]
    fn project_pages_are_bounded_and_stable_after_insertions() {
        let mut projects = vec![("c".to_string(),"last".to_string()),("a".to_string(),"first".to_string()),
            ("b".to_string(),"x".repeat(10000))];
        let first = projects_page(projects.clone(),&json!({"limit":2})).unwrap();
        assert_eq!(first["projects"][0]["projectId"],"a");
        assert_eq!(first["projects"][1]["projectId"],"b");
        assert_eq!(first["projects"][1]["namePreview"],true);
        assert_eq!(first["nextCursor"],"b");
        projects.push(("aa".into(),"inserted before cursor".into()));
        projects.push(("d".into(),"new after cursor".into()));
        let next = projects_page(projects,&json!({"limit":2,"cursor":first["nextCursor"]})).unwrap();
        assert_eq!(next["projects"][0]["projectId"],"c");
        assert_eq!(next["projects"][1]["projectId"],"d");
        assert_eq!(next["nextCursor"],Value::Null);
        assert!(projects_page(vec![],&json!({"limit":21})).is_err());
    }

    #[test]
    fn task_cursor_is_stable_scoped_and_survives_deleted_anchor() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) = super::super::pairing::store::issue_pending(&mut store.db, "Client", 1).unwrap();
        let db = &store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture'),('q','Other','other')", []).unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=0 WHERE id=?1", [&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')", [&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_projects VALUES(?1,'p'),(?1,'q')", [&client]).unwrap();
        for (id, project, time, archive, draft) in [
            ("a","p",10,0,0), ("b","p",20,0,0), ("c","p",20,0,0), ("d","p",40,0,0),
            ("archived","p",90,1,0), ("draft","p",90,0,1), ("other","q",90,0,0),
        ] {
            db.execute("INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at,archived,draft)
                VALUES(?1,?2,?1,'codex','default','ask','idle',?3,?3,?4,?5)",
                params![id,project,time,archive,draft]).unwrap();
        }
        let first = tasks_page(db, &client, &json!({"project_id":"p","limit":2})).unwrap();
        assert_eq!(first["items"][0]["taskId"], "d");
        assert_eq!(first["items"][1]["taskId"], "c");
        assert_eq!(first["hasMore"], true);
        assert!(first["nextCursor"].as_str().unwrap().starts_with("v1:"));
        let cursor = first["nextCursor"].clone();
        db.execute_batch("DELETE FROM sessions WHERE id='c';
            UPDATE sessions SET updated_at=100 WHERE id='a';
            INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at)
                VALUES('new','p','new','codex','default','ask','idle',101,101);").unwrap();
        let next = tasks_page(db, &client, &json!({"project_id":"p","limit":2,"cursor":cursor})).unwrap();
        assert_eq!(next["items"][0]["taskId"], "b");
        assert_eq!(next["items"][1]["taskId"], "a");
        assert_eq!(next["nextCursor"], Value::Null);
        assert_eq!(next["hasMore"], false);
        assert!(tasks_page(db, &client, &json!({"project_id":"q","cursor":cursor})).is_err());
        for invalid in ["v1:bad", "v1:[\"p\",1,\"\"]", "10001", "invalid"] {
            assert!(tasks_page(db, &client, &json!({"project_id":"p","cursor":invalid})).is_err());
        }
        // An existing numeric continuation keeps its old update-time semantics.
        let legacy = tasks_page(db, &client, &json!({"project_id":"p","limit":1,"cursor":"1"})).unwrap();
        assert_eq!(legacy["items"][0]["taskId"], "a");
        assert_eq!(legacy["nextCursor"], "2");
        let fresh = tasks_page(db, &client, &json!({"project_id":"p","limit":100})).unwrap();
        assert_eq!(fresh["pageLimit"], 20);
        assert_eq!(fresh["items"][0]["taskId"], "new");
        assert_eq!(fresh["items"].as_array().unwrap().len(), 4);
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1", [&client]).unwrap();
        assert!(tasks_page(db, &client, &json!({"project_id":"p","cursor":cursor})).is_err());
    }

    #[test]
    fn worktree_associations_are_owned_scoped_and_paged() {
        let mut store=Store::open(std::path::Path::new(":memory:")).unwrap();
        let (first,_) = super::super::pairing::store::issue_pending(&mut store.db,"First",1).unwrap();
        let (second,_) = super::super::pairing::store::issue_pending(&mut store.db,"Second",2).unwrap();
        let db=&store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture'),('q','Other','other')",[]).unwrap();
        for client in [&first,&second] {
            db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=0 WHERE id=?1",[client]).unwrap();
            db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[client]).unwrap();
            db.execute("INSERT INTO local_mcp_client_projects VALUES(?1,'p')",[client]).unwrap();
        }
        for (client,branch) in [(&first,"pandacode/a"),(&first,"pandacode/b"),(&second,"pandacode/private")] {
            let task=store.create_session("p","codex","model","ask").unwrap();
            db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
            db.execute("UPDATE sessions SET draft=0,worktree_path='private-absolute-path',worktree_branch=?2 WHERE id=?1",params![task.id,branch]).unwrap();
        }
        let page=project_worktrees(db,&first,&json!({"project_id":"p","limit":1})).unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(),1);
        assert_eq!(page["hasMore"],true);
        let next=project_worktrees(db,&first,&json!({"project_id":"p","limit":1,"cursor":page["nextCursor"]})).unwrap();
        assert_eq!(next["hasMore"],false);
        assert_ne!(next["items"][0]["taskId"],page["items"][0]["taskId"]);
        for result in [&page,&next] {
            assert!(!result.to_string().contains("pandacode/private"));
            assert!(!result.to_string().contains("private-absolute-path"));
        }
        assert!(project_worktrees(db,&first,&json!({"project_id":"q"})).is_err());
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1",[&first]).unwrap();
        assert!(project_worktrees(db,&first,&json!({"project_id":"p"})).is_err());
    }

    #[test]
    fn worktree_cursors_reject_reuse_across_client_and_project_scopes() {
        let mut store=Store::open(std::path::Path::new(":memory:")).unwrap();
        let (first,_) = super::super::pairing::store::issue_pending(&mut store.db,"First",1).unwrap();
        let (second,_) = super::super::pairing::store::issue_pending(&mut store.db,"Second",2).unwrap();
        let db=&store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture'),('q','Other','other')",[]).unwrap();
        for client in [&first,&second] {
            db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=0 WHERE id=?1",[client]).unwrap();
            db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[client]).unwrap();
            for project in ["p","q"] { db.execute("INSERT INTO local_mcp_client_projects VALUES(?1,?2)",params![client,project]).unwrap(); }
        }
        for (id,client,project) in [("z1",&first,"p"),("z2",&first,"p"),
                                    ("a1",&second,"p"),("a2",&second,"p"),
                                    ("b1",&first,"q"),("b2",&first,"q")] {
            let task=store.create_session(project,"codex","model","ask").unwrap();
            db.execute("UPDATE sessions SET id=?2,draft=0,worktree_path='fixture',worktree_branch='branch' WHERE id=?1",params![task.id,id]).unwrap();
            db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,?3,0)",params![id,client,project]).unwrap();
        }
        let first_page=project_worktrees(db,&first,&json!({"project_id":"p","limit":1})).unwrap();
        let issued=first_page["nextCursor"].as_str().unwrap();
        assert!(project_worktrees(db,&second,&json!({"project_id":"p","limit":1,"cursor":issued})).unwrap_err().starts_with("invalid_cursor:"),
            "the old raw ID silently skipped this client's a1 and a2 rows");
        assert!(issued.starts_with("v1:"),"generated worktree cursors are versioned and opaque");
        let continued=project_worktrees(db,&first,&json!({"project_id":"p","limit":1,"cursor":issued})).unwrap();
        assert_eq!(continued["items"][0]["taskId"],"z2");
        assert!(project_worktrees(db,&first,&json!({"project_id":"q","limit":1,"cursor":issued})).unwrap_err().starts_with("invalid_cursor:"));
        assert!(project_worktrees(db,&first,&json!({"project_id":"p","cursor":"v1:malformed"})).unwrap_err().starts_with("invalid_cursor:"));
        let unsupported=issued.replacen("v1:","v2:",1);
        assert!(project_worktrees(db,&first,&json!({"project_id":"p","cursor":unsupported})).unwrap_err().starts_with("invalid_cursor:"),
            "unknown version must not be interpreted as a legacy task ID");
        assert!(project_worktrees(db,&first,&json!({"project_id":"p","cursor":"v999:malformed"})).unwrap_err().starts_with("invalid_cursor:"));
        let legacy=project_worktrees(db,&first,&json!({"project_id":"p","limit":1,"cursor":"z1"})).unwrap();
        assert_eq!(legacy["items"][0]["taskId"],"z2");
        let unbound_legacy=project_worktrees(db,&second,&json!({"project_id":"p","limit":1,"cursor":"a1"})).unwrap();
        assert_eq!(unbound_legacy["items"][0]["taskId"],"a2");
        assert!(project_worktrees(db,&first,&json!({"project_id":"p","cursor":"x".repeat(129)})).unwrap_err().starts_with("invalid_cursor:"));
    }

    #[test]
    fn local_branch_catalog_is_bounded_and_paged() {
        let page=branches_page(crate::workspace::BranchList{
            current:"main".into(),default_branch:"main".into(),
            branches:(0..200).map(|i|format!("branch-{i}")).collect()
        },"project",199,10);
        assert_eq!(page["items"][0]["branch"],"branch-199");
        assert_eq!(page["items"][0]["exact"],true);
        assert_eq!(page["nextOffset"],Value::Null);
        assert_eq!(page["catalogMayBeIncomplete"],true);
    }

    #[test]
    fn changes_are_owned_and_file_pages_preserve_capture_attribution() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (first,_) = super::super::pairing::store::issue_pending(&mut store.db,"First",1).unwrap();
        let (second,_) = super::super::pairing::store::issue_pending(&mut store.db,"Second",2).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        for client in [&first,&second] {
            store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[client]).unwrap();
            store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[client]).unwrap();
        }
        let task=store.create_session("p","codex","model","ask").unwrap();
        let worker=store.create_session("p","codex","model","ask").unwrap();
        let db=&store.db;
        db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,first]).unwrap();
        let message: i64=db.query_row("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'changes','',1) RETURNING id",
            [&task.id],|r|r.get(0)).unwrap();
        let summary=json!({"files":[{"path":"a.rs","status":"modified","patch":"private-patch"},
            {"path":"b.rs","status":"added"}],"additions":5,"deletions":1,
            "truncated":false,"concurrent":true,"attributed":false});
        db.execute("INSERT INTO turn_changes(id,session_id,message_id,summary,created_at) VALUES('capture',?1,?2,?3,1)",
            params![task.id,message,summary.to_string()]).unwrap();
        let args=json!({"task_id":task.id,"limit":1});
        assert!(changes(db,&second,&args).is_err());
        let first_page=changes(db,&first,&args).unwrap();
        assert_eq!(first_page["items"][0]["file"]["path"],"a.rs");
        assert_eq!(first_page["items"][0]["attributed"],false);
        assert_eq!(first_page["items"][0]["concurrent"],true);
        assert_eq!(first_page["items"][0]["runId"],Value::Null);
        assert!(!first_page.to_string().contains("private-patch"));
        let next=changes(db,&first,&json!({"task_id":task.id,"limit":1,"cursor":first_page["nextCursor"]})).unwrap();
        assert_eq!(next["items"][0]["file"]["path"],"b.rs");
        assert_eq!(next["hasMore"],false);

        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at) VALUES('root-run',?1,?1,1,'codex','model','ask',0,0,1)", [&task.id]).unwrap();
        db.execute("INSERT INTO local_mcp_turn_changes(change_id,session_id,run_id) VALUES('capture',?1,'root-run')", [&task.id]).unwrap();
        let filtered=changes(db,&first,&json!({"task_id":task.id,"run_id":"root-run"})).unwrap();
        assert_eq!(filtered["items"].as_array().unwrap().len(),2);
        assert_eq!(filtered["items"][0]["runId"],"root-run");
        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at) VALUES('later-run',?1,?1,2,'codex','model','ask',0,0,2)", [&task.id]).unwrap();
        let later_message:i64=db.query_row("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'changes','',2) RETURNING id",[&task.id],|r|r.get(0)).unwrap();
        db.execute("INSERT INTO turn_changes(id,session_id,message_id,summary,created_at) VALUES('later-capture',?1,?2,?3,2)",
            params![task.id,later_message,summary.to_string()]).unwrap();
        db.execute("INSERT INTO local_mcp_turn_changes(change_id,session_id,run_id) VALUES('later-capture',?1,'later-run')", [&task.id]).unwrap();
        let later_page=changes(db,&first,&json!({"task_id":task.id,"run_id":"later-run","limit":1})).unwrap();
        assert!(changes(db,&first,&json!({"task_id":task.id,"run_id":"root-run","cursor":later_page["nextCursor"]}))
            .unwrap_err().starts_with("invalid_cursor:"));
        assert!(changes(db,&first,&json!({"task_id":task.id,"cursor":later_page["nextCursor"]}))
            .unwrap_err().starts_with("invalid_cursor:"));
        assert!(changes(db,&first,&json!({"task_id":task.id,"run_id":"later-run","cursor":"v1not-a-cursor"}))
            .unwrap_err().starts_with("invalid_cursor:"));
        assert!(changes(db,&second,&json!({"task_id":task.id,"cursor":later_page["nextCursor"]}))
            .unwrap_err().starts_with("task_not_owned:"));
        assert!(changes(db,&first,&json!({"task_id":task.id,"worker_id":"missing","cursor":"bad"}))
            .unwrap_err().starts_with("task_not_owned:"));
        let legacy=changes(db,&first,&json!({"task_id":task.id,"run_id":"root-run","cursor":format!("{message}:0"),"limit":1})).unwrap();
        assert_eq!(legacy["items"][0]["captureId"],"capture");
        assert!(changes(db,&first,&json!({"task_id":task.id,"run_id":"legacy-run"})).is_err());

        db.execute("INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'worker-1',?2)",params![task.id,worker.id]).unwrap();
        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,worker_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at) VALUES('worker-run',?1,?2,'worker-1',2,'codex','model','ask',0,0,2)",params![task.id,worker.id]).unwrap();
        let worker_message:i64=db.query_row("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'changes','',2) RETURNING id",[&worker.id],|r|r.get(0)).unwrap();
        db.execute("INSERT INTO turn_changes(id,session_id,message_id,summary,created_at) VALUES('worker-capture',?1,?2,?3,2)",
            params![worker.id,worker_message,summary.to_string()]).unwrap();
        db.execute("INSERT INTO local_mcp_turn_changes(change_id,session_id,run_id) VALUES('worker-capture',?1,'worker-run')",[worker.id]).unwrap();
        assert!(changes(db,&first,&json!({"task_id":task.id,"run_id":"worker-run"})).is_err());
        assert!(changes(db,&first,&json!({"task_id":task.id,"worker_id":"worker-1","run_id":"root-run"})).is_err());
        let worker_page=changes(db,&first,&json!({"task_id":task.id,"worker_id":"worker-1","run_id":"worker-run","limit":1})).unwrap();
        assert_eq!(worker_page["items"][0]["captureId"],"worker-capture");
        let worker_next=changes(db,&first,&json!({"task_id":task.id,"worker_id":"worker-1","run_id":"worker-run","limit":1,"cursor":worker_page["nextCursor"]})).unwrap();
        assert_eq!(worker_next["items"][0]["file"]["path"],"b.rs");
        assert!(worker_page["nextCursor"].as_str().unwrap().len()<=42);
        assert!(changes(db,&first,&json!({"task_id":task.id,"worker_id":"worker-1","cursor":worker_page["nextCursor"]}))
            .unwrap_err().starts_with("invalid_cursor:"));
    }

    #[test]
    fn results_are_owned_paged_redacted_and_bounded() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (first, _) =
            super::super::pairing::store::issue_pending(&mut store.db, "First", 1).unwrap();
        let (second, _) =
            super::super::pairing::store::issue_pending(&mut store.db, "Second", 2).unwrap();
        let db = &store.db;
        db.execute(
            "INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",
            [],
        )
        .unwrap();
        for client in [&first, &second] {
            db.execute(
                "UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",
                [client],
            )
            .unwrap();
            db.execute(
                "INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",
                [client],
            )
            .unwrap();
        }
        let task = store.create_session("p", "codex", "model", "ask").unwrap();
        db.execute(
            "INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",
            params![task.id, first],
        )
        .unwrap();
        store
            .message(&task.id, "user", "private user prompt")
            .unwrap();
        store
            .message(&task.id, "assistant", "password: secret-value first")
            .unwrap();
        store
            .message(&task.id, "tool", "private tool output")
            .unwrap();
        store
            .message(&task.id, "assistant", &"é".repeat(3000))
            .unwrap();
        let args = json!({"task_id":task.id,"limit":1});
        assert!(results(db, &second, &args).is_err_and(|e| e.starts_with("task_not_owned:")));
        let page = results(db, &first, &args).unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["content"], "password: [redacted] first");
        assert!(page["afterCursor"].as_str().unwrap().starts_with("v1:"));
        assert!(page["afterCursor"].as_str().unwrap().len() <= 48);
        assert_eq!(page["hasMore"], true);
        let next = results(
            db,
            &first,
            &json!({"task_id":task.id,"cursor":page["nextCursor"]}),
        )
        .unwrap();
        assert_eq!(next["items"].as_array().unwrap().len(), 1);
        assert_eq!(next["items"][0]["truncated"], true);
        assert_eq!(
            next["items"][0]["content"].as_str().unwrap().len(),
            PREVIEW_BYTES
        );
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
        let worker = store.create_session("p", "codex", "model", "ask").unwrap();
        db.execute("INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'worker-one',?2)", params![task.id, worker.id]).unwrap();
        store
            .message(
                &worker.id,
                "assistant",
                &format!(
                    "{}password: hidden-across-page suffix",
                    "x".repeat(PREVIEW_BYTES - 4)
                ),
            )
            .unwrap();
        let a = results(
            db,
            &first,
            &json!({"task_id":task.id,"worker_id":"worker-one"}),
        )
        .unwrap();
        let b = results(
            db,
            &first,
            &json!({"task_id":task.id,"worker_id":"worker-one","cursor":a["nextCursor"]}),
        )
        .unwrap();
        let sanitized = format!(
            "{}{}",
            a["items"][0]["content"].as_str().unwrap(),
            b["items"][0]["content"].as_str().unwrap()
        );
        assert!(sanitized.ends_with("password: [redacted] suffix"));
        assert!(!sanitized.contains("hidden-across-page"));
        assert!(results(
            db,
            &first,
            &json!({"task_id":task.id,"worker_id":"not-a-worker"})
        )
        .is_err());
        assert!(results(
            db,
            &first,
            &json!({"task_id":task.id,"worker_id":"not-a-worker","cursor":"v1:malformed"})
        )
        .unwrap_err()
        .starts_with("task_not_owned:"));
        assert!(results(
            db,
            &second,
            &json!({"task_id":task.id,"worker_id":"worker-one"})
        )
        .is_err());
        assert!(results(
            db,
            &first,
            &json!({"task_id":task.id,"cursor":a["nextCursor"]})
        )
        .is_err());
        assert!(results(db, &first, &json!({"task_id":task.id,"worker_id":"worker-one","run_id":"missing-run","cursor":a["nextCursor"]}))
            .unwrap_err().starts_with("task_not_owned:"));
        assert!(results(
            db,
            &first,
            &json!({"task_id":task.id,"worker_id":"worker-one","cursor":page["afterCursor"]})
        )
        .unwrap_err()
        .starts_with("invalid_cursor:"));
        assert!(results(
            db,
            &first,
            &json!({"task_id":task.id,"worker_id":"worker-one","cursor":"v1:bad"})
        )
        .unwrap_err()
        .starts_with("invalid_cursor:"));
        store
            .message(&task.id, "assistant", &"x".repeat(MAX_MESSAGE_BYTES + 1))
            .unwrap();
        let oversized = results(
            db,
            &first,
            &json!({"task_id":task.id,"cursor":next["items"][0]["messageId"]}),
        )
        .unwrap();
        assert_eq!(oversized["items"][0]["reason"], "message_size_limit");
        assert_eq!(oversized["items"][0]["content"], "");
        assert_eq!(oversized["hasMore"], false);
        assert!(results(db, &first, &json!({"task_id":task.id,"cursor":"-1"})).is_err());
        db.execute(
            "UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1",
            [&first],
        )
        .unwrap();
        assert!(results(db, &first, &args).is_err());
    }

    #[test]
    fn results_legacy_cursor_can_skip_an_authorized_run_stream() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) =
            super::super::pairing::store::issue_pending(&mut store.db, "Client", 1).unwrap();
        let db = &store.db;
        db.execute(
            "INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",
            [],
        )
        .unwrap();
        db.execute(
            "UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",
            [&client],
        )
        .unwrap();
        db.execute(
            "INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",
            [&client],
        )
        .unwrap();
        let task = store.create_session("p", "codex", "model", "ask").unwrap();
        db.execute(
            "INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",
            params![task.id, client],
        )
        .unwrap();
        for (run, turn) in [("result-early", 1), ("result-late", 2)] {
            db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
                saver_context_bytes,saver_context_present,prepared_at) VALUES(?1,?2,?2,?3,'codex','model','ask',0,0,?3)",
                params![run,task.id,turn]).unwrap();
        }
        store
            .message(&task.id, "assistant", "early authorized result")
            .unwrap();
        let early = db.last_insert_rowid();
        store
            .message(&task.id, "assistant", "early second result")
            .unwrap();
        let early_second = db.last_insert_rowid();
        store
            .message(&task.id, "assistant", "later authorized result")
            .unwrap();
        let late = db.last_insert_rowid();
        let maximum_cursor = result_cursor(
            &client,
            &task.id,
            Some("result-late"),
            None,
            i64::MAX,
            Some(MAX_MESSAGE_BYTES * 3),
        );
        assert_eq!(
            maximum_cursor.len(),
            46,
            "19-digit message ID plus maximum byte offset and digest"
        );
        db.execute("INSERT INTO local_mcp_run_results(message_id,run_id) VALUES(?1,'result-early'),(?2,'result-early'),(?3,'result-late')",params![early,early_second,late]).unwrap();
        let first = results(
            db,
            &client,
            &json!({"task_id":task.id,"run_id":"result-early","limit":1}),
        )
        .unwrap();
        assert_eq!(first["items"][0]["messageId"], early.to_string());
        let second=results(db,&client,&json!({"task_id":task.id,"run_id":"result-early","limit":1,"cursor":first["nextCursor"]})).unwrap();
        assert_eq!(second["items"][0]["messageId"], early_second.to_string());
        assert!(!second["hasMore"].as_bool().unwrap());
        let cursor = late.to_string();
        let early_page = results(
            db,
            &client,
            &json!({"task_id":task.id,"run_id":"result-early","cursor":cursor}),
        )
        .unwrap();
        assert!(
            early_page["items"].as_array().unwrap().is_empty(),
            "legacy raw cursor behavior is retained for compatibility"
        );
        let tagged_later = result_cursor(&client, &task.id, Some("result-late"), None, late, None);
        assert!(results(
            db,
            &client,
            &json!({"task_id":task.id,"run_id":"result-early","cursor":tagged_later})
        )
        .unwrap_err()
        .starts_with("invalid_cursor:"));
        let exact = results(
            db,
            &client,
            &json!({"task_id":task.id,"run_id":"result-early"}),
        )
        .unwrap();
        let poll = results(
            db,
            &client,
            &json!({"task_id":task.id,"run_id":"result-early","cursor":exact["afterCursor"]}),
        )
        .unwrap();
        assert_eq!(poll["afterCursor"], exact["afterCursor"]);
        assert!(poll["nextCursor"].is_null());
        assert!(poll["items"].as_array().unwrap().is_empty());
    }
}

#[cfg(any(test, target_os = "windows"))]
const MAX_SAFE_SNAPSHOT_REVISION: u64 = 9_007_199_254_740_991;

#[cfg(any(test, target_os = "windows"))]
fn validate_worker_snapshot(team: &crate::architect::TeamSnapshot, args: &Value) -> Result<(), String> {
    let generation = args.get("generation").and_then(Value::as_u64);
    let revision = args.get("snapshot_revision").and_then(Value::as_u64);
    match (generation, revision) {
        (None, None) if args.get("generation").is_none() && args.get("snapshot_revision").is_none() => Ok(()),
        (Some(generation), Some(revision))
            if generation <= MAX_SAFE_SNAPSHOT_REVISION && revision <= MAX_SAFE_SNAPSHOT_REVISION
                && generation == team.generation && revision == team.revision => Ok(()),
        (Some(generation), Some(revision))
            if generation <= MAX_SAFE_SNAPSHOT_REVISION && revision <= MAX_SAFE_SNAPSHOT_REVISION =>
                Err("stale_snapshot: Team snapshot changed; list_task_workers again.".into()),
        _ => Err("invalid_arguments: generation and snapshot_revision must be supplied together within the supported range.".into()),
    }
}

#[cfg(all(not(test), target_os = "windows"))]
pub(super) fn workers(store: &crate::storage::Store, client_id: &str, args: &Value) -> Result<Value, String> {
    let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id is required.")?;
    let project = owned_project(&store.db, client_id, task_id)?;
    let team = crate::architect::load(store,task_id)?.ok_or("task_not_pending: task has no configured Team.")?;
    validate_worker_snapshot(&team, args)?;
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
    Ok(json!({"taskId":task_id,"generation":team.generation,"revision":team.dispatch_revision,"snapshotRevision":team.revision,
        "teamStatus":team.status,"items":items,"hasMore":next<team.workers.len(),
        "nextOffset":(next<team.workers.len()).then_some(next)}))
}
