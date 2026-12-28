//! Passive, bounded test evidence for native MCP-owned Codex runs.
//! Neither prompt text nor provider stdout can assert a passing test.
use crate::{providers::ToolActivity, storage::{self, Store}};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::Path;

type Result<T> = std::result::Result<T,String>;
const MAX_RECEIPTS_PER_RUN: i64 = 64;

#[cfg(any(target_os="windows",test))]
fn tests_cursor(tool: &str, client: &str, task: &str, run: Option<&str>, worker: Option<&str>, position: i64) -> String {
    let position = position.to_string();
    let fields = [tool, client, task, run.unwrap_or(""), worker.unwrap_or(""), position.as_str()];
    let binding = fields.iter().map(|field| format!("{}:{}", field.len(), field)).collect::<String>();
    let digest = format!("{:x}", Sha256::digest(binding.as_bytes()));
    format!("v1:{position}:{}", &digest[..16])
}

#[cfg(any(target_os="windows",test))]
fn parse_tests_cursor(value: &str, client: &str, task: &str, run: Option<&str>, worker: Option<&str>) -> Result<i64> {
    if let Some(token) = value.strip_prefix("v1:") {
        let (position, digest) = token.split_once(':').ok_or("invalid_cursor: malformed test continuation.")?;
        let position = position.parse::<i64>().ok().filter(|n| *n >= 0 && n.to_string() == position)
            .ok_or("invalid_cursor: invalid test receipt position.")?;
        if digest.len() != 16 || !digest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || tests_cursor("get_task_tests", client, task, run, worker, position) != value {
            return Err("invalid_cursor: continuation does not match this test selector.".into());
        }
        return Ok(position);
    }
    // Legacy numeric positions remain accepted and unbound for compatibility.
    value.parse::<i64>().ok().filter(|n| *n >= 0)
        .ok_or_else(|| "invalid_cursor: invalid test receipt cursor.".into())
}

pub(crate) fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS local_mcp_tests(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        run_id TEXT NOT NULL REFERENCES local_mcp_runs(run_id) ON DELETE CASCADE,
        tool_sha256 TEXT NOT NULL,
        command TEXT NOT NULL CHECK(command IN ('cargo test','npm test')),
        started_at INTEGER,
        snapshot_before TEXT,
        finished_at INTEGER,
        snapshot_after TEXT,
        exit_code INTEGER,
        state TEXT NOT NULL CHECK(state IN ('running','passed','failed','uncertain','interrupted')),
        UNIQUE(run_id,tool_sha256)
    );
    CREATE INDEX IF NOT EXISTS local_mcp_tests_run ON local_mcp_tests(run_id,id);")
        .map_err(|e|e.to_string())
}

