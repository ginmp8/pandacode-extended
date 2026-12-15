//! A single user-authorized new-file effect bound to the existing native
//! Coordinator continuation. Ambient provider shell/filesystem access stays read-only.
use crate::{storage::{self, Store}, providers::{ToolHost, ToolFuture}, workspace::scoped_create, AppState, Result};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path, sync::{Arc, atomic::{AtomicBool, Ordering}}};
use tauri::Manager;

pub(crate) mod test_gate;

pub(crate) const TOOL_NAME: &str = "pandacode_superagent_create_file";
pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sa_scoped_file_creations (
 ticket_id TEXT PRIMARY KEY REFERENCES sa_tickets(id) ON DELETE RESTRICT,
 worker_bot_id TEXT NOT NULL,
 root_path TEXT NOT NULL,
 anchor TEXT NOT NULL,
 relative_path TEXT NOT NULL,
 assignment_id TEXT UNIQUE REFERENCES sa_assignments(id) ON DELETE RESTRICT,
 session_id TEXT UNIQUE,
 assignment_revision INTEGER,
 state TEXT NOT NULL CHECK(state IN ('authorized','bound','reserved','applied','uncertain')),
 content_sha256 TEXT,
 created_at INTEGER NOT NULL,
 updated_at INTEGER NOT NULL,
 CHECK ((state='authorized' AND assignment_id IS NULL AND session_id IS NULL AND assignment_revision IS NULL)
     OR (state<>'authorized' AND assignment_id IS NOT NULL AND session_id IS NOT NULL AND assignment_revision IS NOT NULL)),
 CHECK ((state IN ('authorized','bound') AND content_sha256 IS NULL)
     OR (state IN ('reserved','applied','uncertain') AND content_sha256 IS NOT NULL AND length(content_sha256)=64))
);
CREATE TRIGGER IF NOT EXISTS sa_scoped_file_creation_immutable
BEFORE UPDATE ON sa_scoped_file_creations
WHEN NEW.ticket_id<>OLD.ticket_id OR NEW.worker_bot_id<>OLD.worker_bot_id
 OR NEW.root_path<>OLD.root_path OR NEW.anchor<>OLD.anchor OR NEW.relative_path<>OLD.relative_path
 OR NEW.created_at<>OLD.created_at
 OR (OLD.assignment_id IS NOT NULL AND (NEW.assignment_id IS NOT OLD.assignment_id
     OR NEW.session_id IS NOT OLD.session_id OR NEW.assignment_revision IS NOT OLD.assignment_revision))
 OR (OLD.content_sha256 IS NOT NULL AND NEW.content_sha256 IS NOT OLD.content_sha256)
 OR NOT ((OLD.state='authorized' AND NEW.state='bound')
      OR (OLD.state='bound' AND NEW.state='reserved')
      OR (OLD.state='reserved' AND NEW.state IN ('applied','uncertain')))
BEGIN SELECT RAISE(ABORT,'Scoped creation authority or receipt is immutable'); END;
CREATE TRIGGER IF NOT EXISTS sa_scoped_file_creation_no_delete
BEFORE DELETE ON sa_scoped_file_creations
BEGIN SELECT RAISE(ABORT,'Scoped creation evidence cannot be deleted'); END;
"#;

pub(crate) const RECOVER: &str = r#"
INSERT INTO sa_audit(ticket_id,kind,detail,at)
 SELECT ticket_id,'scoped_creation_uncertain','Restart interrupted a reserved file creation; no replay is authorized.',
 CAST(strftime('%s','now') AS INTEGER)*1000
 FROM sa_scoped_file_creations WHERE state='reserved';
UPDATE sa_scoped_file_creations SET state='uncertain' WHERE state='reserved';
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Authorization {
    pub worker: String,
    pub root: String,
    pub anchor: String,
    pub path: String,
    pub test_command: Option<String>,
}

#[derive(Debug)]
struct Grant {
    scope: Authorization,
    ticket: String,
    assignment: Option<String>,
    session: Option<String>,
    revision: Option<i64>,
    state: String,
    digest: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all="camelCase")]
pub struct Summary {
    pub path: String,
    pub state: String,
    pub sha256: Option<String>,
    pub assignment_id: Option<String>,
    pub test: Option<test_gate::Summary>,
    #[serde(skip_serializing_if="Option::is_none")]
    pub current_file_observation: Option<&'static str>,
}

