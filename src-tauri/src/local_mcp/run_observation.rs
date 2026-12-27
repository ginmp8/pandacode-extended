//! Redacted per-execution metadata captured at native run boundaries.
//! A prepared configuration, a provider handoff and an acknowledged thread
//! are distinct facts; none proves a model/effort unless the provider reports it.
use crate::{providers::{AgentEvent, RunConfig}, storage::{self, Store}};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest,Sha256};
type Result<T> = std::result::Result<T, String>;

pub(crate) fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS local_mcp_runs(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        run_id TEXT NOT NULL UNIQUE,
        task_id TEXT NOT NULL REFERENCES local_mcp_tasks(session_id) ON DELETE CASCADE,
        session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
        worker_id TEXT,
        turn_id INTEGER NOT NULL,
        provider TEXT NOT NULL, model TEXT NOT NULL, reasoning_effort TEXT, mode TEXT NOT NULL,
        saver_context_bytes INTEGER NOT NULL CHECK(saver_context_bytes>=0),
        saver_context_present INTEGER NOT NULL CHECK(saver_context_present IN (0,1)),
        prepared_at INTEGER NOT NULL, dispatched_at INTEGER, native_session_at INTEGER, native_turn_at INTEGER,
        reported_model TEXT, reported_effort TEXT, reported_sandbox TEXT, reported_approval TEXT,
        finished_at INTEGER,
        outcome TEXT CHECK(outcome IN ('completed','failed','cancelled','interrupted'))
    );
    CREATE INDEX IF NOT EXISTS local_mcp_runs_task ON local_mcp_runs(task_id,id);").map_err(|e| e.to_string())
}

/// Explicit, immutable link from a native change capture to the run that
/// produced it. Composite foreign keys prevent linking across sessions.
pub(crate) fn install_change_links_schema(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE UNIQUE INDEX IF NOT EXISTS turn_changes_id_session ON turn_changes(id,session_id);
    CREATE UNIQUE INDEX IF NOT EXISTS local_mcp_runs_id_session ON local_mcp_runs(run_id,session_id);
    CREATE TABLE IF NOT EXISTS local_mcp_turn_changes(
        change_id TEXT PRIMARY KEY,
        session_id TEXT NOT NULL,
        run_id TEXT NOT NULL,
        FOREIGN KEY(change_id,session_id) REFERENCES turn_changes(id,session_id) ON DELETE CASCADE,
        FOREIGN KEY(run_id,session_id) REFERENCES local_mcp_runs(run_id,session_id) ON DELETE CASCADE
    );
    CREATE INDEX IF NOT EXISTS local_mcp_turn_changes_run ON local_mcp_turn_changes(run_id,change_id);").map_err(|e| e.to_string())
}

