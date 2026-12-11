//! Redacted per-execution metadata captured at native run boundaries.
//! A prepared configuration, a provider handoff and an acknowledged thread
//! are distinct facts; none proves a model/effort unless the provider reports it.
use crate::{providers::{AgentEvent, RunConfig}, storage::{self, Store}};
use rusqlite::{params, Connection, OptionalExtension};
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

pub(crate) fn recover(db: &Connection) -> Result<()> {
    super::test_observation::recover(db)?;
    db.execute("UPDATE local_mcp_runs SET outcome='interrupted',finished_at=?1 WHERE outcome IS NULL",
        [storage::now()]).map_err(|e|e.to_string())?;
    Ok(())
}

pub(crate) fn prepare(store: &Store, config: &RunConfig, run_id: &str, turn_id: i64) -> Result<()> {
    let root: Option<(String, Option<String>)> = store.db.query_row(
        "SELECT t.session_id,w.worker_id FROM local_mcp_tasks t
         LEFT JOIN architect_workers w ON w.parent_session_id=t.session_id AND w.session_id=?1
         JOIN sessions root ON root.id=t.session_id JOIN sessions current ON current.id=?1
         WHERE (t.session_id=?1 OR w.session_id=?1) AND root.project_id=current.project_id",
        [&config.session_id], |r| Ok((r.get(0)?,r.get(1)?))
    ).optional().map_err(|e|e.to_string())?;
    let Some((task_id,worker_id)) = root else { return Ok(()); };
    #[cfg(any(target_os = "windows", test))]
    let direct = super::turn_claim::saver_context_for(&config.session_id);
    #[cfg(not(any(target_os = "windows", test)))]
    let direct: Option<String> = None;
    let expected = if direct.is_some() { direct } else {
        crate::architect::load(store,&task_id)?.and_then(|team|team.mcp_saver_context)
    };
    let present = expected.as_ref().is_some_and(|context| !context.is_empty() && config.prompt.contains(context.as_str()));
    store.db.execute("INSERT INTO local_mcp_runs(run_id,task_id,session_id,worker_id,turn_id,
        provider,model,reasoning_effort,mode,saver_context_bytes,saver_context_present,prepared_at)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![run_id,task_id,config.session_id,worker_id,turn_id,config.provider,config.model,
            config.reasoning_effort,config.mode,expected.as_ref().map_or(0,|c|c.len()) as i64,present,storage::now()]
    ).map_err(|e|e.to_string())?;
    Ok(())
}