fn load(store: &Store, ticket: &str) -> Result<Option<Grant>> {
    store.db.query_row(
        "SELECT worker_bot_id,root_path,anchor,relative_path,ticket_id,assignment_id,session_id,assignment_revision,state,content_sha256,
         (SELECT command FROM sa_scoped_creation_tests t WHERE t.ticket_id=sa_scoped_file_creations.ticket_id)
         FROM sa_scoped_file_creations WHERE ticket_id=?1", [ticket],
        |r| Ok(Grant {
            scope: Authorization { worker:r.get(0)?,root:r.get(1)?,anchor:r.get(2)?,path:r.get(3)?,test_command:r.get(10)? },
            ticket:r.get(4)?,assignment:r.get(5)?,session:r.get(6)?,revision:r.get(7)?,
            state:r.get(8)?,digest:r.get(9)?,
        }),
    ).optional().map_err(|e| e.to_string())
}

// File bytes alone do not prove the original scoped Worker produced the
// artifact. Share the persisted identity fence for observation and settlement.
fn original_assignment_current(store: &Store, grant: &Grant) -> Result<bool> {
    let (Some(assignment), Some(session)) =
        (grant.assignment.as_deref(), grant.session.as_deref()) else { return Ok(false); };
    let correlated:bool=store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id
         JOIN sa_mandates m ON m.ticket_id=t.id AND m.project_id=t.project_id
         JOIN sessions s ON s.id=a.session_id
         JOIN sa_assignment_worker_authority wa ON wa.assignment_id=a.id AND wa.worker_bot_id=a.bot_id
         WHERE a.id=?1 AND a.ticket_id=?2 AND a.session_id=?3 AND a.bot_id=?4
         AND s.project_id=m.project_id AND s.provider='codex')",
        params![assignment,grant.ticket,session,grant.scope.worker],|r|r.get(0)
    ).map_err(|e|e.to_string())?;
    Ok(correlated && super::assignment_thread_current(store,session,&grant.ticket)?)
}

// Observe only the original Ticket/Worker/session/checkout. Do not follow
// remapped threads or reuse the active execution grant to inspect a new path.
fn observe_current_file(store: &Store, grant: &Grant) -> Result<&'static str> {
    let session=grant.session.as_deref().ok_or("Missing scoped session.")?;
    let digest=grant.digest.as_deref().ok_or("Missing reserved content digest.")?;
    if !original_assignment_current(store,grant)? {
        return Err("Original scoped file identity is unavailable.".into());
    }
    let native=store.session(session)?;
    if store.workspace_root(&native.project_id,Some(session))?.as_path()!=Path::new(&grant.scope.root) {
        return Err("Original scoped checkout is unavailable.".into());
    }
    scoped_create::observe(Path::new(&grant.scope.root),&grant.scope.path,&grant.scope.anchor,digest)
}

pub(crate) fn summary(store: &Store, ticket: &str) -> Result<Option<Summary>> {
    let test=test_gate::summary(store,ticket)?;
    Ok(load(store,ticket)?.map(|g|{
        let current_file_observation=(g.state=="uncertain")
            .then(||observe_current_file(store,&g).unwrap_or("unavailable"));
        Summary{path:g.scope.path,state:g.state,sha256:g.digest,assignment_id:g.assignment,test,current_file_observation}
    }))
}

pub(crate) fn exists(store: &Store, ticket: &str) -> Result<bool> {
    Ok(load(store, ticket)?.is_some())
}

pub(crate) fn describe(store: &Store, input: &super::QueuedManualDemandInput, path: &str, test_command: Option<&str>) -> Result<Authorization> {
    if test_command.is_some_and(|command| !test_gate::supported(command)) {
        return Err("Choose an exact supported native test command or no test requirement.".into());
    }
    if !input.coordinated || !input.continue_after_coordinator || input.max_worker_attempts != Some(1) {
        return Err("Scoped creation requires Coordinator-first continuation and an explicit single Worker attempt.".into());
    }
    if input.objective.trim().is_empty() || input.objective.len()>super::MAX_OBJECTIVE_BYTES || input.objective.contains('\0') {
        return Err("A bounded nonempty objective is required.".into());
    }
    let cfg=super::configuration(store,&input.orchestration_id)?;
    if cfg.policy_revision != input.expected_team_revision {
        return Err("Team policy changed before scoped creation confirmation.".into());
    }
    let worker=super::direct_team_member(store,&cfg,&input.worker_bot_id)?;
    if worker.provider != "codex" {
        return Err("Scoped creation currently requires a local Codex Worker.".into());
    }
    let root=store.workspace_root(&cfg.project_id,None)?;
    let root_text=root.to_str().ok_or("Scoped creation requires a UTF-8 checkout path.")?.to_owned();
    let anchor=scoped_create::inspect(&root,path,false)?;
    Ok(Authorization{worker:worker.id,root:root_text,anchor,path:path.to_owned(),test_command:test_command.map(str::to_owned)})
}