pub(crate) fn recover(db: &Connection) -> Result<()> {
    db.execute("UPDATE local_mcp_tests SET state='interrupted',finished_at=COALESCE(finished_at,?1)
        WHERE state='running'",[storage::now()]).map_err(|e|e.to_string())?;
    Ok(())
}

pub(crate) fn settle(db: &Connection, run_id: &str) -> Result<()> {
    db.execute("UPDATE local_mcp_tests SET state='uncertain',finished_at=COALESCE(finished_at,?2)
        WHERE run_id=?1 AND state='running'",params![run_id,storage::now()]).map_err(|e|e.to_string())?;
    Ok(())
}

fn test_command(tool: &ToolActivity) -> Option<(&str,&str)> {
    if tool.name!="Command" || !matches!(tool.status.as_str(),"running"|"completed"|"failed")
        || tool.id.is_empty() || tool.id.len()>1024 { return None; }
    let (command,cwd)=tool.input.split_once("\nWorking directory: ")?;
    if !matches!(command,"cargo test"|"npm test") || cwd.is_empty() || cwd.len()>4096
        || cwd.contains(['\n','\r','\0']) || !Path::new(cwd).is_absolute() { return None; }
    Some((command,cwd))
}

pub(crate) fn is_test_event(tool: &ToolActivity) -> bool {
    test_command(tool).is_some()
}

fn outcome(command: &str, original: &str, before: Option<&str>, after: Option<&str>,
    status: &str, exit: Option<i32>) -> &'static str {
    if command!=original || before.is_none() || before!=after { return "uncertain"; }
    match (status,exit) {
        ("completed",Some(0)) => "passed",
        (_,Some(code)) if code!=0 => "failed",
        _ => "uncertain",
    }
}

pub(crate) fn observe(store: &Store, run_id: &str, session_id: &str, tool: &ToolActivity) -> Result<()> {
    let Some((command,cwd))=test_command(tool) else {return Ok(());};
    // This path is only called from the native event sink. A run receipt, its
    // provider handoff, exact session and current outcome fence attribution.
    let live: bool=store.db.query_row("SELECT EXISTS(
        SELECT 1 FROM local_mcp_runs WHERE run_id=?1 AND session_id=?2
          AND provider='codex' AND dispatched_at IS NOT NULL AND outcome IS NULL)",
        params![run_id,session_id],|r|r.get(0)).map_err(|e|e.to_string())?;
    if !live {return Ok(());}
    let tool_hash=format!("{:x}",Sha256::digest(tool.id.as_bytes()));
    let prior: Option<(String,Option<String>,String)>=store.db.query_row(
        "SELECT command,snapshot_before,state FROM local_mcp_tests WHERE run_id=?1 AND tool_sha256=?2",
        params![run_id,tool_hash],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ).optional().map_err(|e|e.to_string())?;
    if prior.as_ref().is_some_and(|(_,_,state)| state!="running" || tool.status=="running") {
        return Ok(());
    }
    if prior.is_none() {
        let count: i64=store.db.query_row("SELECT COUNT(*) FROM local_mcp_tests WHERE run_id=?1",
            [run_id],|r|r.get(0)).map_err(|e|e.to_string())?;
        if count>=MAX_RECEIPTS_PER_RUN {return Ok(());}
    }
    let task=store.session(session_id)?;
    if task.remote_device.is_some() || task.cloud.is_some() {return Ok(());}
    let root=store.workspace_root(&task.project_id,Some(session_id))?;
    // Never read the arbitrary directory named by a tool event. Compare it
    // against the native registered checkout; only hash the verified root.
    if std::fs::canonicalize(cwd).ok().as_deref()!=Some(root.as_path()) {return Ok(());}
    let snapshot=crate::superagent::scheduler::test_runner::native_content_sha256(&root).ok();
    let now=storage::now();
    if tool.status=="running" {
        store.db.execute("INSERT INTO local_mcp_tests(run_id,tool_sha256,command,started_at,snapshot_before,state)
            VALUES(?1,?2,?3,?4,?5,'running')",
            params![run_id,tool_hash,command,now,snapshot]).map_err(|e|e.to_string())?;
    } else if let Some((original,before,_))=prior {
        let state=outcome(command,&original,before.as_deref(),snapshot.as_deref(),&tool.status,tool.exit_code);
        store.db.execute("UPDATE local_mcp_tests SET finished_at=?3,snapshot_after=?4,exit_code=?5,state=?6
            WHERE run_id=?1 AND tool_sha256=?2 AND state='running'",
            params![run_id,tool_hash,now,snapshot,tool.exit_code,state]).map_err(|e|e.to_string())?;
    } else {
        // A completion without its observed start is not a passing test.
        store.db.execute("INSERT INTO local_mcp_tests(run_id,tool_sha256,command,finished_at,snapshot_after,exit_code,state)
            VALUES(?1,?2,?3,?4,?5,?6,'uncertain')",
            params![run_id,tool_hash,command,now,snapshot,tool.exit_code]).map_err(|e|e.to_string())?;
    }
    Ok(())
}

