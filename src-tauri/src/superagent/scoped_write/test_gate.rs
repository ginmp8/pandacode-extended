//! Optional proof gate for the existing scoped file-creation Demand.
//! Native Codex retains its read-only sandbox. This module grants no shell
//! privileges and never spawns a host process or interprets model text as proof.
use super::{active, creation_ready};
use crate::{storage::{self, Store}, AgentEvent, Result};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_scoped_creation_tests (
 ticket_id TEXT PRIMARY KEY REFERENCES sa_scoped_file_creations(ticket_id) ON DELETE RESTRICT,
 command TEXT NOT NULL CHECK(command IN ('npm test','cargo test --locked --offline')),
 state TEXT NOT NULL CHECK(state IN ('authorized','running','passed','failed','uncertain')),
 tool_id TEXT, workspace_sha256 TEXT, started_at INTEGER, finished_at INTEGER,
 exit_code INTEGER, output_sha256 TEXT,
 invalidated INTEGER NOT NULL DEFAULT 0 CHECK(invalidated IN (0,1)),
 CHECK((state='authorized' AND tool_id IS NULL AND workspace_sha256 IS NULL AND started_at IS NULL AND finished_at IS NULL AND exit_code IS NULL AND output_sha256 IS NULL)
 OR (state='running' AND tool_id IS NOT NULL AND workspace_sha256 IS NOT NULL AND length(workspace_sha256)=64 AND started_at IS NOT NULL AND finished_at IS NULL AND exit_code IS NULL AND output_sha256 IS NULL)
 OR (state IN ('passed','failed') AND tool_id IS NOT NULL AND workspace_sha256 IS NOT NULL AND length(workspace_sha256)=64 AND started_at IS NOT NULL AND finished_at IS NOT NULL AND finished_at>=started_at AND exit_code IS NOT NULL AND output_sha256 IS NOT NULL AND length(output_sha256)=64 AND (state<>'passed' OR exit_code=0))
 OR (state='uncertain' AND tool_id IS NOT NULL AND workspace_sha256 IS NOT NULL AND length(workspace_sha256)=64 AND started_at IS NOT NULL AND finished_at IS NOT NULL AND finished_at>=started_at))
);
CREATE TRIGGER IF NOT EXISTS sa_scoped_creation_test_immutable
BEFORE UPDATE ON sa_scoped_creation_tests
WHEN NEW.ticket_id<>OLD.ticket_id OR NEW.command<>OLD.command OR NEW.invalidated<OLD.invalidated
 OR (OLD.tool_id IS NOT NULL AND (NEW.tool_id IS NOT OLD.tool_id OR NEW.workspace_sha256 IS NOT OLD.workspace_sha256 OR NEW.started_at IS NOT OLD.started_at))
 OR (OLD.state IN ('passed','failed','uncertain') AND (NEW.state<>OLD.state OR NEW.finished_at IS NOT OLD.finished_at OR NEW.exit_code IS NOT OLD.exit_code OR NEW.output_sha256 IS NOT OLD.output_sha256))
 OR NOT ((OLD.state='authorized' AND NEW.state IN ('authorized','running')) OR (OLD.state='running' AND NEW.state IN ('running','passed','failed','uncertain')) OR (OLD.state IN ('passed','failed','uncertain') AND NEW.state=OLD.state))
BEGIN SELECT RAISE(ABORT,'Scoped test authority or receipt is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_scoped_creation_test_no_delete
BEFORE DELETE ON sa_scoped_creation_tests
BEGIN SELECT RAISE(ABORT,'Scoped test evidence cannot be deleted'); END;
"#;

pub(crate) const RECOVER: &str = r#"
INSERT INTO sa_audit(ticket_id,kind,detail,at)
 SELECT ticket_id,'scoped_test_uncertain','Restart interrupted the required native test; no pass or replay is inferred.',
 MAX(started_at,CAST(strftime('%s','now') AS INTEGER)*1000)
 FROM sa_scoped_creation_tests WHERE state='running';
UPDATE sa_scoped_creation_tests SET state='uncertain',
 finished_at=MAX(started_at,CAST(strftime('%s','now') AS INTEGER)*1000)
 WHERE state='running';
"#;

pub(crate) fn supported(command: &str) -> bool {
    matches!(command, "npm test" | "cargo test --locked --offline")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all="camelCase")]
pub struct Summary {
    pub command: String,
    pub state: String,
    pub exit_code: Option<i64>,
    pub output_sha256: Option<String>,
}

struct Receipt {
    command: String,
    state: String,
    tool_id: Option<String>,
    workspace: Option<String>,
    exit: Option<i64>,
    output: Option<String>,
    invalidated: bool,
}