pub(crate) fn match_replay(store: &Store, ticket: &str, scope: Option<&Authorization>) -> Result<()> {
    if load(store,ticket)?.as_ref().map(|grant| &grant.scope) != scope {
        return Err("Manual request key cannot change its original scoped creation authority.".into());
    }
    Ok(())
}

pub(crate) fn authorize(store: &Store, ticket: &super::Ticket, scope: &Authorization) -> Result<()> {
    let worker=crate::bots::get(store,&scope.worker)?;
    let root=store.workspace_root(&worker.project_id,None)?;
    if super::ticket_worker(store,&ticket.id)? != scope.worker || worker.provider!="codex"
        || root.to_str()!=Some(scope.root.as_str())
        || scoped_create::inspect(&root,&scope.path,true)? != scope.anchor
    {
        return Err("Confirmed Worker or checkout changed before scoped creation admission.".into());
    }
    let now=storage::now();
    store.db.execute(
        "INSERT INTO sa_scoped_file_creations(ticket_id,worker_bot_id,root_path,anchor,relative_path,state,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,'authorized',?6,?6)",
        params![ticket.id,scope.worker,scope.root,scope.anchor,scope.path,now],
    ).map_err(|e| e.to_string())?;
    if let Some(command)=scope.test_command.as_deref() {test_gate::authorize(store,&ticket.id,command)?;}
    audit(store,&ticket.id,"scoped_creation_authorized",
        &json!({"workerBotId":scope.worker,"path":scope.path}).to_string())
}

fn audit(store: &Store, ticket: &str, kind: &str, detail: &str) -> Result<()> {
    store.db.execute("INSERT INTO sa_audit(ticket_id,kind,detail,at) VALUES(?1,?2,?3,?4)",
        params![ticket,kind,detail,storage::now()]).map_err(|e|e.to_string())?;
    Ok(())
}

pub(super) fn instruction(
    store: &Store, tx: &rusqlite::Transaction<'_>, ticket: &super::Ticket,
    request: Option<&super::headless_dispatch::DispatchRequest>, worker: &str,
) -> Result<String> {
    let Some(grant)=load(store,&ticket.id)? else {return Ok(String::new());};
    let request=request.ok_or("Scoped creation requires its original automatic Coordinator continuation.")?;
    if grant.state!="authorized" || grant.scope.worker!=worker
        || super::ticket_worker(store,&ticket.id)? != worker
    {
        return Err("Scoped creation cannot be routed, retried or upgraded outside its original Desktop continuation.".into());
    }
    super::headless_dispatch::require_coordinator_continuation(tx,request,ticket,None,storage::now())?;
    let test=grant.scope.test_command.as_deref().map(|command|format!(" After the file is created, run exactly `{command}` from the authorized checkout using the existing native read-only Codex sandbox. Do not bypass sandbox or repeat the test. A native zero exit and unchanged checkout observation are required; report a failure or unsupported sandbox without claiming a pass.")).unwrap_or_default();
    Ok(format!("\n\nThe local operator separately authorized exactly one NEW UTF-8 file at project-relative path {}. Use only the native {} tool, if exposed, to create it. No existing file replacement, shell write, arbitrary tool, further effect or final approval is authorized.{}",grant.scope.path,TOOL_NAME,test))
}