/// Only native lifecycle metadata, never prompts, tool arguments, output, or
/// credentials. Old runs are not retrospectively presented as observed events.
pub(crate) fn install_progress_schema(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS local_mcp_run_handoff(
        run_id TEXT PRIMARY KEY REFERENCES local_mcp_runs(run_id) ON DELETE CASCADE,
        expected_saver_sha256 TEXT,
        handoff_provider TEXT, handoff_model TEXT, handoff_effort TEXT, handoff_mode TEXT,
        handoff_saver_present INTEGER CHECK(handoff_saver_present IN (0,1)),
        handoff_recorded_at INTEGER
    );
    CREATE TABLE IF NOT EXISTS local_mcp_run_events(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        run_id TEXT NOT NULL REFERENCES local_mcp_runs(run_id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        recorded_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS local_mcp_events_run ON local_mcp_run_events(run_id,id);
    CREATE TABLE IF NOT EXISTS local_mcp_run_event_omissions(
        run_id TEXT PRIMARY KEY REFERENCES local_mcp_runs(run_id) ON DELETE CASCADE,
        omitted INTEGER NOT NULL CHECK(omitted>=0)
    );").map_err(|e|e.to_string())
}

const PROGRESS_LIMIT: i64=128;
fn progress(db: &Connection,run_id: &str,session: Option<&str>,kind: &str,terminal: bool) -> Result<()> {
    let inserted=db.execute("INSERT INTO local_mcp_run_events(run_id,kind,recorded_at)
        SELECT run_id,?3,?4 FROM local_mcp_runs WHERE run_id=?1 AND outcome IS NULL
        AND (?2 IS NULL OR session_id=?2)
        AND (?5 OR (SELECT COUNT(*) FROM local_mcp_run_events WHERE run_id=?1)<?6)",
        params![run_id,session,kind,storage::now(),terminal,PROGRESS_LIMIT]).map_err(|e|e.to_string())?;
    if inserted==0 && !terminal {
        db.execute("INSERT INTO local_mcp_run_event_omissions(run_id,omitted)
            SELECT run_id,1 FROM local_mcp_runs WHERE run_id=?1 AND outcome IS NULL AND (?2 IS NULL OR session_id=?2)
            ON CONFLICT(run_id) DO UPDATE SET omitted=omitted+1",params![run_id,session]).map_err(|e|e.to_string())?;
    }
    Ok(())
}

fn progress_kind(event: &AgentEvent) -> Option<&'static str> {
    match event.kind.as_str() {
        "session"=>Some("native_session"),
        "turn_start"=>Some("native_turn_started"),
        "turn_complete"=>Some("native_turn_completed"),
        "approval"=>Some("approval_required"),
        "approval_cancelled"=>Some("approval_cancelled"),
        "input_request"=>Some("input_required"),
        "input_cancelled"=>Some("input_cancelled"),
        "error"=>Some("native_error"),
        "tool" if event.tool.as_ref().is_some_and(|tool|matches!(tool.status.as_str(),"completed"|"failed"|"error"))=>Some("tool_finished"),
        _=>None,
    }
}

pub(crate) fn observes_progress(event: &AgentEvent) -> bool {progress_kind(event).is_some()}

fn sha256(text: &str) -> String {format!("{:x}",Sha256::digest(text.as_bytes()))}

#[cfg(any(target_os = "windows", test))]
fn execution_cursor(client: &str, task: &str, run: Option<&str>, position: i64) -> String {
    let position=position.to_string();
    let fields=["get_task_executions",client,task,run.unwrap_or(""),position.as_str()];
    let binding=fields.iter().map(|field|format!("{}:{}",field.len(),field)).collect::<String>();
    format!("v1:{position}:{}",&sha256(&binding)[..16])
}

#[cfg(any(target_os = "windows", test))]
fn parse_execution_cursor(value: &str, client: &str, task: &str) -> Result<i64> {
    if let Some(token)=value.strip_prefix("v1:") {
        let (position,digest)=token.split_once(':').ok_or("invalid_cursor: invalid execution cursor.")?;
        let parsed=position.parse::<i64>().ok().filter(|n|*n>=0 && n.to_string()==position)
            .ok_or("invalid_cursor: invalid execution cursor.")?;
        if digest.len()!=16 || !digest.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || execution_cursor(client,task,None,parsed)!=value {
            return Err("invalid_cursor: execution cursor does not match this task and client.".into());
        }
        return Ok(parsed);
    }
    // Legacy numeric positions remain accepted and unbound for compatibility.
    value.parse::<i64>().ok().filter(|n|*n>=0)
        .ok_or_else(||"invalid_cursor: invalid execution cursor.".into())
}

#[cfg(any(target_os = "windows", test))]
fn event_cursor(task: &str, run: Option<&str>, worker: Option<&str>, client: &str, position: i64) -> String {
    let position_text=position.to_string();
    let fields = ["get_task_events", client, task, run.unwrap_or(""), worker.unwrap_or(""), position_text.as_str()];
    let binding = fields.iter().map(|field|format!("{}:{}",field.len(),field)).collect::<String>();
    format!("v1:{}:{}",position,sha256(&binding))
}

#[cfg(any(target_os = "windows", test))]
fn parse_event_cursor(value: &str, task: &str, run: Option<&str>, worker: Option<&str>, client: &str) -> Result<i64> {
    if let Some(token) = value.strip_prefix("v1:") {
        let (position, digest) = token.split_once(':').ok_or("invalid_cursor: invalid event cursor.")?;
        let parsed = position.parse::<i64>().ok().filter(|n|*n>=0 && n.to_string()==position)
            .ok_or("invalid_cursor: invalid event cursor.")?;
        if digest.len()!=64 || !digest.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || event_cursor(task,run,worker,client,parsed)!=value {
            return Err("invalid_cursor: invalid event cursor for this selector.".into());
        }
        Ok(parsed)
    } else {
        // Legacy numeric cursors carry no selector binding.
        value.parse::<i64>().ok().filter(|v|*v>=0).ok_or_else(||"invalid_cursor: invalid event cursor.".into())
    }
}

/// Check the exact captured first-party guidance in the actual RunConfig passed
/// to the provider entry point. This proves payload presence, not compliance or
/// acknowledgement by the external harness.
fn guidance_present(prompt: &str,expected: &str,len: usize) -> bool {
    len>0 && prompt.match_indices("\n\nResponse style (PandaCode token saver").any(|(start,_)|
        prompt.get(start..start.saturating_add(len)).is_some_and(|block|sha256(block)==expected))
}

pub(crate) fn recover(db: &Connection) -> Result<()> {
    super::test_observation::recover(db)?;
    db.execute("INSERT INTO local_mcp_run_events(run_id,kind,recorded_at) SELECT run_id,'recovered_interrupted',?1 FROM local_mcp_runs WHERE outcome IS NULL",[storage::now()]).map_err(|e|e.to_string())?;
    db.execute("UPDATE local_mcp_runs SET outcome='interrupted',finished_at=?1 WHERE outcome IS NULL",
        [storage::now()]).map_err(|e|e.to_string())?;
    Ok(())
}

pub(crate) fn prepare(store: &Store, config: &RunConfig, run_id: &str, turn_id: i64) -> Result<()> {
    let root: Option<(String, Option<String>, String)> = store.db.query_row(
        "SELECT t.session_id,w.worker_id,root.mode FROM local_mcp_tasks t
         LEFT JOIN architect_workers w ON w.parent_session_id=t.session_id AND w.session_id=?1
         JOIN sessions root ON root.id=t.session_id JOIN sessions current ON current.id=?1
         WHERE (t.session_id=?1 OR w.session_id=?1) AND root.project_id=current.project_id",
        [&config.session_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ).optional().map_err(|e|e.to_string())?;
    let Some((task_id,worker_id,requested_mode)) = root else { return Ok(()); };
    #[cfg(any(target_os = "windows", test))]
    let direct = super::turn_claim::saver_context_for(&config.session_id);
    #[cfg(not(any(target_os = "windows", test)))]
    let direct: Option<String> = None;
    let team = crate::architect::load(store, &task_id)?;
    // Compare a known profile name without exposing user-defined text.
    let team_name = team.as_ref().and_then(|t| t.config.name.as_deref()).map(sha256);
    let expected = direct.or_else(|| team.as_ref().and_then(|t| t.mcp_saver_context.clone()));
    let saver_level = expected.as_deref().and_then(|block| block.lines().last())
        .and_then(|line| line.strip_prefix("PandaCode Caveman level: "))
        .filter(|level| matches!(*level, "lite" | "full" | "ultra" | "off"));
    let present = expected.as_ref().is_some_and(|context| !context.is_empty() && config.prompt.contains(context.as_str()));
    let tx = store.db.unchecked_transaction().map_err(|e|e.to_string())?;
    tx.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,worker_id,turn_id,
        provider,model,reasoning_effort,mode,saver_context_bytes,saver_context_present,prepared_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![run_id,task_id,config.session_id,worker_id,turn_id,config.provider,config.model,
            config.reasoning_effort,config.mode,expected.as_ref().map_or(0,|c|c.len()) as i64,present,storage::now()]
    ).map_err(|e|e.to_string())?;
    tx.execute("INSERT INTO local_mcp_run_handoff(run_id,expected_saver_sha256) VALUES(?1,?2)",
        params![run_id,expected.as_deref().filter(|context|!context.is_empty()).map(sha256)]).map_err(|e|e.to_string())?;
    tx.execute("INSERT INTO local_mcp_run_options(run_id,team_name,saver_level,requested_mode) VALUES(?1,?2,?3,?4)",
        params![run_id,team_name,saver_level,requested_mode]).map_err(|e|e.to_string())?;
    progress(&tx,run_id,Some(&config.session_id),"prepared",false)?;
    tx.commit().map_err(|e|e.to_string())
}

pub(crate) fn dispatched(store: &Store, run_id: &str, config: &RunConfig) -> Result<()> {
    let expected: Option<(Option<String>,i64)>=store.db.query_row(
        "SELECT h.expected_saver_sha256,r.saver_context_bytes FROM local_mcp_runs r
         LEFT JOIN local_mcp_run_handoff h USING(run_id)
         WHERE r.run_id=?1 AND r.session_id=?2 AND r.outcome IS NULL AND r.dispatched_at IS NULL",
        params![run_id,config.session_id],|row|Ok((row.get(0)?,row.get(1)?))).optional().map_err(|e|e.to_string())?;
    let Some((expected,len))=expected else {return Ok(());};
    let present=expected.as_deref().map(|hash|guidance_present(&config.prompt,hash,len.max(0) as usize));
    let tx=store.db.unchecked_transaction().map_err(|e|e.to_string())?;
    tx.execute("INSERT INTO local_mcp_run_handoff(run_id,handoff_provider,handoff_model,handoff_effort,handoff_mode,handoff_saver_present,handoff_recorded_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(run_id) DO UPDATE SET
        handoff_provider=excluded.handoff_provider,handoff_model=excluded.handoff_model,handoff_effort=excluded.handoff_effort,
        handoff_mode=excluded.handoff_mode,handoff_saver_present=excluded.handoff_saver_present,handoff_recorded_at=excluded.handoff_recorded_at",
        params![run_id,config.provider,config.model,config.reasoning_effort,config.mode,present,storage::now()]).map_err(|e|e.to_string())?;
    tx.execute("UPDATE local_mcp_runs SET dispatched_at=?2 WHERE run_id=?1 AND outcome IS NULL AND dispatched_at IS NULL",
        params![run_id,storage::now()]).map_err(|e|e.to_string())?;
    progress(&tx,run_id,Some(&config.session_id),"provider_handoff",false)?;
    tx.commit().map_err(|e|e.to_string())
}

// Only bounded identifiers from the structured native protocol; never store
// the session/thread ID, command line, credentials or prompt/transcript.
fn reported(value: &serde_json::Value, key: &str) -> Option<String> {
    value[key].as_str().filter(|v| !v.is_empty() && v.len()<=200 &&
        v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))).map(str::to_owned)
}

