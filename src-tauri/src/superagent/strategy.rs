//! Versioned Team resource policy. Optimization is advisory; native runtime
//! capabilities and safety floors are enforced independently of the priority.
//! A Team edit never mutates previously admitted Ticket snapshots.

use super::{effects, insert_team_version, load_team_version_snapshot, make_team_snapshot,
    require_main_window, TeamSnapshotProvenance, MAX_ASSIGNMENT_RUN_MS};
use crate::{storage::{self, Store}, AppState, Result};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use tauri::State;

fn default_priority() -> String { "balanced".into() }
fn default_attempt_timeout() -> i64 { MAX_ASSIGNMENT_RUN_MS }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StrategySettings {
    #[serde(default = "default_priority")]
    pub priority: String,
    #[serde(default = "default_attempt_timeout")]
    pub attempt_timeout_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_ceiling: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_cost_ceiling_minor: Option<u64>,
    #[serde(default)]
    pub subagent_delegation_enabled: bool,
}

impl Default for StrategySettings {
    fn default() -> Self {
        Self {
            priority: default_priority(),
            attempt_timeout_ms: MAX_ASSIGNMENT_RUN_MS,
            token_ceiling: None,
            estimated_cost_ceiling_minor: None,
            subagent_delegation_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StrategyUpdate {
    pub priority: String,
    pub attempt_timeout_ms: i64,
    pub max_attempts_per_assignment: u8,
    pub max_concurrent_tasks: u8,
    #[serde(default)]
    pub execution_mode: Option<String>,
    #[serde(default)]
    pub token_ceiling: Option<u64>,
    #[serde(default)]
    pub estimated_cost_ceiling_minor: Option<u64>,
    #[serde(default)]
    pub subagent_delegation_enabled: bool,
}

impl StrategyUpdate {
    fn validate(&self) -> Result<StrategySettings> {
        if !matches!(self.priority.as_str(),
            "balanced" | "cost" | "latency" | "throughput" | "quality") {
            return Err("Optimization priority must be balanced, cost, latency, throughput or quality.".into());
        }
        if !(1..=8).contains(&self.max_attempts_per_assignment)
            || !(1..=8).contains(&self.max_concurrent_tasks) {
            return Err("Worker attempt and concurrency limits must each be between 1 and 8.".into());
        }
        if !(60_000..=MAX_ASSIGNMENT_RUN_MS).contains(&self.attempt_timeout_ms) {
            return Err("Worker attempt timeout must be between 60 seconds and 30 minutes.".into());
        }
        if self.token_ceiling.is_some_and(|value| value == 0)
            || self.estimated_cost_ceiling_minor.is_some_and(|value| value == 0) {
            return Err("Optional resource ceilings must be positive.".into());
        }
        if self.execution_mode.as_deref().is_some_and(|mode| !matches!(mode, "approval" | "full")) {
            return Err("Choose the existing Full Access mode or With Approval.".into());
        }
        Ok(StrategySettings {
            priority: self.priority.clone(),
            attempt_timeout_ms: self.attempt_timeout_ms,
            token_ceiling: self.token_ceiling,
            estimated_cost_ceiling_minor: self.estimated_cost_ceiling_minor,
            subagent_delegation_enabled: self.subagent_delegation_enabled,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StrategyView {
    pub orchestration_id: String,
    pub policy_revision: i64,
    pub team_version: i64,
    pub settings: StrategySettings,
    /// Frozen Team execution behavior, not a permission or an external-effect grant.
    pub execution_mode: String,
    pub max_attempts_per_assignment: u8,
    pub max_concurrent_tasks: u8,
    pub executable_parallel_workers: u8,
    pub token_metering_available: bool,
    pub priced_cost_metering_available: bool,
    pub nested_child_admission_available: bool,
    pub enable_blockers: Vec<String>,
}

fn read(store: &Store, orchestration_id: &str) -> Result<StrategyView> {
    let cfg = super::configuration(store, orchestration_id)?;
    let snapshot = load_team_version_snapshot(&store.db, orchestration_id, cfg.team_version)?;
    if snapshot.policy.policy_revision > cfg.policy_revision
        || snapshot.policy.council_required != cfg.council_required {
        return Err("Team strategy conflicts with the authoritative versioned Team.".into());
    }
    let mut enable_blockers = Vec::new();
    if snapshot.policy.max_concurrent_tasks != 1 {
        enable_blockers.push("Parallel writes over one leased checkout are not supported; the current native scheduler serializes conflicting workers.".into());
    }
    if snapshot.policy.strategy.token_ceiling.is_some() {
        enable_blockers.push("A native provider token meter is not available for a hard token ceiling.".into());
    }
    if snapshot.policy.strategy.estimated_cost_ceiling_minor.is_some() {
        enable_blockers.push("A verified price/usage meter is not available for a hard monetary ceiling.".into());
    }
    if snapshot.policy.strategy.subagent_delegation_enabled {
        enable_blockers.push("The Team strategy alone cannot authorize descendant execution; a separate exact native delegation policy is required.".into());
    }
    Ok(StrategyView {
        orchestration_id: cfg.id,
        policy_revision: cfg.policy_revision,
        team_version: cfg.team_version,
        settings: snapshot.policy.strategy,
        execution_mode: if super::is_full_access_autonomy(&snapshot.policy.autonomy) {
            "full".into()
        } else { snapshot.policy.autonomy },
        max_attempts_per_assignment: snapshot.policy.max_attempts_per_assignment,
        max_concurrent_tasks: snapshot.policy.max_concurrent_tasks,
        executable_parallel_workers: 1,
        token_metering_available: false,
        priced_cost_metering_available: false,
        nested_child_admission_available: true,
        enable_blockers,
    })
}

fn update(store: &Store, orchestration_id: &str, expected_revision: i64,
    input: StrategyUpdate) -> Result<StrategyView> {
    let strategy = input.validate()?;
    let current = super::configuration(store, orchestration_id)?;
    if current.policy_revision != expected_revision || current.enabled {
        return Err("Disable this Team and reload its exact policy revision before editing strategy.".into());
    }
    let previous = load_team_version_snapshot(&store.db, orchestration_id, current.team_version)?;
    let execution_mode = input.execution_mode.as_deref().unwrap_or_else(|| {
        if super::is_full_access_autonomy(&previous.policy.autonomy) {
            "full"
        } else { previous.policy.autonomy.as_str() }
    });
    // Tool permissions, native Council review, and human acceptance are separate gates.
    // Changing execution mode must never silently disable configured reviewers.
    if previous.policy.autonomy == execution_mode && previous.policy.strategy == strategy
        && previous.policy.max_attempts_per_assignment == input.max_attempts_per_assignment
        && previous.policy.max_concurrent_tasks == input.max_concurrent_tasks {
        return read(store, orchestration_id);
    }
    // External effects and active user decisions cannot race a new Team policy.
    let _fence = effects::lock_dispatch(&store.path)?;
    let tx = store.db.unchecked_transaction().map_err(|error| error.to_string())?;
    let unsettled: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_tickets t WHERE t.orchestration_id=?1
           AND (t.state NOT IN ('completed','failed','stopped','interrupted','inconclusive')
             OR EXISTS(SELECT 1 FROM sa_assignments a WHERE a.ticket_id=t.id AND a.state='running')
             OR EXISTS(SELECT 1 FROM sa_effect_receipts e WHERE e.ticket_id=t.id AND e.state IN ('pending','uncertain'))))",
        [orchestration_id], |row| row.get(0),
    ).map_err(|error| error.to_string())?;
    if unsettled {
        return Err("Settle Tickets and uncertain effects before changing Team strategy.".into());
    }
    let next_revision = expected_revision.checked_add(1)
        .ok_or("Team policy revision limit reached.")?;
    let next_version = current.team_version.checked_add(1)
        .ok_or("Team version limit reached.")?;
    let updated = tx.execute(
        "UPDATE sa_orchestrations SET policy_revision=?2,updated_at=?3
         WHERE id=?1 AND enabled=0 AND policy_revision=?4",
        params![orchestration_id, next_revision, storage::now(), expected_revision],
    ).map_err(|error| error.to_string())?;
    if updated != 1 {
        return Err("Team policy changed during strategy update; reload before editing.".into());
    }
    let mut next = make_team_snapshot(&tx, orchestration_id, next_version,
        &current.name, &current.project_id, next_revision,
        &current.coordinator_bot_id, &current.worker_bot_ids,
        &current.reviewer_bot_ids, current.council_required, TeamSnapshotProvenance::Native)?;
    next.policy.max_attempts_per_assignment = input.max_attempts_per_assignment;
    next.policy.max_concurrent_tasks = input.max_concurrent_tasks;
    next.policy.strategy = strategy;
    next.policy.autonomy = execution_mode.into();
    insert_team_version(&tx, &next)?;
    tx.commit().map_err(|error| error.to_string())?;
    read(store, orchestration_id)
}

pub(crate) fn headless_inspect(database_path: &std::path::Path,
    orchestration_id: &str) -> Result<String> {
    let store = Store::open_read_only(database_path)?;
    serde_json::to_string_pretty(&read(&store, orchestration_id)?)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn superagent_strategy_get(
    window: tauri::WebviewWindow, state: State<'_, AppState>,
    orchestration_id: String,
) -> Result<StrategyView> {
    require_main_window(&window)?;
    let store = state.store.lock().map_err(|error| error.to_string())?;
    read(&store, &orchestration_id)
}

#[tauri::command]
pub async fn superagent_strategy_update(
    window: tauri::WebviewWindow, state: State<'_, AppState>,
    orchestration_id: String, expected_revision: i64, input: StrategyUpdate,
) -> Result<StrategyView> {
    require_main_window(&window)?;
    let store = state.store.lock().map_err(|error| error.to_string())?;
    update(&store, &orchestration_id, expected_revision, input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strategy_defaults_preserve_existing_manual_teams() {
        let default = StrategySettings::default();
        assert_eq!(default.priority, "balanced");
        assert_eq!(default.attempt_timeout_ms, MAX_ASSIGNMENT_RUN_MS);
        assert!(default.token_ceiling.is_none());
        assert!(!default.subagent_delegation_enabled);
        let old: StrategySettings = serde_json::from_str("{}").unwrap();
        assert_eq!(old, default);
    }

    #[test]
    fn native_full_access_finishes_without_council_or_fabricated_approval() {
        let path=std::env::temp_dir().join(format!(
            "sa-native-complete-{}.sqlite3",storage::id(),
        ));
        let checkout=std::env::temp_dir().join(format!(
            "sa-native-result-checkout-{}",storage::id(),
        ));
        std::fs::create_dir_all(&checkout).unwrap();
        let mut store=Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Fixture',?1)",
            [checkout.to_string_lossy().as_ref() as &str],
        ).unwrap();
        for bot in ["coordinator","worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![bot,storage::now()],
            ).unwrap();
        }
        let team=super::super::create_configuration(
            &store,super::super::NewOrchestration {
                name:"Council-free native access".into(),
                coordinator_bot_id:"coordinator".into(),
                worker_bot_id:"worker".into(),
            },
        ).unwrap();
        let mode=update(&store,&team.id,team.policy_revision,StrategyUpdate {
            priority:"balanced".into(),attempt_timeout_ms:MAX_ASSIGNMENT_RUN_MS,
            max_attempts_per_assignment:2,max_concurrent_tasks:1,
            token_ceiling:None,estimated_cost_ceiling_minor:None,
            subagent_delegation_enabled:false,execution_mode:Some("full".into()),
        }).unwrap();
        super::super::change_enabled(&store,&team.id,mode.policy_revision,true).unwrap();
        let (ticket,launched)=super::super::admit(
            &mut store,&team.id,"Native provider task","native-full-no-council",false,
        ).unwrap();
        assert!(launched);
        let task=super::super::assignment_session(&store,&ticket.id).unwrap().unwrap();
        assert_eq!(store.session(&task).unwrap().mode,"full");
        assert!(super::super::on_run_finished(
            &store,&task,true,"The native provider turn finished",
        ).unwrap());
        assert_eq!(super::super::get_ticket(&store,&ticket.id).unwrap().state,"completed");
        assert!(!super::super::on_run_finished(
            &store,&task,true,"A stale duplicate callback",
        ).unwrap());
        let native:i64=store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1
             AND kind='native_worker_finished'",
            [&ticket.id],|row|row.get(0),
        ).unwrap();
        let fabricated:i64=store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1
             AND kind IN ('human_accepted','council_passed','council_human_accepted')",
            [&ticket.id],|row|row.get(0),
        ).unwrap();
        assert_eq!(native,1);
        assert_eq!(fabricated,0);
        assert!(super::super::native_worker_chat_context(&store,&task).is_err());
        std::fs::remove_dir_all(checkout).unwrap();
    }

    #[test]
    fn native_full_worker_retains_chat_mode_and_task_guards_without_council() {
        let path=std::env::temp_dir().join(format!(
            "sa-native-mode-{}.sqlite3",storage::id(),
        ));
        let checkout=std::env::temp_dir().join(format!(
            "sa-native-checkout-{}",storage::id(),
        ));
        std::fs::create_dir_all(&checkout).unwrap();
        let mut store=Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('project','Fixture',?1)",
            [checkout.to_string_lossy().as_ref() as &str],
        ).unwrap();
        for bot in ["coordinator","worker"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                params![bot,storage::now()],
            ).unwrap();
        }
        let draft=super::super::create_configuration(
            &store,super::super::NewOrchestration {
                name:"Native access".into(),
                coordinator_bot_id:"coordinator".into(),
                worker_bot_id:"worker".into(),
            },
        ).unwrap();
        let edited=update(&store,&draft.id,draft.policy_revision,StrategyUpdate {
            priority:"balanced".into(),
            attempt_timeout_ms:MAX_ASSIGNMENT_RUN_MS,
            max_attempts_per_assignment:2,max_concurrent_tasks:1,
            execution_mode:Some("full".into()),
            token_ceiling:None,estimated_cost_ceiling_minor:None,
            subagent_delegation_enabled:false,
        }).unwrap();
        let enabled=super::super::change_enabled(
            &store,&draft.id,edited.policy_revision,true,
        ).unwrap();
        assert!(!enabled.council_required);
        assert!(enabled.reviewer_bot_ids.is_empty());
        let ordinary=store.create_session("project","codex","default","ask").unwrap();
        let (ticket,launched)=super::super::admit(
            &mut store,&draft.id,"Implement under native Full Access",
            "native-full-mode-execution",false,
        ).unwrap();
        assert!(launched);
        let task=super::super::assignment_session(
            &store,&ticket.id,
        ).unwrap().unwrap();
        assert_eq!(store.session(&task).unwrap().mode,"full");
        assert_eq!(store.session(&ordinary.id).unwrap().mode,"ask");
        assert_eq!(crate::bots::get(&store,"worker").unwrap().mode,"plan");
        assert_eq!(crate::bots::get(&store,"coordinator").unwrap().mode,"plan");
        // Native Full Access returns no synthetic reviewer tool policy;
        // the provider adapter receives its real task-specific session mode.
        assert!(super::super::read_only_policy(&store,&task).unwrap().is_none());
        assert!(super::super::native_worker_chat_context(&store,&task).unwrap());
        assert!(!super::super::native_worker_chat_context(&store,&ordinary.id).unwrap());
        use crate::bots::gateway::{native_approval_gate, NativeApprovalGate};
        assert_eq!(native_approval_gate(&store,&task).unwrap(), NativeApprovalGate::Pending);
        assert_eq!(native_approval_gate(&store,&ordinary.id).unwrap(), NativeApprovalGate::Ordinary);
        // An orphan internal thread without an assignment cannot fall back to ordinary bot rules.
        let orphan=store.create_session("project","codex","default","ask").unwrap();
        store.db.execute(
            "INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
             VALUES('worker',?1,'orphan-approval',?2,?3)",
            params![super::super::CHANNEL,orphan.id,storage::now()],
        ).unwrap();
        assert_eq!(native_approval_gate(&store,&orphan.id).unwrap(),NativeApprovalGate::Deny);
        #[cfg(windows)]
        {
            use crate::{NativeDesktopRun, RunningAgent, RunInput};
            use std::sync::{Arc, Mutex, atomic::AtomicBool};
            let shared=Mutex::new(store);
            let (tx,mut rx)=tokio::sync::mpsc::unbounded_channel();
            let mut agent=RunningAgent::new(tx,Arc::new(AtomicBool::new(false)));
            let epoch=crate::tray::OpenEpoch::test_value(8801);
            agent.native_desktop=Some(NativeDesktopRun {epoch,assignment:true});
            let scoped=format!("{}:native-worker",agent.run_id);
            agent.approvals.lock().unwrap().insert(scoped.clone());
            // A current Worker gets no automatic approval through the gateway.
            assert!(rx.try_recv().is_err());
            crate::tray::TEST_NATIVE_GATEWAY_EPOCH.sync_scope(
                crate::tray::OpenEpoch::test_value(8802), || {
                    assert!(agent.respond_approval_from(&shared,&task,scoped.clone(),true,true).is_err());
                    assert!(rx.try_recv().is_err());
                    assert!(agent.approvals.lock().unwrap().contains(&scoped));
                },
            );
            crate::tray::TEST_NATIVE_GATEWAY_EPOCH.sync_scope(epoch, || {
                assert!(agent.respond_approval(&shared,&task,scoped.clone(),true).is_err(),
                    "nonlocal approvals cannot borrow the current native desktop");
                assert!(rx.try_recv().is_err());
                agent.respond_approval_from(&shared,&task,scoped.clone(),true,true).unwrap();
                assert!(matches!(rx.try_recv().unwrap(),RunInput::Approval{request_id,approved:true} if request_id=="native-worker"));
                assert!(agent.respond_approval_from(&shared,&task,scoped,true,true).is_err());
            });
            store=shared.into_inner().unwrap();
        }
        assert_eq!(super::super::ordinary_turn_check_denial(&store,&task).unwrap(),None);
        assert!(super::super::guard_gateway_inbound(
            &store,"worker",&ticket.id,"local-user",true,
        ).is_ok());
        assert!(super::super::guard_gateway_inbound(
            &store,"worker",&ticket.id,"untrusted",true,
        ).is_err());
        assert!(super::super::guard_gateway_inbound(
            &store,"worker",&ticket.id,"local-user",false,
        ).is_err());
        // The same native checkout lease protects Full Access Workers.
        assert!(super::super::guard_run_admission(
            &store,&task,std::slice::from_ref(&ordinary.id),
        ).is_err());
        assert!(super::super::guard_cloud_attach(&store,&task).is_err());
        assert!(super::super::guard_cloud_attach(&store,&ordinary.id).is_ok());
        super::super::stop(&store,&ticket.id).unwrap();
        assert!(super::super::native_worker_chat_context(&store,&task).is_err());
        assert!(native_approval_gate(&store,&task).is_err());
        // Revoked history remains fail-closed, but a pending request can still be denied.
        let shared=std::sync::Mutex::new(store);
        let (tx,mut rx)=tokio::sync::mpsc::unbounded_channel();
        let agent=crate::RunningAgent::new(tx,std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let scoped=format!("{}:revoked-worker",agent.run_id);
        agent.approvals.lock().unwrap().insert(scoped.clone());
        assert!(agent.respond_approval(&shared,&task,scoped.clone(),true).is_err());
        assert!(rx.try_recv().is_err());
        // The original denial remains deliverable without positive authorization.
        let stopped_status=shared.lock().unwrap().session(&task).unwrap().status;
        agent.respond_approval(&shared,&task,scoped,false).unwrap();
        assert!(matches!(rx.try_recv().unwrap(),crate::RunInput::Approval{approved:false,..}));
        assert_eq!(shared.lock().unwrap().session(&task).unwrap().status,stopped_status,
            "denying a revoked request must not resurrect its persisted task");
        store=shared.into_inner().unwrap();
        assert!(super::super::ordinary_turn_check_denial(&store,&task).unwrap().is_some());
        assert!(super::super::guard_gateway_inbound(
            &store,"worker",&ticket.id,"local-user",true,
        ).is_err());
        assert!(super::super::guard_cloud_attach(&store,&task).is_err());
        assert_eq!(store.session(&ordinary.id).unwrap().mode,"ask");
        std::fs::remove_dir_all(checkout).unwrap();
    }

    #[test]
    fn configured_council_is_mandatory_even_with_approval_mode() {
        let path=std::env::temp_dir().join(format!("sa-review-{}.sqlite3",storage::id()));
        let store=Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('review-project','Fixture','/tmp/sa-review')",[],
        ).unwrap();
        for id in ["coordinator","worker","reviewer-a","reviewer-b"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,'review-project','codex','default','plan',?2,?2)",
                params![id,storage::now()],
            ).unwrap();
        }
        let team=super::super::create_configuration_roles_with_policy(
            &store,super::super::NewOrchestration {
                name:"Review required".into(),coordinator_bot_id:"coordinator".into(),
                worker_bot_id:"worker".into(),
            },vec!["worker".into()],
            vec!["reviewer-a".into(),"reviewer-b".into()],
            false,
        ).unwrap();
        assert!(team.council_required,
            "Selecting reviewer seats cannot silently disable Council");
        let policy=update(&store,&team.id,team.policy_revision,StrategyUpdate {
            priority:"balanced".into(),attempt_timeout_ms:MAX_ASSIGNMENT_RUN_MS,
            max_attempts_per_assignment:2,max_concurrent_tasks:1,
            token_ceiling:None,estimated_cost_ceiling_minor:None,
            subagent_delegation_enabled:false,execution_mode:Some("approval".into()),
        }).unwrap();
        assert_eq!(policy.execution_mode,"approval");
        let enabled=super::super::change_enabled(
            &store,&team.id,policy.policy_revision,true,
        ).unwrap();
        assert!(enabled.council_required);
        assert_eq!(enabled.reviewer_bot_ids.len(),2);
    }

    #[test]
    fn execution_mode_rejects_unknown_or_ambiguous_values() {
        let mut request = StrategyUpdate {
            priority: "balanced".into(), attempt_timeout_ms: 300_000,
            max_attempts_per_assignment: 2, max_concurrent_tasks: 1,
            token_ceiling: None, estimated_cost_ceiling_minor: None,
            subagent_delegation_enabled: false,
            execution_mode: Some("full".into()),
        };
        assert!(request.validate().is_ok());
        request.execution_mode = Some("approval".into());
        assert!(request.validate().is_ok());
        request.execution_mode = Some("unrestricted".into());
        assert!(request.validate().is_err());
        request.execution_mode = Some(String::new());
        assert!(request.validate().is_err());
    }

    #[test]
    fn capability_budget_validation_is_bounded_and_non_privileged() {
        let mut request = StrategyUpdate {
            priority: "cost".into(), attempt_timeout_ms: 300_000,
            max_attempts_per_assignment: 3, max_concurrent_tasks: 2,
            token_ceiling: None, estimated_cost_ceiling_minor: None,
            subagent_delegation_enabled: false, execution_mode: None,
        };
        assert_eq!(request.validate().unwrap().priority, "cost");
        request.max_concurrent_tasks = 0;
        assert!(request.validate().is_err());
        request.max_concurrent_tasks = 1;
        request.attempt_timeout_ms = MAX_ASSIGNMENT_RUN_MS + 1;
        assert!(request.validate().is_err());
        request.attempt_timeout_ms = 60_000;
        request.priority = "unbounded".into();
        assert!(request.validate().is_err());
    }
}