pub(crate) fn bind(store: &Store, ticket: &str, assignment: &str, session: &str, worker: &str, revision: i64) -> Result<()> {
    let Some(grant)=load(store,ticket)? else {return Ok(());};
    let native=store.session(session)?;
    let root=store.workspace_root(&native.project_id,Some(session))?;
    if grant.state!="authorized" || grant.scope.worker!=worker || native.provider!="codex"
        || root.to_str()!=Some(grant.scope.root.as_str())
        || scoped_create::inspect(&root,&grant.scope.path,true)? != grant.scope.anchor
    {
        return Err("Scoped creation authority changed before Worker assignment.".into());
    }
    let n=store.db.execute(
        "UPDATE sa_scoped_file_creations SET assignment_id=?2,session_id=?3,assignment_revision=?4,state='bound',updated_at=?5
         WHERE ticket_id=?1 AND state='authorized'",
        params![ticket,assignment,session,revision,storage::now()],
    ).map_err(|e|e.to_string())?;
    if n!=1 {return Err("Scoped creation was already bound.".into());}
    audit(store,ticket,"scoped_creation_bound",assignment)
}

fn active(store: &Store, session: &str) -> Result<Option<Grant>> {
    let ticket: Option<String>=store.db.query_row(
        "SELECT ticket_id FROM sa_scoped_file_creations WHERE session_id=?1",[session],|r|r.get(0),
    ).optional().map_err(|e|e.to_string())?;
    let Some(ticket)=ticket else {return Ok(None);};
    let grant=load(store,&ticket)?.ok_or("Scoped creation grant disappeared.")?;
    let current:bool=store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_scoped_file_creations g
         JOIN sa_tickets t ON t.id=g.ticket_id
         JOIN sa_assignments a ON a.id=g.assignment_id AND a.ticket_id=t.id
         JOIN sa_assignment_worker_authority wa ON wa.assignment_id=a.id AND wa.worker_bot_id=a.bot_id
         JOIN sessions s ON s.id=a.session_id
         JOIN sa_orchestrations o ON o.id=t.orchestration_id
         WHERE g.ticket_id=?1 AND g.session_id=?2 AND a.session_id=?2
           AND t.active_assignment_id=a.id AND t.revision=g.assignment_revision
           AND t.state='running' AND a.state='running'
           AND a.bot_id=g.worker_bot_id AND a.bot_id<>o.coordinator_bot_id
           AND s.project_id=t.project_id AND s.provider='codex')",
        params![ticket,session],|r|r.get(0),
    ).map_err(|e|e.to_string())?;
    let native=store.session(session)?;
    if !current || super::read_only_policy(store,session)?.is_none()
        || store.workspace_root(&native.project_id,Some(session))?.to_str()!=Some(grant.scope.root.as_str())
    {
        return Err("Scoped creation Worker authority is no longer current.".into());
    }
    Ok(Some(grant))
}

pub(crate) fn settlement_ready(store: &Store, ticket: &str, session: &str) -> Result<bool> {
    Ok(creation_ready(store,ticket,session)? && test_gate::verified(store,ticket,session)?)
}

fn creation_ready(store: &Store, ticket: &str, session: &str) -> Result<bool> {
    let Some(grant)=load(store,ticket)? else {return Ok(true);};
    if grant.session.as_deref()!=Some(session) || grant.state!="applied"
        || !original_assignment_current(store,&grant)? {return Ok(false);}
    let Some(digest)=grant.digest.as_deref() else {return Ok(false);};
    let Ok(native)=store.session(session) else {return Ok(false);};
    if store.workspace_root(&native.project_id,Some(session)).ok().as_deref()!=Some(Path::new(&grant.scope.root)) {
        return Ok(false);
    }
    Ok(scoped_create::matches(Path::new(&grant.scope.root),&grant.scope.path,&grant.scope.anchor,digest).unwrap_or(false))
}

fn receipt(grant: &Grant, digest: &str) -> Value {
    json!({"ticketId":grant.ticket,"assignmentId":grant.assignment,"sessionId":grant.session,
        "assignmentRevision":grant.revision,"path":grant.scope.path,"sha256":digest,"state":"applied"})
}