pub(crate) fn event(store: &Store, run_id: &str, event: &AgentEvent) -> Result<()> {
    match event.kind.as_str() {
        "session" => {
            let settings = event.data.as_ref().map(|value|&value["nativeSettings"]);
            store.db.execute("UPDATE local_mcp_runs SET native_session_at=COALESCE(native_session_at,?3),
                reported_model=COALESCE(?4,reported_model),reported_effort=COALESCE(?5,reported_effort),
                reported_sandbox=COALESCE(?6,reported_sandbox),reported_approval=COALESCE(?7,reported_approval)
                WHERE run_id=?1 AND session_id=?2 AND dispatched_at IS NOT NULL AND outcome IS NULL",
                params![run_id,event.session_id,storage::now(),settings.and_then(|v|reported(v,"model")),
                settings.and_then(|v|reported(v,"reasoningEffort")),settings.and_then(|v|reported(v,"sandbox")),
                settings.and_then(|v|reported(v,"approvalPolicy"))]).map_err(|e|e.to_string())?;
        }
        "turn_start" => {
            store.db.execute("UPDATE local_mcp_runs SET native_turn_at=COALESCE(native_turn_at,?3)
                WHERE run_id=?1 AND session_id=?2 AND dispatched_at IS NOT NULL AND outcome IS NULL",
                params![run_id,event.session_id,storage::now()]).map_err(|e|e.to_string())?;
        }
        "tool" => {
            if let Some(tool) = &event.tool {
                super::test_observation::observe(store,run_id,&event.session_id,tool)?;
            }
        }
        _ => {}
    }
    if let Some(kind)=progress_kind(event) {
        let live: bool=store.db.query_row("SELECT EXISTS(SELECT 1 FROM local_mcp_runs WHERE run_id=?1 AND session_id=?2 AND dispatched_at IS NOT NULL AND outcome IS NULL)",params![run_id,event.session_id],|row|row.get(0)).map_err(|e|e.to_string())?;
        if live {progress(&store.db,run_id,Some(&event.session_id),kind,false)?;}
    }
    Ok(())
}
pub(crate) fn finish(store: &Store, run_id: &str, success: bool, stopped: bool) -> Result<()> {
    let tx = store.db.unchecked_transaction().map_err(|e|e.to_string())?;
    super::test_observation::settle(&tx,run_id)?;
    let outcome = if stopped {"cancelled"} else if success {"completed"} else {"failed"};
    progress(&tx,run_id,None,outcome,true)?;
    tx.execute("UPDATE local_mcp_runs SET finished_at=?2,outcome=?3 WHERE run_id=?1 AND outcome IS NULL",
        params![run_id,storage::now(),outcome]).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e|e.to_string())
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn page(db: &Connection, client: &str, args: &serde_json::Value) -> Result<serde_json::Value> {
    use serde_json::{json,Value};
    let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id required.")?;
    super::task_observation::owned_project(db,client,task_id)?;
    let run_id = args["run_id"].as_str();
    if run_id.is_some_and(|id| id.is_empty() || id.len() > 128) {
        return Err("invalid_arguments: invalid run ID.".into());
    }
    if run_id.is_some() && args.get("cursor").is_some() {
        return Err("invalid_arguments: choose run_id for a refresh or cursor for a page.".into());
    }
    if let Some(run_id)=run_id {
        let known: bool=db.query_row("SELECT EXISTS(SELECT 1 FROM local_mcp_runs WHERE task_id=?1 AND run_id=?2)",
            params![task_id,run_id],|row|row.get(0)).map_err(|e|e.to_string())?;
        if !known {return Err("task_not_owned: run does not belong to this execution stream.".into());}
    }
    let after = match args["cursor"].as_str() {
        Some(value) => parse_execution_cursor(value,client,task_id)?,
        None => 0,
    };
    let limit = args["limit"].as_u64().unwrap_or(10);
    if !(1..=10).contains(&limit) {return Err("invalid_arguments: invalid execution page limit.".into());}
    let mut stmt = db.prepare("SELECT id,run_id,session_id,worker_id,turn_id,provider,model,reasoning_effort,mode,
        saver_context_bytes,saver_context_present,prepared_at,dispatched_at,native_session_at,native_turn_at,
        reported_model,reported_effort,reported_sandbox,reported_approval,finished_at,outcome,
        handoff_provider,handoff_model,handoff_effort,handoff_mode,handoff_saver_present,handoff_recorded_at,team_name,saver_level,requested_mode
        FROM local_mcp_runs LEFT JOIN local_mcp_run_handoff USING(run_id)
        LEFT JOIN local_mcp_run_options USING(run_id)
        WHERE task_id=?1 AND id>?2 AND (?4 IS NULL OR local_mcp_runs.run_id=?4)
        ORDER BY id LIMIT ?3").map_err(|e|e.to_string())?;
    let rows = stmt.query_map(params![task_id,after,limit as i64+1,run_id], |r| {
        let id = r.get::<_,i64>(0)?;
        let handoff_at=r.get::<_,Option<i64>>(26)?;
        let handoff=if handoff_at.is_some() {json!({"provider":r.get::<_,Option<String>>(21)?,"model":r.get::<_,Option<String>>(22)?,
            "reasoningEffort":r.get::<_,Option<String>>(23)?,"mode":r.get::<_,Option<String>>(24)?,
            "saverGuidancePresent":r.get::<_,Option<bool>>(25)?,"recordedAt":handoff_at})} else {Value::Null};
        Ok((id,json!({"runId":r.get::<_,String>(1)?,"sessionId":r.get::<_,String>(2)?,
            "workerId":r.get::<_,Option<String>>(3)?,"turnId":r.get::<_,i64>(4)?.to_string(),
            "requested":{"mode":r.get::<_,Option<String>>(29)?,"teamNameSha256":r.get::<_,Option<String>>(27)?,
                "cavemanLevel":r.get::<_,Option<String>>(28)?},
            "effective":{"reportedSandbox":r.get::<_,Option<String>>(17)?,
                "reportedApprovalPolicy":r.get::<_,Option<String>>(18)?,
                "workerId":r.get::<_,Option<String>>(3)?,
                "cavemanLevelAtHandoff":if r.get::<_,Option<bool>>(25)? == Some(true) {
                    r.get::<_,Option<String>>(28)?
                } else { None }},
            "nativeLaunchConfiguration":{"provider":r.get::<_,String>(5)?,"model":r.get::<_,String>(6)?,
                "reasoningEffort":r.get::<_,Option<String>>(7)?,"mode":r.get::<_,String>(8)?},
            "saverContextBytes":r.get::<_,i64>(9)?,"saverGuidancePresentAtPreparation":r.get::<_,bool>(10)?,
            "preparedAt":r.get::<_,i64>(11)?,"providerHandoffAt":r.get::<_,Option<i64>>(12)?,
            "nativeSessionAt":r.get::<_,Option<i64>>(13)?,"nativeTurnAt":r.get::<_,Option<i64>>(14)?,
            "providerHandoffConfiguration":handoff,
            "lastReportedThreadSettings":{"model":r.get::<_,Option<String>>(15)?,
                "reasoningEffort":r.get::<_,Option<String>>(16)?,"sandbox":r.get::<_,Option<String>>(17)?,
                "approvalPolicy":r.get::<_,Option<String>>(18)?},
            "finishedAt":r.get::<_,Option<i64>>(19)?,"outcome":r.get::<_,Option<String>>(20)?})))
    }).map_err(|e|e.to_string())?.collect::<std::result::Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    let has_more = rows.len()>limit as usize;
    let last = rows.iter().take(limit as usize).next_back().map_or(after,|r|r.0);
    let items = rows.into_iter().take(limit as usize).map(|r|r.1).collect::<Vec<Value>>();
    let cursor=run_id.is_none().then(||execution_cursor(client,task_id,None,last));
    Ok(json!({"taskId":task_id,"items":items,"hasMore":has_more,"nextCursor":has_more.then(||cursor.clone()).flatten(),"afterCursor":cursor,
        "evidenceScope":"Native launch configuration and separately reported thread settings; missing values are not inferred."}))
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn event_page(db: &Connection,client: &str,args: &serde_json::Value) -> Result<serde_json::Value> {
    use serde_json::{json,Value};
    let task=args["task_id"].as_str().ok_or("invalid_arguments: task_id required.")?;
    let project=super::task_observation::owned_project(db,client,task)?;
    let worker=args["worker_id"].as_str();
    let run=args.get("run_id").map(|v|v.as_str().filter(|id| !id.is_empty() && id.len()<=128)
        .ok_or("invalid_arguments: invalid run ID.")).transpose()?;
    if worker.is_some() && run.is_none() {
        return Err("invalid_arguments: worker_id requires run_id for exact event observation.".into());
    }
    if let Some(run)=run {
        let session=if let Some(worker)=worker {
            db.query_row("SELECT w.session_id FROM architect_workers w JOIN sessions s ON s.id=w.session_id
                WHERE w.parent_session_id=?1 AND w.worker_id=?2 AND s.project_id=?3",
                params![task,worker,project],|row|row.get::<_,String>(0)).optional().map_err(|e|e.to_string())?
                .ok_or("task_not_owned: the worker does not belong to this task.")?
        } else { task.to_owned() };
        let owned:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM local_mcp_runs
            WHERE task_id=?1 AND session_id=?2 AND worker_id IS ?3 AND run_id=?4)",
            params![task,session,worker,run],|row|row.get(0)).map_err(|e|e.to_string())?;
        if !owned {return Err("task_not_owned: run does not belong to this event stream.".into());}
    }
    let after=match args["cursor"].as_str() {
        Some(value)=>parse_event_cursor(value,task,run,worker,client)?,
        None=>0,
    };
    let limit=args["limit"].as_u64().unwrap_or(25);
    if !(1..=50).contains(&limit){return Err("invalid_arguments: invalid event page limit.".into());}
    let mut stmt=db.prepare("SELECT e.id,e.run_id,e.kind,e.recorded_at,r.worker_id,r.session_id
        FROM local_mcp_run_events e JOIN local_mcp_runs r USING(run_id)
        WHERE r.task_id=?1 AND e.id>?2 AND (?3 IS NULL OR r.run_id=?3)
          AND (?4 IS NULL OR r.worker_id=?4) ORDER BY e.id LIMIT ?5").map_err(|e|e.to_string())?;
    let rows=stmt.query_map(params![task,after,run,worker,limit as i64+1],|row|{
        let id=row.get::<_,i64>(0)?;
        Ok((id,json!({"eventId":id.to_string(),"runId":row.get::<_,String>(1)?,"kind":row.get::<_,String>(2)?,
            "recordedAt":row.get::<_,i64>(3)?,"workerId":row.get::<_,Option<String>>(4)?,"sessionId":row.get::<_,String>(5)?})))
    }).map_err(|e|e.to_string())?.collect::<std::result::Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    let omitted: i64=db.query_row("SELECT COALESCE(SUM(o.omitted),0) FROM local_mcp_run_event_omissions o
        JOIN local_mcp_runs r USING(run_id) WHERE r.task_id=?1
          AND (?2 IS NULL OR r.run_id=?2) AND (?3 IS NULL OR r.worker_id=?3)",params![task,run,worker],|row|row.get(0)).map_err(|e|e.to_string())?;
    let has_more=rows.len()>limit as usize;
    let last=rows.iter().take(limit as usize).next_back().map_or(after,|row|row.0);
    let next_cursor=event_cursor(task,run,worker,client,last);
    let items=rows.into_iter().take(limit as usize).map(|row|row.1).collect::<Vec<Value>>();
    let mut page=json!({"taskId":task,"items":items,"hasMore":has_more,"nextCursor":has_more.then(||next_cursor.clone()),
        "afterCursor":next_cursor,"omittedProgressEvents":omitted,"historyFromSchema":77,
        "evidenceScope":"Ordered native metadata only; pre-upgrade history is not reconstructed. Terminal outcomes are retained beyond the per-run progress cap."});
    if let Some(run)=run {page["runId"]=json!(run);}
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn exact_execution_refresh_denies_missing_and_other_task_runs() {
        let mut store=Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client,_)=super::super::pairing::store::issue_pending(&mut store.db,"client",1).unwrap();
        store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[&client]).unwrap();
        store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[&client]).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        let task=store.create_session("p","codex","fixture-model","full").unwrap();
        let empty_task=store.create_session("p","codex","fixture-model","full").unwrap();
        let foreign_task=store.create_session("p","codex","fixture-model","full").unwrap();
        for owned in [&task,&empty_task,&foreign_task] {
            store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![owned.id,client]).unwrap();
        }
        for (run,owner) in [("known-run",&task),("other-task-run",&foreign_task)] {
            store.db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
                saver_context_bytes,saver_context_present,prepared_at) VALUES(?1,?2,?2,1,'codex','fixture-model','full',0,0,1)",
                params![run,owner.id]).unwrap();
        }
        let known=page(&store.db,&client,&json!({"task_id":task.id,"run_id":"known-run"})).unwrap();
        assert_eq!(known["items"].as_array().unwrap().len(),1);
        let aggregate=page(&store.db,&client,&json!({"task_id":empty_task.id})).unwrap();
        assert_eq!(aggregate["items"],json!([]));
        assert!(aggregate["afterCursor"].is_string());
        let missing=page(&store.db,&client,&json!({"task_id":task.id,"run_id":"missing-run"})).unwrap_err();
        let other_task=page(&store.db,&client,&json!({"task_id":task.id,"run_id":"other-task-run"})).unwrap_err();
        assert!(missing.starts_with("task_not_owned:"),"{missing}");
        assert!(other_task.starts_with("task_not_owned:"),"{other_task}");
        assert_eq!(missing,other_task);
    }
    #[test]
    fn prepare_rolls_back_metadata_on_event_failure_and_retries_cleanly() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client,_) = super::super::pairing::store::issue_pending(&mut store.db,"client",1).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        let task = store.create_session("p","codex","fixture-model","full").unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
        let config = RunConfig {session_id:task.id.clone(),provider:"codex".into(),model:"fixture-model".into(),
            reasoning_effort:Some("max".into()),mode:"full".into(),reviewer_boundary:false,reviewer_policy:None,
            cwd:"fixture".into(),resume_id:None,prompt:"private-prompt".into(),instructions:String::new(),
            skill:None,goal:None,codex_settings:None,images:vec![]};
        let counts = || -> (i64,i64,i64,i64) {
            store.db.query_row("SELECT
                (SELECT COUNT(*) FROM local_mcp_runs WHERE run_id=?1),
                (SELECT COUNT(*) FROM local_mcp_run_handoff WHERE run_id=?1),
                (SELECT COUNT(*) FROM local_mcp_run_events WHERE run_id=?1),
                (SELECT COUNT(*) FROM local_mcp_run_events WHERE run_id=?1 AND kind='prepared')",
                ["run"],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap()
        };
        store.db.execute_batch("CREATE TEMP TRIGGER fail_prepared_event
            BEFORE INSERT ON local_mcp_run_events
            WHEN NEW.run_id='run' AND NEW.kind='prepared'
            BEGIN SELECT RAISE(ABORT,'fixture prepared event failure'); END;").unwrap();
        let err = prepare(&store,&config,"run",42).unwrap_err();
        assert!(err.contains("fixture prepared event failure"));
        assert_eq!(counts(),(0,0,0,0));
        store.db.execute_batch("DROP TRIGGER temp.fail_prepared_event;").unwrap();
        prepare(&store,&config,"run",42).unwrap();
        assert_eq!(counts(),(1,1,1,1));
    }
    #[test]
    fn finish_rolls_back_on_outcome_failure_and_retries_exactly_once() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client,_) = super::super::pairing::store::issue_pending(&mut store.db,"client",1).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        let task = store.create_session("p","codex","fixture-model","full").unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
        let config = RunConfig {session_id:task.id.clone(),provider:"codex".into(),model:"fixture-model".into(),
            reasoning_effort:Some("max".into()),mode:"full".into(),reviewer_boundary:false,reviewer_policy:None,
            cwd:"fixture".into(),resume_id:None,prompt:"fixture".into(),instructions:String::new(),
            skill:None,goal:None,codex_settings:None,images:vec![]};
        prepare(&store,&config,"run",42).unwrap();
        store.db.execute("INSERT INTO local_mcp_tests(run_id,tool_sha256,command,started_at,state)
            VALUES('run',?1,'cargo test',42,'running')",["a".repeat(64)]).unwrap();
        let snapshot = || -> (Option<String>,Option<i64>,String,Option<i64>,i64,i64,i64) {
            store.db.query_row("SELECT r.outcome,r.finished_at,t.state,t.finished_at,
                (SELECT COUNT(*) FROM local_mcp_run_events WHERE run_id=r.run_id),
                (SELECT COUNT(*) FROM local_mcp_run_events WHERE run_id=r.run_id AND kind='prepared'),
                (SELECT COUNT(*) FROM local_mcp_run_events WHERE run_id=r.run_id AND kind='completed')
                FROM local_mcp_runs r JOIN local_mcp_tests t ON t.run_id=r.run_id
                WHERE r.run_id='run'",[],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,
                    r.get(4)?,r.get(5)?,r.get(6)?))).unwrap()
        };
        let initial = snapshot();
        assert_eq!(initial,(None,None,"running".into(),None,1,1,0));
        store.db.execute_batch("CREATE TEMP TRIGGER fail_finish_outcome
            BEFORE UPDATE OF outcome ON local_mcp_runs
            WHEN OLD.run_id='run' AND OLD.outcome IS NULL AND NEW.outcome='completed'
            BEGIN SELECT RAISE(ABORT,'fixture outcome update failure'); END;").unwrap();
        let err = finish(&store,"run",true,false).unwrap_err();
        assert!(err.contains("fixture outcome update failure"));
        assert_eq!(snapshot(),initial);
        store.db.execute_batch("DROP TRIGGER temp.fail_finish_outcome;").unwrap();
        finish(&store,"run",true,false).unwrap();
        let completed = snapshot();
        assert_eq!(completed.0.as_deref(),Some("completed"));
        assert!(completed.1.is_some());
        assert_eq!(completed.2,"uncertain");
        assert!(completed.3.is_some());
        assert_eq!((completed.4,completed.5,completed.6),(2,1,1));
        finish(&store,"run",false,true).unwrap();
        assert_eq!(snapshot(),completed);
    }
    #[test]
    fn run_receipt_separates_config_from_provider_ack_and_denies_other_client() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client,_) = super::super::pairing::store::issue_pending(&mut store.db,"client",1).unwrap();
        let (other,_) = super::super::pairing::store::issue_pending(&mut store.db,"other",2).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        for id in [&client,&other] {
            store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[id]).unwrap();
            store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[id]).unwrap();
        }
        let task = store.create_session("p","codex","fixture-model","full").unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
        let config = RunConfig {session_id:task.id.clone(),provider:"codex".into(),model:"fixture-model".into(),
            reasoning_effort:Some("max".into()),mode:"full".into(),reviewer_boundary:false,reviewer_policy:None,
            cwd:"fixture".into(),resume_id:None,prompt:"private-prompt".into(),instructions:String::new(),
            skill:None,goal:None,codex_settings:None,images:vec![]};
        prepare(&store,&config,"run",42).unwrap();
        let args = json!({"task_id":task.id});
        let before = page(&store.db,&client,&args).unwrap();
        assert!(before["items"][0]["nativeSessionAt"].is_null());
        assert_eq!(before["items"][0]["nativeLaunchConfiguration"]["mode"],"full");
        assert!(before["items"][0]["lastReportedThreadSettings"]["model"].is_null());
        assert!(!before.to_string().contains("private-prompt"));
        assert!(page(&store.db,&other,&args).is_err());
        dispatched(&store,"run",&config).unwrap();
        let ack = AgentEvent {session_id:task.id.clone(),kind:"session".into(),text:"private-thread-id".into(),
            request_id:None,tool:None,data:Some(json!({"nativeSettings":{"model":"ack-model","reasoningEffort":"high","sandbox":"dangerFullAccess","approvalPolicy":"never"}}))};
        event(&store,"run",&ack).unwrap();
        let after = page(&store.db,&client,&args).unwrap();
        assert_eq!(after["items"][0]["lastReportedThreadSettings"]["model"],"ack-model");
        assert_eq!(after["items"][0]["lastReportedThreadSettings"]["reasoningEffort"],"high");
        assert_eq!(after["items"][0]["nativeLaunchConfiguration"]["reasoningEffort"],"max");
        assert!(!after.to_string().contains("private-thread-id"));
        assert_eq!(after["items"][0]["providerHandoffConfiguration"]["model"],"fixture-model");
        assert!(after["items"][0]["providerHandoffConfiguration"]["saverGuidancePresent"].is_null());
        let first=event_page(&store.db,&client,&json!({"task_id":task.id,"limit":2})).unwrap();
        assert_eq!(first["items"][0]["kind"],"prepared");
        assert_eq!(first["items"][1]["kind"],"provider_handoff");
        assert!(first["hasMore"].as_bool().unwrap());
        let next=event_page(&store.db,&client,&json!({"task_id":task.id,"cursor":first["nextCursor"]})).unwrap();
        assert_eq!(next["items"][0]["kind"],"native_session");
        assert!(!next.to_string().contains("private-thread-id"));
        assert!(event_page(&store.db,&other,&args).is_err());
        let worker=store.create_session("p","codex","fixture-model","full").unwrap();
        store.db.execute("INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'worker-one',?2)",params![task.id,worker.id]).unwrap();
        let worker_config=RunConfig{session_id:worker.id.clone(),..config.clone()};
        prepare(&store,&worker_config,"worker-run",44).unwrap();
        // Provider handoff is a separate native event, not inferred from preparation.
        dispatched(&store,"worker-run",&worker_config).unwrap();
        let exact=event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one","limit":1})).unwrap();
        assert_eq!(exact["runId"],"worker-run");
        assert_eq!(exact["items"][0]["runId"],"worker-run");
        assert_eq!(exact["items"][0]["workerId"],"worker-one");
        assert_eq!(exact["items"].as_array().unwrap().len(),1);
        assert!(exact["hasMore"].as_bool().unwrap());
        let exact_next=event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one","cursor":exact["nextCursor"],"limit":1})).unwrap();
        assert_eq!(exact_next["items"][0]["kind"],"provider_handoff");
        assert_ne!(exact_next["afterCursor"],exact["afterCursor"]);
        let exact_poll=event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one","cursor":exact_next["afterCursor"]})).unwrap();
        assert_eq!(exact_poll["items"].as_array().unwrap().len(),0);
        assert_eq!(exact_poll["afterCursor"],exact_next["afterCursor"]);
        assert!(exact_poll["nextCursor"].is_null());
        assert!(!exact_next["hasMore"].as_bool().unwrap());
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"cursor":exact["nextCursor"]})).unwrap_err().starts_with("invalid_cursor:"));
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","cursor":exact["nextCursor"]})).unwrap_err().starts_with("task_not_owned:"));
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one","cursor":"v1:01:bad"})).unwrap_err().starts_with("invalid_cursor:"));
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one","cursor":"v1:1:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"})).unwrap_err().starts_with("invalid_cursor:"));
        let legacy=event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one","cursor":"1","limit":1})).unwrap();
        assert_eq!(legacy["items"].as_array().unwrap().len(),1);
        // Before v1, the same numeric position from this exact worker stream was accepted by the aggregate selector.
        let legacy_reuse=event_page(&store.db,&client,&json!({"task_id":task.id,"cursor":"4","limit":1})).unwrap();
        assert_eq!(legacy_reuse["items"][0]["eventId"],"5");
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"run","worker_id":"worker-one"})).is_err());
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"missing"})).is_err());
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"missing"})).is_err());
        assert!(event_page(&store.db,&other,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one"})).is_err());
        let foreign_task=store.create_session("p","codex","fixture-model","full").unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![foreign_task.id,client]).unwrap();
        store.db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at) VALUES('foreign-task-run',?1,?1,45,'codex','fixture-model','full',0,0,1)",[&foreign_task.id]).unwrap();
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"foreign-task-run"})).is_err());
        let aggregate_before=event_page(&store.db,&client,&json!({"task_id":task.id})).unwrap();
        assert!(aggregate_before.get("runId").is_none());
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"cursor":aggregate_before["afterCursor"]})).is_ok());
        assert!(event_page(&store.db,&client,&json!({"task_id":foreign_task.id,"cursor":aggregate_before["afterCursor"]})).unwrap_err().starts_with("invalid_cursor:"));
        let root_stream=event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"run"})).unwrap();
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one","cursor":root_stream["afterCursor"]})).unwrap_err().starts_with("invalid_cursor:"));
        assert!(event_page(&store.db,&client,&json!({"task_id":task.id,"worker_id":"worker-one"})).unwrap_err().starts_with("invalid_arguments:"));
        for _ in 0..PROGRESS_LIMIT {progress(&store.db,"run",Some(&task.id),"tool_finished",false).unwrap();}
        for _ in 0..PROGRESS_LIMIT {progress(&store.db,"worker-run",Some(&worker.id),"tool_finished",false).unwrap();}
        let root_omitted=event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"run"})).unwrap()["omittedProgressEvents"].as_i64().unwrap();
        let worker_omitted=event_page(&store.db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one"})).unwrap()["omittedProgressEvents"].as_i64().unwrap();
        let aggregate_omitted=event_page(&store.db,&client,&args).unwrap()["omittedProgressEvents"].as_i64().unwrap();
        assert!(root_omitted>0);
        assert!(worker_omitted>0);
        assert_eq!(aggregate_omitted,root_omitted+worker_omitted);
        recover(&store.db).unwrap();
        assert_eq!(page(&store.db,&client,&args).unwrap()["items"][0]["outcome"],"interrupted");
        finish(&store,"run",true,false).unwrap();
        assert_eq!(page(&store.db,&client,&args).unwrap()["items"][0]["outcome"],"interrupted");
        let terminal: i64=store.db.query_row("SELECT COUNT(*) FROM local_mcp_run_events WHERE run_id='run' AND kind='recovered_interrupted'",[],|row|row.get(0)).unwrap();
        assert_eq!(terminal,1);

        prepare(&store,&config,"later",43).unwrap();
        let exact = json!({"task_id":task.id,"run_id":"later"});
        let refresh = page(&store.db,&client,&exact).unwrap();
        assert_eq!(refresh["items"].as_array().unwrap().len(),1);
        assert_eq!(refresh["items"][0]["runId"],"later");
        assert!(refresh["items"][0]["outcome"].is_null());
        finish(&store,"later",true,false).unwrap();
        assert_eq!(page(&store.db,&client,&exact).unwrap()["items"][0]["outcome"],"completed");
        assert!(page(&store.db,&other,&exact).is_err());
        assert!(page(&store.db,&client,&json!({"task_id":task.id,"run_id":"unknown"}))
            .unwrap_err().starts_with("task_not_owned:"));
        assert!(page(&store.db,&client,&json!({"task_id":task.id,"run_id":"later","cursor":"1"})).is_err());
    }

    #[tokio::test]
    async fn accepted_turn_replays_and_returns_only_its_own_codex_output() {
        use super::super::{protocol, receipt_store::{claim_in, ReceiptClaim}, task_observation,
            turn_claim::{TurnClaim, MCP_TURN_CLAIM}};
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client, _) = super::super::pairing::store::issue_pending(&mut store.db, "fixture", 1).unwrap();
        let db = &store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')", []).unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1", [&client]).unwrap();
        for cap in ["submitTurns", "fullAccess"] {
            db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,?2)", params![client,cap]).unwrap();
        }
        let task = store.create_session("p","codex","fixture-model","full").unwrap();
        db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)", params![task.id,client]).unwrap();
        let mut first = None;
        for (run, key, reply) in [
            ("run-a", "first", "fixture reply A"),
            ("run-b", "second", "fixture reply B"),
        ] {
            let submit = json!({"task_id":task.id,"prompt":"request","idempotency_key":key});
            protocol::validate_arguments("submit_turn", &submit).unwrap();
            let tx = db.unchecked_transaction().unwrap();
            assert_eq!(claim_in(&tx,&client,"submit_turn",key,"hash").unwrap(), ReceiptClaim::New);
            tx.commit().unwrap();
            let guidance = "\n\nResponse style (PandaCode token saver): fixture\nPandaCode Caveman level: ultra";
            let claim = TurnClaim { client_id:client.clone(), task_id:task.id.clone(), project_id:"p".into(),
                receipt_key:key.into(),payload_hash:"hash".into(),previous_turn_id:super::super::turn_claim::latest_turn(db,&task.id).unwrap(),
                saver_context:guidance.into(),attachment_images_supplied:0 };
            let config = RunConfig {session_id:task.id.clone(),provider:"codex".into(),model:"fixture-model".into(),
                reasoning_effort:None,mode:"full".into(),reviewer_boundary:false,reviewer_policy:None,
                cwd:"fixture".into(),resume_id:None,prompt:format!("{}{guidance}",submit["prompt"].as_str().unwrap()),instructions:String::new(),
                skill:None,goal:None,codex_settings:None,images:vec![]};
            let turn = MCP_TURN_CLAIM
                .scope(claim.clone(), async {
                    let turn = store.begin_task_turn(&task.id, &config.prompt).unwrap();
                    prepare(&store, &config, run, turn).unwrap();
                    turn
                })
                .await;
            let tx = db.unchecked_transaction().unwrap();
            let ReceiptClaim::Replay(saved) = claim_in(&tx,&client,"submit_turn",key,"hash").unwrap() else { panic!() };
            assert_eq!(saved["turnId"], turn.to_string());
            assert_eq!(claim_in(&tx,&client,"submit_turn",key,"changed").unwrap(), ReceiptClaim::Conflict);
            tx.commit().unwrap();
            dispatched(&store,run,&config).unwrap();
            let buffer = std::sync::Mutex::new(String::new());
            for mut e in crate::providers::fixture_codex_turn(config, reply) {
                event(&store,run,&e).unwrap();
                if e.kind == "text" { buffer.lock().unwrap().push_str(&e.text); }
                else { crate::save_run_activity(&store,&buffer,&mut e,None,run).unwrap(); }
            }
            crate::flush_run_assistant(&store,&task.id,&buffer,run).unwrap();
            store.finish_task_turn(&task.id,true,false).unwrap();
            finish(&store,run,true,false).unwrap();
            let args = json!({"task_id":task.id,"run_id":run});
            protocol::validate_arguments("get_task_results",&args).unwrap();
            let status = &page(db,&client,&args).unwrap()["items"][0];
            assert_eq!(status["turnId"], saved["turnId"]);
            assert!(status["nativeTurnAt"].is_number());
            assert_eq!(status["outcome"], "completed");
            assert_eq!(status["effective"]["reportedSandbox"], "dangerFullAccess");
            assert_eq!(status["effective"]["reportedApprovalPolicy"], "never");
            assert_eq!(status["effective"]["cavemanLevelAtHandoff"], "ultra");
            let results = task_observation::results(db,&client,&args).unwrap();
            assert_eq!(results["items"].as_array().unwrap().len(), 1);
            assert_eq!(results["items"][0]["content"], reply);
            let id = results["items"][0]["messageId"].clone();
            if let Some(previous) = first.replace(id.clone()) { assert_ne!(id,previous); }

            // Match the current turn so only the consumed receipt blocks admission.
            let replay = TurnClaim {
                previous_turn_id: turn,
                ..claim
            };
            let error = MCP_TURN_CLAIM
                .scope(replay, async { store.begin_task_turn(&task.id, "request") })
                .await
                .unwrap_err();
            assert!(error.starts_with("receipt_pending:"), "{error}");
        }
        let session = task_observation::results(db, &client, &json!({"task_id":task.id})).unwrap();
        let items = session["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["content"], "fixture reply A");
        assert_eq!(items[1]["content"], "fixture reply B");
        assert_eq!(page(db,&client,&json!({"task_id":task.id})).unwrap()["items"].as_array().unwrap().len(),2);
    }

    #[test]
    fn guidance_hash_verifies_the_exact_provider_handoff_block() {
        let guidance="\n\nResponse style (PandaCode token saver, Ultra)\nFixture guidance.";
        let hash=sha256(guidance);
        assert!(guidance_present(&format!("task{guidance}\nextra"),&hash,guidance.len()));
        assert!(!guidance_present("task without guidance",&hash,guidance.len()));
        assert!(!guidance_present(&guidance.replace("Ultra","Light"),&hash,guidance.len()));
    }

    #[test]
    fn execution_cursors_are_bound_to_task_client_and_run_selector() {
        let mut store=Store::open(std::path::Path::new(":memory:")).unwrap();
        let (client,_)=super::super::pairing::store::issue_pending(&mut store.db,"client",1).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        let task=store.create_session("p","codex","fixture-model","full").unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
        store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[&client]).unwrap();
        store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[&client]).unwrap();
        for (run,turn) in [("first-run",1),("later-run",2)] {
            store.db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
                saver_context_bytes,saver_context_present,prepared_at) VALUES(?1,?2,?2,?3,'codex','fixture-model','full',0,0,1)",
                params![run,task.id,turn]).unwrap();
        }
        let aggregate=page(&store.db,&client,&json!({"task_id":task.id,"limit":1})).unwrap();
        assert_eq!(aggregate["items"][0]["runId"],"first-run");
        assert!(aggregate["afterCursor"].as_str().unwrap().len()<=39);
        assert_eq!(execution_cursor(&client,&task.id,None,i64::MAX).len(),39);
        let later=page(&store.db,&client,&json!({"task_id":task.id,"run_id":"later-run"})).unwrap();
        assert_eq!(later["items"].as_array().unwrap().len(),1);
        assert_eq!(later["items"][0]["runId"],"later-run");
        assert!(later["nextCursor"].is_null());
        assert!(later["afterCursor"].is_null());
        let later_again=page(&store.db,&client,&json!({"task_id":task.id,"run_id":"later-run"})).unwrap();
        assert_eq!(later_again["items"],later["items"]);
        assert!(later_again["nextCursor"].is_null() && later_again["afterCursor"].is_null());
        let legacy=page(&store.db,&client,&json!({"task_id":task.id,"cursor":"0","limit":1})).unwrap();
        assert_eq!(legacy["items"][0]["runId"],"first-run");
        assert!(aggregate["nextCursor"].as_str().unwrap().starts_with("v1:"));
        let continued=page(&store.db,&client,&json!({"task_id":task.id,"cursor":aggregate["nextCursor"]})).unwrap();
        assert_eq!(continued["items"][0]["runId"],"later-run");
        assert_ne!(continued["afterCursor"],aggregate["nextCursor"]);
        assert!(continued["nextCursor"].is_null());
        assert!(page(&store.db,&client,&json!({"task_id":task.id,"cursor":"v1:01:bad"})).unwrap_err().starts_with("invalid_cursor:"));
        assert!(page(&store.db,&client,&json!({"task_id":task.id,"cursor":aggregate["nextCursor"],"run_id":"later-run"})).unwrap_err().starts_with("invalid_arguments:"));
        let other=super::super::pairing::store::issue_pending(&mut store.db,"other",2).unwrap().0;
        store.db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[&other]).unwrap();
        store.db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[&other]).unwrap();
        assert!(page(&store.db,&other,&json!({"task_id":task.id,"cursor":aggregate["nextCursor"]})).unwrap_err().starts_with("task_not_owned:"));
        let other_task=store.create_session("p","codex","fixture-model","full").unwrap();
        store.db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![other_task.id,client]).unwrap();
        assert!(page(&store.db,&client,&json!({"task_id":other_task.id,"cursor":aggregate["nextCursor"]})).unwrap_err().starts_with("invalid_cursor:"));
        assert!(page(&store.db,&client,&json!({"task_id":other_task.id,"cursor":"0"})).is_ok(),"legacy raw positions are unbound");
    }
}