fn load(store: &Store, ticket: &str) -> Result<Option<Receipt>> {
    store.db.query_row(
        "SELECT command,state,tool_id,workspace_sha256,exit_code,output_sha256,invalidated
         FROM sa_scoped_creation_tests WHERE ticket_id=?1",[ticket],
        |r| Ok(Receipt{command:r.get(0)?,state:r.get(1)?,tool_id:r.get(2)?,
            workspace:r.get(3)?,exit:r.get(4)?,output:r.get(5)?,invalidated:r.get(6)?}),
    ).optional().map_err(|e|e.to_string())
}

pub(super) fn authorize(store: &Store, ticket: &str, command: &str) -> Result<()> {
    if !supported(command) {return Err("Unsupported exact native test command.".into());}
    store.db.execute("INSERT INTO sa_scoped_creation_tests(ticket_id,command,state)
        VALUES(?1,?2,'authorized')",params![ticket,command]).map_err(|e|e.to_string())?;
    Ok(())
}

pub(super) fn summary(store: &Store, ticket: &str) -> Result<Option<Summary>> {
    let Some(r)=load(store,ticket)? else {return Ok(None);};
    // The terminal tool row is authoritative even when a conflict arrives
    // after settlement and the active-assignment observer cannot update the
    // receipt. Preserve its original exit/output fields for audit.
    let invalidated = if r.state == "passed" && !r.invalidated {
        let session: Option<String> = store.db.query_row(
            "SELECT session_id FROM sa_scoped_file_creations WHERE ticket_id=?1",
            [ticket], |row| row.get(0),
        ).optional().map_err(|e| e.to_string())?.flatten();
        match (session.as_deref(),r.tool_id.as_deref()) {
            (Some(session),Some(tool)) => !terminal(store,session,tool,&r.command)?
                .is_some_and(|(code,completed,output)|
                    code==0 && completed && r.output.as_deref()==Some(output.as_str())),
            _ => true,
        }
    } else {r.invalidated};
    Ok(Some(Summary{command:r.command,
        state:if invalidated {"invalidated".into()} else {r.state},
        exit_code:r.exit,output_sha256:r.output}))
}

// Do not resolve an arbitrary provider-supplied absolute path (for example
// an unrelated UNC share). Only the known checkout spelling is eligible.
fn expected_cwd(root: &str, cwd: &str) -> bool {
    let same=cwd==root || cfg!(windows) && root.strip_prefix(r"\\?\")==Some(cwd);
    same && std::fs::canonicalize(cwd).ok().as_deref()==Some(std::path::Path::new(root))
}

fn digest(value: &str) -> String {
    format!("{:x}",Sha256::digest(value.as_bytes()))
}

// Read the native stored tool record, not stdout or an assistant message.
// The session/tool key alone cannot certify which command produced a retained
// terminal row. Require its original native command identity even when the
// current callback independently reports the authorized command.
fn terminal(store: &Store, session: &str, tool: &str, command: &str) -> Result<Option<(i64,bool,String)>> {
    let raw:Option<String>=store.db.query_row(
        "SELECT content FROM messages WHERE session_id=?1 AND tool_id=?2 AND role='tool'
         AND CASE WHEN json_valid(content) THEN json_extract(content,'$.nativeScopedTestCommand')=?3 ELSE 0 END",
        params![session,tool,command],|r|r.get(0),
    ).optional().map_err(|e|e.to_string())?;
    let Some(raw)=raw else {return Ok(None);};
    let Ok(record)=serde_json::from_str::<Value>(&raw) else {return Ok(None);};
    if record["type"]!="tool_activity" || record["version"]!=1 || record["name"]!="Command"
        || record["id"].as_str()!=Some(tool)
        || !matches!(record["status"].as_str(),Some("completed"|"failed"))
        || record["nativeCommandOutcome"]["kind"]!="exitCode" {return Ok(None);}
    let Some(code)=record["nativeCommandOutcome"]["code"].as_i64() else {return Ok(None);};
    let Some(output)=record["output"].as_str() else {return Ok(None);};
    Ok(Some((code,record["status"]=="completed",digest(output))))
}

pub(super) fn verified(store: &Store, ticket: &str, session: &str) -> Result<bool> {
    let Some(r)=load(store,ticket)? else {return Ok(true);};
    if r.invalidated || r.state!="passed" || r.exit!=Some(0) {return Ok(false);}
    let Some(tool)=r.tool_id.as_deref() else {return Ok(false);};
    let Some((code,completed,output))=terminal(store,session,tool,&r.command)? else {return Ok(false);};
    Ok(code==0 && completed && r.output.as_deref()==Some(output.as_str())
        && r.workspace.as_deref().is_some_and(|expected|
            crate::superagent::council_adapter::workspace_fingerprint(store,session)
                .is_ok_and(|current|current==expected)))
}

// The raw native Codex frame supplies the exact command and cwd independently
// of the bounded UI preview. Observe only after durable tool persistence.
// A missing start, missing code, changed checkout or duplicate test cannot pass.
pub(crate) fn observe(store: &Store, event: &AgentEvent, starts_tool: bool) -> Result<()> {
    let Some(tool)=event.tool.as_ref().filter(|t|t.name=="Command") else {return Ok(());};
    let Some(data)=event.data.as_ref() else {return Ok(());};
    let Some(command)=data["nativeScopedTestCommand"].as_str().filter(|c|supported(c)) else {return Ok(());};
    let Some(cwd)=data["nativeScopedTestCwd"].as_str() else {return Ok(());};
    if tool.id.is_empty() || tool.id.len()>512 || !std::path::Path::new(cwd).is_absolute() {return Ok(());}
    let session=&event.session_id;
    let ticket:Option<String>=store.db.query_row(
        "SELECT g.ticket_id FROM sa_scoped_file_creations g
         JOIN sa_scoped_creation_tests t ON t.ticket_id=g.ticket_id
         WHERE g.session_id=?1 AND t.command=?2",
        params![session,command],|r|r.get(0),
    ).optional().map_err(|e|e.to_string())?;
    let Some(ticket)=ticket else {return Ok(());};
    let tx=rusqlite::Transaction::new_unchecked(&store.db,TransactionBehavior::Immediate)
        .map_err(|e|e.to_string())?;
    let Ok(Some(grant))=active(store,session) else {return Ok(());};
    if grant.ticket!=ticket || grant.state!="applied" || grant.scope.test_command.as_deref()!=Some(command)
        || !expected_cwd(&grant.scope.root,cwd) {return Ok(());}
    let Some(r)=load(store,&ticket)? else {return Ok(());};
    if r.invalidated {return Ok(());}
    if data["nativeScopedTestConflict"].as_bool()==Some(true) {
        if r.tool_id.as_deref()==Some(tool.id.as_str()) {
            tx.execute("UPDATE sa_scoped_creation_tests SET invalidated=1 WHERE ticket_id=?1",
                [&ticket]).map_err(|e|e.to_string())?;
        }
        return tx.commit().map_err(|e|e.to_string());
    }
    // A second newly encountered native terminal can prove a repeat even
    // when its running frame was lost. Require the persisted exact command
    // result; do not use an assistant claim or an earlier tool's replay.
    // Invalidation must survive temporary file drift and later restoration.
    if starts_tool && r.tool_id.is_some() && (tool.status=="running"
        || (r.tool_id.as_deref()!=Some(tool.id.as_str())
            && matches!(tool.status.as_str(),"completed"|"failed")
            && data["nativeCommandExitCode"].as_i64().is_some()
            && terminal(store,session,&tool.id,command)?.is_some()))
    {
        tx.execute("UPDATE sa_scoped_creation_tests SET invalidated=1 WHERE ticket_id=?1",
            [&ticket]).map_err(|e|e.to_string())?;
        return tx.commit().map_err(|e|e.to_string());
    }
    if !creation_ready(store,&ticket,session)? {return Ok(());}
    let now=storage::now();
    if starts_tool && tool.status=="running" {
        if r.state=="authorized" {
            match crate::superagent::council_adapter::workspace_fingerprint(store,session) {
                Ok(workspace)=>{tx.execute(
                    "UPDATE sa_scoped_creation_tests SET state='running',tool_id=?2,workspace_sha256=?3,started_at=?4
                     WHERE ticket_id=?1 AND state='authorized' AND invalidated=0",
                    params![ticket,tool.id,workspace,now]).map_err(|e|e.to_string())?;}
                Err(_)=>{tx.execute("UPDATE sa_scoped_creation_tests SET invalidated=1 WHERE ticket_id=?1",
                    [&ticket]).map_err(|e|e.to_string())?;}
            }
        }
    } else if r.state=="running" && r.tool_id.as_deref()==Some(tool.id.as_str())
        && matches!(tool.status.as_str(),"completed"|"failed")
        && data["nativeCommandExitCode"].as_i64().is_some()
    {
        let native=terminal(store,session,&tool.id,&r.command)?;
        let current=crate::superagent::council_adapter::workspace_fingerprint(store,session).ok();
        let unchanged=current.is_some() && current==r.workspace;
        let (state,code,output)=match native {
            Some((code,completed,output)) =>
                (if !unchanged {"uncertain"} else if code==0 && completed {"passed"} else {"failed"},
                    Some(code),Some(output)),
            None=>("uncertain",None,None),
        };
        tx.execute("UPDATE sa_scoped_creation_tests SET state=?2,finished_at=MAX(started_at,?3),
            exit_code=?4,output_sha256=?5 WHERE ticket_id=?1 AND state='running'",
            params![ticket,state,now,code,output]).map_err(|e|e.to_string())?;
    }
    tx.commit().map_err(|e|e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::superagent::{self, NewOrchestration};
    use serde_json::json;

    #[test]
    fn scoped_test_summary_requires_the_original_terminal_command_identity() {
        for (case, command, expected) in [
            ("exact", Some("npm test"), "passed"),
            ("different", Some("cargo test --locked --offline"), "invalidated"),
            ("missing", None, "invalidated"),
            ("wrong-case", Some("NPM TEST"), "invalidated"),
        ] {
            let root = std::env::temp_dir().join(format!(
                "sa-test-command-{case}-{}", storage::id()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let checkout = root.join("checkout");
            std::fs::create_dir(&checkout).unwrap();
            let path = root.join("store.sqlite3");
            let mut store = Store::open(&path).unwrap();
            store.db.execute(
                "INSERT INTO projects(id,name,path) VALUES('project','Disposable',?1)",
                [checkout.to_str().unwrap()],
            ).unwrap();
            for (id, name) in [("router", "Router"), ("worker", "Worker")] {
                store.db.execute(
                    "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                     VALUES(?1,?2,'project','codex','default','plan',?3,?3)",
                    params![id,name,storage::now()],
                ).unwrap();
            }
            let cfg = superagent::create_configuration(&store, NewOrchestration {
                name: format!("Terminal command {case}"),
                coordinator_bot_id: "router".into(),
                worker_bot_id: "worker".into(),
            }).unwrap();
            store.db.execute(
                "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
                [&cfg.id],
            ).unwrap();
            let (ticket, launched) = superagent::admit(
                &mut store, &cfg.id, "Inspect terminal evidence", case, false,
            ).unwrap();
            assert!(launched);
            let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
            let running = superagent::get_ticket(&store, &ticket.id).unwrap();
            let mut record = json!({
                "type":"tool_activity", "version":1, "name":"Command", "id":"actual",
                "status":"completed", "nativeCommandOutcome":{"kind":"exitCode","code":0},
                "input":"bounded command display", "output":"identical terminal output", "writePaths":[],
            });
            if let Some(command) = command {
                record["nativeScopedTestCommand"] = json!(command);
            }
            store.tool_message(&session, "actual", &record.to_string()).unwrap();
            // A later matching frame with the same exit code cannot relabel
            // the earlier durable terminal result. Storage preserves that row.
            let first = record.clone();
            record["nativeScopedTestCommand"] = json!("npm test");
            store.tool_message(&session, "actual", &record.to_string()).unwrap();
            let persisted: String = store.db.query_row(
                "SELECT content FROM messages WHERE session_id=?1 AND tool_id='actual' AND role='tool'",
                [&session], |row| row.get(0),
            ).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&persisted).unwrap(), first, "{case}");
            assert!(superagent::on_run_finished(&store, &session, true, "Advisory result").unwrap());

            // Fixture only: model an already persisted receipt whose session,
            // tool, exit code and output agree, but command identity may not.
            // This does not execute a provider or claim a filesystem effect.
            let now = storage::now();
            assert_eq!(store.db.execute(
                "INSERT INTO sa_scoped_file_creations(ticket_id,worker_bot_id,root_path,anchor,
                    relative_path,assignment_id,session_id,assignment_revision,state,
                    content_sha256,created_at,updated_at)
                 SELECT ticket_id,bot_id,'fixture-root','fixture-anchor','fixture.txt',
                    id,session_id,?2,'applied',?3,?4,?4
                 FROM sa_assignments WHERE session_id=?1",
                params![session,running.revision,"a".repeat(64),now],
            ).unwrap(), 1);
            let output = digest("identical terminal output");
            store.db.execute(
                "INSERT INTO sa_scoped_creation_tests(ticket_id,command,state,tool_id,
                    workspace_sha256,started_at,finished_at,exit_code,output_sha256)
                 VALUES(?1,'npm test','passed','actual',?2,?3,?3,0,?4)",
                params![ticket.id,"b".repeat(64),now,output],
            ).unwrap();
            let check = |store: &Store| {
                let view = summary(store, &ticket.id).unwrap().unwrap();
                assert_eq!(view.state, expected, "{case}");
                assert_eq!(view.exit_code, Some(0), "{case}");
                assert_eq!(view.output_sha256.as_deref(), Some(output.as_str()), "{case}");
                if expected == "invalidated" {
                    assert!(!verified(store, &ticket.id, &session).unwrap(), "{case}");
                }
            };
            check(&store);
            drop(store);
            let reopened = Store::open_read_only(&path).unwrap();
            check(&reopened);
            drop(reopened);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