fn apply(store: &Store, session: &str, content: &str, live: impl Fn() -> Result<()>) -> Result<Value> {
    if content.len()>scoped_create::MAX_CONTENT_BYTES || content.contains('\0') {
        return Err("Scoped creation content exceeds the bounded UTF-8 contract.".into());
    }
    live()?;
    let digest=format!("{:x}",Sha256::digest(content.as_bytes()));
    let tx=rusqlite::Transaction::new_unchecked(&store.db,TransactionBehavior::Immediate)
        .map_err(|e|e.to_string())?;
    let grant=active(store,session)?.ok_or("No current scoped creation grant.")?;
    if grant.state=="applied" {
        if grant.digest.as_deref()==Some(digest.as_str()) && creation_ready(store,&grant.ticket,session)? {
            tx.commit().map_err(|e|e.to_string())?;
            return Ok(receipt(&grant,&digest));
        }
        return Err("The single-use creation receipt is already settled or the file changed; no replay.".into());
    }
    if grant.state!="bound" {return Err("Scoped creation has an unresolved effect; no replay.".into());}
    let n=tx.execute("UPDATE sa_scoped_file_creations SET state='reserved',content_sha256=?2,updated_at=?3
        WHERE ticket_id=?1 AND state='bound'",params![grant.ticket,digest,storage::now()]).map_err(|e|e.to_string())?;
    if n!=1 {return Err("Scoped creation reservation changed.".into());}
    audit(store,&grant.ticket,"scoped_creation_reserved",&digest)?;
    tx.commit().map_err(|e|e.to_string())?;

    // The durable reservation precedes the filesystem effect. Recheck under an
    // immediate lock so revocation and other native writers cannot race it.
    let tx=rusqlite::Transaction::new_unchecked(&store.db,TransactionBehavior::Immediate)
        .map_err(|e|e.to_string())?;
    let current=active(store,session)?.ok_or("Scoped creation authority was revoked.")?;
    if current.ticket!=grant.ticket || current.state!="reserved" || current.digest.as_deref()!=Some(digest.as_str()) {
        return Err("Scoped creation reservation changed; inspect native evidence.".into());
    }
    let effect=crate::providers::with_desktop_effect_lease(live, || {
        scoped_create::create(Path::new(&current.scope.root),&current.scope.path,&current.scope.anchor,content)
    })?;
    let state=if effect.is_ok() {"applied"} else {"uncertain"};
    let n=tx.execute("UPDATE sa_scoped_file_creations SET state=?2,updated_at=?3 WHERE ticket_id=?1 AND state='reserved'",
        params![current.ticket,state,storage::now()]).map_err(|e|e.to_string())?;
    if n!=1 {return Err("Scoped creation receipt could not settle.".into());}
    let evidence=receipt(&current,&digest);
    let detail=if effect.is_ok() {evidence.to_string()} else {"Native file creation failed or its outcome is uncertain; replay denied.".to_owned()};
    audit(store,&current.ticket,if effect.is_ok() {"scoped_creation_applied"} else {"scoped_creation_uncertain"},&detail)?;
    tx.commit().map_err(|e|e.to_string())?;
    effect?;
    Ok(evidence)
}

pub(crate) fn host(app: tauri::AppHandle, session: String, stopped: Arc<AtomicBool>) -> Result<Option<ToolHost>> {
    let grant={
        let state=app.state::<AppState>();
        super::require_desktop_dispatch_open(&state.shutdown)?;
        let store=state.store.lock().map_err(|e|e.to_string())?;
        active(&store,&session)?
    };
    let Some(grant)=grant else {return Ok(None);};
    if !matches!(grant.state.as_str(),"bound"|"applied") {return Err("Scoped creation has an unresolved effect.".into());}
    let spec=json!({"type":"function","name":TOOL_NAME,
        "description":format!("Create only the operator-authorized new file {}. Never overwrite or execute commands. A repeated identical request returns the existing receipt.",grant.scope.path),
        "inputSchema":{"type":"object","properties":{"content":{"type":"string","maxLength":scoped_create::MAX_CONTENT_BYTES}},
            "required":["content"],"additionalProperties":false}});
    let handler=Arc::new(move |name:String,args:Value| -> ToolFuture {
        let (app,session,stopped)=(app.clone(),session.clone(),stopped.clone());
        Box::pin(async move {
            if name!=TOOL_NAME || args.as_object().is_none_or(|o|o.len()!=1) {
                return Err("Invalid exact scoped creation tool arguments.".into());
            }
            let content=args.get("content").and_then(Value::as_str).ok_or("Text content is required.")?.to_owned();
            crate::blocking(move || {
                let state=app.state::<AppState>();
                let store=state.store.lock().map_err(|e|e.to_string())?;
                apply(&store,&session,&content,|| {
                    if stopped.load(Ordering::SeqCst) {return Err("Worker stopped; scoped creation denied.".into());}
                    super::require_desktop_dispatch_open(&state.shutdown)
                })
            }).await
        })
    });
    Ok(Some(ToolHost{tools:vec![spec],handler,approval_tools:HashSet::new()}))
}

#[cfg(all(test,windows))]
pub(super) fn apply_fixture(store: &Store, session: &str, content: &str) -> Result<Value> {
    apply(store,session,content,||Ok(()))
}

#[cfg(all(test,windows))]
mod tests {
    use super::*;
    use crate::superagent::{self, NewOrchestration};

    #[test]
    fn uncertain_scoped_creation_reports_current_bytes_without_settling() {
        let root=std::env::temp_dir().join(format!("sa-observe-{}",storage::id()));
        let checkout=root.join("checkout");
        std::fs::create_dir_all(checkout.join("src")).unwrap();
        let path=root.join("store.sqlite3");
        let mut store=Store::open(&path).unwrap();
        store.db.execute("INSERT INTO projects(id,name,path) VALUES('project','Disposable',?1)",
            [checkout.to_str().unwrap()]).unwrap();
        for (id,name) in [("router","Router"),("worker","Worker")] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?2,'project','codex','default','plan',?3,?3)",
                params![id,name,storage::now()]).unwrap();
        }
        let cfg=superagent::create_configuration(&store,NewOrchestration{
            name:"Observe interrupted effect".into(),coordinator_bot_id:"router".into(),
            worker_bot_id:"worker".into(),
        }).unwrap();
        store.db.execute("UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id]).unwrap();
        let (ticket,launched)=superagent::admit(&mut store,&cfg.id,"Inspect recovery","observe",false).unwrap();
        assert!(launched);
        let session=superagent::assignment_session(&store,&ticket.id).unwrap().unwrap();
        let running=superagent::get_ticket(&store,&ticket.id).unwrap();
        let checkout=store.workspace_root("project",Some(&session)).unwrap();
        let relative="src/new.txt";
        let scope=Authorization{worker:"worker".into(),root:checkout.to_str().unwrap().into(),
            anchor:scoped_create::inspect(&checkout,relative,true).unwrap(),path:relative.into(),test_command:None};
        // Controlled crash fixture: a durable reservation and an actual native
        // file creation, with no subsequent receipt settlement or provider run.
        authorize(&store,&ticket,&scope).unwrap();
        bind(&store,&ticket.id,running.active_assignment_id.as_deref().unwrap(),&session,"worker",running.revision).unwrap();
        let digest=format!("{:x}",Sha256::digest(b"original content"));
        store.db.execute("UPDATE sa_scoped_file_creations SET state='reserved',content_sha256=?2 WHERE ticket_id=?1",
            params![ticket.id,digest]).unwrap();
        assert_eq!(summary(&store,&ticket.id).unwrap().unwrap().current_file_observation,None);
        scoped_create::create(&checkout,relative,&scope.anchor,"original content").unwrap();
        drop(store);
        let store=Store::open(&path).unwrap();
        let observe=|store:&Store,expected:&str| {
            let view=summary(store,&ticket.id).unwrap().unwrap();
            assert_eq!(view.state,"uncertain");
            assert_eq!(view.sha256.as_deref(),Some(digest.as_str()));
            assert_eq!(view.current_file_observation,Some(expected));
            assert!(!settlement_ready(store,&ticket.id,&session).unwrap());
        };
        observe(&store,"matching_bytes");
        std::fs::write(checkout.join(relative),"different content").unwrap();
        observe(&store,"different_bytes");
        std::fs::remove_file(checkout.join(relative)).unwrap();
        observe(&store,"missing");
        std::fs::rename(checkout.join("src"),checkout.join("old")).unwrap();
        std::fs::create_dir(checkout.join("src")).unwrap();
        observe(&store,"anchor_changed");
        assert!(store.db.execute("UPDATE sa_scoped_file_creations SET state='applied' WHERE ticket_id=?1",[&ticket.id]).is_err());
        assert!(apply_fixture(&store,&session,"original content").is_err());
        assert!(!checkout.join(relative).exists());
        drop(store);
        let reopened=Store::open_read_only(&path).unwrap();
        observe(&reopened,"anchor_changed");
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }
}