#[cfg(any(target_os="windows",test))]
pub(super) fn page(db: &Connection, client: &str, args: &serde_json::Value) -> Result<serde_json::Value> {
    use serde_json::{json,Value};
    let task=args["task_id"].as_str().ok_or("invalid_arguments: task_id required.")?;
    let project=super::task_observation::owned_project(db,client,task)?;
    let worker=args["worker_id"].as_str();
    let run=args.get("run_id").map(|v| v.as_str().filter(|id| !id.is_empty() && id.len() <= 128)
        .ok_or("invalid_arguments: invalid run ID.")).transpose()?;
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
        if !owned {return Err("task_not_owned: run does not belong to this test stream.".into());}
    }
    let after=match args["cursor"].as_str() {
        Some(v)=>parse_tests_cursor(v,client,task,run,worker)?,
        None=>0,
    };
    let limit=args["limit"].as_u64().unwrap_or(10);
    if !(1..=10).contains(&limit) {return Err("invalid_arguments: invalid test receipt page.".into());}
    let mut stmt=db.prepare("SELECT t.id,t.run_id,r.worker_id,r.turn_id,t.command,t.started_at,
        t.finished_at,t.snapshot_before,t.snapshot_after,t.exit_code,t.state
        FROM local_mcp_tests t JOIN local_mcp_runs r ON r.run_id=t.run_id
        WHERE r.task_id=?1 AND t.id>?2 AND (?3 IS NULL OR r.worker_id=?3) AND (?4 IS NULL OR r.run_id=?4)
        ORDER BY t.id LIMIT ?5").map_err(|e|e.to_string())?;
    let rows=stmt.query_map(params![task,after,worker,run,limit as i64+1],|r| {
        let id=r.get::<_,i64>(0)?;
        Ok((id,json!({"receiptId":id.to_string(),"runId":r.get::<_,String>(1)?,
            "workerId":r.get::<_,Option<String>>(2)?,"turnId":r.get::<_,i64>(3)?.to_string(),
            "command":r.get::<_,String>(4)?,"startedAt":r.get::<_,Option<i64>>(5)?,
            "finishedAt":r.get::<_,Option<i64>>(6)?,"snapshotBefore":r.get::<_,Option<String>>(7)?,
            "snapshotAfter":r.get::<_,Option<String>>(8)?,"exitCode":r.get::<_,Option<i32>>(9)?,
            "state":r.get::<_,String>(10)?})))
    }).map_err(|e|e.to_string())?.collect::<std::result::Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    let more=rows.len()>limit as usize;
    let last=rows.iter().take(limit as usize).next_back().map_or(after,|r|r.0);
    let items=rows.into_iter().take(limit as usize).map(|r|r.1).collect::<Vec<Value>>();
    let mut page=json!({"taskId":task,"items":items,"hasMore":more,
        "nextCursor":more.then(||tests_cursor("get_task_tests",client,task,run,worker,last)),
        "afterCursor":tests_cursor("get_task_tests",client,task,run,worker,last),"receiptLimitPerRun":MAX_RECEIPTS_PER_RUN,
        "supportedCommands":["cargo test","npm test"],"provider":"codex",
        "evidenceScope":"Native provider command exits and matching bounded Git checkout snapshots at observation boundaries; not CI, ignored-file coverage, or independent proof of test assertions."});
    if let Some(run)=run {page["runId"]=json!(run);}
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn structured_exit_and_matching_snapshots_are_required_for_pass() {
        assert_eq!(outcome("cargo test","cargo test",Some("a"),Some("a"),"completed",Some(0)),"passed");
        assert_eq!(outcome("cargo test","cargo test",Some("a"),Some("a"),"completed",Some(1)),"failed");
        assert_eq!(outcome("cargo test","cargo test",Some("a"),Some("a"),"completed",None),"uncertain");
        assert_eq!(outcome("cargo test","cargo test",None,None,"completed",Some(0)),"uncertain");
        assert_eq!(outcome("cargo test","cargo test",Some("a"),Some("b"),"completed",Some(0)),"uncertain");
        assert_eq!(outcome("npm test","cargo test",Some("a"),Some("a"),"completed",Some(0)),"uncertain");
        assert_eq!(outcome("cargo test","cargo test",Some("a"),Some("a"),"failed",Some(0)),"uncertain");
    }

    #[test]
    fn test_event_filter_does_not_accept_shell_compositions_or_model_text() {
        let cwd=std::env::current_dir().unwrap();
        let mut tool=ToolActivity{id:"native-tool".into(),name:"Command".into(),status:"running".into(),
            input:format!("cargo test\nWorking directory: {}",cwd.display()),output:"Exit code: 0".into(),
            write_paths:None,exit_code:None};
        assert!(is_test_event(&tool));
        tool.input=format!("cargo test && echo success\nWorking directory: {}",cwd.display());
        assert!(!is_test_event(&tool));
        tool.input="cargo test\nWorking directory: relative/path".into();
        assert!(!is_test_event(&tool));
        tool.input=format!("cargo test\nWorking directory: {}",cwd.display());
        tool.name="Tool".into();
        assert!(!is_test_event(&tool));
    }

    #[test]
    fn receipt_cursor_from_later_run_does_not_skip_earlier_aggregate_receipts() {
        let mut store=Store::open(Path::new(":memory:")).unwrap();
        let (client,_)=super::super::pairing::store::issue_pending(&mut store.db,"first",1).unwrap();
        let db=&store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[&client]).unwrap();
        db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[&client]).unwrap();
        let task=store.create_session("p","codex","model","ask").unwrap();
        db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
        for (run,turn) in [("early",7),("late",8)] {
            db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
                saver_context_bytes,saver_context_present,prepared_at,dispatched_at)
                VALUES(?1,?2,?2,?3,'codex','model','ask',0,0,1,2)",params![run,task.id,turn]).unwrap();
        }
        let worker=store.create_session("p","codex","model","ask").unwrap();
        db.execute("INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'worker-one',?2)",params![task.id,worker.id]).unwrap();
        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,worker_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at,dispatched_at)
            VALUES('worker-run',?1,?2,'worker-one',9,'codex','model','ask',0,0,1,2)",params![task.id,worker.id]).unwrap();
        db.execute_batch("INSERT INTO local_mcp_tests(run_id,tool_sha256,command,state)
            VALUES('early','early-1','cargo test','passed'),('early','early-2','npm test','passed'),
            ('late','late-1','cargo test','passed'),('late','late-2','npm test','passed');").unwrap();
        let late=page(db,&client,&json!({"task_id":task.id,"run_id":"late","limit":1})).unwrap();
        assert_eq!(late["nextCursor"],late["afterCursor"]);
        assert!(late["nextCursor"].as_str().unwrap().len()<=39);
        assert_eq!(tests_cursor("get_task_tests",&client,&task.id,Some("late"),None,i64::MAX).len(),39);
        assert!(late["nextCursor"].as_str().unwrap().starts_with("v1:"));
        let late_next=page(db,&client,&json!({"task_id":task.id,"run_id":"late","cursor":late["nextCursor"],"limit":1})).unwrap();
        assert_eq!(late_next["items"][0]["runId"],"late");
        assert!(page(db,&client,&json!({"task_id":task.id,"run_id":"early","cursor":late["nextCursor"]})).unwrap_err().starts_with("invalid_cursor:"));
        assert!(page(db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one","cursor":late["nextCursor"]})).unwrap_err().starts_with("invalid_cursor:"));
        assert!(page(db,&client,&json!({"task_id":task.id,"cursor":late["nextCursor"],"limit":1})).unwrap_err().starts_with("invalid_cursor:"),
            "a cursor from the later exact run must be rejected by the aggregate selector");
        assert!(page(db,&client,&json!({"task_id":task.id,"cursor":"v1:nope"})).unwrap_err().starts_with("invalid_cursor:"));
        let legacy=page(db,&client,&json!({"task_id":task.id,"cursor":"0","limit":1})).unwrap();
        assert_eq!(legacy["items"][0]["runId"],"early");
        assert!(legacy["afterCursor"].as_str().unwrap().starts_with("v1:"));
    }

    #[test]
    fn receipts_are_scoped_to_owned_runs_and_recovery_never_infers_a_pass() {
        let mut store=Store::open(Path::new(":memory:")).unwrap();
        let (client,_)=super::super::pairing::store::issue_pending(&mut store.db,"first",1).unwrap();
        let (other,_)=super::super::pairing::store::issue_pending(&mut store.db,"other",2).unwrap();
        let db=&store.db;
        db.execute("INSERT INTO projects(id,name,path) VALUES('p','Project','fixture')",[]).unwrap();
        for id in [&client,&other] {
            db.execute("UPDATE local_mcp_clients SET granted=1,global_scope=1 WHERE id=?1",[id]).unwrap();
            db.execute("INSERT INTO local_mcp_client_capabilities VALUES(?1,'read')",[id]).unwrap();
        }
        let task=store.create_session("p","codex","model","ask").unwrap();
        db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![task.id,client]).unwrap();
        let other_task=store.create_session("p","codex","model","ask").unwrap();
        db.execute("INSERT INTO local_mcp_tasks VALUES(?1,?2,'p',0)",params![other_task.id,client]).unwrap();
        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at,dispatched_at)
            VALUES('run',?1,?1,7,'codex','model','ask',0,0,1,2)",[&task.id]).unwrap();
        let worker=store.create_session("p","codex","model","ask").unwrap();
        db.execute("INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'worker-one',?2)",params![task.id,worker.id]).unwrap();
        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,worker_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at,dispatched_at)
            VALUES('worker-run',?1,?2,'worker-one',8,'codex','model','ask',0,0,1,2)",params![task.id,worker.id]).unwrap();
        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at,dispatched_at)
            VALUES('other-run',?1,?1,9,'codex','model','ask',0,0,1,2)",[&task.id]).unwrap();
        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at,dispatched_at)
            VALUES('empty-run',?1,?1,10,'codex','model','ask',0,0,1,2)",[&task.id]).unwrap();
        db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,turn_id,provider,model,mode,
            saver_context_bytes,saver_context_present,prepared_at,dispatched_at)
            VALUES('other-task-run',?1,?1,11,'codex','model','ask',0,0,1,2)",[&other_task.id]).unwrap();
        db.execute_batch("INSERT INTO local_mcp_tests(run_id,tool_sha256,command,started_at,snapshot_before,state)
            VALUES('run','tool1','cargo test',3,'a','running'),('run','tool2','npm test',4,'b','running'),
            ('worker-run','tool3','cargo test',5,'c','running'),('other-run','tool4','npm test',6,'d','running');").unwrap();
        let args=json!({"task_id":task.id,"limit":1});
        assert!(page(db,&other,&args).is_err());
        let first=page(db,&client,&args).unwrap();
        assert_eq!(first["items"][0]["state"],"running");
        assert!(first["items"][0]["exitCode"].is_null());
        assert_eq!(first["hasMore"],true);
        let second=page(db,&client,&json!({"task_id":task.id,"cursor":first["nextCursor"]})).unwrap();
        assert_eq!(second["items"][0]["command"],"npm test");
        assert_eq!(second["hasMore"],false);
        let selected=page(db,&client,&json!({"task_id":task.id,"run_id":"run","limit":1})).unwrap();
        assert_eq!(selected["runId"],"run");
        assert_eq!(selected["items"][0]["runId"],"run");
        assert!(selected["hasMore"].as_bool().unwrap());
        let selected_next=page(db,&client,&json!({"task_id":task.id,"run_id":"run","cursor":selected["nextCursor"],"limit":1})).unwrap();
        assert_eq!(selected_next["items"].as_array().unwrap().len(),1);
        assert!(!selected_next["hasMore"].as_bool().unwrap());
        assert!(page(db,&client,&json!({"task_id":task.id,"run_id":"worker-run"})).is_err());
        assert!(page(db,&client,&json!({"task_id":task.id,"run_id":"run","worker_id":"worker-one"})).is_err());
        assert!(page(db,&client,&json!({"task_id":task.id,"run_id":"missing"})).is_err());
        let empty=page(db,&client,&json!({"task_id":task.id,"run_id":"worker-run","worker_id":"worker-one"})).unwrap();
        assert_eq!(empty["items"].as_array().unwrap().len(),1);
        let no_receipts=page(db,&client,&json!({"task_id":task.id,"run_id":"empty-run"})).unwrap();
        assert_eq!(no_receipts["items"].as_array().unwrap().len(),0);
        assert!(no_receipts["afterCursor"].as_str().unwrap().starts_with("v1:"));
        let empty_poll=page(db,&client,&json!({"task_id":task.id,"run_id":"empty-run","cursor":no_receipts["afterCursor"]})).unwrap();
        assert_eq!(empty_poll["afterCursor"],no_receipts["afterCursor"]);
        assert!(empty_poll["nextCursor"].is_null());
        assert!(page(db,&client,&json!({"task_id":task.id,"run_id":"other-task-run"})).is_err());
        settle(db,"run").unwrap();
        assert_eq!(page(db,&client,&args).unwrap()["items"][0]["state"],"uncertain");
        db.execute("UPDATE local_mcp_tests SET state='running',finished_at=NULL WHERE tool_sha256='tool2'",[]).unwrap();
        recover(db).unwrap();
        assert_eq!(page(db,&client,&json!({"task_id":task.id,"cursor":first["nextCursor"]})).unwrap()["items"][0]["state"],"interrupted");
        db.execute("UPDATE local_mcp_pairings SET revoked=1 WHERE client_id=?1",[&client]).unwrap();
        assert!(page(db,&client,&args).is_err());
        let revoked=page(db,&client,&json!({"task_id":task.id,"cursor":"malformed"})).unwrap_err();
        assert!(revoked.starts_with("client_not_granted:") || revoked.contains("revoked"),"{revoked}");
    }
}