pub(crate) fn dispatched(store: &Store, run_id: &str) -> Result<()> {
    store.db.execute("UPDATE local_mcp_runs SET dispatched_at=COALESCE(dispatched_at,?2)
        WHERE run_id=?1 AND outcome IS NULL",params![run_id,storage::now()]).map_err(|e|e.to_string())?;
    Ok(())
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
    Ok(())
}
pub(crate) fn finish(store: &Store, run_id: &str, success: bool, stopped: bool) -> Result<()> {
    super::test_observation::settle(&store.db,run_id)?;
    let outcome = if stopped {"cancelled"} else if success {"completed"} else {"failed"};
    store.db.execute("UPDATE local_mcp_runs SET finished_at=?2,outcome=?3 WHERE run_id=?1 AND outcome IS NULL",
        params![run_id,storage::now(),outcome]).map_err(|e|e.to_string())?;
    Ok(())
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn page(db: &Connection, client: &str, args: &serde_json::Value) -> Result<serde_json::Value> {
    use serde_json::{json,Value};
    let task_id = args["task_id"].as_str().ok_or("invalid_arguments: task_id required.")?;
    super::task_observation::owned_project(db,client,task_id)?;
    let after = match args["cursor"].as_str() {
        Some(value) => value.parse::<i64>().ok().filter(|value| *value>=0).ok_or("invalid_cursor: invalid execution cursor.")?,
        None => 0,
    };
    let limit = args["limit"].as_u64().unwrap_or(10);
    if !(1..=10).contains(&limit) {return Err("invalid_arguments: invalid execution page limit.".into());}
    let mut stmt = db.prepare("SELECT id,run_id,session_id,worker_id,turn_id,provider,model,reasoning_effort,mode,
        saver_context_bytes,saver_context_present,prepared_at,dispatched_at,native_session_at,native_turn_at,
        reported_model,reported_effort,reported_sandbox,reported_approval,finished_at,outcome
        FROM local_mcp_runs WHERE task_id=?1 AND id>?2 ORDER BY id LIMIT ?3").map_err(|e|e.to_string())?;
    let rows = stmt.query_map(params![task_id,after,limit as i64+1], |r| {
        let id = r.get::<_,i64>(0)?;
        Ok((id,json!({"runId":r.get::<_,String>(1)?,"sessionId":r.get::<_,String>(2)?,
            "workerId":r.get::<_,Option<String>>(3)?,"turnId":r.get::<_,i64>(4)?.to_string(),
            "nativeLaunchConfiguration":{"provider":r.get::<_,String>(5)?,"model":r.get::<_,String>(6)?,
                "reasoningEffort":r.get::<_,Option<String>>(7)?,"mode":r.get::<_,String>(8)?},
            "saverContextBytes":r.get::<_,i64>(9)?,"saverGuidancePresentAtPreparation":r.get::<_,bool>(10)?,
            "preparedAt":r.get::<_,i64>(11)?,"providerHandoffAt":r.get::<_,Option<i64>>(12)?,
            "nativeSessionAt":r.get::<_,Option<i64>>(13)?,"nativeTurnAt":r.get::<_,Option<i64>>(14)?,
            "lastReportedThreadSettings":{"model":r.get::<_,Option<String>>(15)?,
                "reasoningEffort":r.get::<_,Option<String>>(16)?,"sandbox":r.get::<_,Option<String>>(17)?,
                "approvalPolicy":r.get::<_,Option<String>>(18)?},
            "finishedAt":r.get::<_,Option<i64>>(19)?,"outcome":r.get::<_,Option<String>>(20)?})))
    }).map_err(|e|e.to_string())?.collect::<std::result::Result<Vec<_>,_>>().map_err(|e|e.to_string())?;
    let has_more = rows.len()>limit as usize;
    let last = rows.iter().take(limit as usize).next_back().map_or(after,|r|r.0).to_string();
    let items = rows.into_iter().take(limit as usize).map(|r|r.1).collect::<Vec<Value>>();
    Ok(json!({"taskId":task_id,"items":items,"hasMore":has_more,"nextCursor":has_more.then(||last.clone()),"afterCursor":last,
        "evidenceScope":"Native launch configuration and separately reported thread settings; missing values are not inferred."}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
        dispatched(&store,"run").unwrap();
        let ack = AgentEvent {session_id:task.id.clone(),kind:"session".into(),text:"private-thread-id".into(),
            request_id:None,tool:None,data:Some(json!({"nativeSettings":{"model":"ack-model","reasoningEffort":"high","sandbox":"dangerFullAccess","approvalPolicy":"never"}}))};
        event(&store,"run",&ack).unwrap();
        let after = page(&store.db,&client,&args).unwrap();
        assert_eq!(after["items"][0]["lastReportedThreadSettings"]["model"],"ack-model");
        assert_eq!(after["items"][0]["lastReportedThreadSettings"]["reasoningEffort"],"high");
        assert_eq!(after["items"][0]["nativeLaunchConfiguration"]["reasoningEffort"],"max");
        assert!(!after.to_string().contains("private-thread-id"));
        recover(&store.db).unwrap();
        assert_eq!(page(&store.db,&client,&args).unwrap()["items"][0]["outcome"],"interrupted");
        finish(&store,"run",true,false).unwrap();
        assert_eq!(page(&store.db,&client,&args).unwrap()["items"][0]["outcome"],"interrupted");
    }
}
