use super::*;
use sha2::Digest;
#[path = "council_flow_tests.rs"]
mod flow;
use crate::architect::council::review;
use council::{finish_refusal, parse_score, CouncilConfig, CouncilSeat};

const SINCE: i64 = 1000;

// Native authority records do not create the worker's durable session owner.
// Regression fixtures must establish both independent facts explicitly.
fn link_native_root_reviewers(store: &Store, parent_session_id: &str, workers: &[Worker]) {
    for worker in workers {
        store.db.execute(
            "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
             VALUES(?1,?2,?3)",
            rusqlite::params![parent_session_id, &worker.id, &worker.session_id],
        ).unwrap();
    }
}


#[test]
fn native_composed_root_waves_require_fresh_worker_and_session_identities() {
    let mut team = team_with(on(9.0, 3, 0), vec![
        seat("wave-one", 1, Some(9.6), SINCE + 1),
        seat("wave-two", 2, Some(9.7), SINCE + 2),
    ]);
    assert!(distinct_root_review_waves(&team, &[1, 2]));
    // Reusing a session with a different worker ID is not a new callback.
    team.workers[1].session_id = team.workers[0].session_id.clone();
    assert!(!distinct_root_review_waves(&team, &[1, 2]));
    team.workers[1].session_id = "task-wave-two".into();
    // Nor can the same worker ID be counted in two strategy phases.
    team.workers[1].id = team.workers[0].id.clone();
    assert!(!distinct_root_review_waves(&team, &[1, 2]));
    team.workers[1].id = "wave-two".into();
    assert!(distinct_root_review_waves(&team, &[1, 2]));
    // Historical seats are not counted, but their identities cannot be
    // reused even when a previous review had a different phase number.
    let mut historical = seat("historical", 2, Some(9.8), SINCE - 1);
    assert_ne!(historical.id, team.workers[0].id);
    assert_ne!(historical.session_id, team.workers[0].session_id);
    team.workers.push(historical.clone());
    assert!(distinct_root_review_waves(&team, &[1, 2]));
    historical.session_id = team.workers[0].session_id.clone();
    team.workers[2] = historical.clone();
    assert!(!distinct_root_review_waves(&team, &[1, 2]));
    historical.session_id = "task-historical".into();
    historical.id = team.workers[1].id.clone();
    team.workers[2] = historical;
    assert!(!distinct_root_review_waves(&team, &[1, 2]));
    team.workers.pop();
    // A revoked, abandoned score is not an independently counted callback.
    team.workers[1].abandoned = true;
    assert!(distinct_root_review_waves(&team, &[1, 2]));
}


#[test]
fn council_reported_findings_are_bounded_untrusted_claims_not_native_evidence() {
    let report = "Council findings JSON: [{\"severity\":\"high\",\"category\":\"authorization\",\"title\":\"Missing check\",\"explanation\":\"A route lacks an authorization guard\"},{\"severity\":\"low\",\"category\":\"tests\",\"title\":\"Missing negative test\",\"explanation\":\"Add a denied-path regression\"}]\nCouncil score: 6/10";
    assert_eq!(council::parse_reported_findings(report).len(), 2);
    assert!(council::parse_reported_findings("Council findings JSON: [{\"severity\":\"unknown\",\"category\":\"x\",\"title\":\"bad\",\"explanation\":\"bad\"}]\nCouncil score: 5/10").is_empty());
    assert!(council::parse_reported_findings("Council findings JSON: [{\"severity\":\"high\",\"category\":\"x\",\"title\":\"bad\",\"explanation\":\"bad\",\"permission\":\"write\"}]\nCouncil score: 5/10").is_empty());
    assert!(council::parse_reported_findings("Council score: 10/10").is_empty());
    let finding = |suggestion: serde_json::Value| format!(
        "Council findings JSON: {}\nCouncil score: 6/10",
        serde_json::json!([{"severity":"high","category":"security","title":"Missing guard",
            "explanation":"Unprotected endpoint","suggestedFix":suggestion}])
    );
    assert_eq!(council::parse_reported_findings(&finding(serde_json::json!("Add a guard"))).len(), 1);
    // Invalid optional advice must not erase the finding.
    assert_eq!(council::parse_reported_findings(&finding(serde_json::json!("x".repeat(1001)))).len(), 1);
    assert_eq!(council::parse_reported_findings(&finding(serde_json::json!({"tool":"shell"}))).len(), 1);
}

#[test]
fn native_council_finding_projection_reuses_persisted_report_and_invalidates_after_new_turn() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let root = store.session(&sid).unwrap();
    let review_session = store.create_session(&root.project_id, "codex", "", "full").unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    let mut reviewer = seat("finding-reviewer", 1, Some(6.0), team.council_since + 1);
    reviewer.session_id = review_session.id.clone();
    store.db.execute(
        "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
         VALUES(?1,?2,?3)",
        rusqlite::params![sid, "finding-reviewer", review_session.id],
    ).unwrap();
    team.workers.push(reviewer);
    save(&store, &mut team).unwrap();
    let report = "Council findings JSON: [{\"severity\":\"high\",\"category\":\"security\",\"title\":\"Route lacks auth\",\"explanation\":\"Unprotected read endpoint\",\"suggestedFix\":\"Add an authorization guard\"},{\"severity\":\"medium\",\"category\":\"tests\",\"title\":\"Missing denial test\",\"explanation\":\"No negative request case\"}]\nCouncil score: 6/10";
    store.message(&review_session.id, "assistant", report).unwrap();
    assert!(council::report_claims_escalation(&store, &review_session.id, Some(6.0)).0);
    assert!(!council::report_claims_escalation(&store, &review_session.id, Some(9.9)).0);
    let first = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert_eq!(first.reported_findings.len(), 2);
    assert_eq!(first.finding_triage.reported, 2);
    assert_eq!(first.finding_triage.high_priority_claims, 1);
    assert_eq!(first.finding_triage.unverified_claims, 2);
    assert!(!first.verified_pass);
    assert!(!first.reported_findings[0].evidence_verified);
    assert!(first.reported_findings[0].verified_evidence_refs.is_empty());
    assert!(first.reported_findings[0].artifact_revision.is_none());
    assert_eq!(first.reported_findings[0].worker_id, "finding-reviewer");
    assert_eq!(first.reported_findings[0].round, 1);
    assert_eq!(first.reported_findings[0].schema_version, 1);
    assert_eq!(first.reported_findings[0].suggested_fix.as_deref(), Some("Add an authorization guard"));
    assert!(first.reported_findings[1].suggested_fix.is_none());
    let wire = serde_json::to_value(&first.reported_findings[0]).unwrap();
    assert_eq!(wire["suggestedFix"], "Add an authorization guard");
    assert_eq!(wire["evidenceVerified"], false);
    assert_eq!(first.reported_findings[0].id,
        council_inspection_state(&store, &sid).unwrap().unwrap().reported_findings[0].id);
    store.message(&review_session.id, "coordination", "A new review turn started").unwrap();
    assert!(!council::report_claims_escalation(&store, &review_session.id, Some(6.0)).0);
    let refreshed = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert!(refreshed.reported_findings.is_empty());
    assert_eq!(refreshed.finding_triage.reported, 0);
    assert_eq!(refreshed.finding_triage.high_priority_claims, 0);
    assert_eq!(refreshed.finding_triage.unverified_claims, 0);
    assert_eq!(refreshed.historical_reported_findings.len(), 2,
        "prior native reports remain in history without becoming live evidence");
    assert_eq!(refreshed.historical_reported_findings[0].id, first.reported_findings[0].id);
    assert_eq!(refreshed.historical_reported_findings[0].suggested_fix.as_deref(),
        Some("Add an authorization guard"));
    assert!(refreshed.historical_reported_findings.iter().all(|finding|
        !finding.evidence_verified && finding.verified_evidence_refs.is_empty()));
    store.message(&review_session.id, "assistant",
        "Council findings JSON: [{\"severity\":\"high\",\"category\":\"security\",\"title\":\"Invented fix\",\"explanation\":\"Model claimed verification\"}]\nCouncil score: 10/10").unwrap();
    let forged = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert!(forged.historical_reported_findings.is_empty(),
        "a later model-authored score cannot overwrite a previously admitted native score");
    assert!(!forged.verified_pass);
}


#[test]
fn legacy_automatic_findings_require_a_real_native_reviewer_session_link() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let legitimate = store.create_session(&project, "codex", "", "full").unwrap();
    let foreign = store.create_session(&project, "codex", "", "full").unwrap();
    let report = "Council findings JSON: [{\"severity\":\"high\",\"category\":\"privacy\",\"title\":\"Private report\",\"explanation\":\"Must stay in its owner session\"}]\nCouncil score: 9.5/10";
    store.message(&legitimate.id, "assistant", report).unwrap();
    store.message(&foreign.id, "assistant", report).unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    let mut reviewer = seat("legacy-auto", 1, Some(9.5), team.council_since + 1);
    reviewer.session_id = legitimate.id.clone();
    team.workers.push(reviewer);
    // An M1 score and a valid same-project session are insufficient without
    // the native owner link. A snapshot alone cannot authorize private reads.
    assert!(council::reported_findings(&store, &team).is_empty());
    store.db.execute(
        "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
         VALUES(?1,?2,?3)",
        rusqlite::params![sid, "legacy-auto", legitimate.id],
    ).unwrap();
    assert_eq!(council::reported_findings(&store, &team).len(), 1,
        "historical unbound M1 retains native-linked read-only reporting");
    team.workers[0].session_id = foreign.id.clone();
    assert!(council::reported_findings(&store, &team).is_empty(),
        "another session in the same project is not the Council reviewer");
    team.workers[0].session_id = legitimate.id.clone();
    team.workers[0].read_only = false;
    assert!(council::reported_findings(&store, &team).is_empty(),
        "a writable worker cannot expose legacy reviewer findings");
    team.workers[0].read_only = true;
    store.message(&legitimate.id, "coordination", "New turn").unwrap();
    assert_eq!(council::historical_reported_findings(&store, &team).len(), 1,
        "linked legacy findings remain in historical inspection after a new turn");
    team.workers[0].session_id = foreign.id;
    assert!(council::historical_reported_findings(&store, &team).is_empty(),
        "historical inspection must enforce the same exact native link");
}

#[test]
fn nonlegacy_findings_require_recorded_reviewer_authority() {
    use council::CouncilExecutionStrategy;
    let (state, sid) = state_fixture();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let report = "Council findings JSON: [{\"severity\":\"low\",\"category\":\"quality\",\"title\":\"Review note\",\"explanation\":\"Independent reviewer observation\"}]\nCouncil score: 9.5/10";
    for (name, mixed, strategy, expected_without_grant) in [
        ("legacy", false, CouncilExecutionStrategy::Parallel, 1),
        ("mixed", true, CouncilExecutionStrategy::Parallel, 0),
        ("escalated", false, CouncilExecutionStrategy::Escalated, 0),
        ("two-phase", false, CouncilExecutionStrategy::TwoPhase, 0),
    ] {
        let mut config = on(9.0, 3, if mixed { 0 } else { 2 });
        config.strategy = strategy;
        if mixed {
            config.reviewer_bot_ids = vec!["direct-reviewer".into()];
            config.automatic_reviewers = 1;
        }
        config.validate().unwrap();
        let mut team = team_with(config, Vec::new());
        team.session_id = sid.clone();
        let mut reviewer = seat(&format!("findings-{name}"), 1, Some(9.5), SINCE + 1);
        let session = store.create_session(&project, &reviewer.provider, &reviewer.model, "plan").unwrap();
        reviewer.session_id = session.id.clone();
        store.message(&session.id, "assistant", report).unwrap();
        team.workers.push(reviewer);
        link_native_root_reviewers(&store, &sid, &team.workers);
        assert_eq!(council::reported_findings(&store, &team).len(), expected_without_grant,
            "{name}: an unbound worker must not acquire nonlegacy report authority");

        let worker = &team.workers[0];
        let binding = reviewer_security::ReviewerBinding::native(
            &team, &worker.id, worker.created_at, &worker.provider, &worker.model,
            worker.council.as_ref().unwrap(),
        );
        team.workers[0].reviewer_binding = Some(binding.clone());
        assert_eq!(council::reported_findings(&store, &team).len(), expected_without_grant,
            "{name}: a native-shaped binding is not a recorded grant");
        reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
        assert_eq!(council::reported_findings(&store, &team).len(), 1,
            "{name}: the exact issued reviewer can expose its report");

        store.message(&session.id, "coordination", "New turn").unwrap();
        assert!(council::reported_findings(&store, &team).is_empty());
        assert_eq!(council::historical_reported_findings(&store, &team).len(), 1);
        store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND worker_id=?2 AND kind='reviewer_authority'",
            rusqlite::params![&sid, &team.workers[0].id],
        ).unwrap();
        assert_eq!(council::historical_reported_findings(&store, &team).len(), expected_without_grant,
            "{name}: missing recorded authority must also deny same-cycle history");
    }
}

#[test]
fn unbound_selected_and_composed_reviewers_cannot_expose_foreign_session_findings() {
    let (state, sid) = state_fixture();
    let store = state.store.lock().unwrap();
    let root = store.session(&sid).unwrap();
    let foreign = store.create_session(&root.project_id, "codex", "", "full").unwrap();
    store.message(&foreign.id, "assistant",
        "Council findings JSON: [{\"severity\":\"high\",\"category\":\"security\",\"title\":\"Foreign finding\",\"explanation\":\"Unrelated session report\"}]\nCouncil score: 9.5/10").unwrap();

    let mut teams = Vec::new();
    for (mode, direct, nested, automatic) in [
        ("m2", 2, 0, 0), ("m3", 1, 0, 1), ("m4", 0, 2, 0),
        ("m5", 0, 1, 1), ("m6", 1, 1, 0), ("m7", 1, 1, 1),
    ] {
        let mut config = on(9.0, 3, 0);
        config.reviewer_bot_ids = (0..direct).map(|i| format!("direct-{i}")).collect();
        config.nested_bot_reviewers = (0..nested).map(|i| council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: format!("child-{i}"), child_reviewers: 2,
            child_target: 9.0, child_max_rounds: 2,
        }).collect();
        config.automatic_reviewers = automatic;
        assert_eq!(config.mode(), mode);
        config.validate().unwrap();
        let mut team = team_with(config, Vec::new());
        team.session_id = sid.clone();
        let mut injected = seat("unbound-foreign-session", 1, Some(9.5), SINCE + 1);
        injected.session_id = foreign.id.clone();
        team.workers.push(injected);
        assert!(council::reported_findings(&store, &team).is_empty(),
            "{mode} must not expose a foreign review without an issued native binding");
        teams.push(team);
    }
    // After the foreign session advances, the same denial must hold for the
    // history path, not merely for the live result projection.
    store.message(&foreign.id, "coordination", "Unrelated session continued").unwrap();
    for team in teams {
        assert!(council::historical_reported_findings(&store, &team).is_empty(),
            "unbound composed reviewers cannot replay foreign findings as history");
    }
}

#[test]
fn prior_cycle_findings_remain_unverified_and_require_the_native_parent_session_link() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    // state_fixture starts an active task; a second start must be explicitly
    // prepared as ready, just as other native new-cycle tests do.
    let mut ready = saved(&state, &sid);
    ready.status = "ready".into();
    store_team(&state, &mut ready);
    let (started, _) = start_state(&state, &sid,
        "Inspect native findings across Council cycles", None, None).unwrap();
    assert!(started.council_since > 0, "historical evidence requires a real native cycle");
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("prior-cycle", "security")]
    })).unwrap();
    let store = state.store.lock().unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    let reviewer = &team.workers[0];
    let prior_cycle = reviewer.reviewer_binding.as_ref().unwrap().council_cycle_id.clone();
    let reviewer_session = reviewer.session_id.clone();
    let reviewer_created_at = reviewer.created_at;
    store.message(&reviewer_session, "assistant",
        "Council findings JSON: [{\"severity\":\"high\",\"category\":\"authorization\",\"title\":\"Prior finding\",\"explanation\":\"Requires review\"}]\nCouncil score: 7/10").unwrap();
    team.workers[0].status = "completed".into();
    team.workers[0].council.as_mut().unwrap().score = Some(7.0);
    // A foreign session can contain the same numeric score and well-formed
    // findings. The native parent/worker/session link must still reject it.
    let project = store.session(&sid).unwrap().project_id;
    let foreign_current = store.create_session(&project, "codex", "", "full").unwrap();
    let foreign_report = "Council findings JSON: [{\"severity\":\"critical\",\"category\":\"privacy\",\"title\":\"Foreign Council claim\",\"explanation\":\"Private reviewer data\"}]\nCouncil score: 7/10";
    assert_eq!(council::parse_score(foreign_report), Some(7.0));
    assert_eq!(council::parse_reported_findings(foreign_report).len(), 1);
    store.message(&foreign_current.id, "assistant", foreign_report).unwrap();
    team.workers[0].session_id = foreign_current.id.clone();
    save(&store, &mut team).unwrap();
    assert!(council_inspection_state(&store, &sid).unwrap().unwrap()
        .reported_findings.is_empty(),
        "a mutable worker may not expose foreign-session findings as current native review");
    team.workers[0].session_id = reviewer_session.clone();
    save(&store, &mut team).unwrap();
    assert_eq!(council_inspection_state(&store, &sid).unwrap().unwrap()
        .reported_findings.len(), 1,
        "the real linked native review remains visible");
    // An intact native grant and matching score do not authorize reading an
    // ordinary bot conversation/task that subsequently owns the same session.
    store.db.execute(
        "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
         VALUES('finding-owner','Finding owner',?1,'codex','default','plan',1,1)",
        rusqlite::params![project],
    ).unwrap();
    let assert_isolated_findings = |historical: bool| {
        for (insert, delete) in [
            ("INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'finding-owner')",
             "DELETE FROM bot_tasks WHERE session_id=?1"),
            ("INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
              VALUES('finding-owner','direct','finding-thread',?1,1)",
             "DELETE FROM bot_threads WHERE session_id=?1"),
            ("INSERT INTO architect_teams(session_id,content) VALUES(?1,'{}')",
             "DELETE FROM architect_teams WHERE session_id=?1"),
            ("INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
              VALUES(?1,'foreign-request','dispatch','{}','foreign-worker')",
             "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key='foreign-request'"),
        ] {
            store.db.execute(insert, [&reviewer_session]).unwrap();
            let hidden = council_inspection_state(&store, &sid).unwrap().unwrap();
            assert!(hidden.reported_findings.is_empty());
            assert!(hidden.historical_reported_findings.is_empty(),
                "competing bot ownership cannot expose a native review as history");
            store.db.execute(delete, [&reviewer_session]).unwrap();
            let restored = council_inspection_state(&store, &sid).unwrap().unwrap();
            if historical {
                assert_eq!(restored.historical_reported_findings.len(), 1);
            } else {
                assert_eq!(restored.reported_findings.len(), 1);
            }
        }
        let original = store.session(&reviewer_session).unwrap();
        for (provider, model) in [
            ("foreign-provider", original.model.as_str()),
            (original.provider.as_str(), "foreign-model"),
        ] {
            store.db.execute(
                "UPDATE sessions SET provider=?2,model=?3 WHERE id=?1",
                rusqlite::params![&reviewer_session, provider, model],
            ).unwrap();
            let hidden = council_inspection_state(&store, &sid).unwrap().unwrap();
            assert!(hidden.reported_findings.is_empty());
            assert!(hidden.historical_reported_findings.is_empty(),
                "a drifted native harness cannot expose the original review");
            store.db.execute(
                "UPDATE sessions SET provider=?2,model=?3 WHERE id=?1",
                rusqlite::params![&reviewer_session, &original.provider, &original.model],
            ).unwrap();
            let restored = council_inspection_state(&store, &sid).unwrap().unwrap();
            if historical {
                assert_eq!(restored.historical_reported_findings.len(), 1);
            } else {
                assert_eq!(restored.reported_findings.len(), 1);
            }
        }
        // Matching native ownership and model cannot authorize a report from a
        // different checkout. Check current, same-cycle and retired history.
        let original = store.session(&reviewer_session).unwrap();
        for (path, branch) in [
            (Some("foreign-checkout"), original.worktree_branch.as_deref()),
            (original.worktree_path.as_deref(), Some("foreign-branch")),
        ] {
            store.db.execute(
                "UPDATE sessions SET worktree_path=?2,worktree_branch=?3 WHERE id=?1",
                rusqlite::params![&reviewer_session, path, branch],
            ).unwrap();
            let hidden = council_inspection_state(&store, &sid).unwrap().unwrap();
            assert!(hidden.reported_findings.is_empty());
            assert!(hidden.historical_reported_findings.is_empty(),
                "a reviewer from another checkout cannot expose findings");
            store.db.execute(
                "UPDATE sessions SET worktree_path=?2,worktree_branch=?3 WHERE id=?1",
                rusqlite::params![&reviewer_session, &original.worktree_path, &original.worktree_branch],
            ).unwrap();
            let restored = council_inspection_state(&store, &sid).unwrap().unwrap();
            if historical {
                assert_eq!(restored.historical_reported_findings.len(), 1);
            } else {
                assert_eq!(restored.reported_findings.len(), 1);
            }
        }
    };
    assert_isolated_findings(false);
    // The same identity boundary applies when a new turn moves the score
    // into same-cycle history; historical claims are not approval evidence.
    store.message(&reviewer_session, "coordination", "A new native turn").unwrap();
    store.message(&foreign_current.id, "coordination", "A foreign new turn").unwrap();
    team.workers[0].session_id = foreign_current.id;
    save(&store, &mut team).unwrap();
    assert!(council_inspection_state(&store, &sid).unwrap().unwrap()
        .historical_reported_findings.is_empty(),
        "same-cycle history cannot expose foreign reviewer session content");
    team.workers[0].session_id = reviewer_session.clone();
    save(&store, &mut team).unwrap();
    assert_eq!(council_inspection_state(&store, &sid).unwrap().unwrap()
        .historical_reported_findings.len(), 1,
        "same-cycle native history is restored under its original session");
    assert_isolated_findings(true);
    team.council_since = reviewer_created_at + 1;
    save(&store, &mut team).unwrap();
    let inspected = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert!(inspected.reported_findings.is_empty());
    assert_eq!(inspected.historical_reported_findings.len(), 1);
    let prior = &inspected.historical_reported_findings[0];
    assert_eq!(prior.cycle_id, prior_cycle);
    assert_eq!(prior.title, "Prior finding");
    assert!(!prior.evidence_verified && !prior.location_verified);
    assert!(prior.verified_evidence_refs.is_empty());
    assert!(!inspected.verified_pass);
    assert_isolated_findings(true);

    // A mutable historical worker must not rewrite the lens attributed to
    // an originally authorized and independently scored native reviewer.
    let mut relabeled = load(&store, &sid).unwrap().unwrap();
    let original_lens = relabeled.workers[0].council.as_ref().unwrap().lens.clone();
    relabeled.workers[0].council.as_mut().unwrap().lens = "forged-security".into();
    save(&store, &mut relabeled).unwrap();
    assert!(council_inspection_state(&store, &sid).unwrap().unwrap()
        .historical_reported_findings.is_empty(),
        "a relabeled historical seat must not expose its former scored report");
    relabeled.workers[0].council.as_mut().unwrap().lens = original_lens;
    save(&store, &mut relabeled).unwrap();
    assert_eq!(council_inspection_state(&store, &sid).unwrap().unwrap()
        .historical_reported_findings.len(), 1,
        "restoring exact frozen native attribution restores read-only history");

    let project = store.session(&sid).unwrap().project_id;
    let foreign = store.create_session(&project, "codex", "", "full").unwrap();
    store.message(&foreign.id, "assistant",
        "Council findings JSON: [{\"severity\":\"critical\",\"category\":\"secrets\",\"title\":\"Foreign data\",\"explanation\":\"Private\"}]\nCouncil score: 7/10").unwrap();
    let mut tampered = load(&store, &sid).unwrap().unwrap();
    let mut injected = tampered.workers[0].clone();
    injected.id = "foreign-injected-worker".into();
    injected.session_id = foreign.id;
    injected.reviewer_binding.as_mut().unwrap().seat_id = injected.id.clone();
    tampered.workers.push(injected);
    save(&store, &mut tampered).unwrap();
    let inspected = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert_eq!(inspected.historical_reported_findings.len(), 1,
        "unlinked cross-session messages must never be included in historical inspection");
    assert_eq!(inspected.historical_reported_findings[0].cycle_id, prior_cycle);
    assert!(!inspected.verified_pass);
    let original_seat_id = tampered.workers[0].id.clone();
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, format!("native-reviewer-authority:{original_seat_id}")],
    ).unwrap();
    let revoked = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert!(revoked.historical_reported_findings.is_empty(),
        "revoking the native reviewer authority must remove its historical content from the inspector");
    assert!(!revoked.verified_pass);
}

#[test]
fn council_inspection_is_cycle_scoped_and_never_invents_usage_or_pass() {
    let old = seat("old", 1, Some(10.0), SINCE - 1);
    let mut fresh = seat("fresh-a", 1, Some(10.0), SINCE + 1);
    fresh.updated_at = SINCE + 8;
    let other = seat("fresh-b", 1, Some(9.5), SINCE + 2);
    let team = team_with(on(9.0, 3, 2), vec![old, fresh, other]);
    let inspected = council::inspection(&team, false).unwrap();
    assert_eq!(inspected.status.state, "blocked",
        "score-only native inspection cannot present an unverified Council pass");
    assert!(inspected.status.stale);
    assert!(!inspected.verified_pass);
    assert!(inspected.verified_completion.is_none());
    assert_eq!(inspected.attempts.len(), 2);
    let first = &inspected.attempts[0];
    assert_eq!(first.worker_id, "fresh-a");
    assert_eq!(first.reviewer_source, "automatic");
    let value = serde_json::to_value(inspected).unwrap();
    assert_eq!(value["attempts"][0]["lastUpdatedAt"], SINCE + 8);
    assert_eq!(value["attempts"][0]["usageProvenance"], "unknown");
    assert!(value["attempts"][0]["tokenCount"].is_null());
    assert!(value["attempts"][0]["costAmount"].is_null());
}

#[test]
fn council_inspector_reports_native_queue_wait_and_settled_span_without_provider_claims() {
    let mut settled = seat("settled", 1, Some(9.8), SINCE + 1);
    settled.council.as_mut().unwrap().started_at = SINCE + 5;
    settled.updated_at = SINCE + 25;
    let mut queued = seat("queued", 1, None, SINCE + 2);
    queued.council.as_mut().unwrap().started_at = 0;
    queued.status = "queued".into();
    let mut invalid = seat("invalid", 1, Some(9.0), SINCE + 30);
    invalid.council.as_mut().unwrap().started_at = SINCE + 20;
    invalid.updated_at = SINCE + 31;
    let team = team_with(on(9.0, 3, 3), vec![settled, queued, invalid]);
    let result = council::inspection(&team, false).unwrap();
    assert_eq!(result.attempts.len(), 3);
    let measured = &result.attempts[0];
    assert_eq!(measured.queue_wait_ms, Some(4));
    assert_eq!(measured.observed_span_ms, Some(20));
    assert!(measured.token_count.is_none());
    assert!(measured.cost_amount.is_none());
    assert_eq!(measured.usage_provenance, "unknown");
    assert_eq!(result.attempts[1].queue_wait_ms, None);
    assert_eq!(result.attempts[1].observed_span_ms, None);
    assert_eq!(result.attempts[2].queue_wait_ms, None);
    assert_eq!(result.attempts[2].observed_span_ms, Some(11));
    assert_eq!(result.usage.unique_attempts, 3);
    assert_eq!(result.usage.queue_measured_attempts, 1);
    assert_eq!(result.usage.span_measured_attempts, 2);
    assert_eq!(result.usage.cumulative_queue_wait_ms, Some(4));
    assert_eq!(result.usage.cumulative_observed_span_ms, Some(31));
    assert_eq!(result.usage.settled_review_window_ms, Some(26),
        "elapsed settled reviewer window must not double-count overlap or queued attempts");
    assert!(result.usage.token_count.is_none());
    assert!(result.usage.cost_amount.is_none());
    assert_eq!(result.usage.usage_provenance, "unknown");
    assert!(!result.verified_pass);
}


#[test]
fn native_usage_totals_dedupe_attempt_ids_and_never_treat_absent_receipts_as_zero() {
    let mut first = seat("same-id", 1, Some(9.0), SINCE + 1);
    first.council.as_mut().unwrap().started_at = SINCE + 3;
    first.updated_at = SINCE + 9;
    let mut duplicate = first.clone();
    duplicate.council.as_mut().unwrap().round = 2;
    let inspected = council::inspection(&team_with(on(9.0, 3, 2), vec![first, duplicate]), false).unwrap();
    assert_eq!(inspected.attempts.len(), 2);
    assert_eq!(inspected.usage.unique_attempts, 1);
    assert_eq!(inspected.usage.queue_measured_attempts, 1);
    assert_eq!(inspected.usage.cumulative_queue_wait_ms, Some(2));
    assert_eq!(inspected.usage.cumulative_observed_span_ms, Some(6));
    assert_eq!(inspected.usage.settled_review_window_ms, Some(6),
        "duplicate reviewer IDs must not extend the elapsed window");
    assert!(inspected.usage.token_count.is_none());
    assert!(inspected.usage.cost_amount.is_none());
}

#[test]
fn native_composed_usage_ignores_invalid_child_duration_samples() {
    let mut measured = seat("valid", 1, Some(9.0), SINCE + 1);
    measured.council.as_mut().unwrap().started_at = SINCE + 3;
    measured.updated_at = SINCE + 7;
    let mut attempts = council::inspection(&team_with(on(9.0, 3, 2), vec![measured]), false)
        .unwrap().attempts;
    let valid = attempts.remove(0);
    let mut invalid = valid.clone();
    invalid.worker_id = "invalid-child-leaf".into();
    invalid.round = 2;
    invalid.reviewer_source = "nested_child";
    invalid.queue_wait_ms = Some(-7);
    invalid.observed_span_ms = Some(-8);
    invalid.started_at = SINCE + 10;
    invalid.last_updated_at = SINCE + 11;

    let totals = council::composed_usage(&[valid.clone(), invalid.clone()], &[], &[]);
    assert_eq!(totals.unique_attempts, 2);
    assert_eq!(totals.queue_measured_attempts, 1);
    assert_eq!(totals.span_measured_attempts, 1);
    assert_eq!(totals.cumulative_queue_wait_ms, Some(2));
    assert_eq!(totals.cumulative_observed_span_ms, Some(4));
    assert_eq!(totals.settled_review_window_ms, Some(4),
        "invalid child timestamps must not extend the settled native review window");
    assert!(totals.token_count.is_none() && totals.cost_amount.is_none());

    let by_source = council::composed_usage_by_round_source(
        &[valid, invalid.clone()], &[], &[]);
    assert_eq!(by_source.len(), 2);
    assert_eq!(by_source[0].reviewer_source, "automatic");
    assert_eq!(by_source[1].reviewer_source, "nested_child");
    assert_eq!(by_source[1].usage.unique_attempts, 1);
    assert_eq!(by_source[1].usage.queue_measured_attempts, 0);
    assert_eq!(by_source[1].usage.span_measured_attempts, 0);
    assert_eq!(by_source[1].usage.cumulative_queue_wait_ms, None);
    assert_eq!(by_source[1].usage.cumulative_observed_span_ms, None);
    assert_eq!(by_source[1].usage.settled_review_window_ms, None);

    let unmeasured = council::composed_usage(&[invalid], &[], &[]);
    assert_eq!(unmeasured.unique_attempts, 1);
    assert_eq!(unmeasured.cumulative_queue_wait_ms, None);
    assert_eq!(unmeasured.cumulative_observed_span_ms, None);
    assert_eq!(unmeasured.settled_review_window_ms, None);
}

/// Malformed or replayed inspection rows cannot create anonymous reviewer
/// usage. Actual zero-duration native observations must remain measurable.
#[test]
fn native_composed_usage_requires_a_seated_nonblank_reviewer_identity() {
    let mut reviewer = seat("counted", 1, Some(9.5), SINCE + 1);
    reviewer.council.as_mut().unwrap().started_at = SINCE + 2;
    reviewer.updated_at = SINCE + 4;
    let mut attempts = council::inspection(
        &team_with(on(9.0, 3, 2), vec![reviewer]), false,
    ).unwrap().attempts;
    let valid = attempts.remove(0);
    let mut missing_identity = valid.clone();
    missing_identity.worker_id = " ".into();
    missing_identity.reviewer_source = "nested_child";
    missing_identity.queue_wait_ms = Some(700);
    missing_identity.observed_span_ms = Some(800);
    let mut missing_seat = valid.clone();
    missing_seat.worker_id = "not-a-council-seat".into();
    missing_seat.round = 0;
    missing_seat.reviewer_source = "nested_child";
    missing_seat.queue_wait_ms = Some(900);
    missing_seat.observed_span_ms = Some(1000);
    let mut measured_zero = valid.clone();
    measured_zero.worker_id = "zero-duration-leaf".into();
    measured_zero.round = 2;
    measured_zero.reviewer_source = "nested_child";
    measured_zero.created_at = SINCE + 3;
    measured_zero.started_at = SINCE + 3;
    measured_zero.last_updated_at = SINCE + 3;
    measured_zero.queue_wait_ms = Some(0);
    measured_zero.observed_span_ms = Some(0);

    let attempts = [valid, missing_identity, missing_seat, measured_zero];
    let totals = council::composed_usage(&attempts, &[], &[]);
    assert_eq!(totals.unique_attempts, 2);
    assert_eq!(totals.queue_measured_attempts, 2);
    assert_eq!(totals.span_measured_attempts, 2);
    assert_eq!(totals.cumulative_queue_wait_ms, Some(1));
    assert_eq!(totals.cumulative_observed_span_ms, Some(2));
    assert_eq!(totals.settled_review_window_ms, Some(2));
    assert!(totals.token_count.is_none() && totals.cost_amount.is_none());

    let groups = council::composed_usage_by_round_source(&attempts, &[], &[]);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].round, 1);
    assert_eq!(groups[0].reviewer_source, "automatic");
    assert_eq!(groups[0].usage.unique_attempts, 1);
    assert_eq!(groups[1].round, 2);
    assert_eq!(groups[1].reviewer_source, "nested_child");
    assert_eq!(groups[1].usage.unique_attempts, 1);
    assert_eq!(groups[1].usage.cumulative_queue_wait_ms, Some(0));
    assert_eq!(groups[1].usage.cumulative_observed_span_ms, Some(0));
    assert_eq!(groups.iter().map(|group| group.usage.unique_attempts).sum::<usize>(),
        totals.unique_attempts, "source groups cannot mint unnamed reviewer attempts");
}

/// A positive reported duration is not a native measurement unless it agrees
/// with the stored timestamps and the reviewer has actually settled.
#[test]
fn native_composed_usage_rejects_inconsistent_positive_timing_claims() {
    let mut worker = seat("verified-timing", 1, Some(9.5), SINCE + 1);
    worker.council.as_mut().unwrap().started_at = SINCE + 4;
    worker.updated_at = SINCE + 9;
    let inspected = council::inspection(
        &team_with(on(9.0, 3, 2), vec![worker]), false,
    ).unwrap();
    let measured = inspected.attempts[0].clone();
    assert_eq!(measured.queue_wait_ms, Some(3));
    assert_eq!(measured.observed_span_ms, Some(5));

    let mut forged = measured.clone();
    forged.worker_id = "inflated-child-time".into();
    forged.round = 2;
    forged.reviewer_source = "nested_child";
    forged.queue_wait_ms = Some(800);
    forged.observed_span_ms = Some(900);
    let mut premature = measured.clone();
    premature.worker_id = "not-settled".into();
    premature.round = 2;
    premature.status = "running".into();

    let attempts = [measured, forged, premature];
    let totals = council::composed_usage(&attempts, &[], &[]);
    assert_eq!(totals.unique_attempts, 3);
    assert_eq!(totals.queue_measured_attempts, 2);
    assert_eq!(totals.span_measured_attempts, 1);
    assert_eq!(totals.cumulative_queue_wait_ms, Some(6));
    assert_eq!(totals.cumulative_observed_span_ms, Some(5));
    assert_eq!(totals.settled_review_window_ms, Some(5));
    assert!(totals.cost_amount.is_none() && totals.token_count.is_none());

    let groups = council::composed_usage_by_round_source(&attempts, &[], &[]);
    let child = groups.iter().find(|group| group.reviewer_source == "nested_child").unwrap();
    assert_eq!(child.usage.queue_measured_attempts, 0);
    assert_eq!(child.usage.span_measured_attempts, 0);
    assert_eq!(child.usage.cumulative_queue_wait_ms, None);
    assert_eq!(child.usage.cumulative_observed_span_ms, None);
}

#[test]
fn native_root_usage_breakdown_counts_each_attempt_once_across_rounds() {
    let mut first = seat("same-id", 1, Some(9.2), SINCE + 1);
    first.council.as_mut().unwrap().started_at = SINCE + 3;
    first.updated_at = SINCE + 9;
    let mut duplicate = first.clone();
    duplicate.council.as_mut().unwrap().round = 2;
    let mut second = seat("second", 2, Some(8.0), SINCE + 10);
    second.council.as_mut().unwrap().started_at = SINCE + 12;
    second.updated_at = SINCE + 19;
    let mut queued = seat("queued", 2, None, SINCE + 15);
    queued.council.as_mut().unwrap().started_at = 0;
    queued.status = "queued".into();

    let inspected = council::inspection(
        &team_with(on(9.0, 3, 2), vec![first, duplicate, second, queued]), false,
    ).unwrap();
    assert_eq!(inspected.usage.unique_attempts, 3);
    assert_eq!(inspected.usage_by_round_source.len(), 2);
    assert_eq!(inspected.usage_by_round_source[0].round, 1);
    assert_eq!(inspected.usage_by_round_source[0].usage.unique_attempts, 1);
    assert_eq!(inspected.usage_by_round_source[1].round, 2);
    assert_eq!(inspected.usage_by_round_source[1].usage.unique_attempts, 2);
    assert_eq!(inspected.usage_by_round_source.iter()
        .map(|group| group.usage.unique_attempts).sum::<usize>(), inspected.usage.unique_attempts);
    assert_eq!(inspected.usage.cumulative_queue_wait_ms, Some(4));
    assert_eq!(inspected.usage.cumulative_observed_span_ms, Some(13));
    assert_eq!(inspected.usage.settled_review_window_ms, Some(16),
        "the observed window includes gaps between settled review rounds");
    assert_eq!(inspected.usage_by_round_source[0].usage.settled_review_window_ms, Some(6));
    assert_eq!(inspected.usage_by_round_source[1].usage.settled_review_window_ms, Some(7));
    assert_eq!(inspected.usage_by_round_source[1].usage.span_measured_attempts, 1);
    for group in &inspected.usage_by_round_source {
        assert_eq!(group.reviewer_source, "automatic");
        assert!(group.usage.token_count.is_none());
        assert!(group.usage.cost_amount.is_none());
    }
    let json = serde_json::to_value(&inspected).unwrap();
    assert_eq!(json["usageByRoundSource"][0]["usage"]["usageProvenance"], "unknown");
    assert!(!inspected.verified_pass);
}

#[test]
fn native_completed_council_projection_requires_a_verified_terminal_pass() {
    let mut team = team_with(on(9.0, 3, 2), vec![
        seat("reviewer-a", 1, Some(9.8), SINCE + 1),
        seat("reviewer-b", 1, Some(9.4), SINCE + 2),
    ]);
    assert_eq!(council::status(&team).unwrap().state, "passed");
    assert!(council::inspection(&team, true).unwrap().verified_completion.is_none());

    team.status = "completed".into();
    assert!(council::inspection(&team, false).unwrap().verified_completion.is_none());
    let inspected = council::inspection(&team, true).unwrap();
    assert!(inspected.verified_pass);
    assert_eq!(inspected.session_id, team.session_id);
    assert_eq!(serde_json::to_value(&inspected).unwrap()["sessionId"], team.session_id);
    let completed = inspected.verified_completion.unwrap();
    assert_eq!(completed.session_id, team.session_id);
    assert_eq!(completed.cycle_id, format!("{}:{}", team.session_id, SINCE));
    assert_eq!(completed.team_revision, team.revision);
    assert_eq!(completed.round, 1);
    assert_eq!(completed.lowest, 9.4);

    team.council_accepted = Some(SINCE);
    assert_eq!(council::status(&team).unwrap().state, "accepted");
    assert!(council::inspection(&team, true).unwrap().verified_completion.is_none());
    team.council_accepted = None;
    team.workers[1].council.as_mut().unwrap().score = Some(7.0);
    assert_eq!(council::status(&team).unwrap().state, "fixing");
    assert!(council::inspection(&team, true).unwrap().verified_completion.is_none());
}
#[test]
fn council_inspector_never_uses_live_checkpoint_time_as_completed_latency() {
    let mut running = seat("live", 1, None, SINCE + 1);
    running.status = "running".into();
    running.council.as_mut().unwrap().started_at = SINCE + 2;
    running.updated_at = SINCE + 20; // A heartbeat, not terminal completion.
    let team = team_with(on(9.0, 3, 2), vec![running]);
    let result = council::inspection(&team, false).unwrap();
    assert_eq!(result.attempts[0].queue_wait_ms, Some(1));
    assert_eq!(result.attempts[0].observed_span_ms, None);
    assert!(result.attempts[0].token_count.is_none());
}
#[test]
fn council_inspection_never_converts_missing_scores_or_human_acceptance_to_pass() {
    let mut team = team_with(on(9.0, 3, 2), vec![
        seat("first", 1, Some(10.0), SINCE + 1),
        seat("unfinished", 1, None, SINCE + 2),
    ]);
    assert!(!council::inspection(&team, true).unwrap().verified_pass);
    team.council_accepted = Some(team.council_since);
    let accepted = council::inspection(&team, true).unwrap();
    assert_eq!(accepted.status.state, "accepted");
    assert!(!accepted.verified_pass);
}
#[test]
fn trusted_native_cycle_inspection_fails_closed_for_stale_or_wrong_scope() {
    let (state, sid) = council_state(on(9.0, 3, 0));
    let store = state.store.lock().unwrap();
    let current = council_inspection_state(&store, &sid).unwrap().unwrap();
    let cycle = format!("{}:{}", sid, current.cycle_started_at);
    let matched = council_inspection_scoped_state(&store, &sid, &cycle, current.team_revision).unwrap();
    assert_eq!(matched.cycle_started_at, current.cycle_started_at);
    assert!(council_inspection_select_state(&store, &sid, None, None).unwrap().is_some());
    assert!(council_inspection_select_state(&store, &sid, Some(&cycle), Some(current.team_revision)).unwrap().is_some());
    assert!(council_inspection_select_state(&store, &sid, Some(&cycle), None).unwrap_err().contains("must be supplied together"));
    assert!(council_inspection_select_state(&store, &sid, None, Some(current.team_revision)).unwrap_err().contains("must be supplied together"));
    assert!(!matched.verified_pass);
    assert!(council_inspection_scoped_state(&store, &sid, "foreign:cycle", current.team_revision)
        .unwrap_err().contains("council_inspection_stale"));
    assert!(council_inspection_scoped_state(&store, &sid, &cycle, current.team_revision + 1)
        .unwrap_err().contains("council_inspection_stale"));
    assert!(council_inspection_scoped_state(&store, "missing-task", &cycle, current.team_revision)
        .unwrap_err().contains("council_inspection_denied"));
}
#[test]
fn native_council_inspection_reuses_the_existing_task_state() {
    let (state, sid) = council_state(on(9.0, 3, 0));
    let store = state.store.lock().unwrap();
    let inspected = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert_eq!(inspected.status.state, "waiting");
    assert!(!inspected.verified_pass);
    assert!(inspected.attempts.is_empty());
}



#[test]
fn post_acceptance_github_action_requires_one_exact_repository_and_user_grant() {
    let mut config = CouncilConfig {
        post_acceptance_issue: Some(council::PostAcceptanceIssue {
            authorization_id: "local-user-approval".into(),
            repository: "owner/repo-name".into(),
        }),
        ..Default::default()
    };
    assert!(config.validate().is_ok());
    config.post_acceptance_issue.as_mut().unwrap().repository = "owner/../other".into();
    assert!(config.validate().unwrap_err().contains("owner/name"));
    config.post_acceptance_issue.as_mut().unwrap().repository = "owner/repo-name".into();
    config.post_acceptance_issue.as_mut().unwrap().authorization_id.clear();
    assert!(config.validate().unwrap_err().contains("user-authorized"));
}


#[test]
fn user_and_hybrid_criteria_are_versioned_and_reject_invalid_anchors() {
    let legacy = on(9.0, 10, 0);
    assert_eq!(serde_json::to_value(&legacy).unwrap(),
        json!({"target":9.0,"maxRounds":10,"reviewers":0}));
    let mut config: CouncilConfig = serde_json::from_value(json!({
        "target": 9.0, "criteriaSource": "hybrid",
        "criteria": [
            {"id":"security","lens":"Security","target":9.8},
            {"id":"quality","lens":"Quality","target":9.5}
        ]
    })).unwrap();
    assert_eq!(config.criteria_source, council::CouncilCriteriaSource::Hybrid);
    assert_eq!(config.criteria.len(), 2);
    assert!(config.criteria.iter().all(|criterion| criterion.required));
    assert!(config.validate().is_ok());
    let encoded = serde_json::to_value(&config).unwrap();
    assert_eq!(encoded["criteriaSource"], "hybrid");
    assert_eq!(encoded["criteria"][0]["id"], "security");
    config.criteria[1].lens = " security ".into();
    assert!(config.validate().unwrap_err().contains("distinct"));
    config.criteria[1].lens = "Quality".into();
    config.criteria[1].id = "security".into();
    assert!(config.validate().unwrap_err().contains("unique"));
    config.criteria[1].id = "quality".into();
    config.criteria[1].target = 11.0;
    assert!(config.validate().unwrap_err().contains("between 1 and 10"));
    config.criteria[1].target = 9.5;
    config.criteria[1].required = false;
    config.criteria[1].evidence_required = true;
    assert!(config.validate().unwrap_err().contains("required evidence"),
        "a mandatory native evidence gate cannot be hidden in an optional criterion");
    config.criteria[1].evidence_required = false;
    assert!(config.validate().is_ok(), "optional criteria without mandatory evidence remain valid");
    config.criteria_source = council::CouncilCriteriaSource::Architect;
    assert!(config.validate().unwrap_err().contains("criteria source"));
}

#[test]
fn required_native_criterion_lens_and_target_are_not_averaged_away() {
    let mut config = on(9.0, 3, 2);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = vec![council::CouncilCriterion {
        id: "security".into(), lens: "Security".into(),
        required: true, target: 9.8, evidence_required: false, native_evidence: None,
    }];
    assert!(config.validate().is_ok());
    let mut reviewers = vec![
        seat("reviewer-a", 1, Some(9.9), SINCE + 1),
        seat("reviewer-b", 1, Some(10.0), SINCE + 2),
    ];
    reviewers[0].council.as_mut().unwrap().lens = "Security".into();
    reviewers[1].council.as_mut().unwrap().lens = "Security".into();
    let team = team_with(config.clone(), reviewers);
    assert!(council::complete(&team, &config, 1));
    assert_eq!(council::status(&team).unwrap().state, "passed");
    let mut low = team.clone();
    low.workers[0].council.as_mut().unwrap().score = Some(9.5);
    assert_eq!(council::status(&low).unwrap().state, "fixing");
    assert!(finish_refusal(&low).unwrap().contains("criterion security"));
    let mut missing = team.clone();
    for worker in &mut missing.workers {
        worker.council.as_mut().unwrap().lens = "Unlisted".into();
    }
    assert!(!council::complete(&missing, &config, 1));
    assert_ne!(council::status(&missing).unwrap().state, "passed");
    assert!(finish_refusal(&missing).unwrap().contains("Required criteria"));
    assert!(council::seat_for(&team, Some("Unlisted"), None).unwrap_err().contains("User-defined"));
    let mut evidence = team.clone();
    evidence.config.council.as_mut().unwrap().criteria[0].evidence_required = true;
    assert_eq!(council::status(&evidence).unwrap().state, "fixing");
    assert!(finish_refusal(&evidence).unwrap().contains("native evidence"));
}

#[test]
fn native_criterion_inspector_never_converts_scored_reports_to_required_evidence() {
    let mut config = on(9.0, 3, 2);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = vec![council::CouncilCriterion {
        id: "security".into(), lens: "Security".into(),
        required: true, target: 9.8, evidence_required: true, native_evidence: None,
    }];
    let mut workers = vec![
        seat("reviewer-a", 1, Some(9.9), SINCE + 1),
        seat("reviewer-b", 1, Some(10.0), SINCE + 2),
    ];
    for worker in &mut workers {
        worker.council.as_mut().unwrap().lens = "Security".into();
    }
    let mut team = team_with(config, workers);
    let observed = council::inspection(&team, false).unwrap();
    assert_eq!(observed.criterion_observations.len(), 1);
    let criterion = &observed.criterion_observations[0];
    assert_eq!(criterion.state, "native_evidence_unverified");
    assert_eq!(criterion.root_scored_seats, 2);
    assert_eq!(criterion.lowest_root_score, Some(9.9));
    assert!(!observed.verified_pass);
    assert_ne!(council::status(&team).unwrap().state, "passed");

    team.workers[0].council.as_mut().unwrap().score = Some(8.0);
    let below = council::inspection(&team, false).unwrap();
    assert_eq!(below.criterion_observations[0].state, "below_target");
    assert_eq!(below.criterion_observations[0].lowest_root_score, Some(8.0));
    team.workers[0].council.as_mut().unwrap().lens = "Not Security".into();
    team.workers[1].council.as_mut().unwrap().lens = "Not Security".into();
    let missing = council::inspection(&team, false).unwrap();
    assert_eq!(missing.criterion_observations[0].state, "missing_root_score");
    assert_eq!(missing.criterion_observations[0].root_scored_seats, 0);
}

#[test]
fn native_round_and_criterion_observations_reject_invalid_persisted_scores() {
    for criteria_source in [
        council::CouncilCriteriaSource::Architect,
        council::CouncilCriteriaSource::User,
        council::CouncilCriteriaSource::Hybrid,
    ] {
        let mut config = on(9.0, 3, 2);
        config.criteria_source = criteria_source;
        if criteria_source != council::CouncilCriteriaSource::Architect {
            config.criteria = vec![council::CouncilCriterion {
                id: "security".into(), lens: "Security".into(), required: true,
                target: 9.8, evidence_required: false, native_evidence: None,
            }];
        }
        let mut reviewers = vec![
            seat("reviewer-a", 1, Some(9.9), SINCE + 1),
            seat("reviewer-b", 1, Some(10.0), SINCE + 2),
        ];
        for worker in &mut reviewers {
            worker.council.as_mut().unwrap().lens = "Security".into();
        }
        let mut team = team_with(config.clone(), reviewers);
        assert!(council::complete(&team, &config, 1));
        for invalid in [10.1, -0.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            team.workers[1].council.as_mut().unwrap().score = Some(invalid);
            assert!(!council::complete(&team, &config, 1), "invalid score {invalid}");
            assert_ne!(council::status(&team).unwrap().state, "passed");
            if criteria_source != council::CouncilCriteriaSource::Architect {
                assert!(!council::root_wave_evidence_satisfied(&team, &config, 1));
                let inspected = council::inspection(&team, false).unwrap();
                let criterion = &inspected.criterion_observations[0];
                assert_eq!(criterion.state, "invalid_root_score");
                assert_eq!(criterion.root_scored_seats, 1);
                assert_eq!(criterion.lowest_root_score, Some(9.9));
            }
        }
        team.workers[1].council.as_mut().unwrap().score = Some(0.0);
        assert!(council::complete(&team, &config, 1), "zero is a valid failing score");
        assert_ne!(council::status(&team).unwrap().state, "passed");
        team.workers[1].council.as_mut().unwrap().score = Some(10.0);
        assert!(council::complete(&team, &config, 1));
        assert_eq!(council::status(&team).unwrap().state, "passed");
    }
}

#[test]
fn criterion_failures_cannot_complete_by_exhausting_round_limit() {
    let mut config = on(9.0, 1, 2);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = vec![council::CouncilCriterion {
        id: "security".into(), lens: "Security".into(),
        required: true, target: 9.8, evidence_required: false, native_evidence: None,
    }];
    let mut reviewers = vec![
        seat("reviewer-a", 1, Some(9.6), SINCE + 1),
        seat("reviewer-b", 1, Some(10.0), SINCE + 2),
    ];
    for worker in &mut reviewers {
        worker.council.as_mut().unwrap().lens = "Security".into();
    }
    let team = team_with(config, reviewers);
    assert_eq!(council::status(&team).unwrap().state, "limit");
    assert!(finish_refusal(&team).unwrap().contains("round limit"));
}

#[test]
fn user_defined_criteria_reject_unreviewable_rosters() {
    let mut config = on(9.0, 3, 2);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = (0..3).map(|i| council::CouncilCriterion {
        id: format!("criterion-{i}"), lens: format!("Criterion {i}"),
        required: true, target: 9.0, evidence_required: false, native_evidence: None,
    }).collect();
    assert!(config.validate().unwrap_err().contains("available reviewer seats"));
    config.criteria.truncate(1);
    assert!(config.validate().is_ok());
    config.criteria[0].required = false;
    assert!(config.validate().unwrap_err().contains("required criterion"));
}

#[test]
fn automatic_council_reserves_real_native_seats_for_every_required_criterion() {
    let mut config = on(9.0, 3, 0);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = (0..3).map(|i| council::CouncilCriterion {
        id: format!("required-{i}"), lens: format!("Requirement {i}"),
        required: true, target: 9.4, evidence_required: false, native_evidence: None,
    }).collect();
    assert_eq!(config.needed(), 3);
    assert!(config.validate().is_ok());

    let mut reviewers = (0..3).map(|i| {
        let mut reviewer = seat(&format!("native-{i}"), 1, Some(9.7), SINCE + i as i64 + 1);
        reviewer.council.as_mut().unwrap().lens = format!("Requirement {i}");
        reviewer
    }).collect::<Vec<_>>();
    let incomplete = team_with(config.clone(), reviewers[..2].to_vec());
    assert!(!council::complete(&incomplete, &config, 1));
    assert_ne!(council::status(&incomplete).unwrap().state, "passed");

    let complete = team_with(config.clone(), std::mem::take(&mut reviewers));
    assert!(council::complete(&complete, &config, 1));
    assert_eq!(council::status(&complete).unwrap().state, "passed");
    assert!(council::lead_rules(&complete, false).contains("at least 3"));

    // A fixed two-reviewer user request cannot be silently enlarged.
    config.reviewers = 2;
    assert!(config.validate().unwrap_err().contains("available reviewer seats"));
    // Legacy automatic Council without user anchors still uses two seats.
    assert_eq!(on(9.0, 3, 0).needed(), 2);
}

#[test]
fn native_hybrid_dispatch_reserves_required_criteria_before_optional_or_duplicate_lenses() {
    let mut config = on(9.0, 3, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    config.criteria_source = council::CouncilCriteriaSource::Hybrid;
    config.criteria = ["Security", "Quality"].into_iter().map(|lens| council::CouncilCriterion {
        id: lens.to_lowercase(), lens: lens.into(),
        required: true, target: 9.0, evidence_required: false, native_evidence: None,
    }).collect();
    let (state, sid) = council_state(config);
    for second in ["Optional architecture", " SECURITY "] {
        let denied = call(&state, &sid, "pandacode_dispatch_workers", json!({
            "assignments": [
                reviewer_assignment("security", "Security"),
                reviewer_assignment("other", second)
            ]
        })).unwrap_err();
        assert!(denied.contains("reserve seats for required criteria"), "{denied}");
        assert!(saved(&state, &sid).workers.is_empty(), "denied batch must roll back all reviewer admissions");
        let store = state.store.lock().unwrap();
        let count: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_workers WHERE parent_session_id=?1",
            [&sid], |row| row.get(0),
        ).unwrap();
        assert_eq!(count, 0, "rejected batch must not retain native worker ownership");
    }
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [
            reviewer_assignment("security", "Security"),
            reviewer_assignment("other", "Quality")
        ]
    })).unwrap();
    assert_ne!(council::status(&saved(&state, &sid)).unwrap().state, "passed");
    for _ in 0..2 {
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (run, _) = claim(&state, action);
        assert!(run.config.reviewer_boundary);
        finish(&state, &run, "Independent native review.\nCouncil score: 9.7/10", true);
    }
    let completed = saved(&state, &sid);
    assert_eq!(completed.workers.len(), 2);
    assert_eq!(council::status(&completed).unwrap().state, "passed");
    assert!(finish_refusal(&completed).is_none());
}

#[test]
fn flat_council_reserves_required_lenses_across_modes_and_strategies() {
    use council::CouncilExecutionStrategy::{Parallel, Escalated, TwoPhase};
    for strategy in [Parallel, Escalated, TwoPhase] {
        for mode in ["m1", "m2", "m3"] {
            let mut config = on(9.0, 3, if mode == "m1" { 2 } else { 0 });
            config.strategy = strategy;
            config.criteria_source = council::CouncilCriteriaSource::Hybrid;
            config.criteria = ["Security", "Quality"].into_iter().map(|lens| council::CouncilCriterion {
                id: lens.to_lowercase(), lens: lens.into(),
                required: true, target: 9.0, evidence_required: false, native_evidence: None,
            }).collect();
            if mode == "m2" { config.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()]; }
            if mode == "m3" {
                config.reviewer_bot_ids = vec!["bot-a".into()];
                config.automatic_reviewers = 1;
            }
            assert_eq!(config.mode(), mode);
            config.validate().unwrap();
            let team = team_with(config.clone(), Vec::new());
            assert!(council::seat_for(&team, Some("Optional"), None).unwrap_err()
                .contains("reserve seats for required criteria"), "{mode}");
            assert!(council::seat_for(&team, Some(" security "), None).is_ok(), "{mode}");
            config.criteria[1].required = false;
            let spare = team_with(config, Vec::new());
            assert!(council::seat_for(&spare, Some("Optional"), None).is_ok(), "{mode}");
        }
    }
}

#[test]
fn optional_reviewer_skills_only_apply_to_explicit_unique_bot_assignments() {
    let mut council = on(9.0, 10, 0);
    council.optional_skill_ids = vec!["optional".into()];
    assert!(council.validate().unwrap_err().contains("selected bots"));
    council.reviewer_bot_ids = vec!["reviewer-one".into(), "reviewer-two".into()];
    assert!(council.validate().is_ok());
    council.optional_skill_ids.push("optional".into());
    assert!(council.validate().unwrap_err().contains("unique"));
    council.optional_skill_ids = vec!["../escaped".into()];
    assert!(council.validate().unwrap_err().contains("valid IDs"));
}


#[test]
fn mandatory_skill_check_without_native_evidence_cannot_pass_on_scores_alone() {
    let config = on(9.0, 10, 2);
    let mut team = team_with(config, vec![
        seat("reviewer-a", 1, Some(9.8), SINCE + 1),
        seat("reviewer-b", 1, Some(9.7), SINCE + 2),
    ]);
    assert_eq!(council::status(&team).unwrap().state, "passed",
        "ordinary Council without skill obligations keeps its native score gate");

    let worker = &team.workers[0];
    let mut binding = reviewer_security::ReviewerBinding::native(
        &team, &worker.id, worker.created_at, &worker.provider, &worker.model,
        worker.council.as_ref().unwrap(),
    );
    binding.snapshot.skills = Some(crate::skills::reviewer::ReviewerSkills {
        pins: vec![crate::skills::reviewer::SkillPin {
            id: "required-check".into(),
            source_kind: "folder".into(),
            source_location: "local".into(),
            source_ref: None,
            source_commit: None,
            content_sha256: "a".repeat(64),
            file_sha256: Default::default(),
            dependencies: vec![],
            required_for_acceptance: true,
            check_required: true,
            delivery_mode: "bounded_prompt".into(),
            staged_path: None,
            imported: true,
            bot_assigned: true,
            eligible: true,
            supplied: true,
            invoked: false,
            check_executed: false,
            evidence_verified: false,
        }],
        prompt: String::new(),
        skipped: vec![],
    });
    team.workers[0].reviewer_binding = Some(binding);

    assert_eq!(council::status(&team).unwrap().state, "fixing",
        "an unverified mandatory check must never create an automatic passed verdict");
    assert!(finish_refusal(&team).unwrap().contains("reviewer_skill_evidence_unverified"));
    assert_eq!(review(&team).unwrap()["passed"].as_bool(), Some(false));

    // A mandatory methodology skill need not imply a required executable check.
    team.workers[0].reviewer_binding.as_mut().unwrap().snapshot.skills.as_mut().unwrap()
        .pins[0].check_required = false;
    assert_eq!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).is_none());
}

#[test]
fn native_skill_tools_observe_retrieval_and_integrity_without_model_self_reports() {
    let (state, sid) = state_fixture();
    let mut team = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    team.config.council = Some(on(9.0, 10, 2));
    team.council_since = SINCE;
    let mut reviewer = seat("native-seat", 1, Some(9.8), SINCE + 1);
    reviewer.status = "running".into();
    // Host evidence requires a real task-owned native reviewer session, not
    // only a synthetic ID in the mutable worker snapshot.
    let native_reviewer_session = {
        let store = state.store.lock().unwrap();
        let root = store.session(&sid).unwrap();
        let session = store.create_session(&root.project_id, &reviewer.provider, &reviewer.model, &root.mode).unwrap();
        store.db.execute(
            "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,?2,?3)",
            rusqlite::params![&sid, "native-seat", &session.id],
        ).unwrap();
        session
    };
    reviewer.session_id = native_reviewer_session.id.clone();
    let mut binding = reviewer_security::ReviewerBinding::native(
        &team, &reviewer.id, reviewer.created_at, &reviewer.provider,
        &reviewer.model, reviewer.council.as_ref().unwrap(),
    );
    binding.snapshot.skills = Some(crate::skills::reviewer::ReviewerSkills {
        pins: vec![crate::skills::reviewer::SkillPin {
            id: "native-check".into(), source_kind: "folder".into(),
            source_location: "test".into(), source_ref: None, source_commit: None,
            content_sha256: "b".repeat(64), file_sha256: Default::default(),
            dependencies: vec![], required_for_acceptance: true, check_required: true,
            delivery_mode: "bounded_prompt".into(), staged_path: None,
            imported: true, bot_assigned: true, eligible: true, supplied: true,
            invoked: false, check_executed: false, evidence_verified: false,
        }],
        prompt: "Frozen reviewer skill methodology.".into(), skipped: vec![],
    });
    {
        let store = state.store.lock().unwrap();
        reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
    }
    reviewer.reviewer_binding = Some(binding);
    team.workers.push(reviewer);
    team.workers.push(seat("peer", 1, Some(9.7), SINCE + 2));
    {
        let store = state.store.lock().unwrap();
        save(&store, &mut team).unwrap();
    }
    let generation = team.generation;
    let actor = coordination::Actor::Worker { id: "native-seat".into(), attempt: 1 };
    let args = || json!({"skillId": "native-check"});
    // An accepted cycle no longer authorizes even an otherwise valid retained
    // native skill host. Acceptance must not be a window to mint new evidence.
    {
        let store = state.store.lock().unwrap();
        let mut accepted = load(&store, &sid).unwrap().unwrap();
        accepted.council_accepted = Some(accepted.council_since);
        save(&store, &mut accepted).unwrap();
    }
    let accepted_snapshot = serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap();
    for tool in ["pandacode_reviewer_skill_open", "pandacode_reviewer_skill_verify"] {
        let denied = reviewer_skill_evidence::dispatch_state(
            &state, &sid, generation, &actor, tool, args(),
        ).unwrap_err();
        assert!(denied.contains("Council is no longer active"), "{denied}");
        assert_eq!(serde_json::to_value(
            load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
        ).unwrap(), accepted_snapshot);
    }
    {
        let store = state.store.lock().unwrap();
        let mut restored = load(&store, &sid).unwrap().unwrap();
        restored.council_accepted = None;
        save(&store, &mut restored).unwrap();
    }
    assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &actor, "pandacode_reviewer_skill_verify", args()).unwrap_err().contains("first open"));
    assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &actor, "pandacode_reviewer_skill_open", json!({"skillId": "missing"}))
        .unwrap_err().contains("not supplied"));
    assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &actor, "pandacode_reviewer_skill_open", json!({"skillId": "native-check", "verified": true}))
        .unwrap_err().contains("invalid arguments"));
    assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &coordination::Actor::Architect, "pandacode_reviewer_skill_open", args()).is_err());
    // Provider/model drift must deny both tools before any frozen skill
    // content is returned or a first retrieval/check receipt can be minted.
    let before_first_read = serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap();
    for (provider, model) in [
        ("claude", native_reviewer_session.model.as_str()),
        (native_reviewer_session.provider.as_str(), "unissued-model"),
    ] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET provider=?2,model=?3 WHERE id=?1",
                rusqlite::params![&native_reviewer_session.id, provider, model],
            ).unwrap();
        }
        for tool in ["pandacode_reviewer_skill_open", "pandacode_reviewer_skill_verify"] {
            let denied = reviewer_skill_evidence::dispatch_state(
                &state, &sid, generation, &actor, tool, args(),
            ).unwrap_err();
            assert!(denied.contains("native reviewer session is no longer authorized"), "{denied}");
            assert_eq!(serde_json::to_value(
                load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
            ).unwrap(), before_first_read);
        }
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET provider=?2,model=?3 WHERE id=?1",
            rusqlite::params![&native_reviewer_session.id, &native_reviewer_session.provider,
                &native_reviewer_session.model],
        ).unwrap();
    }
    let (opened, _) = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &actor, "pandacode_reviewer_skill_open", args()).unwrap();
    assert!(opened["lowerTrustInstructions"].as_str().unwrap().contains("Frozen reviewer"));
    assert_eq!(opened["nativeRetrievalRecorded"], true);
    let (checked, _) = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &actor, "pandacode_reviewer_skill_verify", args()).unwrap();
    assert_eq!(checked["pinnedInputIntegrityVerified"], true);
    let (_, duplicate) = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &actor, "pandacode_reviewer_skill_verify", args()).unwrap();
    assert!(duplicate.is_none(), "duplicate native calls are idempotent");
    // Revoking the *native session* must block even a retained tool host whose
    // in-memory team snapshot still says running. Neither open nor verify may
    // create a new receipt or change the persisted Council.
    let original_root = state.store.lock().unwrap().session(&sid).unwrap();
    let before_revocation = serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap();
    for (status, stage, archived) in [
        ("interrupted", original_root.task_stage.as_str(), false),
        ("error", original_root.task_stage.as_str(), false),
        ("paused", original_root.task_stage.as_str(), false),
        ("stopped", original_root.task_stage.as_str(), false),
        ("completed", original_root.task_stage.as_str(), false),
        (original_root.status.as_str(), "completed", false),
        (original_root.status.as_str(), original_root.task_stage.as_str(), true),
    ] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET status=?2,task_stage=?3,archived=?4 WHERE id=?1",
                rusqlite::params![&sid, status, stage, archived],
            ).unwrap();
        }
        for tool in ["pandacode_reviewer_skill_open", "pandacode_reviewer_skill_verify"] {
            let denied = reviewer_skill_evidence::dispatch_state(
                &state, &sid, generation, &actor, tool, args(),
            ).unwrap_err();
            assert!(denied.contains("no longer authorized"),
                "{tool} must reject a revoked native root session: {denied}");
            assert_eq!(serde_json::to_value(
                load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
            ).unwrap(), before_revocation, "revoked host calls must not alter Council evidence");
        }
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2,task_stage=?3,archived=?4 WHERE id=?1",
            rusqlite::params![&sid, original_root.status, original_root.task_stage, original_root.archived],
        ).unwrap();
    }
    let before_leaf_revocation = serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap();
    for (status, stage, archived) in [
        ("interrupted", native_reviewer_session.task_stage.as_str(), false),
        ("error", native_reviewer_session.task_stage.as_str(), false),
        ("paused", native_reviewer_session.task_stage.as_str(), false),
        ("stopped", native_reviewer_session.task_stage.as_str(), false),
        ("completed", native_reviewer_session.task_stage.as_str(), false),
        (native_reviewer_session.status.as_str(), "completed", false),
        (native_reviewer_session.status.as_str(), native_reviewer_session.task_stage.as_str(), true),
    ] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET status=?2,task_stage=?3,archived=?4 WHERE id=?1",
                rusqlite::params![&native_reviewer_session.id, status, stage, archived],
            ).unwrap();
        }
        for tool in ["pandacode_reviewer_skill_open", "pandacode_reviewer_skill_verify"] {
            let denied = reviewer_skill_evidence::dispatch_state(
                &state, &sid, generation, &actor, tool, args(),
            ).unwrap_err();
            assert!(denied.contains("native reviewer session is no longer authorized"),
                "{tool} must reject revoked leaf authority: {denied}");
            assert_eq!(serde_json::to_value(
                load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
            ).unwrap(), before_leaf_revocation,
                "stale native leaf hosts must not modify task-bound evidence");
        }
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2,task_stage=?3,archived=?4 WHERE id=?1",
            rusqlite::params![&native_reviewer_session.id,
                native_reviewer_session.status, native_reviewer_session.task_stage,
                native_reviewer_session.archived],
        ).unwrap();
    }
    // A still-running native reviewer must also lose host evidence authority
    // if its task ownership, checkout, or permission mode is changed. These
    // are real persisted session mutations, not forged model-tool arguments.
    let before_scope_revocation = serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap();
    for tamper in ["owner", "mode", "checkout", "branch", "channel"] {
        {
            let store = state.store.lock().unwrap();
            match tamper {
                "owner" => {
                    store.db.execute(
                        "UPDATE architect_workers SET parent_session_id=?2 WHERE session_id=?1",
                        rusqlite::params![&native_reviewer_session.id, &native_reviewer_session.id],
                    ).unwrap();
                }
                "mode" => {
                    let changed = if original_root.mode == "plan" { "full" } else { "plan" };
                    store.db.execute(
                        "UPDATE sessions SET mode=?2 WHERE id=?1",
                        rusqlite::params![&native_reviewer_session.id, changed],
                    ).unwrap();
                }
                "checkout" => {
                    store.db.execute(
                        "UPDATE sessions SET worktree_path='foreign-checkout' WHERE id=?1",
                        [&native_reviewer_session.id],
                    ).unwrap();
                }
                "branch" => {
                    store.db.execute(
                        "UPDATE sessions SET worktree_branch='foreign-reviewer-branch' WHERE id=?1",
                        [&native_reviewer_session.id],
                    ).unwrap();
                }
                "channel" => {
                    store.db.execute(
                        "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                         VALUES('foreign-skill-owner','Foreign skill owner',?1,'codex','default','plan',?2,?2)",
                        rusqlite::params![&original_root.project_id, storage::now()],
                    ).unwrap();
                    attach_executor_delivery_without_council(&store, &native_reviewer_session.id, "foreign-skill-owner");
                }
                _ => unreachable!(),
            }
        }
        for tool in ["pandacode_reviewer_skill_open", "pandacode_reviewer_skill_verify"] {
            let denied = reviewer_skill_evidence::dispatch_state(
                &state, &sid, generation, &actor, tool, args(),
            ).unwrap_err();
            assert!(denied.contains("native reviewer session is no longer authorized"),
                "{tool} must reject a {tamper} scope change: {denied}");
            assert_eq!(serde_json::to_value(
                load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
            ).unwrap(), before_scope_revocation,
                "a revoked native reviewer scope must never mutate recorded evidence");
        }
        {
            let store = state.store.lock().unwrap();
            if tamper == "channel" {
                store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE id='executor-only-delivery'", []).unwrap();
            }
            store.db.execute(
                "UPDATE architect_workers SET parent_session_id=?2 WHERE session_id=?1",
                rusqlite::params![&native_reviewer_session.id, &sid],
            ).unwrap();
            store.db.execute(
                "UPDATE sessions SET mode=?2,worktree_path=?3,worktree_branch=?4 WHERE id=?1",
                rusqlite::params![&native_reviewer_session.id,
                    &native_reviewer_session.mode, &native_reviewer_session.worktree_path,
                    &native_reviewer_session.worktree_branch],
            ).unwrap();
        }
    }
    // A still-linked native seat that has become writable or recorded a
    // file effect cannot retrieve skills or issue further evidence.
    for violation in ["writable", "write_timestamp", "files"] {
        {
            let store = state.store.lock().unwrap();
            let mut changed = load(&store, &sid).unwrap().unwrap();
            match violation {
                "writable" => changed.workers[0].read_only = false,
                "write_timestamp" => changed.workers[0].wrote_at = SINCE + 10,
                "files" => changed.workers[0].files.push("unexpected.txt".into()),
                _ => unreachable!(),
            }
            save(&store, &mut changed).unwrap();
        }
        let snapshot = serde_json::to_value(
            load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
        ).unwrap();
        for tool in ["pandacode_reviewer_skill_open", "pandacode_reviewer_skill_verify"] {
            let denied = reviewer_skill_evidence::dispatch_state(
                &state, &sid, generation, &actor, tool, args(),
            ).unwrap_err();
            assert!(denied.contains("native reviewer session is no longer authorized"), "{denied}");
            assert_eq!(serde_json::to_value(
                load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
            ).unwrap(), snapshot);
        }
        {
            let store = state.store.lock().unwrap();
            let mut restored = load(&store, &sid).unwrap().unwrap();
            restored.workers[0].read_only = true;
            restored.workers[0].wrote_at = 0;
            restored.workers[0].files.clear();
            save(&store, &mut restored).unwrap();
        }
    }
    let (_, after_restore) = reviewer_skill_evidence::dispatch_state(
        &state, &sid, generation, &actor, "pandacode_reviewer_skill_verify", args(),
    ).unwrap();
    assert!(after_restore.is_none(), "restoring native authority keeps existing host proof idempotent");
    let mut persisted = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    persisted.workers[0].status = "completed".into();
    {
        let store = state.store.lock().unwrap();
        save(&store, &mut persisted).unwrap();
    }
    assert_eq!(council::status(&persisted).unwrap().state, "passed");
    let evidence = persisted.workers[0].reviewer_binding.as_ref().unwrap()
        .skill_evidence.get("native-check").unwrap();
    assert!(evidence.invoked && evidence.check_executed && evidence.evidence_verified);
    persisted.workers[0].reviewer_binding.as_mut().unwrap().skill_evidence
        .get_mut("native-check").unwrap().content_sha256 = "stale".into();
    assert_eq!(council::status(&persisted).unwrap().state, "fixing");

    // A revoked authority row cannot silently fall back to the old automatic
    // M1 grant after this same task opts into S2.
    let mut escalated = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    escalated.config.council.as_mut().unwrap().strategy =
        council::CouncilExecutionStrategy::Escalated;
    escalated.workers[0].status = "running".into();
    {
        let store = state.store.lock().unwrap();
        save(&store, &mut escalated).unwrap();
        store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1
             AND key=?2 AND kind='reviewer_authority'",
            rusqlite::params![&sid, "native-reviewer-authority:native-seat"],
        ).unwrap();
    }
    let denied = reviewer_skill_evidence::dispatch_state(
        &state, &sid, generation, &actor, "pandacode_reviewer_skill_verify", args(),
    ).unwrap_err();
    assert!(denied.contains("no recorded native authority"),
        "S2 must never fall back to a legacy grant: {denied}");
}


#[test]
fn criterion_pinned_input_integrity_requires_native_receipts_and_denies_replay() {
    let mut config = on(9.0, 3, 0);
    config.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];
    config.required_check_skill_ids = vec!["pinned-check".into()];
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = vec![council::CouncilCriterion {
        id: "pinned-check".into(), lens: "Pinned input integrity: pinned-check".into(),
        required: true, target: 9.5, evidence_required: true,
        native_evidence: Some(council::CouncilCriterionNativeEvidence {
            kind: "pinned_input_integrity".into(), skill_id: "pinned-check".into(),
            path: None, expected_sha256: None, expected_text: None,
        }),
    }];
    assert!(config.validate().is_ok());
    let encoded = serde_json::to_value(&config).unwrap();
    assert_eq!(encoded["criteria"][0]["nativeEvidence"]["kind"], "pinned_input_integrity");
    let mut unsupported = config.clone();
    unsupported.criteria[0].lens = "Security".into();
    assert!(unsupported.validate().unwrap_err().contains("exact lens"),
        "pinned input integrity cannot substitute for a security check");
    unsupported.criteria[0].lens = config.criteria[0].lens.clone();
    unsupported.criteria[0].native_evidence.as_mut().unwrap().kind = "project_tests".into();
    assert!(unsupported.validate().unwrap_err().contains("native criterion check is unsupported"),
        "an unimplemented host check cannot pass as pinned-input integrity");

    let mut workers = vec![
        seat("integrity-a", 1, Some(9.8), SINCE + 1),
        seat("integrity-b", 1, Some(9.9), SINCE + 2),
    ];
    for worker in &mut workers {
        worker.council.as_mut().unwrap().lens = config.criteria[0].lens.clone();
    }
    let mut team = team_with(config, workers);
    for index in 0..team.workers.len() {
        let worker = &team.workers[index];
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &worker.id, worker.created_at, &worker.provider, &worker.model,
            worker.council.as_ref().unwrap(),
        );
        binding.snapshot.skills = Some(crate::skills::reviewer::ReviewerSkills {
            pins: vec![crate::skills::reviewer::SkillPin {
                id: "pinned-check".into(), source_kind: "folder".into(),
                source_location: "test".into(), source_ref: None, source_commit: None,
                content_sha256: "f".repeat(64), file_sha256: Default::default(),
                dependencies: vec![], required_for_acceptance: true, check_required: true,
                delivery_mode: "bounded_prompt".into(), staged_path: None,
                imported: true, bot_assigned: true, eligible: true, supplied: true,
                invoked: false, check_executed: false, evidence_verified: false,
            }],
            prompt: String::new(), skipped: vec![],
        });
        team.workers[index].reviewer_binding = Some(binding);
    }
    assert_eq!(council::status(&team).unwrap().state, "fixing",
        "a score and a pinned skill without a host check cannot pass");
    assert_eq!(council::inspection(&team, false).unwrap()
        .criterion_observations[0].state, "native_evidence_unverified");
    for index in 0..team.workers.len() {
        let binding = team.workers[index].reviewer_binding.as_mut().unwrap();
        binding.skill_evidence.insert("pinned-check".into(),
            reviewer_skill_evidence::ObservedSkillEvidence {
                content_sha256: "f".repeat(64),
                artifact_revision: binding.artifact_revision.clone(),
                invoked: true, check_executed: true, evidence_verified: true,
                check_kind: Some("pinned_input_integrity".into()),
                criterion_receipt: None,
            });
    }
    assert_eq!(council::status(&team).unwrap().state, "fixing",
        "old skill checks without task-bound criterion receipts do not satisfy required evidence");
    for index in 0..team.workers.len() {
        let receipt = reviewer_skill_evidence::NativeCriterionEvidenceReceipt::from_host_check(
            &team, &team.workers[index], &team.config.council.as_ref().unwrap().criteria[0],
            "pinned-check", &"f".repeat(64),
        ).unwrap();
        team.workers[index].reviewer_binding.as_mut().unwrap().skill_evidence
            .get_mut("pinned-check").unwrap().criterion_receipt = Some(receipt);
    }
    let native_receipt = team.workers[0].reviewer_binding.as_ref().unwrap()
        .skill_evidence.get("pinned-check").unwrap()
        .criterion_receipt.as_ref().unwrap();
    assert_eq!(native_receipt.schema_version, 3);
    assert_eq!(native_receipt.objective_sha256,
        format!("{:x}", sha2::Sha256::digest(team.objective.as_bytes())));
    assert_eq!(native_receipt.criterion_policy_sha256,
        format!("{:x}", sha2::Sha256::digest(
            serde_json::to_vec(&team.config.council.as_ref().unwrap().criteria[0]).unwrap())));
    assert_eq!(native_receipt.council_policy_sha256,
        format!("{:x}", sha2::Sha256::digest(
            serde_json::to_vec(team.config.council.as_ref().unwrap()).unwrap())));
    assert_eq!(council::inspection(&team, false).unwrap()
        .criterion_observations[0].state, "pinned_input_integrity_verified");
    assert_eq!(council::status(&team).unwrap().state, "passed",
        "only the precisely named pinned-input criterion may use this native check");

    let mut stale = team.clone();
    stale.workers[1].reviewer_binding.as_mut().unwrap().skill_evidence
        .get_mut("pinned-check").unwrap().artifact_revision = "old-cycle".into();
    assert_eq!(council::status(&stale).unwrap().state, "fixing");
    let mut tainted = team.clone();
    tainted.workers[0].wrote_at = SINCE + 5;
    assert_eq!(council::status(&tainted).unwrap().state, "fixing");
    let mut changed_task = team.clone();
    changed_task.objective.push_str(" changed independently of the cycle");
    assert_eq!(council::status(&changed_task).unwrap().state, "fixing",
        "a host check from another task objective cannot authorize this required criterion");
    let mut changed_criterion_policy = team.clone();
    changed_criterion_policy.config.council.as_mut().unwrap().criteria[0].target = 9.0;
    assert_eq!(council::status(&changed_criterion_policy).unwrap().state, "fixing",
        "a prior host receipt cannot authorize a silently weakened required target");
    let mut changed_council_policy = team.clone();
    changed_council_policy.config.council.as_mut().unwrap().criteria_source =
        council::CouncilCriteriaSource::Hybrid;
    assert_eq!(council::status(&changed_council_policy).unwrap().state, "fixing",
        "a host receipt must bind to the entire frozen Council policy");
    let mut previous_schema = team.clone();
    let v2_receipt = previous_schema.workers[0].reviewer_binding.as_mut().unwrap()
        .skill_evidence.get_mut("pinned-check").unwrap()
        .criterion_receipt.as_mut().unwrap();
    let mut v2_json = serde_json::to_value(&*v2_receipt).unwrap();
    v2_json.as_object_mut().unwrap().remove("criterionPolicySha256");
    v2_json.as_object_mut().unwrap().remove("councilPolicySha256");
    v2_json["schemaVersion"] = serde_json::json!(2);
    *v2_receipt = serde_json::from_value(v2_json).unwrap();
    assert_eq!(council::status(&previous_schema).unwrap().state, "fixing",
        "v2 receipts remain readable but cannot bypass frozen policy validation");
    let mut old_version = team.clone();
    let legacy_record = old_version.workers[0].reviewer_binding.as_mut().unwrap()
        .skill_evidence.get_mut("pinned-check").unwrap()
        .criterion_receipt.as_mut().unwrap();
    let mut old_json = serde_json::to_value(&*legacy_record).unwrap();
    old_json.as_object_mut().unwrap().remove("objectiveSha256");
    old_json["schemaVersion"] = serde_json::json!(1);
    *legacy_record = serde_json::from_value(old_json).unwrap();
    assert_eq!(council::status(&old_version).unwrap().state, "fixing",
        "old receipts remain readable but cannot bypass the new task-identity gate");
    for mutated in ["cycle", "criterion", "lens", "round", "worker", "session", "objective", "criterion_policy", "council_policy", "artifact", "digest", "kind"] {
        let mut altered = team.clone();
        let record = altered.workers[0].reviewer_binding.as_mut().unwrap()
            .skill_evidence.get_mut("pinned-check").unwrap()
            .criterion_receipt.as_mut().unwrap();
        match mutated {
            "cycle" => record.cycle_id = "other-cycle".into(),
            "criterion" => record.criterion_id = "other-criterion".into(),
            "lens" => record.criterion_lens = "Other criterion".into(),
            "round" => record.round += 1,
            "worker" => record.worker_id = "foreign-worker".into(),
            "session" => record.reviewer_session_id = "foreign-session".into(),
            "objective" => record.objective_sha256 = "0".repeat(64),
            "criterion_policy" => record.criterion_policy_sha256 = "0".repeat(64),
            "council_policy" => record.council_policy_sha256 = "0".repeat(64),
            "artifact" => record.artifact_revision = "other-revision".into(),
            "digest" => record.content_sha256 = "0".repeat(64),
            "kind" => record.check_kind = "model_report".into(),
            _ => unreachable!(),
        }
        assert_eq!(council::status(&altered).unwrap().state, "fixing",
            "a task-bound native evidence receipt cannot be replayed across {mutated}");
    }
    let mut forged = team;
    forged.workers[0].reviewer_binding.as_mut().unwrap().skill_evidence
        .get_mut("pinned-check").unwrap().check_kind = Some("reviewer_claim".into());
    assert_eq!(council::status(&forged).unwrap().state, "fixing");
}


#[test]
fn required_file_digest_is_host_executed_bounded_and_task_bound() {
    let (state, sid) = state_fixture();
    let folder = std::env::temp_dir().join(format!("native-council-file-{}", uuid::Uuid::new_v4()));
    let checkout = folder.to_string_lossy().into_owned();
    std::fs::create_dir_all(&folder).unwrap();
    let file_path = folder.join("expected.txt");
    std::fs::write(&file_path, b"reviewed native artifact\n").unwrap();
    let digest = format!("{:x}", sha2::Sha256::digest(b"reviewed native artifact\n"));
    let mut config = on(9.0, 3, 2);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = vec![council::CouncilCriterion {
        id: "file-proof".into(), lens: "File SHA-256: expected.txt".into(),
        required: true, target: 9.0, evidence_required: true,
        native_evidence: Some(council::CouncilCriterionNativeEvidence {
            kind: "reviewed_file_sha256".into(), skill_id: String::new(),
            path: Some("expected.txt".into()), expected_sha256: Some(digest.clone()), expected_text: None,
        }),
    }];
    config.validate().unwrap();
    for invalid in ["../secret", "/etc/passwd", "other\\file", "a//b"] {
        let mut bad = config.clone();
        bad.criteria[0].native_evidence.as_mut().unwrap().path = Some(invalid.into());
        assert!(bad.validate().is_err(), "unsafe file scope {invalid} was admitted");
    }
    let mut unsupported = config.clone();
    unsupported.criteria[0].native_evidence.as_mut().unwrap().kind = "project_tests".into();
    assert!(unsupported.validate().is_err(), "unsupported test execution must not be assumed");
    let mut bad_hash = config.clone();
    bad_hash.criteria[0].native_evidence.as_mut().unwrap().expected_sha256 = Some("0".into());
    assert!(bad_hash.validate().is_err());
    let mut team = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    team.config.council = Some(config);
    team.council_since = SINCE;
    let mut reviewer_ids = Vec::new();
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
            rusqlite::params![&sid, &checkout]).unwrap();
        for (i, id) in ["file-a", "file-b"].iter().enumerate() {
            let root = store.session(&sid).unwrap();
            let reviewer_session = store.create_session(&root.project_id, "codex", "", &root.mode).unwrap();
            store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
                rusqlite::params![&reviewer_session.id, &checkout]).unwrap();
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,?2,?3)",
                rusqlite::params![&sid, id, &reviewer_session.id],
            ).unwrap();
            let mut worker = seat(id, 1, Some(9.8), SINCE + i as i64 + 1);
            worker.status = "running".into();
            worker.provider = reviewer_session.provider.clone();
            worker.model = reviewer_session.model.clone();
            worker.session_id = reviewer_session.id.clone();
            worker.council.as_mut().unwrap().lens = "File SHA-256: expected.txt".into();
            let binding = reviewer_security::ReviewerBinding::native(
                &team, &worker.id, worker.created_at, &worker.provider, &worker.model,
                worker.council.as_ref().unwrap(),
            );
            reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
            worker.reviewer_binding = Some(binding);
            reviewer_ids.push(worker.id.clone());
            team.workers.push(worker);
        }
        save(&store, &mut team).unwrap();
    }
    assert!(team.workers.iter().all(|worker|
        reviewer_skill_evidence::file_tool_eligible(&team, worker)),
        "required SHA-256 evidence must remain exposed through the native reviewer tool host");
    let mut writable = team.workers[0].clone();
    writable.read_only = false;
    assert!(!reviewer_skill_evidence::file_tool_eligible(&team, &writable),
        "a write-capable seat must never receive the native read-only file check");
    let generation = team.generation;
    // Native host evidence must not be minted after a file reviewer switches
    // branches within the same checkout, even when the seat remains active.
    let first_file_session = team.workers.iter().find(|worker|
        worker.id == reviewer_ids[0]).unwrap().session_id.clone();
    let before_branch_drift = serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap();
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET worktree_branch='foreign-file-branch' WHERE id=?1",
            [&first_file_session],
        ).unwrap();
    }
    let first_actor = coordination::Actor::Worker { id: reviewer_ids[0].clone(), attempt: 1 };
    let denied = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &first_actor, "pandacode_reviewer_file_verify",
        json!({"criterionId":"file-proof"})).unwrap_err();
    assert!(denied.contains("native reviewer scope or read-only authority changed"),
        "branch drift must deny host-verified file evidence: {denied}");
    assert_eq!(serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap(), before_branch_drift,
        "a revoked reviewer branch must not persist a native evidence receipt");
    {
        let store = state.store.lock().unwrap();
        let original_branch = store.session(&sid).unwrap().worktree_branch;
        store.db.execute("UPDATE sessions SET worktree_branch=?2 WHERE id=?1",
            rusqlite::params![&first_file_session, original_branch]).unwrap();
    }
    // A retained file-check host must not mint fresh evidence when the
    // native root or reviewer session is paused, stopped or completed but TeamSnapshot
    // and worker status still say running.
    let original_root_status = state.store.lock().unwrap().session(&sid).unwrap().status;
    let original_leaf_status = state.store.lock().unwrap().session(&first_file_session).unwrap().status;
    let before_pause = serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap();
    for revoked in ["paused", "stopped", "completed"] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&sid, revoked]).unwrap();
        }
        let denied = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
            &first_actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"file-proof"})).unwrap_err();
        assert!(denied.contains("Council is no longer authorized"),
            "revoked root must deny native file evidence: {denied}");
        {
            let store = state.store.lock().unwrap();
            store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&sid, &original_root_status]).unwrap();
            store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&first_file_session, revoked]).unwrap();
        }
        let denied = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
            &first_actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"file-proof"})).unwrap_err();
        assert!(denied.contains("native reviewer scope or read-only authority changed"),
            "revoked reviewer must deny native file evidence: {denied}");
        {
            let store = state.store.lock().unwrap();
            store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&first_file_session, &original_leaf_status]).unwrap();
        }
        assert_eq!(serde_json::to_value(
            load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
        ).unwrap(), before_pause, "revoked host calls must not persist file evidence");
    }

    // Issued native identity is part of a host evidence receipt, not merely
    // a property of the later approval gate. A retained host must fail closed
    // before reading checkout bytes after either identity is changed.
    let original_native = state.store.lock().unwrap().session(&first_file_session).unwrap();
    for (provider, model) in [
        ("foreign-provider", original_native.model.as_str()),
        (original_native.provider.as_str(), "foreign-model"),
    ] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET provider=?2,model=?3 WHERE id=?1",
                rusqlite::params![&first_file_session, provider, model],
            ).unwrap();
        }
        let denied = reviewer_skill_evidence::dispatch_state(
            &state, &sid, generation, &first_actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"file-proof"}),
        ).unwrap_err();
        assert!(denied.contains("native reviewer scope or read-only authority changed"), "{denied}");
        assert_eq!(serde_json::to_value(
            load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
        ).unwrap(), before_pause, "identity drift must not mint file evidence");
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET provider=?2,model=?3 WHERE id=?1",
            rusqlite::params![&first_file_session, &original_native.provider, &original_native.model],
        ).unwrap();
        let mut accepted = load(&store, &sid).unwrap().unwrap();
        accepted.council_accepted = Some(accepted.council_since);
        save(&store, &mut accepted).unwrap();
    }
    let accepted_snapshot = serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap();
    let denied = reviewer_skill_evidence::dispatch_state(
        &state, &sid, generation, &first_actor, "pandacode_reviewer_file_verify",
        json!({"criterionId":"file-proof"}),
    ).unwrap_err();
    assert!(denied.contains("Council is no longer authorized"), "{denied}");
    assert_eq!(serde_json::to_value(
        load(&state.store.lock().unwrap(), &sid).unwrap().unwrap()
    ).unwrap(), accepted_snapshot);
    {
        let store = state.store.lock().unwrap();
        let mut restored = load(&store, &sid).unwrap().unwrap();
        restored.council_accepted = None;
        save(&store, &mut restored).unwrap();
    }

    for id in &reviewer_ids {
        let actor = coordination::Actor::Worker { id: id.clone(), attempt: 1 };
        assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
            &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"wrong"})).is_err());
        let (result, changed) = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
            &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"file-proof"})).unwrap();
        assert_eq!(result["nativeFileDigestVerified"], true);
        assert!(changed.is_some());
        let (_, duplicate) = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
            &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"file-proof"})).unwrap();
        assert!(duplicate.is_none(), "repeated native checks must be idempotent");
    }
    let mut verified = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    for worker in &mut verified.workers { worker.status = "completed".into(); }
    assert!(!child_council::missing_required_first_wave_evidence(
        &verified, verified.config.council.as_ref().unwrap(),
    ), "fresh native file-check receipts must not force an unnecessary S2 escalation");
    let mut missing_receipt = verified.clone();
    missing_receipt.workers[0].reviewer_binding.as_mut().unwrap()
        .skill_evidence.remove("criterion-file:file-proof");
    assert!(child_council::missing_required_first_wave_evidence(
        &missing_receipt, missing_receipt.config.council.as_ref().unwrap(),
    ), "a single missing reviewer receipt must require escalation despite passing scores");
    assert_eq!(council::status(&verified).unwrap().state, "passed");
    assert_eq!(council::inspection(&verified, false).unwrap()
        .criterion_observations[0].state, "reviewed_file_sha256_verified");
    verified.config.council.as_mut().unwrap().criteria[0].target = 9.8;
    assert!(child_council::missing_required_first_wave_evidence(
        &verified, verified.config.council.as_ref().unwrap(),
    ), "changing frozen criterion policy must invalidate native first-wave evidence");
    assert_eq!(council::status(&verified).unwrap().state, "fixing",
        "a changed required target invalidates prior host proof");
    std::fs::remove_file(file_path).unwrap();
    std::fs::remove_dir(folder).unwrap();
}



#[test]
fn required_project_json_syntax_uses_host_bytes_not_reviewer_claims() {
    let (state, sid) = state_fixture();
    let folder = std::env::temp_dir().join(format!("native-council-json-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("package.json");
    std::fs::write(&path, b"{\"scripts\":").unwrap();
    let checkout = folder.to_string_lossy().into_owned();
    let mut config = on(9.0, 3, 2);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = vec![council::CouncilCriterion {
        id: "json-proof".into(), lens: "File valid JSON: package.json".into(),
        required: true, target: 9.0, evidence_required: true,
        native_evidence: Some(council::CouncilCriterionNativeEvidence {
            kind: "reviewed_file_json_valid".into(), skill_id: String::new(),
            path: Some("package.json".into()), expected_sha256: None, expected_text: None,
        }),
    }];
    config.validate().unwrap();
    for field in ["digest", "fragment", "skill", "lens", "path"] {
        let mut invalid = config.clone();
        match field {
            "digest" => invalid.criteria[0].native_evidence.as_mut().unwrap().expected_sha256 =
                Some("0".repeat(64)),
            "fragment" => invalid.criteria[0].native_evidence.as_mut().unwrap().expected_text =
                Some("true".into()),
            "skill" => invalid.criteria[0].native_evidence.as_mut().unwrap().skill_id =
                "unassigned".into(),
            "lens" => invalid.criteria[0].lens = "Unrelated lens".into(),
            "path" => invalid.criteria[0].native_evidence.as_mut().unwrap().path =
                Some("../outside.json".into()),
            _ => unreachable!(),
        }
        assert!(invalid.validate().is_err(), "invalid JSON check policy: {field}");
    }
    let mut team = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    team.config.council = Some(config);
    team.council_since = SINCE;
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
            rusqlite::params![&sid, &checkout]).unwrap();
        for (i, id) in ["json-a", "json-b"].iter().enumerate() {
            let root = store.session(&sid).unwrap();
            let reviewer_session = store.create_session(&root.project_id, "codex", "", &root.mode).unwrap();
            store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
                rusqlite::params![&reviewer_session.id, &checkout]).unwrap();
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,?2,?3)",
                rusqlite::params![&sid, id, &reviewer_session.id],
            ).unwrap();
            let mut worker = seat(id, 1, Some(9.8), SINCE + i as i64 + 1);
            worker.status = "running".into();
            worker.provider = reviewer_session.provider.clone();
            worker.model = reviewer_session.model.clone();
            worker.session_id = reviewer_session.id;
            worker.council.as_mut().unwrap().lens = "File valid JSON: package.json".into();
            let binding = reviewer_security::ReviewerBinding::native(
                &team, &worker.id, worker.created_at, &worker.provider, &worker.model,
                worker.council.as_ref().unwrap(),
            );
            reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
            worker.reviewer_binding = Some(binding);
            team.workers.push(worker);
        }
        save(&store, &mut team).unwrap();
    }
    assert!(team.workers.iter().all(|worker|
        reviewer_skill_evidence::file_tool_eligible(&team, worker)));
    let first = coordination::Actor::Worker { id: "json-a".into(), attempt: 1 };
    let err = reviewer_skill_evidence::dispatch_state(&state, &sid, team.generation,
        &first, "pandacode_reviewer_file_verify",
        json!({"criterionId":"json-proof"})).unwrap_err();
    assert!(err.contains("invalid syntax"), "malformed JSON must fail closed: {err}");
    let unfinished = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    assert!(unfinished.workers.iter().all(|worker|
        worker.reviewer_binding.as_ref().unwrap().skill_evidence.is_empty()),
        "failed parsing must not persist any successful host receipt");
    std::fs::write(&path, vec![b' '; 4 * 1024 * 1024 + 1]).unwrap();
    let oversized = reviewer_skill_evidence::dispatch_state(&state, &sid, team.generation,
        &first, "pandacode_reviewer_file_verify",
        json!({"criterionId":"json-proof"})).unwrap_err();
    assert!(oversized.contains("size limit"), "unbounded project input must fail: {oversized}");
    std::fs::write(&path, b"{\"scripts\":{\"test\":\"vitest run\"}}\n").unwrap();
    for id in ["json-a", "json-b"] {
        let actor = coordination::Actor::Worker { id: id.into(), attempt: 1 };
        let (receipt, changed) = reviewer_skill_evidence::dispatch_state(
            &state, &sid, team.generation, &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"json-proof"})).unwrap();
        assert_eq!(receipt["checkKind"], "reviewed_file_json_valid");
        assert_eq!(receipt["nativeJsonSyntaxVerified"], true);
        assert_eq!(receipt["nativeFileDigestVerified"], false);
        assert_eq!(receipt["nativeTextMatchVerified"], false);
        assert!(changed.is_some());
        assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, team.generation,
            &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"json-proof"})).unwrap().1.is_none());
    }
    let mut verified = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    for worker in &mut verified.workers { worker.status = "completed".into(); }
    assert_eq!(council::status(&verified).unwrap().state, "passed");
    assert_eq!(council::inspection(&verified, false).unwrap()
        .criterion_observations[0].state, "reviewed_file_json_verified");
    verified.workers[0].reviewer_binding.as_mut().unwrap().skill_evidence
        .get_mut("criterion-file:json-proof").unwrap().check_kind = Some("model_claim".into());
    assert_eq!(council::status(&verified).unwrap().state, "fixing");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(folder).unwrap();
}

#[test]
fn required_project_toml_syntax_uses_host_bytes_not_reviewer_claims() {
    let (state, sid) = state_fixture();
    let folder = std::env::temp_dir().join(format!("native-council-toml-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("Cargo.toml");
    std::fs::write(&path, b"[package\n").unwrap();
    let checkout = folder.to_string_lossy().into_owned();
    let mut config = on(9.0, 3, 2);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = vec![council::CouncilCriterion {
        id: "toml-proof".into(), lens: "File valid TOML: Cargo.toml".into(),
        required: true, target: 9.0, evidence_required: true,
        native_evidence: Some(council::CouncilCriterionNativeEvidence {
            kind: "reviewed_file_toml_valid".into(), skill_id: String::new(),
            path: Some("Cargo.toml".into()), expected_sha256: None, expected_text: None,
        }),
    }];
    config.validate().unwrap();
    let mut wrong_extension = config.clone();
    wrong_extension.criteria[0].native_evidence.as_mut().unwrap().path = Some("Cargo.json".into());
    assert!(wrong_extension.validate().is_err(), "TOML evidence requires a TOML checkout path");
    for field in ["digest", "fragment", "skill", "lens", "path"] {
        let mut invalid = config.clone();
        match field {
            "digest" => invalid.criteria[0].native_evidence.as_mut().unwrap().expected_sha256 =
                Some("0".repeat(64)),
            "fragment" => invalid.criteria[0].native_evidence.as_mut().unwrap().expected_text =
                Some("true".into()),
            "skill" => invalid.criteria[0].native_evidence.as_mut().unwrap().skill_id =
                "unassigned".into(),
            "lens" => invalid.criteria[0].lens = "Unrelated lens".into(),
            "path" => invalid.criteria[0].native_evidence.as_mut().unwrap().path =
                Some("../outside.toml".into()),
            _ => unreachable!(),
        }
        assert!(invalid.validate().is_err(), "invalid TOML check policy: {field}");
    }
    let mut team = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    team.config.council = Some(config);
    team.council_since = SINCE;
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
            rusqlite::params![&sid, &checkout]).unwrap();
        for (i, id) in ["toml-a", "toml-b"].iter().enumerate() {
            let root = store.session(&sid).unwrap();
            let reviewer_session = store.create_session(&root.project_id, "codex", "", &root.mode).unwrap();
            store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
                rusqlite::params![&reviewer_session.id, &checkout]).unwrap();
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,?2,?3)",
                rusqlite::params![&sid, id, &reviewer_session.id],
            ).unwrap();
            let mut worker = seat(id, 1, Some(9.8), SINCE + i as i64 + 1);
            worker.status = "running".into();
            worker.provider = reviewer_session.provider.clone();
            worker.model = reviewer_session.model.clone();
            worker.session_id = reviewer_session.id;
            worker.council.as_mut().unwrap().lens = "File valid TOML: Cargo.toml".into();
            let binding = reviewer_security::ReviewerBinding::native(
                &team, &worker.id, worker.created_at, &worker.provider, &worker.model,
                worker.council.as_ref().unwrap(),
            );
            reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
            worker.reviewer_binding = Some(binding);
            team.workers.push(worker);
        }
        save(&store, &mut team).unwrap();
    }
    assert!(team.workers.iter().all(|worker|
        reviewer_skill_evidence::file_tool_eligible(&team, worker)));
    let first = coordination::Actor::Worker { id: "toml-a".into(), attempt: 1 };
    let err = reviewer_skill_evidence::dispatch_state(&state, &sid, team.generation,
        &first, "pandacode_reviewer_file_verify",
        json!({"criterionId":"toml-proof"})).unwrap_err();
    assert!(err.contains("invalid syntax"), "malformed TOML must fail closed: {err}");
    let unfinished = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    assert!(unfinished.workers.iter().all(|worker|
        worker.reviewer_binding.as_ref().unwrap().skill_evidence.is_empty()),
        "failed parsing must not persist any successful host receipt");
    std::fs::write(&path, vec![b' '; 4 * 1024 * 1024 + 1]).unwrap();
    let oversized = reviewer_skill_evidence::dispatch_state(&state, &sid, team.generation,
        &first, "pandacode_reviewer_file_verify",
        json!({"criterionId":"toml-proof"})).unwrap_err();
    assert!(oversized.contains("size limit"), "unbounded project input must fail: {oversized}");
    std::fs::write(&path, b"[package]\nname = \"demo\"\nversion = \"0.1.0\"\n").unwrap();
    for id in ["toml-a", "toml-b"] {
        let actor = coordination::Actor::Worker { id: id.into(), attempt: 1 };
        let (receipt, changed) = reviewer_skill_evidence::dispatch_state(
            &state, &sid, team.generation, &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"toml-proof"})).unwrap();
        assert_eq!(receipt["checkKind"], "reviewed_file_toml_valid");
        assert_eq!(receipt["nativeTomlSyntaxVerified"], true);
        assert_eq!(receipt["nativeFileDigestVerified"], false);
        assert_eq!(receipt["nativeTextMatchVerified"], false);
        assert!(changed.is_some());
        assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, team.generation,
            &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"toml-proof"})).unwrap().1.is_none());
    }
    let mut verified = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    for worker in &mut verified.workers { worker.status = "completed".into(); }
    assert_eq!(council::status(&verified).unwrap().state, "passed");
    assert_eq!(council::inspection(&verified, false).unwrap()
        .criterion_observations[0].state, "reviewed_file_toml_verified");
    verified.workers[0].reviewer_binding.as_mut().unwrap().skill_evidence
        .get_mut("criterion-file:toml-proof").unwrap().check_kind = Some("model_claim".into());
    assert_eq!(council::status(&verified).unwrap().state, "fixing");
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(folder).unwrap();
}

#[test]
fn required_text_fragment_uses_bounded_native_host_receipts_not_model_claims() {
    assert_required_text_fragment_receipts(false);
}

#[test]
fn required_text_fragment_rejects_individually_valid_receipts_for_different_bytes() {
    assert_required_text_fragment_receipts(true);
}

fn assert_required_text_fragment_receipts(divergent_bytes: bool) {
    let (state, sid) = state_fixture();
    let folder = std::env::temp_dir().join(format!("native-council-text-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("policy.txt");
    std::fs::write(&path, b"feature: disabled\n").unwrap();
    let checkout = folder.to_string_lossy().into_owned();
    let mut config = on(9.0, 3, 2);
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria = vec![council::CouncilCriterion {
        id: "text-proof".into(), lens: "File contains: policy.txt".into(),
        required: true, target: 9.0, evidence_required: true,
        native_evidence: Some(council::CouncilCriterionNativeEvidence {
            kind: "reviewed_file_text_contains".into(), skill_id: String::new(),
            path: Some("policy.txt".into()), expected_sha256: None,
            expected_text: Some("feature: enabled".into()),
        }),
    }];
    config.validate().unwrap();
    let long = "X".repeat(257);
    for invalid in ["", "\0", long.as_str()] {
        let mut bad = config.clone();
        bad.criteria[0].native_evidence.as_mut().unwrap().expected_text = Some(invalid.into());
        assert!(bad.validate().is_err(), "invalid native fragment was admitted");
    }
    let mut bad = config.clone();
    bad.criteria[0].native_evidence.as_mut().unwrap().expected_sha256 = Some("0".repeat(64));
    assert!(bad.validate().is_err(), "a text check cannot smuggle an unrelated digest");
    let mut bad = config.clone();
    bad.criteria[0].lens = "Security".into();
    assert!(bad.validate().is_err(), "native checks cannot impersonate an arbitrary lens");
    let mut team = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    team.config.council = Some(config);
    team.council_since = SINCE;
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
            rusqlite::params![&sid, &checkout]).unwrap();
        for (i, id) in ["text-a", "text-b"].iter().enumerate() {
            let root = store.session(&sid).unwrap();
            let native = store.create_session(&root.project_id, "codex", "", &root.mode).unwrap();
            store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
                rusqlite::params![&native.id, &checkout]).unwrap();
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,?2,?3)",
                rusqlite::params![&sid, id, &native.id],
            ).unwrap();
            let mut worker = seat(id, 1, Some(9.8), SINCE + i as i64 + 1);
            worker.status = "running".into();
            worker.provider = native.provider.clone();
            worker.model = native.model.clone();
            worker.session_id = native.id;
            worker.council.as_mut().unwrap().lens = "File contains: policy.txt".into();
            let binding = reviewer_security::ReviewerBinding::native(
                &team, &worker.id, worker.created_at, &worker.provider, &worker.model,
                worker.council.as_ref().unwrap(),
            );
            reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
            worker.reviewer_binding = Some(binding);
            team.workers.push(worker);
        }
        save(&store, &mut team).unwrap();
    }
    assert!(team.workers.iter().all(|worker|
        reviewer_skill_evidence::file_tool_eligible(&team, worker)),
        "required text-fragment verification must be exposed to the assigned native reviewer");
    let mut wrong_lens = team.workers[0].clone();
    wrong_lens.council.as_mut().unwrap().lens = "Unrelated review".into();
    assert!(!reviewer_skill_evidence::file_tool_eligible(&team, &wrong_lens),
        "an unrelated reviewer cannot request another criterion's file check");
    let mut stale_binding = team.workers[0].clone();
    stale_binding.reviewer_binding.as_mut().unwrap().artifact_revision.push_str(":stale");
    assert!(!reviewer_skill_evidence::file_tool_eligible(&team, &stale_binding),
        "a stale reviewer binding must not expose native file verification");
    let mut without_binding = team.workers[0].clone();
    without_binding.reviewer_binding = None;
    assert!(!reviewer_skill_evidence::file_tool_eligible(&team, &without_binding),
        "an unbound reviewer cannot receive native evidence tools");
    let mut optional = team.clone();
    optional.config.council.as_mut().unwrap().criteria[0].evidence_required = false;
    assert!(!reviewer_skill_evidence::file_tool_eligible(&optional, &optional.workers[0]),
        "non-mandatory file checks are not native approval evidence");
    let generation = team.generation;
    let first = coordination::Actor::Worker { id: "text-a".into(), attempt: 1 };
    assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
        &first, "pandacode_reviewer_file_verify", json!({"criterionId":"text-proof"})).is_err(),
        "an absent fragment cannot be attested by a reviewer claim");
    std::fs::write(&path, b"feature: enabled\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let allowed_content = folder.join("actual-policy.txt");
        std::fs::write(&allowed_content, b"feature: enabled\n").unwrap();
        std::fs::remove_file(&path).unwrap();
        symlink(&allowed_content, &path).unwrap();
        let denied = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
            &first, "pandacode_reviewer_file_verify",
            json!({"criterionId":"text-proof"})).unwrap_err();
        assert!(denied.contains("symbolic link"),
            "even an in-checkout symlink cannot redirect a required file check: {denied}");
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(allowed_content).unwrap();
        std::fs::write(&path, b"feature: enabled\n").unwrap();
    }
    for id in ["text-a", "text-b"] {
        if divergent_bytes && id == "text-b" {
            // Both observations satisfy the required fragment, but refer to
            // different contents within the very same frozen review round.
            std::fs::write(&path, b"feature: enabled\nother: changed\n").unwrap();
        }
        let actor = coordination::Actor::Worker { id: id.into(), attempt: 1 };
        let (receipt, changed) = reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
            &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"text-proof"})).unwrap();
        assert_eq!(receipt["checkKind"], "reviewed_file_text_contains");
        assert_eq!(receipt["nativeTextMatchVerified"], true);
        assert_eq!(receipt["nativeFileDigestVerified"], false);
        assert!(changed.is_some());
        assert!(reviewer_skill_evidence::dispatch_state(&state, &sid, generation,
            &actor, "pandacode_reviewer_file_verify",
            json!({"criterionId":"text-proof"})).unwrap().1.is_none());
    }
    let mut verified = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    for worker in &mut verified.workers { worker.status = "completed".into(); }
    if divergent_bytes {
        let criterion = &verified.config.council.as_ref().unwrap().criteria[0];
        let digests = verified.workers.iter().map(|worker| {
            let record = &worker.reviewer_binding.as_ref().unwrap().skill_evidence["criterion-file:text-proof"];
            assert!(record.evidence_verified);
            assert!(record.criterion_receipt.as_ref().unwrap()
                .valid_file_for(&verified, worker, criterion, &record.content_sha256));
            record.content_sha256.as_str()
        }).collect::<Vec<_>>();
        assert_ne!(digests[0], digests[1]);
        assert!(!council::native_criterion_check_verified(&verified, criterion, 1));
        assert_ne!(council::status(&verified).unwrap().state, "passed");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(folder).unwrap();
        return;
    }
    assert_eq!(council::status(&verified).unwrap().state, "passed");
    assert_eq!(council::inspection(&verified, false).unwrap()
        .criterion_observations[0].state, "reviewed_file_text_contains_verified");
    verified.workers[0].reviewer_binding.as_mut().unwrap()
        .skill_evidence.get_mut("criterion-file:text-proof").unwrap()
        .check_kind = Some("model_claim".into());
    assert_eq!(council::status(&verified).unwrap().state, "fixing",
        "a model claim cannot replace host-issued evidence");

    // Rechecking an already-attested seat after observing changed bytes
    // must durably invalidate the original proof, not overwrite or restore it.
    // The changed file also fails the original predicate.
    std::fs::write(&path, b"feature: disabled\n").unwrap();
    let (response, changed) = reviewer_skill_evidence::dispatch_state(
        &state, &sid, generation, &first, "pandacode_reviewer_file_verify",
        json!({"criterionId":"text-proof"})).unwrap();
    assert_eq!(response["status"], "artifact_content_changed");
    assert_eq!(response["nativeTextMatchVerified"], false);
    assert!(changed.is_some());
    let mut revoked = load(&state.store.lock().unwrap(), &sid).unwrap().unwrap();
    let record = &revoked.workers[0].reviewer_binding.as_ref().unwrap()
        .skill_evidence["criterion-file:text-proof"];
    assert!(!record.evidence_verified);
    assert!(record.criterion_receipt.is_some(), "retain original receipt provenance");
    for worker in &mut revoked.workers { worker.status = "completed".into(); }
    assert_ne!(council::status(&revoked).unwrap().state, "passed");
    std::fs::write(&path, b"feature: enabled\n").unwrap();
    assert!(reviewer_skill_evidence::dispatch_state(
        &state, &sid, generation, &first, "pandacode_reviewer_file_verify",
        json!({"criterionId":"text-proof"})).unwrap_err().contains("fresh native review round"));
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(folder).unwrap();
}

#[test]
fn selected_bot_config_requires_distinct_bounded_identity_roster() {
    let mut c = on(9.0, 10, 0);
    c.reviewer_bot_ids = vec!["bot-1".into()];
    assert!(c.validate().unwrap_err().contains("2 to 8"));
    c.reviewer_bot_ids.push("bot-1".into());
    assert!(c.validate().unwrap_err().contains("unique"));
    c.reviewer_bot_ids[1] = "bot-2".into();
    assert!(c.validate().is_ok());
    let two = team_with(c.clone(), vec![seat("first", 1, Some(9.0), SINCE + 1), seat("second", 1, Some(9.0), SINCE + 2)]);
    assert!(council::complete(&two, &c, 1));
    c.reviewer_bot_ids.push("bot-3".into());
    assert!(!council::complete(&two, &c, 1));
    c.reviewer_bot_ids.extend((3..=9).map(|i| format!("bot-{i}")));
    assert!(c.validate().unwrap_err().contains("2 to 8"));
    c.reviewer_bot_ids.clear();
    assert!(c.validate().is_ok());
    assert!(council::complete(&two, &c, 1));
}

#[test]
fn native_legacy_council_quorum_rejects_duplicate_scored_sessions() {
    let team = team_with(on(9.0, 3, 2), vec![
        seat("legacy-first", 1, Some(9.7), SINCE + 1),
        seat("legacy-second", 1, Some(9.6), SINCE + 2),
    ]);
    assert_eq!(council::status(&team).unwrap().state, "passed");
    let mut reused = team.clone();
    reused.workers[1].session_id = reused.workers[0].session_id.clone();
    assert_ne!(council::status(&reused).unwrap().state, "passed");
    assert!(finish_refusal(&reused).is_some());
    let mut missing = team;
    missing.workers[1].session_id.clear();
    assert_ne!(council::status(&missing).unwrap().state, "passed");
}

#[test]
fn native_user_forced_s2_requires_two_fresh_independent_rounds_before_pass() {
    let mut config = on(9.0, 4, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    config.force_escalation = true;
    assert!(config.validate().is_ok());
    assert_eq!(serde_json::to_value(&config).unwrap()["strategy"], "escalated");
    let mut team = team_with(config.clone(), vec![
        seat("initial-a", 1, Some(9.5), SINCE + 1),
        seat("initial-b", 1, Some(9.7), SINCE + 2),
    ]);
    assert_eq!(council::status(&team).unwrap().state, "dispatch");
    assert!(finish_refusal(&team).unwrap().contains("S2 forced escalation"));
    assert_eq!(council::round_for(&team, &config, None).unwrap(), 2);
    // The new round must review the same fixed lenses under fresh worker IDs.
    let mut wrong_lenses = team.clone();
    wrong_lenses.workers.extend([
        seat("fresh-a", 2, Some(9.6), SINCE + 3),
        seat("fresh-b", 2, Some(9.8), SINCE + 4),
    ]);
    assert_ne!(council::status(&wrong_lenses).unwrap().state, "passed",
        "new identities cannot silently substitute new review criteria");
    let mut first = seat("fresh-a", 2, Some(9.6), SINCE + 3);
    first.council.as_mut().unwrap().lens = "lens initial-a".into();
    let mut second = seat("fresh-b", 2, Some(9.8), SINCE + 4);
    second.council.as_mut().unwrap().lens = "lens initial-b".into();
    team.workers.extend([first, second]);
    assert_eq!(council::status(&team).unwrap().state, "passed");
    let inspected = council::inspection(&team, false).unwrap();
    assert_eq!(inspected.strategy, council::CouncilExecutionStrategy::Escalated);
    assert!(inspected.force_escalation);
    assert_eq!(inspected.criteria_source, council::CouncilCriteriaSource::Architect);
    let mut replay = team.clone();
    replay.workers[2].id = "initial-a".into();
    assert_ne!(council::status(&replay).unwrap().state, "passed",
        "reusing a reviewer identity cannot satisfy the fresh native S2 round");
    let mut reused_session = team.clone();
    reused_session.workers[2].session_id = team.workers[0].session_id.clone();
    assert_ne!(council::status(&reused_session).unwrap().state, "passed",
        "S2 must not count a renamed worker that reuses a previous reviewer session");
    assert!(finish_refusal(&team).is_none());
    // A later artifact change invalidates both phases, not only the last score.
    team.changed_at = SINCE + 5;
    assert_ne!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).is_some());
}

#[test]
fn forced_s2_cannot_approve_uncorrected_high_severity_or_count_severe_rounds() {
    let mut config = on(9.0, 4, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    config.force_escalation = true;
    let mut severe = seat("original-a", 1, Some(9.8), SINCE + 1);
    severe.council.as_mut().unwrap().reported_severe_finding = true;
    let mut team = team_with(config, vec![
        severe,
        seat("original-b", 1, Some(9.7), SINCE + 2),
    ]);
    // Two subsequent clean rounds do not erase an unresolved severe report.
    for round in 2..=3 {
        let mut first = seat(&format!("fresh-a-{round}"), round, Some(9.8),
            SINCE + (round as i64) * 2 + 1);
        first.council.as_mut().unwrap().lens = "lens original-a".into();
        let mut second = seat(&format!("fresh-b-{round}"), round, Some(9.9),
            SINCE + (round as i64) * 2 + 2);
        second.council.as_mut().unwrap().lens = "lens original-b".into();
        team.workers.extend([first, second]);
    }
    assert_ne!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).unwrap().contains("S2 forced escalation"));
    // An actual revision change after the severe report and before both clean
    // rounds permits two independent clean passes on that corrected revision.
    team.changed_at = SINCE + 3;
    assert_eq!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).is_none());
    let mut wrote_during_review = team.clone();
    wrote_during_review.workers[2].wrote_at = SINCE + 4;
    assert_ne!(council::status(&wrote_during_review).unwrap().state, "passed",
        "S2 cannot count a scored reviewer that wrote to the artifact");
    let mut abandoned_score = team.clone();
    abandoned_score.workers[3].abandoned = true;
    assert_ne!(council::status(&abandoned_score).unwrap().state, "passed",
        "S2 cannot recycle an abandoned review with a persisted score");
    // A severe finding in the second round is again unresolved; high numeric
    // scores, even in round three, cannot approve without another correction.
    team.workers[2].council.as_mut().unwrap().reported_severe_finding = true;
    assert_ne!(council::status(&team).unwrap().state, "passed");
}

#[test]
fn flat_s2_historical_reviewer_authority_violation_blocks_further_dispatch_and_approval() {
    let mut config = on(9.0, 5, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    config.force_escalation = true;
    let mut team = team_with(config.clone(), vec![
        seat("original-a", 1, Some(8.0), SINCE + 1),
        seat("original-b", 1, Some(9.7), SINCE + 2),
    ]);
    // A legitimate executor correction permits fresh native reviews after
    // the stale first score. Forced S2 requires two clean rounds.
    team.changed_at = SINCE + 3;
    for round in 2..=3 {
        let mut a = seat(&format!("fresh-a-{round}"), round, Some(9.8),
            SINCE + (round as i64) * 2 + 1);
        a.council.as_mut().unwrap().lens = "lens original-a".into();
        let mut b = seat(&format!("fresh-b-{round}"), round, Some(9.9),
            SINCE + (round as i64) * 2 + 2);
        b.council.as_mut().unwrap().lens = "lens original-b".into();
        team.workers.extend([a, b]);
    }
    for forced in [false, true] {
        let mut valid = team.clone();
        let mut policy = config.clone();
        policy.force_escalation = forced;
        valid.config.council = Some(policy.clone());
        if !forced {
            valid.workers.truncate(4);
        }
        assert_eq!(council::status(&valid).unwrap().state, "passed");
        assert!(finish_refusal(&valid).is_none());

        // The stale first wave is not exempt from the native read-only
        // boundary. Later valid reports cannot sanitize the violation.
        for violation in ["writable", "wrote", "files"] {
            let mut invalid = valid.clone();
            match violation {
                "writable" => invalid.workers[0].read_only = false,
                "wrote" => invalid.workers[0].wrote_at = SINCE + 2,
                _ => invalid.workers[0].files.push("src".into()),
            }
            assert_eq!(council::status(&invalid).unwrap().state, "blocked",
                "forced={forced}: {violation}");
            assert!(finish_refusal(&invalid).unwrap().contains("reviewer_policy_violation"));
            assert!(council::round_for(&invalid, &policy, None).unwrap_err()
                .contains("reviewer_policy_violation"));
        }
    }
}

#[test]
fn native_s2_score_trigger_requires_a_fresh_independent_review_from_the_enabled_source() {
    let mut config = on(9.0, 4, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    assert!(!config.force_escalation);
    let mut team = team_with(config.clone(), vec![
        seat("original-a", 1, Some(9.4), SINCE + 1),
        seat("original-b", 1, Some(9.5), SINCE + 2),
    ]);
    // S2 does not require a second round without a deterministic trigger.
    assert_eq!(council::status(&team).unwrap().state, "passed");
    let mut no_trigger_writer = team.clone();
    no_trigger_writer.workers[0].wrote_at = SINCE + 2;
    assert_ne!(council::status(&no_trigger_writer).unwrap().state, "passed",
        "even no-trigger S2 must reject a reviewer that modified the artifact");
    team.workers[0].council.as_mut().unwrap().score = Some(8.0);
    assert_eq!(council::status(&team).unwrap().state, "dispatch");
    assert_eq!(council::round_for(&team, &config, None).unwrap(), 2,
        "a scored S2 trigger must admit fresh reviewers before an artifact edit");
    team.changed_at = SINCE + 3; // Work was corrected after the low score.
    let mut first = seat("fresh-a", 2, Some(9.6), SINCE + 4);
    first.council.as_mut().unwrap().lens = "lens original-a".into();
    let mut second = seat("fresh-b", 2, Some(9.7), SINCE + 5);
    second.council.as_mut().unwrap().lens = "lens original-b".into();
    team.workers.extend([first, second]);
    assert_eq!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).is_none());
    for changed in ["wrote", "abandoned", "writable"] {
        let mut invalid = team.clone();
        match changed {
            "wrote" => invalid.workers[2].wrote_at = SINCE + 4,
            "abandoned" => invalid.workers[3].abandoned = true,
            _ => invalid.workers[2].read_only = false,
        }
        assert_ne!(council::status(&invalid).unwrap().state, "passed",
            "S2 fresh reviewer authority cannot be bypassed by a persisted score");
    }
    let mut replay = team.clone();
    replay.workers[2].id = "original-a".into();
    assert_ne!(council::status(&replay).unwrap().state, "passed");
    assert!(finish_refusal(&replay).unwrap().contains("S2 automatic escalation"));
    let mut reused_session = team.clone();
    reused_session.workers[2].session_id = team.workers[0].session_id.clone();
    assert_ne!(council::status(&reused_session).unwrap().state, "passed",
        "an S2 escalation must use a distinct native session, not just a new worker ID");
    let mut shared_escalation_session = team.clone();
    shared_escalation_session.workers[3].session_id = team.workers[2].session_id.clone();
    assert_ne!(council::status(&shared_escalation_session).unwrap().state, "passed",
        "concurrent escalated seats must not double-count one native session");
    replay.config.council.as_mut().unwrap().max_rounds = 2;
    assert!(finish_refusal(&replay).unwrap().contains("S2 escalation reached the round limit"));
}



#[test]
fn native_unforced_s2_low_score_admits_fresh_real_reviewer_sessions() {
    let mut config = on(9.0, 3, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    let (state, sid) = council_state(config);
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [
            reviewer_assignment("initial-security", "security"),
            reviewer_assignment("initial-quality", "quality")
        ]
    })).unwrap();
    for score in [8.0, 9.7] {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (run, _) = claim(&state, launch);
        assert!(run.config.reviewer_boundary, "S2 must use native read-only reviewers");
        finish(&state, &run, &format!(
            "Independent first-wave review.\nCouncil score: {score}/10"
        ), true);
    }
    let initial = saved(&state, &sid);
    assert_eq!(council::status(&initial).unwrap().state, "dispatch");
    assert_eq!(council::round_for(
        &initial, initial.config.council.as_ref().unwrap(), None,
    ).unwrap(), 2, "a failed initial score is a native escalation trigger");
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [
            reviewer_assignment("fresh-security", "security"),
            reviewer_assignment("fresh-quality", "quality")
        ]
    })).unwrap();
    let admitted = saved(&state, &sid);
    assert_eq!(admitted.workers.iter().filter(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 2)
    ).count(), 2, "S2 must admit real second-wave reviewer sessions");
    assert_ne!(council::status(&admitted).unwrap().state, "passed",
        "admission alone cannot approve a Council");
    for score in [9.6, 9.7] {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (run, _) = claim(&state, launch);
        assert!(run.config.reviewer_boundary);
        finish(&state, &run, &format!(
            "Fresh independent escalation review.\nCouncil score: {score}/10"
        ), true);
    }
    let completed = saved(&state, &sid);
    assert_eq!(council::status(&completed).unwrap().state, "passed");
    let store = state.store.lock().unwrap();
    let mut sessions = std::collections::HashSet::new();
    for worker in completed.workers.iter().filter(|worker| worker.council.is_some()) {
        assert!(sessions.insert(worker.session_id.as_str()),
            "S2 must not reuse a reviewer session across waves");
        let binding = worker.reviewer_binding.as_ref().unwrap();
        assert!(reviewer_security::validate_recorded_authority(
            &store, &sid, binding,
        ).is_ok(), "each S2 callback needs an independently issued native grant");
        assert_eq!(council::latest_score(&store, &worker.session_id),
            worker.council.as_ref().unwrap().score,
            "each Council score must be observed in the native reviewer session");
    }
    assert_eq!(sessions.len(), 4);
}

#[test]
fn s2_incomplete_original_evidence_requires_independent_replacement_and_bounded_rounds() {
    let mut config = on(9.0, 2, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    let mut fresh_a = seat("fresh-a", 2, Some(9.8), SINCE + 3);
    fresh_a.council.as_mut().unwrap().lens = "lens original-a".into();
    let mut fresh_b = seat("fresh-b", 2, Some(9.7), SINCE + 4);
    fresh_b.council.as_mut().unwrap().lens = "lens original-b".into();
    let team = team_with(config, vec![
        seat("original-a", 1, Some(9.6), SINCE + 1),
        seat("original-b", 1, None, SINCE + 2),
        fresh_a, fresh_b,
    ]);
    assert_eq!(council::status(&team).unwrap().state, "passed",
        "a fully independent, bounded review must remain eligible");

    let mut untriggered = team.clone();
    untriggered.workers[1].council.as_mut().unwrap().score = Some(9.7);
    assert_ne!(council::status(&untriggered).unwrap().state, "passed",
        "a complete passing first wave must not authorize an untriggered follow-up");
    let mut missing = team.clone();
    missing.workers[0].council.as_mut().unwrap().score = None;
    assert_eq!(council::status(&missing).unwrap().state, "passed",
        "a fresh complete wave may replace incomplete original evidence");
    let mut reused = missing.clone();
    reused.workers[2].session_id = missing.workers[0].session_id.clone();
    assert_ne!(council::status(&reused).unwrap().state, "passed",
        "missing first-wave evidence must trigger fresh native session verification");
    assert!(finish_refusal(&reused).unwrap().contains("S2 escalation reached the round limit"));

    let mut over_budget = team.clone();
    let mut excess_a = seat("excess-a", 3, Some(9.9), SINCE + 5);
    excess_a.council.as_mut().unwrap().lens = "lens original-a".into();
    let mut excess_b = seat("excess-b", 3, Some(9.9), SINCE + 6);
    excess_b.council.as_mut().unwrap().lens = "lens original-b".into();
    over_budget.workers.extend([excess_a, excess_b]);
    assert_ne!(council::status(&over_budget).unwrap().state, "passed",
        "restored S2 rounds beyond max_rounds cannot authorize approval");
    over_budget.config.council.as_mut().unwrap().force_escalation = true;
    assert_ne!(council::status(&over_budget).unwrap().state, "passed",
        "forced S2 uses the same immutable root-round ceiling");
}

#[test]
fn native_s2_scored_conflict_claim_triggers_fresh_independent_review() {
    let mut config = on(9.0, 3, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    let mut team = team_with(config.clone(), vec![
        seat("original-a", 1, Some(9.8), SINCE + 1),
        seat("original-b", 1, Some(9.7), SINCE + 2),
    ]);
    assert_eq!(council::status(&team).unwrap().state, "passed");
    team.workers[0].council.as_mut().unwrap().reported_conflict = true;
    assert_eq!(council::status(&team).unwrap().state, "fixing");
    assert!(finish_refusal(&team).unwrap().contains("S2 automatic escalation"));
    assert!(council::round_for(&team, &config, None).is_err(),
        "an unresolved conflict must not mint new reviewer authority");
    team.changed_at = SINCE + 3; // The conflict was corrected after its scored report.
    assert_eq!(council::round_for(&team, &config, None).unwrap(), 2);

    let mut fresh_a = seat("fresh-a", 2, Some(9.8), SINCE + 3);
    fresh_a.council.as_mut().unwrap().lens = "lens original-a".into();
    let mut fresh_b = seat("fresh-b", 2, Some(9.6), SINCE + 4);
    fresh_b.council.as_mut().unwrap().lens = "lens original-b".into();
    team.workers.extend([fresh_a, fresh_b]);
    assert_eq!(council::status(&team).unwrap().state, "passed");
    let mut unresolved = team.clone();
    unresolved.changed_at = 0;
    assert_ne!(council::status(&unresolved).unwrap().state, "passed",
        "a later clean score cannot erase an unresolved earlier conflict");
    let mut reused = team.clone();
    reused.workers[2].id = "original-a".into();
    assert_ne!(council::status(&reused).unwrap().state, "passed");
    team.workers[2].council.as_mut().unwrap().reported_conflict = true;
    assert_ne!(council::status(&team).unwrap().state, "passed");
    let mut forced = team.clone();
    forced.config.council.as_mut().unwrap().force_escalation = true;
    assert_ne!(council::status(&forced).unwrap().state, "passed",
        "forced S2 cannot count a conflicted review as one of its clean rounds");
}

#[test]
fn native_conflict_claim_requires_same_scored_persisted_report() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let root = store.session(&sid).unwrap();
    let reviewer = store.create_session(&root.project_id, "codex", "", "full").unwrap();
    let report = "Council findings JSON: [{\"severity\":\"medium\",\"category\":\"conflict\",\"title\":\"Inconsistent security verdict\",\"explanation\":\"The observed checks disagree on the same access rule\"}]\nCouncil score: 9.8/10";
    store.message(&reviewer.id, "assistant", report).unwrap();
    assert_eq!(council::report_claims_escalation(&store, &reviewer.id, Some(9.8)), (false, true));
    assert_eq!(council::report_claims_escalation(&store, &reviewer.id, Some(9.9)), (false, false));
    assert_eq!(council::report_claims_escalation(&store, &reviewer.id, None), (false, false));
    store.message(&reviewer.id, "coordination", "New reviewer task").unwrap();
    assert_eq!(council::report_claims_escalation(&store, &reviewer.id, Some(9.8)), (false, false));
}

#[test]
fn native_high_severity_report_blocks_pass_and_triggers_fresh_s2_review() {
    let mut config = on(9.0, 3, 2);
    let mut team = team_with(config.clone(), vec![
        seat("reviewer-a", 1, Some(9.7), SINCE + 1),
        seat("reviewer-b", 1, Some(9.8), SINCE + 2),
    ]);
    team.workers[0].council.as_mut().unwrap().reported_severe_finding = true;
    assert_ne!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).unwrap().contains("critical/high"));
    assert!(council::round_for(&team, &config, None).unwrap_err().contains("critical/high"));
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    team.config.council = Some(config);
    let mut next_a = seat("fresh-a", 2, Some(9.7), SINCE + 4);
    next_a.council.as_mut().unwrap().lens = "lens reviewer-a".into();
    let mut next_b = seat("fresh-b", 2, Some(9.8), SINCE + 5);
    next_b.council.as_mut().unwrap().lens = "lens reviewer-b".into();
    team.workers.extend([next_a, next_b]);
    // Two independent new identities must not pass before the actual
    // high-severity finding has been addressed in the reviewed artifact.
    assert_ne!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).unwrap().contains("S2 automatic escalation"));
    team.changed_at = SINCE + 3;
    assert_eq!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).is_none());
    let mut replay = team.clone();
    replay.workers[2].id = "reviewer-a".into();
    assert_ne!(council::status(&replay).unwrap().state, "passed");
    assert!(finish_refusal(&replay).unwrap().contains("S2 automatic escalation"));
    team.workers[2].council.as_mut().unwrap().reported_severe_finding = true;
    assert_ne!(council::status(&team).unwrap().state, "passed");
}

#[test]
fn native_s2_missing_mandatory_skill_evidence_requires_a_fresh_verified_review() {
    let mut config = on(9.0, 4, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    let mut team = team_with(config, vec![
        seat("original-a", 1, Some(9.5), SINCE + 1),
        seat("original-b", 1, Some(9.6), SINCE + 2),
    ]);
    // These are synthetic test fixtures for native gate transitions, not
    // independent proof that a live provider performed the mandatory check.
    let attach = |team: &mut TeamSnapshot, index: usize, verified: bool| {
        let worker = &team.workers[index];
        let mut binding = reviewer_security::ReviewerBinding::native(
            team, &worker.id, worker.created_at, &worker.provider, &worker.model,
            worker.council.as_ref().unwrap(),
        );
        let sha = "e".repeat(64);
        binding.snapshot.skills = Some(crate::skills::reviewer::ReviewerSkills {
            pins: vec![crate::skills::reviewer::SkillPin {
                id: "required-check".into(), source_kind: "folder".into(),
                source_location: "test".into(), source_ref: None, source_commit: None,
                content_sha256: sha.clone(), file_sha256: Default::default(),
                dependencies: vec![], required_for_acceptance: true, check_required: true,
                delivery_mode: "bounded_prompt".into(), staged_path: None,
                imported: true, bot_assigned: true, eligible: true, supplied: true,
                invoked: false, check_executed: false, evidence_verified: false,
            }],
            prompt: String::new(), skipped: vec![],
        });
        if verified {
            binding.skill_evidence.insert("required-check".into(),
                reviewer_skill_evidence::ObservedSkillEvidence {
                    content_sha256: sha,
                    artifact_revision: binding.artifact_revision.clone(),
                    invoked: true, check_executed: true, evidence_verified: true,
                    check_kind: Some("pinned_input_integrity".into()),
                    criterion_receipt: None,
                });
        }
        team.workers[index].reviewer_binding = Some(binding);
    };
    attach(&mut team, 0, false);
    assert_ne!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).unwrap().contains("reviewer_skill_evidence_unverified"));

    let mut second_a = seat("fresh-a", 2, Some(9.7), SINCE + 3);
    second_a.council.as_mut().unwrap().lens = "lens original-a".into();
    let mut second_b = seat("fresh-b", 2, Some(9.8), SINCE + 4);
    second_b.council.as_mut().unwrap().lens = "lens original-b".into();
    team.workers.extend([second_a, second_b]);
    attach(&mut team, 2, true);
    assert_eq!(council::status(&team).unwrap().state, "passed",
        "only fresh, independently evidenced review can recover this S2 trigger");
    let mut replay = team.clone();
    replay.workers[2].id = "original-a".into();
    assert_ne!(council::status(&replay).unwrap().state, "passed",
        "a reused reviewer identity cannot bypass missing native evidence");
    assert!(finish_refusal(&replay).unwrap().contains("S2 automatic escalation"));
    team.workers[2].reviewer_binding.as_mut().unwrap().skill_evidence.clear();
    assert_ne!(council::status(&team).unwrap().state, "passed",
        "missing evidence on the fresh round also fails the native pass gate");
}

#[test]
fn escalated_native_source_policy_preserves_legacy_modes_and_denies_unimplemented_phase_two() {
    let original = on(9.0, 4, 2);
    assert_eq!(serde_json::to_value(&original).unwrap(),
        json!({"target":9.0,"maxRounds":4,"reviewers":2}));
    let mut direct = on(9.0, 4, 0);
    direct.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];
    direct.strategy = council::CouncilExecutionStrategy::Escalated;
    direct.force_escalation = true;
    assert_eq!(direct.mode(), "m2");
    assert_eq!(direct.automatic_reviewers, 0);
    assert!(direct.validate().is_ok());
    let team = team_with(direct.clone(), vec![
        seat("direct-a", 1, Some(9.3), SINCE + 1),
        seat("direct-b", 1, Some(9.4), SINCE + 2),
    ]);
    assert_eq!(council::status(&team).unwrap().state, "dispatch");
    assert_eq!(council::round_for(&team, &direct, None).unwrap(), 2);
    direct.max_rounds = 1;
    assert!(direct.validate().unwrap_err().contains("at least two"));
    direct.max_rounds = 4;
    direct.strategy = council::CouncilExecutionStrategy::Parallel;
    assert!(direct.validate().unwrap_err().contains("requires the escalated"));
    direct.force_escalation = false;
    direct.strategy = council::CouncilExecutionStrategy::TwoPhase;
    assert!(direct.validate().is_ok());
    direct.max_rounds = 1;
    assert!(direct.validate().unwrap_err().contains("at least two"));
}

#[test]
fn s3_challenge_handoff_requires_genuine_pinned_reports_and_never_transfers_scores() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let parent = store.session(&sid).unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    let mut config = on(9.0, 3, 2);
    config.strategy = council::CouncilExecutionStrategy::TwoPhase;
    team.config.council = Some(config);
    let reports = [
        "Council findings JSON: [{\"severity\":\"medium\",\"category\":\"correctness\",\"title\":\"Missing edge\",\"explanation\":\"The missing edge case requires testing\"}]\nCouncil score: 9.4/10",
        "Council score: 9.5/10",
    ];
    let mut sessions = Vec::new();
    for (index, report) in reports.iter().enumerate() {
        let worker_session = store.create_session(&parent.project_id, "codex", "test-model", "plan").unwrap();
        let mut reviewer = seat(&format!("real-review-{index}"), 1, Some(9.4 + index as f64 * 0.1), team.council_since + index as i64 + 1);
        reviewer.session_id = worker_session.id.clone();
        // Pin the issued worker to the actual native session model before recording authority.
        reviewer.model = "test-model".into();
        let binding = reviewer_security::ReviewerBinding::native(
            &team, &reviewer.id, reviewer.created_at, &reviewer.provider,
            &reviewer.model, reviewer.council.as_ref().unwrap(),
        );
        reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
        store.db.execute(
            "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
             VALUES(?1,?2,?3)",
            rusqlite::params![&sid, &reviewer.id, &worker_session.id],
        ).unwrap();
        reviewer.reviewer_binding = Some(binding);
        store.message(&worker_session.id, "assistant", report).unwrap();
        sessions.push(worker_session.id);
        team.workers.push(reviewer);
    }
    let payload = council::phase_one_challenge_handoff(&store, &team, 2, None).unwrap().unwrap();
    assert!(payload.contains("Missing edge"));
    assert!(payload.contains("reportMessageId"));
    assert!(payload.contains("rootCycleId"));
    assert!(payload.contains("\"evidenceVerified\":false"));
    assert!(!payload.contains("Council score"));
    assert!(!payload.contains("9.4"));
    assert!(!payload.contains("9.5"));
    assert!(council::phase_one_challenge_handoff(&store, &team, 1, None).unwrap().is_none());
    let live = council::reported_findings(&store, &team);
    assert_eq!(live.len(), 1);
    let original_id = live[0].id.clone();
    let report_id = live[0].report_message_id;
    let seat = team.workers[0].council.as_ref().unwrap();
    for changed in [
        format!("{}\n{}", "x".repeat(8192), reports[0]),
        format!("{}\n{}", "\u{00e9}".repeat(4200), reports[0]),
        format!("Council findings JSON: []\n{}", reports[0]),
        "Council findings JSON: [\nCouncil score: 9.4/10".to_string(),
    ] {
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![report_id, changed]).unwrap();
        assert!(!council::scored_report_is_current_for_strategy(
            &store, &sessions[0], seat, council::CouncilExecutionStrategy::TwoPhase),
            "phase-one evidence must remain complete after challenge handoff");
        assert!(council::reported_findings(&store, &team).is_empty(),
            "malformed or oversized phase-one evidence cannot appear as live findings");
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![report_id, reports[0]]).unwrap();
    }
    assert_eq!(council::reported_findings(&store, &team)[0].id, original_id);
    // The original owner row is insufficient if this session also belongs
    // to an ordinary bot delivery, or no longer assesses the task checkout.
    let saved_team = serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap();
    let original_session = store.session(&sessions[0]).unwrap();
    store.db.execute(
        "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
         VALUES('foreign-handoff-owner','Foreign handoff owner',?1,'codex','default','plan',?2,?2)",
        rusqlite::params![&parent.project_id, storage::now()],
    ).unwrap();
    attach_executor_delivery_without_council(&store, &sessions[0], "foreign-handoff-owner");
    for status in ["queued", "completed"] {
        store.db.execute(
            "UPDATE bot_shared_channel_deliveries SET status=?1 WHERE id='executor-only-delivery'",
            [status],
        ).unwrap();
        assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
            .unwrap_err().contains("unlinked native reviewer session"),
            "a {status} Channel delivery cannot also seed a native challenge");
    }
    store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE id='executor-only-delivery'", []).unwrap();
    for tamper in [
        "UPDATE sessions SET worktree_path='foreign-checkout' WHERE id=?1",
        "UPDATE sessions SET worktree_branch='foreign-branch' WHERE id=?1",
        "UPDATE sessions SET status='paused' WHERE id=?1",
        "UPDATE sessions SET status='interrupted' WHERE id=?1",
        "UPDATE sessions SET status='stopped' WHERE id=?1",
        "UPDATE sessions SET status='error' WHERE id=?1",
        "UPDATE sessions SET provider='foreign-provider' WHERE id=?1",
        "UPDATE sessions SET model='foreign-model' WHERE id=?1",
    ] {
        store.db.execute(tamper, [&sessions[0]]).unwrap();
        assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
            .unwrap_err().contains("unlinked native reviewer session"), "{tamper}");
        store.db.execute(
            "UPDATE sessions SET worktree_path=?2,worktree_branch=?3,status=?4,provider=?5,model=?6 WHERE id=?1",
            rusqlite::params![&sessions[0], &original_session.worktree_path,
                &original_session.worktree_branch, &original_session.status,
                &original_session.provider, &original_session.model],
        ).unwrap();
        assert_eq!(council::phase_one_challenge_handoff(&store, &team, 2, None)
            .unwrap().unwrap(), payload, "restoring native authority must restore the same handoff");
    }
    assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), saved_team,
        "denied handoffs must not mutate the persisted root team");
    // A recorded reviewer grant cannot be redirected to a different same-project
    // session, even when the foreign session reports the identical score.
    let foreign = store.create_session(&parent.project_id, "codex", "test-model", "plan").unwrap();
    store.message(&foreign.id, "assistant", reports[0]).unwrap();
    let mut redirected = team.clone();
    redirected.workers[0].session_id = foreign.id;
    assert!(council::phase_one_challenge_handoff(&store, &redirected, 2, None)
        .unwrap_err().contains("unlinked native reviewer session"),
        "S3 must never reveal a same-project foreign session's private findings");
    // Archiving the legitimate reviewer also revokes its historical handoff,
    // even when the scored TeamSnapshot and native grant were not updated.
    store.db.execute("UPDATE sessions SET archived=1 WHERE id=?1", [&sessions[0]]).unwrap();
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
        .unwrap_err().contains("revoked"),
        "an archived native review may not seed another Council phase");
    store.db.execute("UPDATE sessions SET archived=0 WHERE id=?1", [&sessions[0]]).unwrap();
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None).is_ok());
    // Removing the durable owner link must invalidate the report regardless
    // of the old valid authorization record or unchanged score.
    store.db.execute(
        "DELETE FROM architect_workers WHERE parent_session_id=?1
         AND worker_id=?2 AND session_id=?3",
        rusqlite::params![&sid, &team.workers[0].id, &sessions[0]],
    ).unwrap();
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
        .unwrap_err().contains("unlinked native reviewer session"));
    store.db.execute(
        "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
         VALUES(?1,?2,?3)",
        rusqlite::params![&sid, &team.workers[0].id, &sessions[0]],
    ).unwrap();
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None).is_ok());
    // A native-shaped automatic binding is not a recorded S3 grant.
    let binding = team.workers[0].reviewer_binding.as_ref().unwrap();
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1
         AND kind='reviewer_authority' AND worker_id=?2",
        rusqlite::params![&sid, &team.workers[0].id],
    ).unwrap();
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
        .unwrap_err().contains("no recorded native authority"));
    reviewer_security::record_native_authority(&store, &sid, binding).unwrap();
    // A replacement report with the same numeric score cannot hide a new
    // high-severity finding or conflict from the first-phase admission gate.
    for changed in [
        reports[0].replace("\"medium\"", "\"high\""),
        reports[0].replace("\"correctness\"", "\"conflict\""),
    ] {
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![report_id, changed]).unwrap();
        assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
            .unwrap_err().contains("changed native escalation claims"));
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![report_id, reports[0]]).unwrap();
    }
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None).is_ok());
    // Even with persisted passing scores, abandoned or writable work cannot
    // become a phase-two challenge handoff. A conflicting first-phase report
    // must be resolved before fresh reviewers consume its findings.
    for violation in 0..5 {
        let mut invalid = team.clone();
        match violation {
            0 => invalid.workers[0].abandoned = true,
            1 => invalid.workers[0].read_only = false,
            2 => invalid.workers[0].wrote_at = team.council_since + 4,
            3 => invalid.workers[0].council.as_mut().unwrap().reported_conflict = true,
            _ => invalid.workers[1].session_id = invalid.workers[0].session_id.clone(),
        }
        assert!(council::phase_one_challenge_handoff(&store, &invalid, 2, None).is_err(),
            "an unsafe or reused first-phase reviewer must not authorize a challenge handoff: {violation}");
    }
    // A later coordination turn is no longer an authenticated scored report,
    // even if the previous native score remains in the team snapshot.
    store.message(&sessions[0], "coordination", "New phase-one turn").unwrap();
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
        .unwrap_err().contains("cannot locate"));
    let mut stale = team.clone();
    stale.changed_at = team.council_since + 100;
    assert!(council::phase_one_challenge_handoff(&store, &stale, 2, None)
        .unwrap_err().contains("fresh"));
    // A valid score at the tail of an oversized report must not hide findings
    // omitted by a suffix-only SQL read. UTF-8 byte size matters as well.
    for padding in ["x".repeat(8_500), "∑".repeat(3_000)] {
        let long_report = format!(
            "Council findings JSON: [{{\"severity\":\"medium\",\"category\":\"correctness\",\"title\":\"MUST-NOT-DROP\",\"explanation\":\"First-phase gap\"}}]\n{padding}\nCouncil score: 9.4/10"
        );
        store.message(&sessions[0], "assistant", &long_report).unwrap();
        assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
            .unwrap_err().contains("exceeds the bounded native report budget"),
            "S3 must reject a truncated native report before admitting its challengers");
    }
    for report in [
        "Council findings JSON: [\nCouncil score: 9.4/10",
        "Council findings JSON: [{\"severity\":\"high\",\"category\":\"security\",\"title\":\"Unresolved\",\"explanation\":\"Must not be hidden\"}]\nCouncil findings JSON: []\nCouncil score: 9.4/10",
    ] {
        store.message(&sessions[0], "assistant", report).unwrap();
        assert!(council::phase_one_challenge_handoff(&store, &team, 2, None)
            .unwrap_err().contains("malformed or duplicate structured findings"));
    }
    store.message(&sessions[0], "assistant",
        "Council findings JSON: [ ]\nCouncil score: 9.4/10").unwrap();
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None).is_ok());
}

#[test]
fn native_s3_uses_fresh_read_only_challengers_and_never_passes_phase_one_alone() {
    let mut config = on(9.0, 3, 2);
    config.strategy = council::CouncilExecutionStrategy::TwoPhase;
    assert!(config.validate().is_ok());
    let mut team = team_with(config.clone(), vec![
        seat("phase-one-a", 1, Some(9.3), SINCE + 1),
        seat("phase-one-b", 1, Some(9.6), SINCE + 2),
    ]);
    assert_eq!(council::status(&team).unwrap().state, "dispatch");
    assert!(finish_refusal(&team).unwrap().contains("S3 phase one passed"));
    assert_eq!(council::round_for(&team, &config, None).unwrap(), 2);
    let mut second_a = seat("phase-two-a", 2, Some(9.5), SINCE + 3);
    second_a.council.as_mut().unwrap().lens = "lens phase-one-a".into();
    let mut second_b = seat("phase-two-b", 2, Some(9.4), SINCE + 4);
    second_b.council.as_mut().unwrap().lens = "lens phase-one-b".into();
    team.workers.extend([second_a, second_b]);
    assert_eq!(council::status(&team).unwrap().state, "passed");
    assert!(finish_refusal(&team).is_none());
    for index in [0, 3] {
        let mut tampered = team.clone();
        tampered.workers[index].wrote_at = SINCE + 4;
        assert_ne!(council::status(&tampered).unwrap().state, "passed",
            "either S3 phase must reject a reviewer that wrote to the artifact");
    }
    let mut abandoned_challenger = team.clone();
    abandoned_challenger.workers[2].abandoned = true;
    assert_ne!(council::status(&abandoned_challenger).unwrap().state, "passed",
        "an abandoned S3 challenge is not an independent completed review");
    assert!(council::round_for(&team, &config, None).unwrap_err().contains("challenge allocation"));

    // Either phase can report an unresolved contradiction; a numeric score
    // from phase two is not proof that the conflict was independently resolved.
    for index in [0, 3] {
        let mut contradicted = team.clone();
        contradicted.workers[index].council.as_mut().unwrap().reported_conflict = true;
        assert_ne!(council::status(&contradicted).unwrap().state, "passed");
        assert!(finish_refusal(&contradicted).unwrap().contains("S3 two-phase"));
    }

    let mut shared_session = team.clone();
    shared_session.workers[1].session_id = shared_session.workers[0].session_id.clone();
    assert_ne!(council::status(&shared_session).unwrap().state, "passed");

    let mut replay = team.clone();
    replay.workers[2].id = "phase-one-a".into();
    assert_ne!(council::status(&replay).unwrap().state, "passed");
    assert!(finish_refusal(&replay).unwrap().contains("S3 two-phase"));
    let mut reused_session = team.clone();
    reused_session.workers[2].session_id = team.workers[0].session_id.clone();
    assert_ne!(council::status(&reused_session).unwrap().state, "passed",
        "S3 challengers cannot reuse phase-one sessions under new worker IDs");
    let mut shared_challenge_session = team.clone();
    shared_challenge_session.workers[3].session_id = team.workers[2].session_id.clone();
    assert_ne!(council::status(&shared_challenge_session).unwrap().state, "passed",
        "two challenger workers cannot claim the same native session");

    let mut writable = team.clone();
    writable.workers[3].read_only = false;
    assert_ne!(council::status(&writable).unwrap().state, "passed");

    let mut stale = team.clone();
    stale.changed_at = SINCE + 5;
    assert_ne!(council::status(&stale).unwrap().state, "passed");

    let mut below = team.clone();
    below.workers[3].council.as_mut().unwrap().score = Some(8.3);
    assert_ne!(council::status(&below).unwrap().state, "passed");

    let only_first = team_with(config, team.workers[..2].to_vec());
    assert!(finish_refusal(&only_first).unwrap().contains("S3 phase one passed"));
}

#[test]
fn s3_phase_one_conflicts_and_untrusted_scores_cannot_admit_a_challenge_or_finish() {
    let mut config = on(9.0, 3, 2);
    config.strategy = council::CouncilExecutionStrategy::TwoPhase;
    let baseline = team_with(config.clone(), vec![
        seat("initial-security", 1, Some(9.6), SINCE + 1),
        seat("initial-quality", 1, Some(9.5), SINCE + 2),
    ]);
    assert_eq!(council::status(&baseline).unwrap().state, "dispatch");
    assert_eq!(council::round_for(&baseline, &config, None).unwrap(), 2);
    assert!(finish_refusal(&baseline).unwrap().contains("S3 phase one passed"));

    let mut conflict = baseline.clone();
    conflict.workers[0].council.as_mut().unwrap().reported_conflict = true;
    let mut abandoned = baseline.clone();
    abandoned.workers[0].abandoned = true;
    let mut failed = baseline.clone();
    failed.workers[0].status = "error".into();
    let mut writable = baseline.clone();
    writable.workers[0].read_only = false;
    let mut changed = baseline.clone();
    changed.workers[0].files.push("unexpected-write.txt".into());
    let mut out_of_range = baseline.clone();
    out_of_range.workers[0].council.as_mut().unwrap().score = Some(10.1);
    for invalid_score in [10.1, -0.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut invalid = baseline.clone();
        invalid.workers[0].council.as_mut().unwrap().score = Some(invalid_score);
        assert_eq!(council::status(&invalid).unwrap().state, "blocked");
        assert!(finish_refusal(&invalid).unwrap().contains("invalid persisted reviewer score"));
        assert!(council::round_for(&invalid, &config, None).is_err(),
            "a malformed persisted score must not mint a replacement or challenge seat");
    }
    for (case, invalid) in [
        ("unresolved contradiction", conflict),
        ("scored abandoned reviewer", abandoned),
        ("failed reviewer with a retained score", failed),
        ("writable reviewer", writable),
        ("reviewer with changed files", changed),
        ("out-of-range phase-one score", out_of_range),
    ] {
        assert_ne!(council::status(&invalid).unwrap().state, "dispatch",
            "{case} must not advertise an authorized S3 challenge");
        assert!(finish_refusal(&invalid).is_some(),
            "{case} must not allow the Architect to finish after phase one");
        assert_ne!(council::round_for(&invalid, &config, None).ok(), Some(2),
            "{case} must not reserve a phase-two reviewer");
    }
}

#[test]
fn s2_and_s3_reject_abandoned_reviewer_replay_even_when_both_scored_rounds_pass() {
    for strategy in [council::CouncilExecutionStrategy::Escalated, council::CouncilExecutionStrategy::TwoPhase] {
        let mut config = on(9.0, 3, 2);
        config.strategy = strategy;
        config.force_escalation = strategy == council::CouncilExecutionStrategy::Escalated;
        let mut second_a = seat("second-a", 2, Some(9.7), SINCE + 3);
        second_a.council.as_mut().unwrap().lens = "lens first-a".into();
        let mut second_b = seat("second-b", 2, Some(9.8), SINCE + 4);
        second_b.council.as_mut().unwrap().lens = "lens first-b".into();
        let mut team = team_with(config, vec![
            seat("first-a", 1, Some(9.5), SINCE + 1),
            seat("first-b", 1, Some(9.6), SINCE + 2),
            second_a, second_b,
        ]);
        assert_eq!(council::status(&team).unwrap().state, "passed", "{strategy:?} baseline");
        for index in [0, 2] {
            let mut over_range = team.clone();
            over_range.workers[index].council.as_mut().unwrap().score = Some(10.1);
            assert_ne!(council::status(&over_range).unwrap().state, "passed",
                "{strategy:?} must not approve a 10.1 score in either native wave");
        }
        for index in [0, 2] {
            let mut changed = team.clone();
            changed.workers[index].files.push("unexpected-reviewer-write.rs".into());
            assert_ne!(council::status(&changed).unwrap().state, "passed",
                "{strategy:?} must reject a scored reviewer with recorded changes in either wave");
        }
        let mut abandoned = seat("discarded-first", 1, None, SINCE + 5);
        abandoned.council.as_mut().unwrap().lens = "lens first-a".into();
        abandoned.abandoned = true;
        abandoned.status = "stopped".into();
        abandoned.session_id = "revoked-native-session".into();
        team.workers.push(abandoned);
        assert_eq!(council::status(&team).unwrap().state, "passed",
            "{strategy:?} must not reject legitimate fresh scores merely because a discarded attempt exists");

        let mut absent_retired_session = team.clone();
        absent_retired_session.workers.last_mut().unwrap().session_id.clear();
        assert_ne!(council::status(&absent_retired_session).unwrap().state, "passed",
            "{strategy:?} cannot treat a retired attempt without a native session as independent");
        let mut absent_first_session = team.clone();
        absent_first_session.workers[0].session_id.clear();
        assert_ne!(council::status(&absent_first_session).unwrap().state, "passed",
            "{strategy:?} cannot approve a missing first-wave native reviewer session");

        let mut session_replay = team.clone();
        session_replay.workers[2].session_id = "revoked-native-session".into();
        assert_ne!(council::status(&session_replay).unwrap().state, "passed",
            "{strategy:?} cannot reuse a discarded first-wave session as an independent reviewer");
        let mut identity_replay = team;
        identity_replay.workers[2].id = "discarded-first".into();
        assert_ne!(council::status(&identity_replay).unwrap().state, "passed",
            "{strategy:?} cannot reuse a discarded first-wave worker identity");
    }
}

#[test]
fn unforced_s2_rejects_untriggered_and_replayed_clean_waves() {
    let mut config = on(9.0, 4, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    let mut second_a = seat("on-demand-second-a", 2, Some(9.8), SINCE + 3);
    second_a.council.as_mut().unwrap().lens = "lens on-demand-first-a".into();
    let mut second_b = seat("on-demand-second-b", 2, Some(9.7), SINCE + 4);
    second_b.council.as_mut().unwrap().lens = "lens on-demand-first-b".into();
    let mut team = team_with(config, vec![
        seat("on-demand-first-a", 1, Some(9.6), SINCE + 1),
        seat("on-demand-first-b", 1, Some(9.5), SINCE + 2),
        second_a, second_b,
    ]);
    assert_ne!(council::status(&team).unwrap().state, "passed",
        "an unforced second wave must not be accepted without a first-wave trigger");
    assert_ne!(council::status(&team).unwrap().state, "dispatch",
        "an unsupported second wave must not advertise further review");
    assert!(finish_refusal(&team).is_some());

    let mut first_only = team.clone();
    first_only.workers.truncate(2);
    assert_eq!(council::status(&first_only).unwrap().state, "passed");
    assert!(council::round_for(&first_only, first_only.config.council.as_ref().unwrap(), None)
        .is_err(), "a clean first wave cannot launch a spontaneous second wave");
    first_only.workers[0].council.as_mut().unwrap().score = Some(8.4);
    assert_eq!(council::status(&first_only).unwrap().state, "dispatch");
    assert_eq!(council::round_for(&first_only, first_only.config.council.as_ref().unwrap(), None)
        .unwrap(), 2, "a genuine below-target first wave admits fresh S2 reviewers");

    team.workers[0].council.as_mut().unwrap().score = Some(8.4);
    assert_eq!(council::status(&team).unwrap().state, "passed",
        "a fresh, clean wave may resolve a real below-target S2 trigger");
    assert!(council::round_for(&team, team.config.council.as_ref().unwrap(), None)
        .is_err(), "a clean second wave cannot start an unsupported third wave");

    let mut third_a = seat("on-demand-third-a", 3, Some(9.8), SINCE + 5);
    third_a.council.as_mut().unwrap().lens = "lens on-demand-first-a".into();
    let mut third_b = seat("on-demand-third-b", 3, Some(9.8), SINCE + 6);
    third_b.council.as_mut().unwrap().lens = "lens on-demand-first-b".into();
    team.workers.extend([third_a, third_b]);
    assert_ne!(council::status(&team).unwrap().state, "passed",
        "a third wave may not reuse an earlier trigger after a clean second wave");
    assert!(finish_refusal(&team).is_some());

    let mut triggered_third = team.clone();
    triggered_third.workers.truncate(4);
    triggered_third.workers[2].council.as_mut().unwrap().score = Some(8.2);
    assert_eq!(council::status(&triggered_third).unwrap().state, "dispatch");
    assert_eq!(council::round_for(
        &triggered_third, triggered_third.config.council.as_ref().unwrap(), None,
    ).unwrap(), 3, "a second genuine failure authorizes a fresh bounded third wave");
    team.workers[2].council.as_mut().unwrap().score = Some(8.2);
    assert_eq!(council::status(&team).unwrap().state, "passed",
        "a second distinct below-target wave may trigger a third independent S2 review");

    // A later genuine trigger cannot authorize an earlier unsupported wave.
    // All three rounds have distinct identities and no artifact change.
    team.workers[0].council.as_mut().unwrap().score = Some(9.6);
    assert_ne!(council::status(&team).unwrap().state, "passed",
        "a failing second wave must not launder its own untriggered admission");
    assert!(finish_refusal(&team).is_some(),
        "terminal settlement must reject the unsupported escalation history");

    team.workers.truncate(4);
    assert_ne!(council::status(&team).unwrap().state, "dispatch",
        "an invalid historical wave must not advertise another review");
    assert!(council::round_for(&team, team.config.council.as_ref().unwrap(), None)
        .is_err(), "the dispatcher must not extend an unsupported escalation history");
}

#[test]
fn unforced_s2_later_numeric_trigger_cannot_erase_historical_findings() {
    let mut config = on(9.0, 4, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    for conflict in [false, true] {
        let mut first = seat("original-a", 1, Some(9.8), SINCE + 1);
        let report = first.council.as_mut().unwrap();
        report.reported_conflict = conflict;
        report.reported_severe_finding = !conflict;
        let mut second_a = seat("second-a", 2, Some(8.2), SINCE + 4);
        second_a.council.as_mut().unwrap().lens = "lens original-a".into();
        let mut second_b = seat("second-b", 2, Some(9.8), SINCE + 5);
        second_b.council.as_mut().unwrap().lens = "lens original-b".into();
        let mut team = team_with(config.clone(), vec![
            first, seat("original-b", 1, Some(9.8), SINCE + 2), second_a, second_b,
        ]);
        assert_eq!(council::status(&team).unwrap().state, "fixing");
        assert!(council::round_for(&team, &config, None).is_err(),
            "a later numeric trigger cannot authorize another wave while a historical finding remains uncorrected");

        let mut third_a = seat("third-a", 3, Some(9.8), SINCE + 6);
        third_a.council.as_mut().unwrap().lens = "lens original-a".into();
        let mut third_b = seat("third-b", 3, Some(9.8), SINCE + 7);
        third_b.council.as_mut().unwrap().lens = "lens original-b".into();
        team.workers.extend([third_a, third_b]);
        assert_ne!(council::status(&team).unwrap().state, "passed");
        assert!(finish_refusal(&team).is_some());
        let mut limited = team.clone();
        limited.config.council.as_mut().unwrap().max_rounds = 3;
        assert!(finish_refusal(&limited).is_some(),
            "the round ceiling cannot authorize unresolved findings");

        // A real correction before the fresh second and third waves permits
        // the numeric trigger to be resolved by the independent third wave.
        team.changed_at = SINCE + 3;
        assert_eq!(council::status(&team).unwrap().state, "passed");
        assert!(finish_refusal(&team).is_none());
    }
}

#[test]
fn flat_s2_malformed_score_history_never_admits_or_approves_a_fresh_wave() {
    for forced in [false, true] {
        let mut config = on(9.0, 4, 2);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.force_escalation = forced;
        let baseline = team_with(config.clone(), vec![
            seat("initial-security", 1, Some(if forced { 9.6 } else { 8.0 }), SINCE + 1),
            seat("initial-quality", 1, Some(9.5), SINCE + 2),
        ]);
        assert_eq!(council::round_for(&baseline, &config, None).unwrap(), 2);
        let mut fresh_a = seat("fresh-security", 2, Some(9.7), SINCE + 3);
        fresh_a.council.as_mut().unwrap().lens = "lens initial-security".into();
        let mut fresh_b = seat("fresh-quality", 2, Some(9.8), SINCE + 4);
        fresh_b.council.as_mut().unwrap().lens = "lens initial-quality".into();
        let mut complete = baseline.clone();
        complete.workers.extend([fresh_a, fresh_b]);
        assert_eq!(council::status(&complete).unwrap().state, "passed");
        for malformed in [-0.1, 10.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut pending = baseline.clone();
            pending.workers[0].council.as_mut().unwrap().score = Some(malformed);
            assert_eq!(council::status(&pending).unwrap().state, "blocked");
            assert!(council::round_for(&pending, &config, None).is_err(),
                "malformed evidence cannot mint another reviewer");
            assert!(finish_refusal(&pending).unwrap().contains("invalid persisted reviewer score"));

            let mut restored = complete.clone();
            restored.workers[0].council.as_mut().unwrap().score = Some(malformed);
            assert_eq!(council::status(&restored).unwrap().state, "blocked",
                "a fresh high score cannot conceal a corrupted previous wave");
            assert!(finish_refusal(&restored).unwrap().contains("invalid persisted reviewer score"));
            assert!(council::round_for(&restored, &config, None).is_err());
        }
    }
}

/// The unforced S2 branch must distinguish a clean wave from a genuine
/// low-score trigger in every flat mode. Exercise issued native sessions,
/// task receipts and both outcomes rather than only the forced S2 matrix.
#[test]
fn root_m1_m2_m3_on_demand_s2_native_callbacks_require_a_real_trigger() {
    for (mode, direct_count, automatic_count) in [
        ("m1", 0_usize, 0_usize),
        ("m2", 2_usize, 0_usize),
        ("m3", 1_usize, 1_usize),
    ] {
        for triggered in [false, true] {
            crate::providers::with_test_executable_override("codex", || {
                let (state, sid) = state_fixture();
                {
                    let store = state.store.lock().unwrap();
                    let project = store.session(&sid).unwrap().project_id;
                    for index in 0..direct_count {
                        let bot_id = format!("direct-{index}");
                        store.db.execute(
                            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                             VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                            rusqlite::params![bot_id, project, storage::now()],
                        ).unwrap();
                    }
                    let mut config = on(9.0, 3, 0);
                    config.reviewer_bot_ids =
                        (0..direct_count).map(|index| format!("direct-{index}")).collect();
                    config.automatic_reviewers = automatic_count;
                    config.strategy = council::CouncilExecutionStrategy::Escalated;
                    assert_eq!(config.mode(), mode);
                    config.validate().unwrap();
                    let mut root = load(&store, &sid).unwrap().unwrap();
                    root.config.council = Some(config);
                    root.status = "ready".into();
                    root.round = 0;
                    save(&store, &mut root).unwrap();
                }
                let (started, _) = start_state(
                    &state, &sid, "Verify native on-demand review callbacks", None, None,
                ).unwrap();
                let (project, artifact, request) = {
                    let store = state.store.lock().unwrap();
                    let project = store.session(&sid).unwrap().project_id;
                    let artifact = "e".repeat(64);
                    let request = council_requests::admit_native_task(
                        &store, &sid, &project, "on-demand-matrix", &artifact,
                    ).unwrap();
                    (project, artifact, request)
                };
                let automatic = if mode == "m1" { 2 } else { automatic_count };
                let waves = if triggered { 2 } else { 1 };
                for round in 1..=waves {
                    let mut assignments = Vec::new();
                    for index in 0..direct_count {
                        let mut reviewer = reviewer_assignment(
                            &format!("round-{round}-direct-{index}"),
                            &format!("Direct criterion {index}"),
                        );
                        reviewer["councilReviewerSource"] = json!("direct_bot");
                        assignments.push(reviewer);
                    }
                    for index in 0..automatic {
                        let mut reviewer = reviewer_assignment(
                            &format!("round-{round}-automatic-{index}"),
                            &format!("Automatic criterion {index}"),
                        );
                        if mode != "m1" {
                            reviewer["councilReviewerSource"] = json!("automatic");
                        }
                        assignments.push(reviewer);
                    }
                    call(&state, &sid, "pandacode_dispatch_workers",
                        json!({"assignments": assignments})).unwrap();
                    for index in 0..(direct_count + automatic) {
                        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
                        let (run, _) = claim(&state, action);
                        assert!(run.config.reviewer_boundary);
                        let score = if triggered && round == 1 && index == 0 { 8.0 } else { 9.7 };
                        finish(&state, &run, &format!(
                            "Independent native S2 review.\nCouncil score: {score}/10"
                        ), true);
                    }
                    if round < waves {
                        let pending = saved(&state, &sid);
                        assert_eq!(council::status(&pending).unwrap().state, "dispatch",
                            "{mode}: a real low score must admit a fresh wave");
                        let store = state.store.lock().unwrap();
                        assert!(!verified_council_pass(&store, &pending));
                        assert!(council_requests::record_native_terminal(
                            &store, &sid, &project, "on-demand-matrix", &artifact, &request.request_id,
                        ).is_err(), "{mode}: a triggering wave cannot issue a terminal receipt");
                    }
                }
                let snapshot = saved(&state, &sid);
                assert_eq!(council::status(&snapshot).unwrap().state, "passed");
                assert!(council::round_for(
                    &snapshot, snapshot.config.council.as_ref().unwrap(), None,
                ).is_err(), "{mode}: a clean wave must not authorize additional review");
                let (settled, _) = dispatch_state(
                    &state, &sid, started.generation, "pandacode_finish_team",
                    json!({"summary":"Native S2 review completed"}),
                    &std::sync::atomic::AtomicBool::new(false),
                ).unwrap();
                assert_eq!(settled["completed"], true);
                let store = state.store.lock().unwrap();
                let receipt = council_requests::record_native_terminal(
                    &store, &sid, &project, "on-demand-matrix", &artifact, &request.request_id,
                ).unwrap();
                assert_eq!(receipt.outcome, "passed");
                assert_eq!(receipt.reviewed_round, Some(waves));
                let mut ids = std::collections::HashSet::new();
                for worker in snapshot.workers.iter().filter(|worker| worker.council.is_some()) {
                    assert!(ids.insert(worker.session_id.as_str()));
                    let binding = worker.reviewer_binding.as_ref().unwrap();
                    assert!(reviewer_security::validate_recorded_authority(
                        &store, &sid, binding,
                    ).is_ok());
                    assert_eq!(council::latest_score(&store, &worker.session_id),
                        worker.council.as_ref().unwrap().score);
                }
                assert_eq!(ids.len(), waves * (direct_count + automatic));
                assert_eq!(council_requests::read_native_terminal(
                    &store, &sid, &project, "on-demand-matrix", &artifact, &request.request_id,
                ).unwrap(), receipt);
            });
        }
    }
}

#[test]
fn automatic_s2_clean_wave_rejects_scored_reviewer_file_changes() {
    let mut config = on(9.0, 3, 2);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    let clean = team_with(config, vec![
        seat("s2-first", 1, Some(9.7), SINCE + 1),
        seat("s2-second", 1, Some(9.6), SINCE + 2),
    ]);
    assert_eq!(council::status(&clean).unwrap().state, "passed");
    let mut changed = clean;
    changed.workers[0].files.push("unexpected-reviewer-write.rs".into());
    assert_ne!(council::status(&changed).unwrap().state, "passed",
        "an automatic S2 wave cannot approve a scored reviewer that modified files");
}

#[test]
fn s3_selected_bots_can_cross_challenge_only_with_new_native_worker_sessions() {
    let mut config = on(9.0, 3, 0);
    config.reviewer_bot_ids = vec!["reviewer-a".into(), "reviewer-b".into()];
    config.strategy = council::CouncilExecutionStrategy::TwoPhase;
    assert!(config.validate().is_ok());
    let mut first_a = seat("first-a", 1, Some(9.6), SINCE + 1);
    first_a.council.as_mut().unwrap().lens = "Security".into();
    let mut first_b = seat("first-b", 1, Some(9.5), SINCE + 2);
    first_b.council.as_mut().unwrap().lens = "Architecture".into();
    let mut second_a = seat("second-a", 2, Some(9.7), SINCE + 3);
    second_a.council.as_mut().unwrap().lens = "Architecture".into();
    let mut second_b = seat("second-b", 2, Some(9.8), SINCE + 4);
    second_b.council.as_mut().unwrap().lens = "Security".into();
    let mut team = team_with(config, vec![first_a, first_b, second_a, second_b]);
    for (index, bot_id) in ["reviewer-a", "reviewer-b", "reviewer-a", "reviewer-b"].iter().enumerate() {
        let worker = &team.workers[index];
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &worker.id, worker.created_at, &worker.provider,
            &worker.model, worker.council.as_ref().unwrap(),
        );
        binding.reviewer_bot_id = Some((*bot_id).into());
        team.workers[index].reviewer_binding = Some(binding);
    }
    assert_eq!(council::phase_one_selected_bot_ids(&team).len(), 2);
    assert_eq!(council::status(&team).unwrap().state, "passed",
        "fresh native worker sessions can challenge each other's reports without adding sources");

    // Neither phase can forge a missing selected bot as an automatic seat.
    // The status gate enforces native source identity, not only a 2-seat count.
    let mut wrong_source = team.clone();
    wrong_source.workers[3].reviewer_binding.as_mut().unwrap().reviewer_bot_id = None;
    assert_ne!(council::status(&wrong_source).unwrap().state, "passed");
    let mut wrong_first_source = team.clone();
    wrong_first_source.workers[0].reviewer_binding.as_mut().unwrap().reviewer_bot_id = None;
    assert_ne!(council::status(&wrong_first_source).unwrap().state, "passed");

    // Reusing the same native worker is never a fresh phase, regardless of
    // which selected bot or lens it claims to represent.
    let mut replay = team.clone();
    replay.workers[3].id = "first-b".into();
    assert_ne!(council::status(&replay).unwrap().state, "passed");

    // Both challengers claiming one bot leaves that bot's own report without
    // a distinct challenger, and must not unlock the native gate.
    team.workers[3].reviewer_binding.as_mut().unwrap().reviewer_bot_id = Some("reviewer-a".into());
    assert_ne!(council::status(&team).unwrap().state, "passed");
}

#[test]
fn s3_selected_challengers_receive_only_authenticated_peer_reports() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let parent = store.session(&sid).unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    let mut config = on(9.0, 3, 0);
    config.strategy = council::CouncilExecutionStrategy::TwoPhase;
    config.reviewer_bot_ids = vec!["security".into(), "quality".into()];
    team.config.council = Some(config);
    let reports = [
        ("security", "Security", r#"Council findings JSON: [{"severity":"medium","category":"authorization","title":"SECURITY-ONLY","explanation":"Check missing authorization"}]
Council score: 9.4/10"#),
        ("quality", "Quality", r#"Council findings JSON: [{"severity":"medium","category":"testing","title":"QUALITY-ONLY","explanation":"Check missing edge test"}]
Council score: 9.4/10"#),
    ];
    for (index, (bot_id, lens, report)) in reports.iter().enumerate() {
        let session = store.create_session(&parent.project_id, "codex", "test-model", "plan").unwrap();
        let mut reviewer = seat(&format!("first-{bot_id}"), 1, Some(9.4), team.council_since + index as i64 + 1);
        reviewer.session_id = session.id.clone();
        reviewer.model = "test-model".into();
        reviewer.council.as_mut().unwrap().lens = (*lens).into();
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &reviewer.id, reviewer.created_at, &reviewer.provider,
            &reviewer.model, reviewer.council.as_ref().unwrap(),
        );
        binding.reviewer_bot_id = Some((*bot_id).into());
        binding.roster_bot_ids = vec!["security".into(), "quality".into()];
        binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
            bot_created_at: None,
            name: (*bot_id).into(), role: String::new(),
            instructions: String::new(), goals: String::new(),
            soul: String::new(), reasoning_effort: String::new(),
            skill_ids: Vec::new(),
        });
        reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
        // The native report must have the same durable session ownership as
        // the issued grant; a TeamSnapshot alone is not an authority link.
        store.db.execute(
            "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
             VALUES(?1,?2,?3)",
            rusqlite::params![&sid, &reviewer.id, &session.id],
        ).unwrap();
        reviewer.reviewer_binding = Some(binding);
        store.message(&session.id, "assistant", report).unwrap();
        team.workers.push(reviewer);
    }
    let security = council::phase_one_challenge_handoff(&store, &team, 2, Some("security")).unwrap().unwrap();
    assert!(security.contains("QUALITY-ONLY"));
    assert!(!security.contains("SECURITY-ONLY"));
    let quality = council::phase_one_challenge_handoff(&store, &team, 2, Some("quality")).unwrap().unwrap();
    assert!(quality.contains("SECURITY-ONLY"));
    assert!(!quality.contains("QUALITY-ONLY"));
    // Model/provider drift must block every challenger, including the author
    // whose own report would otherwise be filtered from the handoff.
    let original = store.session(&team.workers[0].session_id).unwrap();
    for tamper in [
        "UPDATE sessions SET provider='foreign-provider' WHERE id=?1",
        "UPDATE sessions SET model='foreign-model' WHERE id=?1",
    ] {
        store.db.execute(tamper, [&team.workers[0].session_id]).unwrap();
        for challenger in ["security", "quality"] {
            assert!(council::phase_one_challenge_handoff(&store, &team, 2, Some(challenger))
                .unwrap_err().contains("unlinked native reviewer session"));
        }
        store.db.execute(
            "UPDATE sessions SET provider=?2,model=?3 WHERE id=?1",
            rusqlite::params![&team.workers[0].session_id, &original.provider, &original.model],
        ).unwrap();
        assert_eq!(council::phase_one_challenge_handoff(&store, &team, 2, Some("security"))
            .unwrap().unwrap(), security);
        assert_eq!(council::phase_one_challenge_handoff(&store, &team, 2, Some("quality"))
            .unwrap().unwrap(), quality);
    }
    // Validate even a report excluded from this challenger's payload: a
    // revoked first-wave author cannot silently disappear behind filtering.
    store.db.execute(
        "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
         VALUES('foreign-selected-handoff-owner','Foreign selected handoff owner',?1,'codex','default','plan',?2,?2)",
        rusqlite::params![&parent.project_id, storage::now()],
    ).unwrap();
    attach_executor_delivery_without_council(&store, &team.workers[0].session_id,
        "foreign-selected-handoff-owner");
    for challenger in ["security", "quality"] {
        assert!(council::phase_one_challenge_handoff(&store, &team, 2, Some(challenger))
            .unwrap_err().contains("unlinked native reviewer session"),
            "a Channel-owned first-phase report cannot authorize {challenger}");
    }
    store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE id='executor-only-delivery'", []).unwrap();
    assert_eq!(council::phase_one_challenge_handoff(&store, &team, 2, Some("security"))
        .unwrap().unwrap(), security);
    assert_eq!(council::phase_one_challenge_handoff(&store, &team, 2, Some("quality"))
        .unwrap().unwrap(), quality);
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, Some("unselected")).unwrap_err().contains("not enabled"));
    assert!(council::phase_one_challenge_handoff(&store, &team, 2, None).unwrap_err().contains("not enabled"));
}

#[test]
fn automatic_council_rejects_explicit_single_seat_in_all_strategies() {
    for strategy in [
        council::CouncilExecutionStrategy::Parallel,
        council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase,
    ] {
        let mut config = on(9.0, 3, 1);
        config.strategy = strategy;
        assert!(config.validate().unwrap_err().contains("at least two"),
            "an explicit single reviewer cannot satisfy the root quorum");
        config.reviewers = 0;
        assert_eq!(config.needed(), 2);
        assert!(config.validate().is_ok(), "the original automatic mode remains valid");
        config.reviewers = 2;
        assert!(config.validate().is_ok(), "two explicit seats remain valid");
    }
}

#[test]
fn seven_native_source_combinations_have_distinct_modes_without_unsafe_child_dispatch() {
    let nested = |id: &str| council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: id.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 3,
    };
    for (mode, direct, children, automatic) in [
        ("m1", 0, 0, 0), ("m2", 2, 0, 0), ("m3", 1, 0, 1),
        ("m4", 0, 2, 0), ("m5", 0, 1, 1), ("m6", 1, 1, 0), ("m7", 1, 1, 1),
    ] {
        let mut config = on(9.0, 3, 0);
        config.reviewer_bot_ids = (0..direct).map(|i| format!("direct-{i}")).collect();
        config.nested_bot_reviewers = (0..children).map(|i| nested(&format!("child-{i}"))).collect();
        config.automatic_reviewers = automatic;
        assert_eq!(config.mode(), mode);
        assert!(config.needed() >= 2 && config.needed() <= 8);
        // Orthogonal strategy selection must preserve source identity and
        // fail-closed nested admission in all 21 combinations, never invent
        // a completed child review or an automatically added reviewer.
        for strategy in [
            council::CouncilExecutionStrategy::Parallel,
            council::CouncilExecutionStrategy::Escalated,
            council::CouncilExecutionStrategy::TwoPhase,
        ] {
            config.strategy = strategy;
            assert!(config.validate().is_ok(), "{mode}/{strategy:?} preflight");
            let team = team_with(config.clone(), vec![]);
            let inspected = council::inspection(&team, false).unwrap();
            assert_eq!(inspected.mode, mode);
            assert_eq!(inspected.strategy, strategy);
            assert!(!inspected.verified_pass, "{mode}/{strategy:?} cannot invent approval");
            assert!(inspected.attempts.is_empty(), "{mode}/{strategy:?} cannot invent workers");
            if children > 0 {
                assert_eq!(council::status(&team).unwrap().state, "blocked");
                let source = council::reviewer_source_for(
                    &team,
                    &CouncilSeat { round: 1, lens: "Security".into(), score: None, started_at: 0, closed_by_selection: false, reported_severe_finding: false, reported_conflict: false },
                    None, None,
                );
                match (mode, strategy) {
                    ("m5", council::CouncilExecutionStrategy::Parallel | council::CouncilExecutionStrategy::Escalated | council::CouncilExecutionStrategy::TwoPhase) =>
                        assert_eq!(source.unwrap(), council::CouncilReviewerSource::Automatic),
                    ("m6", council::CouncilExecutionStrategy::Parallel | council::CouncilExecutionStrategy::Escalated | council::CouncilExecutionStrategy::TwoPhase) =>
                        assert_eq!(source.unwrap(), council::CouncilReviewerSource::DirectBot),
                    ("m7", council::CouncilExecutionStrategy::Parallel | council::CouncilExecutionStrategy::Escalated | council::CouncilExecutionStrategy::TwoPhase) =>
                        assert!(source.unwrap_err().contains("councilReviewerSource")),
                    _ => assert!(source.unwrap_err().contains("child_council_unavailable")),
                }
                if strategy == council::CouncilExecutionStrategy::TwoPhase {
                    let challenge = council::reviewer_source_for(
                        &team,
                        &CouncilSeat { round: 2, lens: "Security".into(), score: None, started_at: 0, closed_by_selection: false, reported_severe_finding: false, reported_conflict: false },
                        None, None,
                    );
                    assert!(challenge.unwrap_err().contains("child_council_unavailable"),
                        "{mode}/S3 must not dispatch unimplemented native root or child challengers");
                }
                if strategy == council::CouncilExecutionStrategy::Escalated {
                    let second_wave = council::reviewer_source_for(
                        &team,
                        &CouncilSeat { round: 2, lens: "Security".into(), score: None, started_at: 0, closed_by_selection: false, reported_severe_finding: false, reported_conflict: false },
                        None, None,
                    );
                    assert!(second_wave.unwrap_err().contains("child_council_unavailable"),
                        "{mode}/S2 must not dispatch an unimplemented fresh hierarchy");
                }
            } else {
                assert_ne!(inspected.status.state, "passed");
            }
        }
    }
}



#[test]
fn all_21_modes_and_strategies_create_frozen_native_task_reservations_without_a_verdict() {
    for (mode, direct_count, child_count, automatic_count) in [
        ("m1", 0, 0, 0), ("m2", 2, 0, 0), ("m3", 1, 0, 1),
        ("m4", 0, 2, 0), ("m5", 0, 1, 1), ("m6", 1, 1, 0),
        ("m7", 1, 1, 1),
    ] {
        for strategy in [
            council::CouncilExecutionStrategy::Parallel,
            council::CouncilExecutionStrategy::Escalated,
            council::CouncilExecutionStrategy::TwoPhase,
        ] {
            let (state, sid) = state_fixture();
            {
                let store = state.store.lock().unwrap();
                let project = store.session(&sid).unwrap().project_id;
                let bot_ids = (0..direct_count).map(|i| format!("direct-{i}"))
                    .chain((0..child_count).map(|i| format!("child-{i}")))
                    .collect::<Vec<_>>();
                for bot in &bot_ids {
                    store.db.execute(
                        "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                         VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                        rusqlite::params![bot, project, storage::now()],
                    ).unwrap();
                }
                let mut config = on(9.0, 3, 0);
                config.strategy = strategy;
                config.reviewer_bot_ids = (0..direct_count)
                    .map(|i| format!("direct-{i}")).collect();
                config.nested_bot_reviewers = (0..child_count)
                    .map(|i| council::CouncilNestedReviewer {
                        escalation_policy: Default::default(),
                        bot_id: format!("child-{i}"), child_reviewers: 2,
                        child_target: 9.0, child_max_rounds: 2,
                    }).collect();
                config.automatic_reviewers = automatic_count;
                assert_eq!(config.mode(), mode);
                config.validate().unwrap();
                let mut root = load(&store, &sid).unwrap().unwrap();
                root.config.council = Some(config);
                root.status = "ready".into();
                root.round = 0;
                save(&store, &mut root).unwrap();
            }
            let (started, _) = start_state(
                &state, &sid, "Review a frozen native task", None, None,
            ).unwrap();
            assert!(started.council_since > 0, "{mode}/{strategy:?}");
            let store = state.store.lock().unwrap();
            let root = load(&store, &sid).unwrap().unwrap();
            let reservations = child_council::inspect(&store, &root).unwrap();
            assert_eq!(reservations.len(), child_count, "{mode}/{strategy:?}");
            let distinct = reservations.iter().map(|child| child.child_session_id.as_str())
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(distinct.len(), child_count, "{mode}/{strategy:?}");
            for child in &reservations {
                assert_eq!(child.root_cycle_id,
                    format!("{}:{}", sid, root.council_since), "{mode}/{strategy:?}");
                let child_team = load(&store, &child.child_session_id).unwrap().unwrap();
                assert_eq!(child_team.status, "blocked", "{mode}/{strategy:?}");
                assert!(child_team.workers.is_empty(),
                    "{mode}/{strategy:?} cannot dispatch leaves before the root barrier");
                assert_eq!(parent_of(&store, &child.child_session_id).unwrap().as_deref(),
                    Some(sid.as_str()), "{mode}/{strategy:?}");
            }
            let recorded: i64 = store.db.query_row(
                "SELECT COUNT(*) FROM architect_requests
                 WHERE parent_session_id=?1 AND kind='council_child'",
                [&sid], |row| row.get(0),
            ).unwrap();
            assert_eq!(recorded, child_count as i64, "{mode}/{strategy:?}");
            let inspected = council_inspection_state(&store, &sid).unwrap().unwrap();
            assert_eq!(inspected.mode, mode);
            assert_eq!(inspected.strategy, strategy);
            assert!(!inspected.verified_pass && !verified_council_pass(&store, &root),
                "{mode}/{strategy:?} cannot pass from reservation-only state");
            // The reusable native task boundary must be operational in every
            // source/strategy combination without converting mere reservations
            // (including child reservations) into a synthetic terminal pass.
            let project = store.session(&sid).unwrap().project_id;
            let artifact = "d".repeat(64);
            let request = council_requests::admit_native_task(
                &store, &sid, &project, "matrix-task", &artifact,
            ).unwrap();
            let task = council_requests::inspect_native_task(
                &store, &sid, &project, "matrix-task", &artifact, &request.request_id,
            ).unwrap();
            assert_eq!(task.request, request, "{mode}/{strategy:?}");
            assert!(!task.native.verified_pass, "{mode}/{strategy:?}");
            let denied = council_requests::record_native_terminal(
                &store, &sid, &project, "matrix-task", &artifact, &request.request_id,
            ).unwrap_err();
            assert!(denied.contains("no independently verified root Council pass"),
                "{mode}/{strategy:?}: {denied}");
            assert!(council_requests::read_native_terminal(
                &store, &sid, &project, "matrix-task", &artifact, &request.request_id,
            ).is_err(), "{mode}/{strategy:?} cannot expose an unissued terminal receipt");
        }
    }
}

#[test]
fn m3_root_never_admits_forged_partial_sources_in_any_strategy() {
    for strategy in [
        council::CouncilExecutionStrategy::Parallel,
        council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase,
    ] {
        let mut config = on(9.0, 3, 0);
        config.reviewer_bot_ids = vec!["selected-reviewer".into()];
        config.automatic_reviewers = 1;
        config.strategy = strategy;
        let mut team = team_with(config, vec![]);
        let mut direct = seat("m3-direct", 1, None, SINCE + 1);
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &direct.id, direct.created_at, &direct.provider, &direct.model,
            direct.council.as_ref().unwrap(),
        );
        binding.reviewer_bot_id = Some("selected-reviewer".into());
        binding.roster_bot_ids = vec!["selected-reviewer".into()];
        binding.required_reviewers = Some(2);
        binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
            bot_created_at: None,
            name: "Selected reviewer".into(), role: "Security".into(),
            instructions: String::new(), goals: String::new(), soul: String::new(),
            reasoning_effort: String::new(), skill_ids: vec![],
        });
        direct.reviewer_binding = Some(binding);
        team.workers.push(direct);
        assert_eq!(council::status(&team).unwrap().state, "dispatch");
        assert_eq!(council::round_for(&team, team.config.council.as_ref().unwrap(), None).unwrap(), 1);
        for invalid in ["unbound", "foreign"] {
            let mut corrupted = team.clone();
            if invalid == "unbound" {
                corrupted.workers[0].reviewer_binding = None;
            } else {
                corrupted.workers[0].reviewer_binding.as_mut().unwrap().reviewer_bot_id =
                    Some("foreign-reviewer".into());
            }
            assert_ne!(council::status(&corrupted).unwrap().state, "dispatch",
                "{strategy:?}/{invalid} must not advertise native reviewer admission");
            assert!(council::round_for(
                &corrupted, corrupted.config.council.as_ref().unwrap(), None,
            ).is_err(), "{strategy:?}/{invalid} must not issue another reviewer slot");
        }
        let mut automatic = seat("m3-automatic", 1, None, SINCE + 2);
        automatic.reviewer_binding = Some(reviewer_security::ReviewerBinding::native(
            &team, &automatic.id, automatic.created_at, &automatic.provider,
            &automatic.model, automatic.council.as_ref().unwrap(),
        ));
        team.workers.push(automatic);
        assert_eq!(council::status(&team).unwrap().state, "dispatch",
            "a valid, unfinished M3 roster must still allow its native review");
        assert_eq!(council::round_for(
            &team, team.config.council.as_ref().unwrap(), None,
        ).unwrap(), 1);
        // Partially issued M3/M7 rounds cannot dispatch a fresh reviewer if
        // two selected sources alias the same native worker or session.
        for alias in ["worker", "session", "empty_worker", "empty_session"] {
            let mut corrupted = team.clone();
            match alias {
                "worker" => corrupted.workers[1].id = corrupted.workers[0].id.clone(),
                "session" => corrupted.workers[1].session_id = corrupted.workers[0].session_id.clone(),
                "empty_worker" => corrupted.workers[1].id.clear(),
                "empty_session" => corrupted.workers[1].session_id.clear(),
                _ => unreachable!(),
            }
            let denied = council::round_for(
                &corrupted, corrupted.config.council.as_ref().unwrap(), None,
            ).unwrap_err();
            assert!(denied.contains("Mixed Council reviewer sources"),
                "{strategy:?}/{alias} must reject aliased native reviewer identities: {denied}");
        }
        // Native source labels are not sufficient when a persisted seat's
        // frozen cycle, identity or reviewer snapshot has been tampered with.
        // Existing valid, partially admitted rosters still remain dispatchable.
        for altered in ["cycle", "seat", "round", "lens", "revision", "model"] {
            let mut corrupted = team.clone();
            let binding = corrupted.workers[0].reviewer_binding.as_mut().unwrap();
            match altered {
                "cycle" => binding.council_cycle_id = "foreign:cycle".into(),
                "seat" => binding.seat_id = "foreign-seat".into(),
                "round" => binding.round = 2,
                "lens" => binding.snapshot.lens = "Forged lens".into(),
                "revision" => binding.artifact_revision = "forged-revision".into(),
                "model" => binding.snapshot.model = "foreign-model".into(),
                _ => unreachable!(),
            }
            assert!(council::round_for(
                &corrupted, corrupted.config.council.as_ref().unwrap(), None,
            ).unwrap_err().contains("Mixed Council reviewer sources"),
                "{strategy:?}/{altered} must deny a new native reviewer after binding tampering");
        }
        let mut duplicated = team.clone();
        duplicated.workers[1].reviewer_binding.as_mut().unwrap().reviewer_bot_id =
            Some("selected-reviewer".into());
        assert_ne!(council::status(&duplicated).unwrap().state, "dispatch",
            "{strategy:?} may not mistake two selected bots for one direct and one automatic seat");
        assert!(council::round_for(
            &duplicated, duplicated.config.council.as_ref().unwrap(), None,
        ).is_err());
    }
}


#[test]
fn m7_partial_root_roster_rejects_foreign_and_duplicate_sources_before_new_dispatch() {
    // A composite child seat never authorizes a duplicate or substituted root reviewer.
    for strategy in [
        council::CouncilExecutionStrategy::Parallel,
        council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase,
    ] {
        let mut config = on(9.0, 3, 0);
        config.reviewer_bot_ids = vec!["selected-reviewer".into()];
        config.nested_bot_reviewers = vec![council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "child-reviewer".into(), child_reviewers: 2,
            child_target: 9.0, child_max_rounds: 3,
        }];
        config.automatic_reviewers = 1;
        config.strategy = strategy;
        assert_eq!(config.mode(), "m7");
        config.validate().unwrap();
        let mut team = team_with(config, vec![]);
        let mut direct = seat("m7-direct", 1, None, SINCE + 1);
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &direct.id, direct.created_at, &direct.provider, &direct.model,
            direct.council.as_ref().unwrap(),
        );
        binding.reviewer_bot_id = Some("selected-reviewer".into());
        binding.roster_bot_ids = vec!["selected-reviewer".into()];
        binding.required_reviewers = Some(3);
        binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
            bot_created_at: None,
            name: "Selected reviewer".into(), role: "Security".into(),
            instructions: String::new(), goals: String::new(), soul: String::new(),
            reasoning_effort: String::new(), skill_ids: vec![],
        });
        direct.reviewer_binding = Some(binding);
        team.workers.push(direct);
        assert_eq!(council::round_for(&team, team.config.council.as_ref().unwrap(), None).unwrap(), 1,
            "{strategy:?} must permit a valid, unfinished M7 root roster");

        for invalid in ["unbound", "foreign"] {
            let mut corrupt = team.clone();
            if invalid == "unbound" {
                corrupt.workers[0].reviewer_binding = None;
            } else {
                corrupt.workers[0].reviewer_binding.as_mut().unwrap().reviewer_bot_id =
                    Some("other-reviewer".into());
            }
            assert!(council::round_for(&corrupt, corrupt.config.council.as_ref().unwrap(), None)
                .unwrap_err().contains("Mixed Council reviewer sources"),
                "{strategy:?}/{invalid} cannot issue more root seats from an invalid M7 roster");
        }

        let mut automatic = seat("m7-automatic", 1, None, SINCE + 2);
        automatic.reviewer_binding = Some(reviewer_security::ReviewerBinding::native(
            &team, &automatic.id, automatic.created_at, &automatic.provider,
            &automatic.model, automatic.council.as_ref().unwrap(),
        ));
        team.workers.push(automatic);
        // Nested S3 may reserve a second root wave before its authenticated
        // child callback gate allows dispatch. Admission remains separate from
        // the root round reservation, so do not assume a fixed round here.
        assert!(council::round_for(&team, team.config.council.as_ref().unwrap(), None).is_ok(),
            "{strategy:?} must keep a valid M7 parent roster dispatchable");
        // Partially issued M3/M7 rounds cannot dispatch a fresh reviewer if
        // two selected sources alias the same native worker or session.
        for alias in ["worker", "session", "empty_worker", "empty_session"] {
            let mut corrupted = team.clone();
            match alias {
                "worker" => corrupted.workers[1].id = corrupted.workers[0].id.clone(),
                "session" => corrupted.workers[1].session_id = corrupted.workers[0].session_id.clone(),
                "empty_worker" => corrupted.workers[1].id.clear(),
                "empty_session" => corrupted.workers[1].session_id.clear(),
                _ => unreachable!(),
            }
            let denied = council::round_for(
                &corrupted, corrupted.config.council.as_ref().unwrap(), None,
            ).unwrap_err();
            assert!(denied.contains("Mixed Council reviewer sources"),
                "{strategy:?}/{alias} must reject aliased native reviewer identities: {denied}");
        }
        // Native source labels are not sufficient when a persisted seat's
        // frozen cycle, identity or reviewer snapshot has been tampered with.
        // Existing valid, partially admitted rosters still remain dispatchable.
        for altered in ["cycle", "seat", "round", "lens", "revision", "model"] {
            let mut corrupted = team.clone();
            let binding = corrupted.workers[0].reviewer_binding.as_mut().unwrap();
            match altered {
                "cycle" => binding.council_cycle_id = "foreign:cycle".into(),
                "seat" => binding.seat_id = "foreign-seat".into(),
                "round" => binding.round = 2,
                "lens" => binding.snapshot.lens = "Forged lens".into(),
                "revision" => binding.artifact_revision = "forged-revision".into(),
                "model" => binding.snapshot.model = "foreign-model".into(),
                _ => unreachable!(),
            }
            assert!(council::round_for(
                &corrupted, corrupted.config.council.as_ref().unwrap(), None,
            ).unwrap_err().contains("Mixed Council reviewer sources"),
                "{strategy:?}/{altered} must deny a new native reviewer after binding tampering");
        }
        let mut duplicate = team.clone();
        duplicate.workers[1].reviewer_binding.as_mut().unwrap().reviewer_bot_id =
            Some("selected-reviewer".into());
        assert!(council::round_for(&duplicate, duplicate.config.council.as_ref().unwrap(), None)
            .unwrap_err().contains("Mixed Council reviewer sources"),
            "{strategy:?} cannot replace an automatic root seat with a duplicated direct bot");
    }
}

#[test]
fn nested_m5_m6_root_source_integrity_gates_all_strategies() {
    // A child composite occupies its own parent seat. The existing root
    // automatic/direct source cannot be silently substituted during S1/S2/S3.
    for strategy in [
        council::CouncilExecutionStrategy::Parallel,
        council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase,
    ] {
        for direct_source in [false, true] {
            let mode = if direct_source { "m6" } else { "m5" };
            let mut config = on(9.0, 3, 0);
            config.nested_bot_reviewers = vec![council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: "child-reviewer".into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 3,
            }];
            if direct_source {
                config.reviewer_bot_ids = vec!["direct-reviewer".into()];
            } else {
                config.automatic_reviewers = 1;
            }
            config.strategy = strategy;
            assert_eq!(config.mode(), mode);
            config.validate().unwrap();
            let mut team = team_with(config, vec![]);
            let mut root = seat("nested-root", 1, None, SINCE + 1);
            let mut binding = reviewer_security::ReviewerBinding::native(
                &team, &root.id, root.created_at, &root.provider, &root.model,
                root.council.as_ref().unwrap(),
            );
            if direct_source {
                binding.reviewer_bot_id = Some("direct-reviewer".into());
                binding.roster_bot_ids = vec!["direct-reviewer".into()];
                binding.required_reviewers = Some(2);
                binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
                    bot_created_at: None,
                    name: "Direct reviewer".into(), role: "Security".into(),
                    instructions: String::new(), goals: String::new(),
                    soul: String::new(), reasoning_effort: String::new(),
                    skill_ids: vec![],
                });
            }
            root.reviewer_binding = Some(binding);
            team.workers.push(root);
            assert!(council::round_for(
                &team, team.config.council.as_ref().unwrap(), None,
            ).is_ok(), "{mode}/{strategy:?} must admit the valid frozen root source");

            for corruption in [
                "unbound", "wrong_source", "foreign_cycle", "foreign_model",
                "foreign_revision", "foreign_round", "empty_worker", "empty_session",
            ] {
                let mut corrupt = team.clone();
                match corruption {
                    "unbound" => corrupt.workers[0].reviewer_binding = None,
                    "wrong_source" => {
                        let grant = corrupt.workers[0].reviewer_binding.as_mut().unwrap();
                        if direct_source {
                            grant.reviewer_bot_id = None;
                            grant.snapshot.bot_context = None;
                        } else {
                            grant.reviewer_bot_id = Some("unknown-reviewer".into());
                            grant.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
                                bot_created_at: None,
                                name: "Unknown".into(), role: "Review".into(),
                                instructions: String::new(), goals: String::new(),
                                soul: String::new(), reasoning_effort: String::new(),
                                skill_ids: vec![],
                            });
                        }
                    }
                    "foreign_cycle" => corrupt.workers[0].reviewer_binding.as_mut().unwrap()
                        .council_cycle_id = "other:cycle".into(),
                    "foreign_model" => corrupt.workers[0].reviewer_binding.as_mut().unwrap()
                        .snapshot.model = "other-model".into(),
                    "foreign_revision" => corrupt.workers[0].reviewer_binding.as_mut().unwrap()
                        .artifact_revision = "other-revision".into(),
                    "foreign_round" => corrupt.workers[0].reviewer_binding.as_mut().unwrap()
                        .round = 2,
                    "empty_worker" => corrupt.workers[0].id.clear(),
                    "empty_session" => corrupt.workers[0].session_id.clear(),
                    _ => unreachable!(),
                }
                assert!(!council::m3_sources_match(
                    &corrupt, corrupt.config.council.as_ref().unwrap(), 1,
                ), "{mode}/{strategy:?}/{corruption} must not satisfy frozen sources");
                let denial = council::round_for(
                    &corrupt, corrupt.config.council.as_ref().unwrap(), None,
                ).unwrap_err();
                assert!(denial.contains("Mixed Council reviewer sources"),
                    "{mode}/{strategy:?}/{corruption} must prevent new reviewer admission: {denial}");
            }
            let mut over_quota = team.clone();
            let mut extra = seat("extra-root", 1, None, SINCE + 2);
            let mut extra_binding = reviewer_security::ReviewerBinding::native(
                &team, &extra.id, extra.created_at, &extra.provider, &extra.model,
                extra.council.as_ref().unwrap(),
            );
            if direct_source {
                extra_binding.reviewer_bot_id = Some("direct-reviewer".into());
                extra_binding.roster_bot_ids = vec!["direct-reviewer".into()];
                extra_binding.required_reviewers = Some(2);
                extra_binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
                    bot_created_at: None,
                    name: "Duplicate".into(), role: "Security".into(),
                    instructions: String::new(), goals: String::new(),
                    soul: String::new(), reasoning_effort: String::new(),
                    skill_ids: vec![],
                });
            }
            extra.reviewer_binding = Some(extra_binding);
            over_quota.workers.push(extra);
            assert!(council::round_for(
                &over_quota, over_quota.config.council.as_ref().unwrap(), None,
            ).is_err(), "{mode}/{strategy:?} must reject a second root source without a seat");
        }
    }
}

#[test]
fn s2_preflight_reserves_independent_escalation_rounds_in_all_seven_modes() {
    let nested = |bot: &str| council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
    };
    for (mode, direct, children, automatic) in [
        ("m1", 0, 0, 0), ("m2", 2, 0, 0), ("m3", 1, 0, 1),
        ("m4", 0, 2, 0), ("m5", 0, 1, 1), ("m6", 1, 1, 0),
        ("m7", 1, 1, 1),
    ] {
        let mut config = on(9.0, 1, 0);
        config.reviewer_bot_ids = (0..direct).map(|i| format!("direct-{i}")).collect();
        config.nested_bot_reviewers = (0..children)
            .map(|i| nested(&format!("child-{i}"))).collect();
        config.automatic_reviewers = automatic;
        assert_eq!(config.mode(), mode);
        assert!(config.validate().is_ok(), "{mode} S1 with one round remains valid");
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        for forced in [false, true] {
            config.force_escalation = forced;
            assert!(config.validate().unwrap_err().contains("two bounded root review rounds"),
                "{mode} S2 must reserve a root escalation round even when on-trigger");
            config.max_rounds = 2;
            assert!(config.validate().is_ok(), "{mode} S2 two-round admission");
            if !config.nested_bot_reviewers.is_empty() {
                config.nested_bot_reviewers[0].child_max_rounds = 1;
                assert!(config.validate().unwrap_err().contains("two child Council rounds"),
                    "{mode} S2 must reserve independent child escalation leaves");
                config.nested_bot_reviewers[0].child_max_rounds = 2;
                assert!(config.validate().is_ok(), "{mode} S2 restored child capacity");
            }
            config.max_rounds = 1;
        }
    }
}

#[test]
fn nested_parallel_root_admits_only_enabled_native_sources_with_separate_quotas() {
    let child = council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: "child".into(), child_reviewers: 2,
        child_target: 9.0, child_max_rounds: 2,
    };
    let pending = CouncilSeat {
        round: 1, lens: "Security".into(), score: None, started_at: 0,
        closed_by_selection: false, reported_severe_finding: false,
        reported_conflict: false,
    };
    let mut config = on(9.0, 3, 0);
    config.nested_bot_reviewers.push(child);
    config.automatic_reviewers = 1;
    let mut automatic = team_with(config.clone(), vec![]);
    assert_eq!(council::reviewer_source_for(&automatic, &pending, None, None).unwrap(),
        council::CouncilReviewerSource::Automatic);
    assert!(council::reviewer_source_for(&automatic, &pending, None,
        Some(council::CouncilReviewerSource::DirectBot)).is_err());
    automatic.workers.push(seat("automatic-one", 1, None, SINCE + 1));
    assert!(council::reviewer_source_for(&automatic, &pending, None, None)
        .unwrap_err().contains("no remaining seats"));

    config.automatic_reviewers = 0;
    config.reviewer_bot_ids = vec!["direct".into()];
    let mut direct = team_with(config.clone(), vec![]);
    assert_eq!(council::reviewer_source_for(&direct, &pending, None, None).unwrap(),
        council::CouncilReviewerSource::DirectBot);
    assert!(council::reviewer_source_for(&direct, &pending, None,
        Some(council::CouncilReviewerSource::Automatic)).is_err());
    let mut direct_worker = seat("direct-one", 1, None, SINCE + 1);
    let mut binding = reviewer_security::ReviewerBinding::native(
        &direct, &direct_worker.id, direct_worker.created_at,
        &direct_worker.provider, &direct_worker.model, direct_worker.council.as_ref().unwrap(),
    );
    binding.reviewer_bot_id = Some("direct".into());
    direct_worker.reviewer_binding = Some(binding);
    direct.workers.push(direct_worker.clone());
    assert!(council::reviewer_source_for(&direct, &pending, None, None)
        .unwrap_err().contains("no remaining seats"));

    config.automatic_reviewers = 1;
    let mut combined = team_with(config, vec![direct_worker]);
    assert!(council::reviewer_source_for(&combined, &pending, None, None)
        .unwrap_err().contains("councilReviewerSource"));
    assert_eq!(council::reviewer_source_for(&combined, &pending, None,
        Some(council::CouncilReviewerSource::Automatic)).unwrap(),
        council::CouncilReviewerSource::Automatic);
    assert!(council::reviewer_source_for(&combined, &pending, None,
        Some(council::CouncilReviewerSource::DirectBot))
        .unwrap_err().contains("no remaining seats"));
    combined.workers.push(seat("automatic-two", 1, None, SINCE + 2));
    assert!(council::reviewer_source_for(&combined, &pending, None,
        Some(council::CouncilReviewerSource::Automatic))
        .unwrap_err().contains("no remaining seats"));
    assert_eq!(council::status(&combined).unwrap().state, "blocked",
        "root-only scores cannot approve a mixed Council without verified child receipts");
    assert!(council::lead_rules(&combined, false).contains("1 task-owned child Councils"));
}

#[test]
fn nested_source_preflight_rejects_identity_aliasing_quorum_and_unsafe_child_limits() {
    let nested = |id: &str| council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: id.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 3,
    };
    let mut config = on(9.0, 3, 0);
    config.nested_bot_reviewers = vec![nested("child-a")];
    assert!(config.validate().unwrap_err().contains("2 to 8 total"));
    config.nested_bot_reviewers.push(nested("child-a"));
    assert!(config.validate().unwrap_err().contains("unique"));
    config.nested_bot_reviewers[1].bot_id = "child-b".into();
    config.reviewer_bot_ids = vec!["child-b".into()];
    assert!(config.validate().unwrap_err().contains("distinct from direct"));
    config.reviewer_bot_ids = Vec::new();
    config.nested_bot_reviewers[1].child_reviewers = 1;
    assert!(config.validate().unwrap_err().contains("2 to 8 child"));
    config.nested_bot_reviewers[1].child_reviewers = 2;
    config.nested_bot_reviewers[1].child_target = f64::NAN;
    assert!(config.validate().unwrap_err().contains("target 1 to 10"));
    config.nested_bot_reviewers[1].child_target = 9.0;
    config.nested_bot_reviewers.extend((2..9).map(|i| nested(&format!("child-{i}"))));
    assert!(config.validate().unwrap_err().contains("2 to 8 total"));
    assert!(serde_json::from_value::<council::CouncilNestedReviewer>(
        json!({"botId":"child-a","childReviewers":2,"childTarget":9.0,"childMaxRounds":3,"grant":"all"})
    ).is_err(), "untrusted nested fields cannot introduce tool grants");
}

#[test]
fn nested_council_bounds_total_leaf_attempts_before_any_child_admission() {
    let mut config = on(9.0, 3, 0);
    config.nested_bot_reviewers = ["security-child", "architecture-child"].into_iter()
        .map(|id| council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: id.into(), child_reviewers: 8, child_target: 9.0, child_max_rounds: 16,
        }).collect();
    assert_eq!(config.mode(), "m4");
    assert!(config.validate().is_ok(), "two children at 8 x 16 reach exactly 256 allowed attempts");
    config.nested_bot_reviewers[0].child_max_rounds = 17;
    assert!(config.validate().unwrap_err().contains("256 child reviewer attempts"));
    config.nested_bot_reviewers[0].child_max_rounds = 16;
    config.nested_bot_reviewers[1].child_max_rounds = 17;
    assert!(config.validate().unwrap_err().contains("256 child reviewer attempts"));
    config.nested_bot_reviewers[1].child_max_rounds = 16;
    config.reviewer_bot_ids.push("direct-reviewer".into());
    assert!(config.validate().is_ok(), "direct root seats cannot inflate child-attempt accounting");
}

#[test]
fn composed_council_bounds_root_and_child_rounds_without_changing_legacy_modes() {
    let child = |id: &str| council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: id.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 10,
    };
    let mut config = on(9.0, 24, 0);
    config.nested_bot_reviewers = vec![child("security-child"), child("architecture-child")];
    // Two parent seats and up to 40 fresh child leaf attempts per root round.
    // 24 * (2 + 40) = 1008, while 25 * (2 + 40) = 1050.
    for strategy in [
        council::CouncilExecutionStrategy::Parallel,
        council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase,
    ] {
        config.strategy = strategy;
        assert!(config.validate().is_ok(), "{strategy:?} remains within the task budget");
        config.max_rounds = 25;
        assert!(config.validate().unwrap_err().contains("1024 planned reviewer attempts"));
        config.max_rounds = 24;
    }
    config.reviewer_bot_ids.push("direct-reviewer".into());
    assert!(config.validate().unwrap_err().contains("1024 planned reviewer attempts"),
        "direct parent seats also consume budget; they cannot be ignored");
    // Existing M1 and M2 configurations retain their established review limits.
    assert!(on(9.0, 100, 8).validate().is_ok());
    let mut selected = on(9.0, 100, 0);
    selected.reviewer_bot_ids = (0..8).map(|i| format!("legacy-{i}")).collect();
    assert!(selected.validate().is_ok());
}

#[test]
fn composed_root_admission_caps_actual_reviewer_attempts_without_legacy_changes() {
    let mut mixed = on(9.0, 3, 0);
    mixed.reviewer_bot_ids = vec!["direct-bot".into()];
    mixed.automatic_reviewers = 1;
    assert!(mixed.validate().is_ok());
    let mut team = team_with(mixed, Vec::new());
    for i in 0..1024 {
        team.workers.push(seat(&format!("root-attempt-{i}"), 1, None, SINCE + 1));
    }
    assert!(council::require_root_attempt_capacity(&team).unwrap_err()
        .contains("1024 admitted root reviewer attempts"));
    team.workers.pop();
    assert!(council::require_root_attempt_capacity(&team).is_ok());
    // Abandoned/replaced attempts still consume a finite admission budget.
    team.workers.push(seat("abandoned-attempt", 1, None, SINCE + 1));
    team.workers.last_mut().unwrap().abandoned = true;
    assert!(council::require_root_attempt_capacity(&team).is_err());
    // A preexisting Council cycle must not be counted toward a fresh one.
    team.workers.last_mut().unwrap().created_at = SINCE - 1;
    assert!(council::require_root_attempt_capacity(&team).is_ok());

    // This limit is strictly additive: it must not change M1/M2 behavior.
    let mut auto = team.clone();
    auto.config.council = Some(on(9.0, 100, 8));
    assert!(council::require_root_attempt_capacity(&auto).is_ok());
    auto.config.council.as_mut().unwrap().reviewer_bot_ids =
        (0..8).map(|i| format!("legacy-{i}")).collect();
    auto.config.council.as_mut().unwrap().reviewers = 0;
    assert!(council::require_root_attempt_capacity(&auto).is_ok());
}

#[test]
fn native_s2_and_s3_bound_automatic_and_selected_bot_retry_admissions() {
    use council::CouncilExecutionStrategy::{Escalated, Parallel, TwoPhase};
    // The new strategies must not inherit the unbounded fresh-seat retry
    // behavior of the original M1/M2 parallel Council.
    for selected in [false, true] {
        let mut config = on(9.0, 100, if selected { 0 } else { 8 });
        if selected {
            config.reviewer_bot_ids = (0..8).map(|i| format!("bot-{i}")).collect();
        }
        let mut team = team_with(config, Vec::new());
        for i in 0..1023 {
            let mut attempt = seat(&format!("spent-{i}"), 1, None, SINCE + 1);
            attempt.abandoned = true;
            team.workers.push(attempt);
        }
        for strategy in [Escalated, TwoPhase] {
            team.config.council.as_mut().unwrap().strategy = strategy;
            assert!(team.config.council.as_ref().unwrap().validate().is_ok());
            assert!(council::require_root_attempt_capacity(&team).is_ok());
            team.workers.push(seat("last-admitted", 2, None, SINCE + 2));
            assert!(council::require_root_attempt_capacity(&team).is_err(),
                "selected={selected}, strategy={strategy:?}: fresh keys cannot refund attempts");
            // A historical cycle does not consume this task's budget.
            team.workers.last_mut().unwrap().created_at = SINCE - 1;
            assert!(council::require_root_attempt_capacity(&team).is_ok());
            team.workers.pop();
        }
        team.workers.push(seat("last-parallel", 1, None, SINCE + 2));
        team.config.council.as_mut().unwrap().strategy = Parallel;
        assert!(council::require_root_attempt_capacity(&team).is_ok(),
            "original parallel M1/M2 behavior is preserved");
    }
}

#[test]
fn composed_runtime_budget_counts_actual_child_and_root_attempts() {
    let mut config = on(9.0, 3, 0);
    config.nested_bot_reviewers = ["security-child", "architecture-child"]
        .into_iter().map(|bot_id| council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: bot_id.into(), child_reviewers: 2,
            child_target: 9.0, child_max_rounds: 2,
        }).collect();
    let mut root = team_with(config, Vec::new());
    assert!(council::require_composed_attempt_budget(&root, 1023, 1).is_ok());
    assert!(council::require_composed_attempt_budget(&root, 1023, 2)
        .unwrap_err().contains("1024 admitted root and child reviewer attempts"));
    root.workers.push(seat("admitted-root", 1, None, SINCE + 1));
    assert!(council::require_composed_attempt_budget(&root, 1022, 1).is_ok());
    assert!(council::require_composed_attempt_budget(&root, 1023, 1).is_err(),
        "one direct root review and issued child leaves must share the budget");
    root.workers[0].abandoned = true;
    assert!(council::require_composed_attempt_budget(&root, 1023, 1).is_err(),
        "abandoned reviewer attempts cannot refund consumed capacity");
    root.config.council = Some(on(9.0, 100, 8));
    assert!(council::require_composed_attempt_budget(&root, usize::MAX, 2).is_ok(),
        "legacy M1 keeps its existing, non-composed budget");
}

#[test]
fn composed_council_rejects_forged_failed_and_duplicate_native_seats_at_limit() {
    let mut config = on(9.0, 1, 0);
    config.reviewer_bot_ids = vec!["selected-reviewer".into()];
    config.automatic_reviewers = 7;
    assert!(config.validate().is_ok());
    let mut team = team_with(config.clone(), Vec::new());
    let mut selected = seat("direct", 1, Some(9.9), SINCE + 1);
    let mut binding = reviewer_security::ReviewerBinding::native(
        &team, &selected.id, selected.created_at, &selected.provider,
        &selected.model, selected.council.as_ref().unwrap(),
    );
    binding.reviewer_bot_id = Some("selected-reviewer".into());
    binding.roster_bot_ids = config.reviewer_bot_ids.clone();
    binding.required_reviewers = Some(8);
    binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
        bot_created_at: None,
        name: "Selected reviewer".into(), role: "Security".into(),
        instructions: String::new(), goals: String::new(), soul: String::new(),
        reasoning_effort: String::new(), skill_ids: vec![],
    });
    selected.reviewer_binding = Some(binding);
    team.workers.push(selected);
    for i in 0..7 {
        let mut worker = seat(&format!("automatic-{i}"), 1, Some(9.5), SINCE + 2 + i);
        worker.reviewer_binding = Some(reviewer_security::ReviewerBinding::native(
            &team, &worker.id, worker.created_at, &worker.provider,
            &worker.model, worker.council.as_ref().unwrap(),
        ));
        team.workers.push(worker);
    }
    assert_eq!(council::status(&team).unwrap().state, "passed");
    assert!(council::finish_refusal(&team).is_none());

    let mut failed = team.clone();
    failed.workers[1].status = "failed".into();
    assert_ne!(council::status(&failed).unwrap().state, "passed");
    assert!(council::finish_refusal(&failed).unwrap().contains("distinct authenticated completed"));

    let mut forged = team.clone();
    forged.workers[1].reviewer_binding.as_mut().unwrap().snapshot.model = "substituted".into();
    assert_ne!(council::status(&forged).unwrap().state, "passed");
    assert!(council::finish_refusal(&forged).unwrap().contains("distinct authenticated completed"));

    let mut reused_session = team.clone();
    reused_session.workers[7].session_id = reused_session.workers[6].session_id.clone();
    assert_ne!(council::status(&reused_session).unwrap().state, "passed");
    assert!(council::finish_refusal(&reused_session).unwrap().contains("distinct authenticated completed"));

    let mut duplicate_vote = team.clone();
    duplicate_vote.workers[7] = duplicate_vote.workers[6].clone();
    assert_ne!(council::status(&duplicate_vote).unwrap().state, "passed");
    assert!(council::finish_refusal(&duplicate_vote).unwrap().contains("distinct authenticated completed"));

    // Exceptional human acceptance must remain distinct from a native pass.
    duplicate_vote.council_accepted = Some(SINCE);
    assert_eq!(council::status(&duplicate_vote).unwrap().state, "accepted");
}

#[test]
fn mixed_root_terminal_gate_requires_recorded_native_reviewer_authority() {
    let (state, sid) = state_fixture();
    let store = state.store.lock().unwrap();
    let mut config = on(9.0, 1, 0);
    config.reviewer_bot_ids = vec!["selected-reviewer".into()];
    config.automatic_reviewers = 1;
    let mut team = team_with(config, Vec::new());
    team.session_id = sid.clone();
    let project = store.session(&sid).unwrap().project_id;
    store.db.execute(
        "INSERT INTO bots(id,name,role,project_id,provider,model,mode,created_at,updated_at)
         VALUES('selected-reviewer','Selected reviewer','Security',?1,'codex','default','plan',1,1)",
        [&project],
    ).unwrap();

    let mut direct = seat("direct-auth", 1, Some(9.8), SINCE + 1);
    let direct_session = store.create_session(&project, &direct.provider, &direct.model, "plan").unwrap();
    direct.session_id = direct_session.id;
    store.message(&direct.session_id, "assistant", "Independent direct review.\nCouncil score: 9.8/10").unwrap();
    let mut direct_binding = reviewer_security::ReviewerBinding::native(
        &team, &direct.id, direct.created_at, &direct.provider, &direct.model,
        direct.council.as_ref().unwrap(),
    );
    direct_binding.reviewer_bot_id = Some("selected-reviewer".into());
    direct_binding.roster_bot_ids = vec!["selected-reviewer".into()];
    direct_binding.required_reviewers = Some(2);
    direct_binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
        bot_created_at: None,
        name: "Selected reviewer".into(), role: "Security".into(),
        instructions: String::new(), goals: String::new(), soul: String::new(),
        reasoning_effort: String::new(), skill_ids: vec![],
    });
    direct.reviewer_binding = Some(direct_binding);

    let mut automatic = seat("automatic-auth", 1, Some(9.6), SINCE + 2);
    let automatic_session = store.create_session(&project, &automatic.provider, &automatic.model, "plan").unwrap();
    automatic.session_id = automatic_session.id;
    store.message(&automatic.session_id, "assistant", "Independent automatic review.\nCouncil score: 9.6/10").unwrap();
    automatic.reviewer_binding = Some(reviewer_security::ReviewerBinding::native(
        &team, &automatic.id, automatic.created_at, &automatic.provider, &automatic.model,
        automatic.council.as_ref().unwrap(),
    ));
    team.workers = vec![direct, automatic];
    assert_eq!(council::status(&team).unwrap().state, "passed",
        "the in-memory gate alone is not a persisted authority receipt");
    link_native_root_reviewers(&store, &sid, &team.workers);
    assert!(!mixed_native_authority_current(&store, &team),
        "plausible scored workers cannot approve without native grants");
    let mut projected = team.clone();
    refresh_council(&store, &mut projected);
    assert_eq!(projected.council_status.as_ref().unwrap().state, "blocked",
        "M3 snapshots must not display a score-only pass as native approval");
    assert!(projected.council_status.as_ref().unwrap().notice.as_deref()
        .unwrap_or_default().contains("Native reviewer authority"));

    reviewer_security::record_native_authority(
        &store, &sid, team.workers[0].reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    assert!(!mixed_native_authority_current(&store, &team),
        "the legacy automatic read-only fallback cannot substitute for an M3 grant");
    reviewer_security::record_native_authority(
        &store, &sid, team.workers[1].reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    assert!(mixed_native_authority_current(&store, &team),
        "both recorded, distinct completed read-only native seats qualify");
    let mut forged_score = team.clone();
    forged_score.workers[0].council.as_mut().unwrap().score = Some(10.0);
    assert!(!mixed_native_authority_current(&store, &forged_score),
        "a forged M3 score cannot replace the original native reviewer callback");
    let mut abandoned = team.clone();
    abandoned.workers[0].abandoned = true;
    assert!(!mixed_native_authority_current(&store, &abandoned),
        "an abandoned scored M3 seat cannot retain native approval");
    let mut projected_abandoned = abandoned;
    refresh_council(&store, &mut projected_abandoned);
    assert_eq!(projected_abandoned.council_status.as_ref().unwrap().state, "blocked",
        "the visible M3 status must not project an abandoned reviewer as passed");
    let mut wrote = team.clone();
    wrote.workers[1].wrote_at = SINCE + 3;
    assert!(!mixed_native_authority_current(&store, &wrote),
        "a scored reviewer that wrote after admission cannot approve M3");
    let mut changed_files = team.clone();
    changed_files.workers[0].files.push("src/main.ts".into());
    assert!(!mixed_native_authority_current(&store, &changed_files),
        "recorded reviewer file changes invalidate native authority");
    refresh_council(&store, &mut projected);
    assert_eq!(projected.council_status.as_ref().unwrap().state, "passed",
        "only reauthenticated native reviewer authority can restore visible approval");

    let mut forged = team.clone();
    forged.workers[0].reviewer_binding.as_mut().unwrap().roster_bot_ids.push("forged".into());
    assert!(!mixed_native_authority_current(&store, &forged));
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, "native-reviewer-authority:automatic-auth"],
    ).unwrap();
    assert!(!mixed_native_authority_current(&store, &team),
        "revoking even an automatic native authority blocks composed approval");
    refresh_council(&store, &mut projected);
    assert_eq!(projected.council_status.as_ref().unwrap().state, "blocked",
        "revoked native authority must also revoke the displayed passing status");

    let mut legacy = team.clone();
    legacy.config.council.as_mut().unwrap().automatic_reviewers = 0;
    assert!(mixed_native_authority_current(&store, &legacy),
        "M1/M2 continue using their existing native Council contract");
}

#[test]
fn selected_m2_native_terminal_denies_revoked_replayed_and_foreign_review_proof() {
    let (state, sid) = state_fixture();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    for bot in ["m2-security", "m2-quality"] {
        store.db.execute(
            "INSERT INTO bots(id,name,role,project_id,provider,model,mode,created_at,updated_at)
             VALUES(?1,?1,'Reviewer',?2,'codex','default','plan',1,1)",
            rusqlite::params![bot, project],
        ).unwrap();
    }
    let mut config = on(9.0, 3, 0);
    config.reviewer_bot_ids = vec!["m2-security".into(), "m2-quality".into()];
    let mut team = team_with(config.clone(), Vec::new());
    team.session_id = sid.clone();
    // No assessed files changed in this fixture. A wall-clock timestamp here
    // would spuriously mark reviews created at SINCE as stale before authority
    // verification is exercised.
    team.changed_at = 0;
    for (index, bot_id) in config.reviewer_bot_ids.iter().enumerate() {
        let id = format!("m2-granted-{index}");
        let mut worker = seat(&id, 1, Some(9.8), SINCE + index as i64 + 1);
        let session = store.create_session(
            &project, &worker.provider, &worker.model, "plan",
        ).unwrap();
        worker.session_id = session.id;
        store.message(&worker.session_id, "assistant",
            "Observed native reviewer callback.\nCouncil score: 9.8/10").unwrap();
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &worker.id, worker.created_at, &worker.provider,
            &worker.model, worker.council.as_ref().unwrap(),
        );
        binding.reviewer_bot_id = Some(bot_id.clone());
        binding.roster_bot_ids = config.reviewer_bot_ids.clone();
        binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext::from_bot(
            &crate::bots::get(&store, bot_id).unwrap(),
        ));
        worker.reviewer_binding = Some(binding);
        team.workers.push(worker);
    }
    assert_eq!(council::status(&team).unwrap().state, "passed");
    link_native_root_reviewers(&store, &sid, &team.workers);
    team.council_status = council::status(&team);
    assert!(!selected_direct_native_authority_current(&store, &team),
        "model scores cannot replace a recorded native M2 reviewer grant");
    assert!(!verified_council_pass(&store, &team));
    refresh_council(&store, &mut team);
    assert_eq!(team.council_status.as_ref().unwrap().state, "blocked");

    reviewer_security::record_native_authority(
        &store, &sid, team.workers[0].reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    assert!(!selected_direct_native_authority_current(&store, &team),
        "one selected bot cannot approve for the other");
    reviewer_security::record_native_authority(
        &store, &sid, team.workers[1].reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    assert!(selected_direct_native_authority_current(&store, &team));
    refresh_council(&store, &mut team);
    assert_eq!(team.council_status.as_ref().unwrap().state, "passed");
    assert!(verified_council_pass(&store, &team));

    // A mutable worker and its embedded binding agreeing is not sufficient:
    // the independently issued native authority must still match exactly.
    for change in ["round", "lens", "provider", "model"] {
        let mut altered = team.clone();
        let worker = &mut altered.workers[0];
        match change {
            "round" => {
                worker.council.as_mut().unwrap().round = 2;
                worker.reviewer_binding.as_mut().unwrap().round = 2;
            }
            "lens" => {
                worker.council.as_mut().unwrap().lens = "substituted lens".into();
                worker.reviewer_binding.as_mut().unwrap().snapshot.lens = "substituted lens".into();
            }
            "provider" => {
                worker.provider = "substituted-provider".into();
                worker.reviewer_binding.as_mut().unwrap().snapshot.provider = worker.provider.clone();
            }
            "model" => {
                worker.model = "substituted-model".into();
                worker.reviewer_binding.as_mut().unwrap().snapshot.model = worker.model.clone();
            }
            _ => unreachable!(),
        }
        let worker = &altered.workers[0];
        let binding = worker.reviewer_binding.as_ref().unwrap();
        assert!(binding.validate(&altered, worker).is_ok(),
            "{change}: the mutable binding by itself cannot detect paired tampering");
        assert!(reviewer_security::validate_recorded_authority(&store, &sid, binding).is_err(),
            "{change}: independently pinned native identity must reject substitution");
    }

    let mut forged = team.clone();
    forged.workers[1].council.as_mut().unwrap().score = Some(10.0);
    assert!(!selected_direct_native_authority_current(&store, &forged),
        "a modified in-memory score cannot substitute for the original callback");
    let mut replay = team.clone();
    replay.workers[1].session_id = replay.workers[0].session_id.clone();
    assert!(!selected_direct_native_authority_current(&store, &replay),
        "two reviewer identities cannot count one native session twice");

    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, "native-reviewer-authority:m2-granted-1"],
    ).unwrap();
    assert!(!verified_council_pass(&store, &team),
        "revoking a selected bot's native grant invalidates the terminal verdict");
    refresh_council(&store, &mut team);
    assert_eq!(team.council_status.as_ref().unwrap().state, "blocked");
    reviewer_security::record_native_authority(
        &store, &sid, team.workers[1].reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    assert!(selected_direct_native_authority_current(&store, &team));
    store.db.execute(
        "UPDATE bots SET paused=1 WHERE id='m2-security'", [],
    ).unwrap();
    assert!(!verified_council_pass(&store, &team),
        "a paused selected bot may not retain a pass-equivalent final callback");
    let original = team.clone();
    let mut m1 = original;
    m1.config.council = Some(on(9.0, 3, 2));
    assert!(selected_direct_native_authority_current(&store, &m1),
        "the original M1 automatic Council preserves its preexisting gate");
}

#[test]
fn legacy_reviewer_grants_remain_usable_only_for_original_parallel_councils() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    team.council_since = SINCE;
    let reviewer = seat("legacy-reviewer", 1, Some(9.8), SINCE + 1);
    let binding = reviewer_security::ReviewerBinding::native(
        &team, &reviewer.id, reviewer.created_at, &reviewer.provider,
        &reviewer.model, reviewer.council.as_ref().unwrap(),
    );
    reviewer_security::record_native_authority(&store, &sid, &binding).unwrap();
    let key = "native-reviewer-authority:legacy-reviewer";
    let raw: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, key], |row| row.get(0),
    ).unwrap();
    let mut historic: serde_json::Value = serde_json::from_str(&raw).unwrap();
    historic.as_object_mut().unwrap().remove("seatContext");
    store.db.execute(
        "UPDATE architect_requests SET content=?1 WHERE parent_session_id=?2 AND key=?3",
        rusqlite::params![historic.to_string(), sid, key],
    ).unwrap();
    assert!(reviewer_security::validate_recorded_authority(&store, &sid, &binding).is_ok(),
        "an original M1 parallel reviewer may resume with its historical authority");
    team.config.council.as_mut().unwrap().strategy = council::CouncilExecutionStrategy::Escalated;
    save(&store, &mut team).unwrap();
    assert!(reviewer_security::validate_recorded_authority(&store, &sid, &binding).is_err(),
        "historical grants cannot acquire S2 authority without a native frozen context");
}

#[test]
fn s2_s3_native_authority_rounds_never_drop_the_original_review() {
    use council::CouncilExecutionStrategy::{Escalated, Parallel, TwoPhase};
    assert_eq!(native_reviewer_authority_rounds(Parallel, 3), vec![3]);
    assert_eq!(native_reviewer_authority_rounds(Escalated, 1), vec![1]);
    assert_eq!(native_reviewer_authority_rounds(Escalated, 2), vec![1, 2]);
    assert_eq!(native_reviewer_authority_rounds(Escalated, 3), vec![1, 2, 3]);
    assert_eq!(native_reviewer_authority_rounds(TwoPhase, 2), vec![1, 2]);
}

#[test]
fn forced_m3_root_rechecks_both_authenticated_native_rounds() {
    let (state, sid) = state_fixture();
    let store = state.store.lock().unwrap();
    let mut config = on(9.0, 2, 0);
    config.reviewer_bot_ids = vec!["selected-reviewer".into()];
    config.automatic_reviewers = 1;
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    config.force_escalation = true;
    let mut team = team_with(config, Vec::new());
    team.session_id = sid.clone();
    let project = store.session(&sid).unwrap().project_id;
    store.db.execute(
        "INSERT INTO bots(id,name,role,project_id,provider,model,mode,created_at,updated_at)
         VALUES('selected-reviewer','Selected reviewer','Security',?1,'codex','default','plan',1,1)",
        [&project],
    ).unwrap();
    team.changed_at = 0;
    for round in 1..=2 {
        let mut direct = seat(&format!("s2-{round}-direct"), round, Some(9.8),
            SINCE + (round * 2 - 1) as i64);
        direct.council.as_mut().unwrap().lens = "security".into();
        let mut automatic = seat(&format!("s2-{round}-automatic"), round, Some(9.7),
            SINCE + (round * 2) as i64);
        let direct_session = store.create_session(&project, &direct.provider, &direct.model, "plan").unwrap();
        direct.session_id = direct_session.id;
        store.message(&direct.session_id, "assistant", "Independent direct review.\nCouncil score: 9.8/10").unwrap();
        let automatic_session = store.create_session(&project, &automatic.provider, &automatic.model, "plan").unwrap();
        automatic.session_id = automatic_session.id;
        store.message(&automatic.session_id, "assistant", "Independent automatic review.\nCouncil score: 9.7/10").unwrap();
        automatic.council.as_mut().unwrap().lens = "quality".into();
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &direct.id, direct.created_at, &direct.provider, &direct.model,
            direct.council.as_ref().unwrap(),
        );
        binding.reviewer_bot_id = Some("selected-reviewer".into());
        binding.roster_bot_ids = vec!["selected-reviewer".into()];
        binding.required_reviewers = Some(2);
        binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
            bot_created_at: None,
            name: "Selected reviewer".into(), role: "Security".into(),
            instructions: String::new(), goals: String::new(), soul: String::new(),
            reasoning_effort: String::new(), skill_ids: vec![],
        });
        direct.reviewer_binding = Some(binding);
        automatic.reviewer_binding = Some(reviewer_security::ReviewerBinding::native(
            &team, &automatic.id, automatic.created_at, &automatic.provider, &automatic.model,
            automatic.council.as_ref().unwrap(),
        ));
        team.workers.extend([direct, automatic]);
    }
    assert_eq!(council::status(&team).unwrap().state, "passed");
    link_native_root_reviewers(&store, &sid, &team.workers);
    for worker in &team.workers {
        reviewer_security::record_native_authority(
            &store, &sid, worker.reviewer_binding.as_ref().unwrap(),
        ).unwrap();
    }
    assert!(mixed_native_authority_current(&store, &team),
        "two S2 waves with separate recorded native authorities can qualify");
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, "native-reviewer-authority:s2-1-direct"],
    ).unwrap();
    assert!(!mixed_native_authority_current(&store, &team),
        "the terminal wave cannot launder a revoked first-wave native reviewer");
}

#[test]
fn m3_on_demand_s2_rechecks_first_wave_sources_before_native_terminal_approval() {
    let (state, sid) = state_fixture();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let mut config = on(9.0, 2, 0);
    config.reviewer_bot_ids = vec!["selected-reviewer".into()];
    config.automatic_reviewers = 1;
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    let mut team = team_with(config, Vec::new());
    team.session_id = sid.clone();
    team.changed_at = 0;
    for round in 1..=2 {
        for (source, score) in [
            ("direct", if round == 1 { 6.0 } else { 9.8 }),
            ("automatic", 9.7),
        ] {
            let mut reviewer = seat(
                &format!("m3-s2-{round}-{source}"), round, Some(score),
                SINCE + (round * 2) as i64 + (source == "automatic") as i64,
            );
            reviewer.council.as_mut().unwrap().lens = source.into();
            let session = store.create_session(
                &project, &reviewer.provider, &reviewer.model, "plan",
            ).unwrap();
            reviewer.session_id = session.id;
            store.message(&reviewer.session_id, "assistant",
                &format!("Independent native reviewer callback.\nCouncil score: {score}/10")
            ).unwrap();
            let mut binding = reviewer_security::ReviewerBinding::native(
                &team, &reviewer.id, reviewer.created_at,
                &reviewer.provider, &reviewer.model,
                reviewer.council.as_ref().unwrap(),
            );
            // A historical first wave with two selected-bot identities
            // is not the configured M3 direct+automatic source roster.
            if source == "direct" || round == 1 {
                binding.reviewer_bot_id = Some("selected-reviewer".into());
                binding.roster_bot_ids = vec!["selected-reviewer".into()];
                binding.required_reviewers = Some(2);
                binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
                    bot_created_at: None,
                    name: "Selected reviewer".into(), role: "Security".into(),
                    instructions: String::new(), goals: String::new(),
                    soul: String::new(), reasoning_effort: String::new(),
                    skill_ids: vec![],
                });
            }
            reviewer.reviewer_binding = Some(binding);
            team.workers.push(reviewer);
        }
    }
    assert!(!council::m3_sources_match(&team, team.config.council.as_ref().unwrap(), 1));
    assert!(council::m3_sources_match(&team, team.config.council.as_ref().unwrap(), 2));
    for worker in &team.workers {
        reviewer_security::record_native_authority(
            &store, &sid, worker.reviewer_binding.as_ref().unwrap(),
        ).unwrap();
    }
    assert_ne!(council::status(&team).unwrap().state, "passed",
        "a corrected second wave cannot launder a duplicate original source");
    assert!(!mixed_native_authority_current(&store, &team),
        "native grants and scored callbacks cannot replace the frozen M3 source allocation");
    assert!(!verified_council_pass(&store, &team));
}

#[test]
fn mixed_two_phase_revalidates_both_native_reviewer_rounds_before_approval() {
    let (state, sid) = state_fixture();
    let store = state.store.lock().unwrap();
    let mut config = on(9.0, 2, 0);
    config.reviewer_bot_ids = vec!["selected-reviewer".into()];
    config.automatic_reviewers = 1;
    config.strategy = council::CouncilExecutionStrategy::TwoPhase;
    let mut team = team_with(config, Vec::new());
    team.session_id = sid.clone();
    let project = store.session(&sid).unwrap().project_id;
    store.db.execute(
        "INSERT INTO bots(id,name,role,project_id,provider,model,mode,created_at,updated_at)
         VALUES('selected-reviewer','Selected reviewer','Security',?1,'codex','default','plan',1,1)",
        [&project],
    ).unwrap();

    for round in 1..=2 {
        let mut direct = seat(&format!("phase-{round}-direct"), round, Some(9.8),
            SINCE + (round * 2 - 1) as i64);
        let mut automatic = seat(&format!("phase-{round}-automatic"), round, Some(9.7),
            SINCE + (round * 2) as i64);
        let direct_session = store.create_session(&project, &direct.provider, &direct.model, "plan").unwrap();
        direct.session_id = direct_session.id;
        store.message(&direct.session_id, "assistant", "Independent direct review.\nCouncil score: 9.8/10").unwrap();
        let automatic_session = store.create_session(&project, &automatic.provider, &automatic.model, "plan").unwrap();
        automatic.session_id = automatic_session.id;
        store.message(&automatic.session_id, "assistant", "Independent automatic review.\nCouncil score: 9.7/10").unwrap();
        if round == 2 {
            direct.council.as_mut().unwrap().lens = "lens phase-1-direct".into();
            automatic.council.as_mut().unwrap().lens = "lens phase-1-automatic".into();
        }
        let mut direct_binding = reviewer_security::ReviewerBinding::native(
            &team, &direct.id, direct.created_at, &direct.provider, &direct.model,
            direct.council.as_ref().unwrap(),
        );
        direct_binding.reviewer_bot_id = Some("selected-reviewer".into());
        direct_binding.roster_bot_ids = vec!["selected-reviewer".into()];
        direct_binding.required_reviewers = Some(2);
        direct_binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
            bot_created_at: None,
            name: "Selected reviewer".into(), role: "Security".into(),
            instructions: String::new(), goals: String::new(), soul: String::new(),
            reasoning_effort: String::new(), skill_ids: vec![],
        });
        direct.reviewer_binding = Some(direct_binding);
        automatic.reviewer_binding = Some(reviewer_security::ReviewerBinding::native(
            &team, &automatic.id, automatic.created_at, &automatic.provider, &automatic.model,
            automatic.council.as_ref().unwrap(),
        ));
        team.workers.extend([direct, automatic]);
    }
    assert_eq!(council::status(&team).unwrap().state, "passed");
    // M3/S3 must not treat swapped, missing, or foreign reviewer sources
    // as a valid two-phase quorum, even when all numeric scores are high.
    for (label, worker_index, selected_bot) in [
        ("missing phase-one direct", 0usize, None),
        ("duplicate phase-one direct", 1, Some("selected-reviewer")),
        ("missing phase-two direct", 2, None),
        ("duplicate phase-two direct", 3, Some("selected-reviewer")),
        ("foreign phase-two bot", 2, Some("foreign-reviewer")),
    ] {
        let mut forged = team.clone();
        forged.workers[worker_index].reviewer_binding.as_mut().unwrap().reviewer_bot_id =
            selected_bot.map(|id| id.to_string());
        assert_ne!(council::status(&forged).unwrap().state, "passed",
            "{label} must not satisfy an M3 native S3 reviewer source");
        assert!(finish_refusal(&forged).is_some(),
            "{label} must keep the terminal gate closed");
    }
    let mut first_phase = team.clone();
    first_phase.workers.retain(|worker| worker.council.as_ref()
        .is_some_and(|seat| seat.round == 1));
    assert_eq!(council::status(&first_phase).unwrap().state, "dispatch");
    // A valid partially filled wave must still admit its missing source.
    let mut pending = first_phase.clone();
    pending.workers.retain(|worker| worker.id == "phase-1-direct");
    assert_eq!(council::status(&pending).unwrap().state, "dispatch");
    assert_eq!(council::round_for(&pending, pending.config.council.as_ref().unwrap(), None).unwrap(), 1);
    first_phase.workers[0].reviewer_binding.as_mut().unwrap().reviewer_bot_id = None;
    assert_ne!(council::status(&first_phase).unwrap().state, "dispatch",
        "an M3 source-less first phase must not advertise S3 challenge admission");
    assert!(council::round_for(&first_phase, first_phase.config.council.as_ref().unwrap(), None).is_err(),
        "a malformed M3 source roster must not admit another S3 reviewer");
    link_native_root_reviewers(&store, &sid, &team.workers);
    for worker in &team.workers {
        reviewer_security::record_native_authority(
            &store, &sid, worker.reviewer_binding.as_ref().unwrap(),
        ).unwrap();
    }
    assert!(mixed_native_authority_current(&store, &team),
        "a complete M3 S3 Council needs recorded read-only authority in both phases");
    for worker in &team.workers[2..] {
        assert_bounded_native_report(&store, &worker.session_id, || {
            assert!(!mixed_native_authority_current(&store, &team),
                "invalid S3 challenger reports cannot authorize a root pass");
        });
        assert!(mixed_native_authority_current(&store, &team));
    }

    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, "native-reviewer-authority:phase-1-direct"],
    ).unwrap();
    assert!(!mixed_native_authority_current(&store, &team),
        "a phase-two score cannot approve a revoked phase-one direct reviewer");
    reviewer_security::record_native_authority(
        &store, &sid, team.workers[0].reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, "native-reviewer-authority:phase-1-automatic"],
    ).unwrap();
    assert!(!mixed_native_authority_current(&store, &team),
        "a phase-two score cannot approve a missing phase-one automatic grant");
    reviewer_security::record_native_authority(
        &store, &sid, team.workers[1].reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, "native-reviewer-authority:phase-2-automatic"],
    ).unwrap();
    assert!(!mixed_native_authority_current(&store, &team),
        "the existing latest-phase authority gate remains mandatory");
}

#[test]
fn mixed_automatic_and_direct_bot_sources_preserve_legacy_defaults_and_capacity() {
    let original = on(9.0, 10, 0);
    assert_eq!(serde_json::to_value(&original).unwrap(),
        json!({"target":9.0,"maxRounds":10,"reviewers":0}));
    let mut mixed = original.clone();
    mixed.reviewer_bot_ids = vec!["security-bot".into()];
    mixed.automatic_reviewers = 1;
    assert!(mixed.validate().is_ok());
    assert_eq!(mixed.needed(), 2);
    assert_eq!(serde_json::to_value(&mixed).unwrap()["automaticReviewers"], 1);
    assert!(council::reviewer_source_for(&team_with(mixed.clone(), vec![]),
        &CouncilSeat { round: 1, lens: "Security".into(), score: None, started_at: 0, closed_by_selection: false, reported_severe_finding: false, reported_conflict: false },
        None, None).unwrap_err().contains("councilReviewerSource"));
    mixed.automatic_reviewers = 8;
    assert!(mixed.validate().unwrap_err().contains("eight top-level"));
    mixed.automatic_reviewers = 1;
    mixed.reviewers = 2;
    assert!(mixed.validate().unwrap_err().contains("reviewers=0"));
    let mut direct_only = original;
    direct_only.reviewer_bot_ids = vec!["security-bot".into()];
    assert!(direct_only.validate().unwrap_err().contains("2 to 8"));
    assert_eq!(council::reviewer_source_for(&team_with(on(9.0, 10, 0), vec![]),
        &CouncilSeat { round: 1, lens: "Security".into(), score: None, started_at: 0, closed_by_selection: false, reported_severe_finding: false, reported_conflict: false },
        None, Some(council::CouncilReviewerSource::DirectBot)).unwrap_err(),
        "Council reviewer source is not enabled for this task.");
}

#[test]
fn mixed_council_admission_gates_each_real_source_and_preserves_its_score() {
    let mut config = on(9.0, 3, 0);
    config.reviewer_bot_ids = vec!["security-bot".into()];
    config.automatic_reviewers = 1;
    let mut team = team_with(config.clone(), vec![]);
    let direct = council::seat_for(&team, Some("Security"), None).unwrap().unwrap();
    assert_eq!(council::reviewer_source_for(&team, &direct, None, Some(council::CouncilReviewerSource::DirectBot)).unwrap(),
        council::CouncilReviewerSource::DirectBot);
    let mut worker = seat("bot-review", 1, Some(9.9), SINCE + 1);
    worker.council.as_mut().unwrap().lens = "Security".into();
    let mut binding = reviewer_security::ReviewerBinding::native(
        &team, &worker.id, worker.created_at, &worker.provider, &worker.model, worker.council.as_ref().unwrap());
    binding.reviewer_bot_id = Some("security-bot".into());
    binding.roster_bot_ids = config.reviewer_bot_ids.clone();
    binding.required_reviewers = Some(2);
    binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
        bot_created_at: None,
        name: "Security".into(), role: "QA".into(), instructions: String::new(),
        goals: String::new(), soul: String::new(), reasoning_effort: String::new(), skill_ids: vec![],
    });
    worker.reviewer_binding = Some(binding);
    team.workers.push(worker);
    let automatic = council::seat_for(&team, Some("Compatibility"), None).unwrap().unwrap();
    assert_eq!(council::reviewer_source_for(&team, &automatic, None, Some(council::CouncilReviewerSource::Automatic)).unwrap(),
        council::CouncilReviewerSource::Automatic);
    let mut other = seat("automatic-review", 1, Some(7.0), SINCE + 2);
    other.council.as_mut().unwrap().lens = "Compatibility".into();
    other.reviewer_binding = Some(reviewer_security::ReviewerBinding::native(
        &team, &other.id, other.created_at, &other.provider, &other.model, other.council.as_ref().unwrap()));
    team.workers.push(other);
    assert!(team.workers.iter().all(|w| w.reviewer_binding.as_ref().unwrap().validate(&team, w).is_ok()));
    assert!(council::complete(&team, &config, 1), "both real top-level sources must report");
    assert_eq!(council::status(&team).unwrap().lowest, Some(7.0));
    assert_eq!(council::reviewer_source_for(&team, &automatic, None, Some(council::CouncilReviewerSource::Automatic)).unwrap_err(),
        "The selected Council reviewer source has no remaining seats in this round.");
    assert_eq!(council::reviewer_source_for(&team, &direct, None, Some(council::CouncilReviewerSource::DirectBot)).unwrap_err(),
        "The selected Council reviewer source has no remaining seats in this round.");
    assert!(council::reviewer_source_for(&team, &automatic, Some("bot-review"),
        Some(council::CouncilReviewerSource::Automatic)).unwrap_err().contains("replacement cannot change"));
}

#[test]
fn mixed_council_never_substitutes_duplicate_bot_or_automatic_scores_for_required_sources() {
    let mut config = on(9.0, 3, 0);
    config.reviewer_bot_ids = vec!["security-bot".into()];
    config.automatic_reviewers = 1;
    let mut team = team_with(config.clone(), vec![
        seat("first-auto", 1, Some(9.9), SINCE + 1),
        seat("second-auto", 1, Some(9.7), SINCE + 2),
    ]);
    assert!(!council::complete(&team, &config, 1));
    assert_ne!(council::status(&team).unwrap().state, "passed");

    let mut direct_binding = reviewer_security::ReviewerBinding::native(
        &team, &team.workers[0].id, team.workers[0].created_at,
        &team.workers[0].provider, &team.workers[0].model,
        team.workers[0].council.as_ref().unwrap(),
    );
    direct_binding.reviewer_bot_id = Some("security-bot".into());
    direct_binding.roster_bot_ids = config.reviewer_bot_ids.clone();
    direct_binding.required_reviewers = Some(config.needed());
    direct_binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
        bot_created_at: None,
        name: "Security".into(), role: "Reviewer".into(), instructions: String::new(),
        goals: String::new(), soul: String::new(), reasoning_effort: String::new(),
        skill_ids: vec![],
    });
    team.workers[0].reviewer_binding = Some(direct_binding.clone());
    assert!(!council::complete(&team, &config, 1),
        "a selected bot must not make an unbound automatic seat count");
    let automatic = reviewer_security::ReviewerBinding::native(
        &team, &team.workers[1].id, team.workers[1].created_at,
        &team.workers[1].provider, &team.workers[1].model,
        team.workers[1].council.as_ref().unwrap(),
    );
    team.workers[1].reviewer_binding = Some(automatic);
    assert!(team.workers.iter().all(|w| w.reviewer_binding.as_ref().unwrap().validate(&team, w).is_ok()));
    assert!(council::complete(&team, &config, 1));
    assert_eq!(council::status(&team).unwrap().state, "passed");

    team.workers[1].reviewer_binding = Some(direct_binding);
    assert!(!council::complete(&team, &config, 1), "one bot cannot take both top-level seats");
    assert_ne!(council::status(&team).unwrap().state, "passed");

    team.workers[1].reviewer_binding = None;
    team.workers[1].read_only = false;
    assert!(!council::complete(&team, &config, 1), "writable workers cannot review");
}

#[test]
fn selected_bot_quorum_is_frozen_when_later_round_chooses_more_bots() {
    let mut original = on(9.0, 10, 0);
    original.reviewer_bot_ids = vec!["bot-1".into(), "bot-2".into()];
    let mut team = team_with(original.clone(), vec![
        seat("worker-one", 1, Some(9.0), SINCE + 1),
        seat("worker-two", 1, Some(9.0), SINCE + 2),
    ]);
    for index in 0..team.workers.len() {
        let worker = &team.workers[index];
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &worker.id, worker.created_at, &worker.provider, &worker.model, worker.council.as_ref().unwrap(),
        );
        binding.reviewer_bot_id = Some(original.reviewer_bot_ids[index].clone());
        binding.roster_bot_ids = original.reviewer_bot_ids.clone();
        binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
            bot_created_at: None,
            name: format!("Reviewer {}", index + 1), role: "QA".into(),
            instructions: String::new(), goals: String::new(), soul: String::new(),
            reasoning_effort: String::new(), skill_ids: vec![],
        });
        team.workers[index].reviewer_binding = Some(binding);
    }
    assert!(council::complete(&team, &original, 1));
    let mut changed_while_open = original.clone();
    changed_while_open.reviewer_bot_ids.push("bot-3".into());
    // A completed round can be followed by an explicitly selected new roster,
    // but the previous issued quorum remains two.
    assert!(bot_reviewers::allow_roster_change(&team, &Some(changed_while_open.clone())).is_ok());
    let mut expanded = original.clone();
    expanded.reviewer_bot_ids.push("bot-3".into());
    assert!(council::complete(&team, &expanded, 1));
    team.workers[1].council.as_mut().unwrap().score = None;
    team.config.council = Some(expanded);
    assert!(finish_refusal(&team).unwrap().contains("at least 2 needed"), "the refusal must report the issued quorum too");
    assert!(!bot_reviewers::occupied_bot_ids(&team, 2, None).contains("bot-1"));
    team.council_since += 20;
    assert!(bot_reviewers::occupied_bot_ids(&team, 1, None).is_empty());
}

#[test]
fn automatic_quorum_edits_apply_to_issued_and_legacy_s2_seats() {
    let original = on(9.0, 10, 3);
    let mut team = team_with(original.clone(), vec![
        seat("a", 1, Some(9.0), SINCE + 1), seat("b", 1, Some(9.0), SINCE + 2),
    ]);
    for index in 0..team.workers.len() {
        let worker = &team.workers[index];
        let mut binding = reviewer_security::ReviewerBinding::native(
            &team, &worker.id, worker.created_at, &worker.provider, &worker.model, worker.council.as_ref().unwrap(),
        );
        assert_eq!(binding.required_reviewers, None);
        // Previously issued S2 automatic bindings incorrectly froze this count.
        binding.required_reviewers = Some(3);
        team.workers[index].reviewer_binding = Some(binding);
    }
    assert!(!council::complete(&team, &original, 1));
    team.config.council = Some(on(9.0, 10, 2));
    assert!(finish_refusal(&team).is_none(), "lowering the automatic count completes the round");
    team.config.council = Some(on(9.0, 10, 4));
    assert!(finish_refusal(&team).unwrap().contains("at least 4 needed"));
}

#[test]
fn selected_roster_change_recovers_a_settled_incomplete_round_without_losing_history() {
    let mut original = on(9.0, 10, 0);
    original.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];
    let mut team = team_with(original.clone(), vec![
        seat("a", 1, Some(5.0), SINCE + 1), seat("b", 1, None, SINCE + 2),
    ]);
    team.workers[1].status = "running".into();
    let mut next = original.clone();
    next.reviewer_bot_ids[1] = "bot-c".into();
    assert!(bot_reviewers::allow_roster_change(&team, &Some(next.clone())).unwrap_err().contains("Finish or stop"));
    team.workers[1].status = "stopped".into();
    assert!(bot_reviewers::allow_roster_change(&team, &Some(next.clone())).is_ok());
    bot_reviewers::recover_roster_change(&mut team, &Some(next.clone()));
    team.config.council = Some(next.clone());
    assert!(team.workers[1].abandoned);
    assert!(!team.workers[0].abandoned);
    assert_eq!(team.workers[0].council.as_ref().unwrap().score, Some(5.0));
    assert!(finish_refusal(&team).unwrap().contains("closed by the user's reviewer selection change"));
    assert_eq!(council::round_for(&team, &next, None).unwrap(), 2, "a user selection change explicitly recovers, even after a low score");
    assert!(council::seat_for(&team, Some("new lens"), None).unwrap_err().contains("fixed"));
    let saved = serde_json::to_string(&team).unwrap();
    let restored: TeamSnapshot = serde_json::from_str(&saved).unwrap();
    assert_eq!(council::round_for(&restored, &next, None).unwrap(), 2);
    next.max_rounds = 1;
    team.config.council = Some(next.clone());
    assert!(council::round_for(&team, &next, None).unwrap_err().contains("limit"));
    assert_eq!(finish_refusal(&team), None, "recovery cannot bypass the native round limit");
}

#[test]
fn selected_roster_cannot_shrink_below_the_cycles_fixed_lenses() {
    let mut original = on(9.0, 10, 0);
    original.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into(), "bot-c".into()];
    let mut team = team_with(original.clone(), vec![
        seat("a", 1, Some(9.0), SINCE + 1), seat("b", 1, Some(9.0), SINCE + 2), seat("c", 1, Some(9.0), SINCE + 3),
    ]);
    let mut smaller = original;
    smaller.reviewer_bot_ids.pop();
    assert!(bot_reviewers::allow_roster_change(&team, &Some(smaller.clone())).unwrap_err().contains("fixed 3 lenses"));
    team.council_since += 100;
    assert!(bot_reviewers::allow_roster_change(&team, &Some(smaller.clone())).is_ok(), "previous-cycle lenses do not constrain a new roster");
    team.council_since = SINCE;
    team.config.council = Some(smaller);
    team.workers.pop();
    team.workers[1].council.as_mut().unwrap().score = None;
    team.workers[1].abandoned = true;
    assert!(council::seat_for(&team, Some("third lens"), None).unwrap_err().contains("cannot cover"));
}

#[test]
fn recovering_an_automatic_round_with_a_smaller_selected_quorum_needs_fresh_scores() {
    let mut team = team_with(on(9.0, 10, 3), vec![
        seat("a", 1, Some(9.0), SINCE + 1), seat("b", 1, Some(9.0), SINCE + 2),
    ]);
    let mut selected = on(9.0, 10, 0);
    selected.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];
    bot_reviewers::allow_roster_change(&team, &Some(selected.clone())).unwrap();
    bot_reviewers::recover_roster_change(&mut team, &Some(selected.clone()));
    team.config.council = Some(selected.clone());
    assert!(!council::complete(&team, &selected, 1));
    assert_eq!(council::status(&team).unwrap().state, "dispatch");
    assert!(finish_refusal(&team).unwrap().contains("closed"));
    assert_eq!(council::round_for(&team, &selected, None).unwrap(), 2);
}

#[test]
fn resumed_selected_seat_fails_closed_if_bot_was_paused_or_removed() {
    let (store, mut team) = fixture();
    let project = store.session(&team.session_id).unwrap().project_id;
    store.db.execute(
        "INSERT INTO bots(id,name,role,project_id,provider,model,mode,created_at,updated_at)
         VALUES('bot-a','Reviewer','QA',?1,'codex','frozen-model','full',1,1)",
        [&project],
    ).unwrap();
    let mut worker = seat("resume-reviewer", 1, None, SINCE + 1);
    worker.status = "running".into();
    team.council_since = SINCE;
    team.config.council = Some(on(9.0, 10, 2));
    let mut binding = reviewer_security::ReviewerBinding::native(
        &team, &worker.id, worker.created_at, &worker.provider,
        &worker.model, worker.council.as_ref().unwrap(),
    );
    binding.snapshot.provider = "codex".into();
    binding.snapshot.model = "frozen-model".into();
    binding.reviewer_bot_id = Some("bot-a".into());
    binding.snapshot.bot_context = Some(
        reviewer_security::ReviewerBotContext::from_bot(&crate::bots::get(&store, "bot-a").unwrap()),
    );
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false).is_ok());
    store.db.execute(
        "UPDATE bots SET name='Changed',instructions='New instructions',model='new-model'
         WHERE id='bot-a'",
        [],
    ).unwrap();
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false).is_ok(),
        "profile edits must not rewrite or invalidate an already frozen seat");
    assert_eq!(binding.snapshot.model, "frozen-model");
    assert_eq!(binding.snapshot.bot_context.as_ref().unwrap().name, "Reviewer");
    store.db.execute("UPDATE bots SET paused=1 WHERE id='bot-a'", []).unwrap();
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false)
        .unwrap_err().contains("paused"));
    store.db.execute("DELETE FROM bots WHERE id='bot-a'", []).unwrap();
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false)
        .unwrap_err().contains("removed"));
    store.db.execute(
        "INSERT INTO bots(id,name,role,project_id,provider,model,mode,created_at,updated_at)
         VALUES('bot-a','Replacement','QA',?1,'codex','frozen-model','full',2,2)",
        [&project],
    ).unwrap();
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false)
        .unwrap_err().contains("identity was replaced"));
}

// A durable delivery without an isolated Council thread or opt-in is still
// an explicit executor identity. Exercise the shared native boundary without
// creating an unrelated Council request or broadening Channel authorization.
fn attach_executor_delivery_without_council(store: &Store, sid: &str, bot_id: &str) {
    let now = storage::now();
    store.db.execute(
        "INSERT INTO bot_shared_channels(id,name,created_at,updated_at)
         VALUES('executor-only-channel','Executor only',?1,?1)", [now],
    ).unwrap();
    store.db.execute(
        "INSERT INTO bot_shared_channel_messages(id,channel_id,kind,text,status,created_at)
         VALUES('executor-only-message','executor-only-channel','user','Execute','in_progress',?1)",
        [now],
    ).unwrap();
    store.db.execute(
        "INSERT INTO bot_shared_channel_deliveries
         (id,channel_id,message_id,bot_id,session_id,status,depth,created_at,updated_at)
         VALUES('executor-only-delivery','executor-only-channel','executor-only-message',
                ?1,?2,'queued',0,?3,?3)",
        params![bot_id, sid, now],
    ).unwrap();
}

#[test]
fn selected_reviewer_cannot_be_either_current_root_executor() {
    let (store, mut team) = fixture();
    let project = store.session(&team.session_id).unwrap().project_id;
    for id in ["thread-owner", "task-owner", "independent"] {
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES(?1,?1,?2,'codex','frozen-model','plan',1,1)",
            params![id, project],
        ).unwrap();
    }
    store.db.execute(
        "INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
         VALUES('thread-owner','direct','review-root',?1,1)",
        [&team.session_id],
    ).unwrap();
    let mut config = on(9.0, 3, 0);
    config.reviewer_bot_ids = vec!["task-owner".into(), "independent".into()];
    team.config.council = Some(config);
    team.council_since = SINCE;

    // Freeze a legitimate independent reviewer before task ownership changes.
    let first = bot_reviewers::seat_bot_inner(&store, &team, 1, None, false).unwrap().unwrap();
    assert_eq!(first.id, "task-owner");
    let mut worker = seat("selected-review", 1, Some(9.5), SINCE + 1);
    worker.provider = first.profile.provider.clone();
    worker.model = first.profile.model.clone();
    let mut binding = reviewer_security::ReviewerBinding::native(
        &team, &worker.id, worker.created_at, &worker.provider,
        &worker.model, worker.council.as_ref().unwrap(),
    );
    binding.reviewer_bot_id = Some(first.id);
    binding.snapshot.bot_context = Some(first.context);
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false).is_ok());

    store.db.execute(
        "INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'task-owner')",
        [&team.session_id],
    ).unwrap();
    // The first thread owner must not mask the second explicit task owner.
    for id in ["thread-owner", "task-owner"] {
        assert!(bot_reviewers::require_independent_reviewer(&store, &team.session_id, id)
            .unwrap_err().contains("own task"));
    }
    assert!(bot_reviewers::require_independent_reviewer(&store, &team.session_id, "independent").is_ok());
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
        .unwrap_err().contains("own task"), "frozen roster must recheck ownership");
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 2, None, false)
        .unwrap_err().contains("own task"), "fresh roster must recheck ownership");
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false)
        .unwrap_err().contains("own task"), "a previous grant must not authorize self-review");

    store.db.execute("DELETE FROM bot_tasks WHERE session_id=?1", [&team.session_id]).unwrap();
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false).is_ok());
    assert_eq!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
        .unwrap().unwrap().id, "task-owner");

    // A delivery may still exist when an ordinary thread/task association
    // does not. A frozen or fresh selected seat cannot review its executor.
    attach_executor_delivery_without_council(&store, &team.session_id, "task-owner");
    assert!(bot_reviewers::require_independent_reviewer(&store, &team.session_id, "task-owner")
        .unwrap_err().contains("own task"));
    assert!(bot_reviewers::require_independent_reviewer(&store, &team.session_id, "independent").is_ok());
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
        .unwrap_err().contains("own task"));
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 3, None, false)
        .unwrap_err().contains("own task"));
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false)
        .unwrap_err().contains("own task"));
    store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE id='executor-only-delivery'", []).unwrap();
    assert!(bot_reviewers::validate_frozen_seat(&store, &binding, false).is_ok());
}

#[test]
fn selected_council_failover_never_changes_its_frozen_provider_or_permissions() {
    let (state, sid, _run) = failover_state("gpt-5", &["codex", "cline"]);
    let store = state.store.lock().unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    team.workers[0].status = "failed".into();
    team.workers[0].council = Some(CouncilSeat {
        round: 1, lens: "security".into(), score: None, started_at: 1, closed_by_selection: false, reported_severe_finding: false, reported_conflict: false,
    });
    let worker = &team.workers[0];
    let mut binding = reviewer_security::ReviewerBinding::native(
        &team, &worker.id, worker.created_at, &worker.provider,
        &worker.model, worker.council.as_ref().unwrap(),
    );
    binding.reviewer_bot_id = Some("selected-bot".into());
    binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
        bot_created_at: None,
        name: "Selected".into(), role: "QA".into(), instructions: "Review".into(),
        goals: String::new(), soul: String::new(), reasoning_effort: String::new(),
        skill_ids: Vec::new(),
    });
    team.workers[0].reviewer_binding = Some(binding.clone());
    let before = (team.workers[0].provider.clone(), team.workers[0].model.clone(),
        team.workers[0].session_id.clone());
    assert!(!fail_over(&store, &mut team, 0, "provider failure").unwrap(),
        "a cross-harness fallback cannot inherit a selected seat's tool authority");
    assert_eq!((team.workers[0].provider.clone(),team.workers[0].model.clone(),
        team.workers[0].session_id.clone()), before);
    assert_eq!(team.workers[0].reviewer_binding.as_ref(),Some(&binding));
    assert_eq!(team.workers[0].status, "failed");
    assert!(team.workers[0].error.as_deref().unwrap().contains("policy_unsupported"));
    assert_eq!(store.session(&before.2).unwrap().provider, before.0,
        "the native session must not be silently changed on an unsupported fallback");
}

#[test]
fn selected_round_freezes_all_profiles_before_split_dispatch_and_replacement() {
    let (store, mut team) = fixture();
    let project = store.session(&team.session_id).unwrap().project_id;
    for id in ["bot-a", "bot-b"] {
        store.db.execute("INSERT INTO bots(id,name,role,instructions,goals,soul,project_id,provider,model,mode,created_at,updated_at,skills) VALUES(?1,?1,'QA','Original instructions','Original goals','Original soul',?2,'codex','frozen-model','full',1,1,'[\"original-skill\"]')", params![id, project]).unwrap();
    }
    let mut config = on(9.0, 10, 0);
    config.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];
    config.review_permissions = Some(reviewer_security::ReviewerPermissionSelection {
        authorization_id: "user-task-grant".into(),
        grants: vec![reviewer_security::ReviewerCapabilityGrant {
            tool: "pandacode_open_file".into(), action: "call".into(), action_argument: None,
            resource_argument: "path".into(), resource: "src/main.ts".into(),
        }],
    });
    team.config.council = Some(config);
    team.council_since = SINCE;
    // Only executable discovery is disabled: this test executes the real DB resolver and policy.
    let first = bot_reviewers::seat_bot_inner(&store, &team, 1, None, false).unwrap().unwrap();
    let mut worker = seat("first", 1, None, SINCE + 1);
    worker.status = "failed".into();
    worker.provider = first.profile.provider.clone();
    worker.model = first.profile.model.clone();
    let mut binding = reviewer_security::ReviewerBinding::native(&team, &worker.id, worker.created_at, &worker.provider, &worker.model, worker.council.as_ref().unwrap());
    binding.reviewer_bot_id = Some(first.id.clone());
    binding.roster_bot_ids = first.roster_bot_ids.clone();
    binding.snapshot.bot_context = Some(first.context.clone());
    binding.snapshot.tool_policy = first.tool_policy.clone();
    reviewer_security::record_native_authority(&store, &team.session_id, &binding).unwrap();
    worker.reviewer_binding = Some(binding);
    team.workers.push(worker);
    store.db.execute("UPDATE bots SET provider='claude',model='edited-model',name='Edited',instructions='Edited instructions',goals='Edited goals',soul='Edited soul',reasoning_effort='high',skills='[\"edited-skill\"]'", []).unwrap();
    // Simulate a persisted reload between separate dispatches and an unrelated setting edit.
    team = serde_json::from_str(&serde_json::to_string(&team).unwrap()).unwrap();
    team.config.council.as_mut().unwrap().review_permissions = None;
    let second = bot_reviewers::seat_bot_inner(&store, &team, 1, None, false).unwrap().unwrap();
    assert_eq!(second.id, "bot-b");
    assert_eq!(second.profile.provider, "codex");
    assert_eq!(second.profile.model, "frozen-model");
    assert_eq!(second.profile.reasoning_effort, None);
    assert_eq!(second.context.instructions, "Original instructions");
    assert_eq!(second.context.goals, "Original goals");
    assert_eq!(second.context.soul, "Original soul");
    assert_eq!(second.context.skill_ids, vec!["original-skill"]);
    assert_eq!(second.tool_policy, first.tool_policy);
    let replacement = bot_reviewers::seat_bot_inner(&store, &team, 1, Some("first"), false).unwrap().unwrap();
    assert_eq!(replacement, first, "replacements retain persona, model, identity and task grants");
    let ordinary = crate::bots::get(&store, "bot-a").unwrap();
    assert_eq!(ordinary.model, "edited-model", "resolving frozen seats never rewrites the ordinary bot profile");
    assert_eq!(ordinary.instructions, "Edited instructions");
    let fresh = bot_reviewers::seat_bot_inner(&store, &team, 2, None, false).unwrap().unwrap();
    assert_eq!(fresh.profile.model, "edited-model", "a fresh round may adopt profile edits");
    assert_eq!(fresh.tool_policy, reviewer_security::ReviewerToolPolicy::NativeReadOnly);
    // The second bot has a frozen round profile even before its first worker
    // is admitted. Reusing its ID must not inherit that profile or grant.
    store.db.execute("UPDATE bots SET created_at=2 WHERE id='bot-b'", []).unwrap();
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
        .unwrap_err().contains("identity was replaced"));
    store.db.execute("UPDATE bots SET created_at=1 WHERE id='bot-b'", []).unwrap();
    assert_eq!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false).unwrap().unwrap(), second);
    store.db.execute("UPDATE bots SET paused=1 WHERE id='bot-b'", []).unwrap();
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false).unwrap_err().contains("paused"));
    store.db.execute("DELETE FROM bots WHERE id='bot-b'", []).unwrap();
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false).unwrap_err().contains("removed"));
    team.workers[0].reviewer_binding.as_mut().unwrap().snapshot.bot_context.as_mut().unwrap().instructions = "forged".into();
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, Some("first"), false).unwrap_err().contains("native authorization"));
}

#[test]
fn frozen_selected_roster_cannot_admit_removed_or_duplicate_direct_seats() {
    let (store, mut team) = fixture();
    let project = store.session(&team.session_id).unwrap().project_id;
    for id in ["bot-a", "bot-b", "bot-c"] {
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES(?1,?1,?2,'codex','frozen-model','plan',1,1)",
            params![id, project],
        ).unwrap();
    }
    let mut config = on(9.0, 3, 0);
    config.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];
    team.config.council = Some(config);
    team.council_since = SINCE;
    let first = bot_reviewers::seat_bot_inner(&store, &team, 1, None, false).unwrap().unwrap();
    assert_eq!(first.id, "bot-a");
    let key = format!("native-reviewer-round:{}:1", team.council_since);
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
        params![team.session_id, key], |row| row.get(0),
    ).unwrap();

    // An old persisted round must not resurrect a deselected bot.
    team.config.council.as_mut().unwrap().reviewer_bot_ids = vec!["bot-b".into(), "bot-c".into()];
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
        .unwrap_err().contains("frozen reviewer roster"));
    team.config.council.as_mut().unwrap().reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];

    // A duplicate or mismatched roster inside the frozen record must fail closed.
    let mut corrupted: serde_json::Value = serde_json::from_str(&original).unwrap();
    corrupted[1]["id"] = serde_json::json!("bot-a");
    store.db.execute(
        "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
        params![team.session_id, key, corrupted.to_string()],
    ).unwrap();
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
        .unwrap_err().contains("frozen reviewer roster"));
    let mut corrupted: serde_json::Value = serde_json::from_str(&original).unwrap();
    corrupted[0]["roster_bot_ids"] = serde_json::json!(["bot-a", "bot-c"]);
    let corrupted = corrupted.to_string();
    store.db.execute(
        "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
        params![team.session_id, key, corrupted],
    ).unwrap();
    assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
        .unwrap_err().contains("frozen reviewer roster"));
    let retained: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
        params![team.session_id, key], |row| row.get(0),
    ).unwrap();
    assert_eq!(retained, corrupted, "denied admission must not rewrite the frozen round");
    store.db.execute(
        "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
        params![team.session_id, key, original],
    ).unwrap();
    assert_eq!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
        .unwrap().unwrap(), first);
}

#[test]
fn composed_direct_rosters_reject_missing_frozen_creation_identity() {
    use council::{CouncilExecutionStrategy, CouncilNestedReviewer};
    // M3, M6 and M7 all use the same frozen direct-bot admission path.
    for (automatic, nested) in [(1, false), (0, true), (1, true)] {
        for strategy in [CouncilExecutionStrategy::Parallel, CouncilExecutionStrategy::Escalated, CouncilExecutionStrategy::TwoPhase] {
            let (store, mut team) = fixture();
            let project = store.session(&team.session_id).unwrap().project_id;
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES('bot-a','Reviewer',?1,'codex','frozen-model','plan',1,1)",
                [&project],
            ).unwrap();
            let mut config = on(9.0, 3, 0);
            config.reviewer_bot_ids = vec!["bot-a".into()];
            config.automatic_reviewers = automatic;
            config.strategy = strategy;
            if nested {
                config.nested_bot_reviewers = vec![CouncilNestedReviewer {
                    bot_id: "child-a".into(), child_reviewers: 2, child_target: 9.0,
                    child_max_rounds: 3, escalation_policy: Default::default(),
                }];
            }
            config.validate().unwrap();
            team.config.council = Some(config);
            team.council_since = SINCE;
            let first = bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
                .unwrap().unwrap();
            let key = format!("native-reviewer-round:{}:1", team.council_since);
            let original: String = store.db.query_row(
                "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
                params![team.session_id, key], |row| row.get(0),
            ).unwrap();
            let mut corrupted: serde_json::Value = serde_json::from_str(&original).unwrap();
            assert_eq!(corrupted[0]["context"]["botCreatedAt"], json!(1));
            assert!(corrupted[0]["context"].as_object_mut().unwrap().remove("botCreatedAt").is_some());
            let corrupted = corrupted.to_string();
            store.db.execute(
                "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
                params![team.session_id, key, &corrupted],
            ).unwrap();
            // Reusing an ID must not inherit the previous bot's frozen persona.
            store.db.execute("UPDATE bots SET created_at=2 WHERE id='bot-a'", []).unwrap();
            assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
                .unwrap_err().contains("frozen reviewer creation identity"));
            let retained: String = store.db.query_row(
                "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
                params![team.session_id, key], |row| row.get(0),
            ).unwrap();
            assert_eq!(retained, corrupted, "denied admission must not rewrite the frozen record");
            store.db.execute(
                "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2 AND kind='reviewer_round'",
                params![team.session_id, key, &original],
            ).unwrap();
            assert!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
                .unwrap_err().contains("identity was replaced"));
            store.db.execute("UPDATE bots SET created_at=1 WHERE id='bot-a'", []).unwrap();
            assert_eq!(bot_reviewers::seat_bot_inner(&store, &team, 1, None, false)
                .unwrap().unwrap(), first);
        }
    }
}

#[test]
fn selected_reviewer_skills_are_frozen_with_native_round_without_global_activation() {
    selected_reviewer_skill_round_case(false);
}

#[test]
fn composed_direct_reviewer_skills_reject_foreign_round_scope_and_replacement() {
    selected_reviewer_skill_round_case(true);
}

fn selected_reviewer_skill_round_case(composed: bool) {
    use crate::skills::{Kind, Library, Source};
    let (store, mut team) = fixture();
    let root = std::env::temp_dir().join(format!("council-s3-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("skills")).unwrap();
    let library = Library::new(root.join("skills"), root.clone());
    let imported = library.import(
        Kind::Skill,
        vec![("SKILL.md".into(), b"Use a source-linked checklist for this review.".to_vec())],
        "review-checklist",
        Source { kind: "folder".into(), location: "review-checklist".into(), git_ref: None, commit: None },
    ).unwrap();
    let skill_id = imported.meta.id;
    let project = store.session(&team.session_id).unwrap().project_id;
    for id in ["bot-a", "bot-b"] {
        store.db.execute(
            "INSERT INTO bots(id,name,role,instructions,goals,soul,project_id,provider,model,mode,created_at,updated_at,skills) VALUES(?1,?1,'Reviewer','Inspect sources','','',?2,'codex','frozen-model','full',1,1,?3)",
            params![id, project, serde_json::json!([skill_id.clone()]).to_string()],
        ).unwrap();
    }
    let mut config = on(9.0, 10, 0);
    config.reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];
    if composed { config.automatic_reviewers = 1; }
    let quorum = config.needed();
    team.config.council = Some(config);
    team.council_since = SINCE;
    let first = bot_reviewers::seat_bot_inner_with_skills(&store, &team, 1, None, &library).unwrap().unwrap();
    let initial = first.skills.as_ref().unwrap();
    assert_eq!(initial.pins.len(), 1);
    assert_eq!(initial.pins[0].id, skill_id);
    assert_eq!(initial.pins[0].delivery_mode, "isolated_files");
    assert!(initial.prompt.contains("source-linked checklist"));
    assert!(initial.verify().is_ok());
    assert!(library.list().unwrap().iter().all(|entry| entry.meta.activations.is_empty()));

    let mut worker = seat("first", 1, None, SINCE + 1);
    worker.provider = first.profile.provider.clone();
    worker.model = first.profile.model.clone();
    let mut binding = reviewer_security::ReviewerBinding::native(
        &team, &worker.id, worker.created_at, &worker.provider, &worker.model, worker.council.as_ref().unwrap(),
    );
    binding.reviewer_bot_id = Some(first.id.clone());
    binding.roster_bot_ids = first.roster_bot_ids.clone();
    binding.required_reviewers = Some(quorum);
    binding.snapshot.bot_context = Some(first.context.clone());
    binding.snapshot.tool_policy = first.tool_policy.clone();
    binding.snapshot.skills = first.skills.clone();
    reviewer_security::record_native_authority(&store, &team.session_id, &binding).unwrap();
    worker.reviewer_binding = Some(binding);
    team.workers.push(worker);
    let issued = team.workers[0].reviewer_binding.as_ref().unwrap().clone();
    assert!(reviewer_security::validate_issued_authority(&store, &team.session_id, &issued).is_ok());
    let mut tampered = issued;
    tampered.snapshot.skills.as_mut().unwrap().prompt.push_str("\nForged instruction");
    assert!(reviewer_security::validate_issued_authority(&store, &team.session_id, &tampered)
        .unwrap_err().contains("reviewer_session_mismatch"));

    // A library replacement between separately dispatched seats cannot alter this round.
    library.import(
        Kind::Skill,
        vec![("SKILL.md".into(), b"This new revision must wait for the next Council round.".to_vec())],
        "review-checklist",
        Source { kind: "folder".into(), location: "review-checklist".into(), git_ref: None, commit: None },
    ).unwrap();
    let second = bot_reviewers::seat_bot_inner_with_skills(&store, &team, 1, None, &library).unwrap().unwrap();
    assert_eq!(second.id, "bot-b");
    let second_skills = second.skills.as_ref().unwrap();
    assert_eq!(second_skills.pins[0].content_sha256, initial.pins[0].content_sha256,
        "an in-flight Council must retain its original pinned package digest");
    assert_eq!(second_skills.pins[0].file_sha256, initial.pins[0].file_sha256,
        "a replacement in the central library must not alter the frozen file set");
    assert_ne!(second_skills.pins[0].staged_path, initial.pins[0].staged_path,
        "distinct reviewers must not share an immutable staging directory");
    assert!(second_skills.verify().is_ok());
    assert!(second_skills.prompt.contains("source-linked checklist"));
    assert!(!second.skills.as_ref().unwrap().prompt.contains("new revision"));

    let key = format!("native-reviewer-round:{}:1", team.council_since);
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        params![team.session_id, key], |row| row.get(0),
    ).unwrap();
    let update = |value: &str| {
        store.db.execute(
            "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
            params![team.session_id, key, value],
        ).unwrap();
    };
    let mut foreign: Value = serde_json::from_str(&original).unwrap();
    foreign[0]["skills"] = serde_json::to_value(second_skills).unwrap();
    update(&foreign.to_string());
    let error = bot_reviewers::seat_bot_inner_with_skills(&store, &team, 1, Some("first"), &library).unwrap_err();
    assert!(error.contains(if composed { "another reviewer round" } else { "replacement differs" }), "{error}");

    let mut changed_prompt: Value = serde_json::from_str(&original).unwrap();
    changed_prompt[0]["skills"]["prompt"] = json!("Different frozen instructions");
    update(&changed_prompt.to_string());
    assert!(bot_reviewers::seat_bot_inner_with_skills(&store, &team, 1, Some("first"), &library)
        .unwrap_err().contains("replacement differs"));

    if composed {
        // The second bot has no issued worker yet. Its own scoped pin is
        // still required; package integrity alone cannot authorize reuse.
        let mut foreign: Value = serde_json::from_str(&original).unwrap();
        foreign[1]["skills"] = serde_json::to_value(initial).unwrap();
        update(&foreign.to_string());
        assert!(bot_reviewers::seat_bot_inner_with_skills(&store, &team, 1, None, &library)
            .unwrap_err().contains("another reviewer round"));
        let mut missing: Value = serde_json::from_str(&original).unwrap();
        missing[1]["skills"]["pins"][0]["stagedPath"] = Value::Null;
        update(&missing.to_string());
        assert!(bot_reviewers::seat_bot_inner_with_skills(&store, &team, 1, None, &library)
            .unwrap_err().contains("inconsistent frozen skill delivery mode"));
    }
    update(&original);
    assert_eq!(bot_reviewers::seat_bot_inner_with_skills(&store, &team, 1, Some("first"), &library).unwrap().unwrap(), first);
    assert_eq!(bot_reviewers::seat_bot_inner_with_skills(&store, &team, 1, None, &library).unwrap().unwrap(), second);
    assert!(library.list().unwrap().iter().all(|entry| entry.meta.activations.is_empty()));
    let staged = initial.pins[0].staged_path.as_ref().unwrap();
    let file = std::path::Path::new(staged).join("SKILL.md");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    #[cfg(windows)]
    crate::skills::reviewer::clear_staged_readonly(&file).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn both_native_configuration_paths_recover_stopped_selected_rounds() {
    for use_setup in [false, true] {
        let (state, sid) = council_state(on(9.0, 10, 0));
        let mut team = saved(&state, &sid);
        team.config.council.as_mut().unwrap().reviewer_bot_ids = vec!["bot-a".into(), "bot-b".into()];
        team.workers = vec![seat("stopped", 1, None, storage::now())];
        team.workers[0].status = "stopped".into();
        team.status = "paused".into();
        store_team(&state, &mut team);
        let recovered = if use_setup {
            let store = state.store.lock().unwrap();
            let mut config = team.config.clone();
            config.council.as_mut().unwrap().reviewer_bot_ids.clear();
            let setup = profiles::TeamSetup { architect: profiles::ModelSelection::from_session(&store.session(&sid).unwrap()), config };
            apply_setup(&store, &mut team, &setup).unwrap();
            save(&store, &mut team).unwrap();
            team
        } else {
            council::set(&state, &sid, Some(on(9.0, 10, 0))).unwrap()
        };
        assert_eq!(recovered.status, "paused", "the user still controls Resume");
        assert!(recovered.workers[0].abandoned);
        assert!(recovered.workers[0].council.as_ref().unwrap().closed_by_selection);
        assert_eq!(council::round_for(&recovered, recovered.config.council.as_ref().unwrap(), None).unwrap(), 2);
    }
}

#[test]
fn selected_bot_authority_cannot_be_forged_in_a_legacy_reviewer() {
    let (state, sid) = council_state(on(9.0, 2, 2));
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments": [reviewer_assignment("review", "security")]})).unwrap();
    let mut team = saved(&state, &sid);
    let session = team.workers[0].session_id.clone();
    let id = team.workers[0].id.clone();
    let binding = team.workers[0].reviewer_binding.as_mut().unwrap();
    binding.reviewer_bot_id = Some("forged-bot".into());
    binding.snapshot.bot_context = Some(reviewer_security::ReviewerBotContext {
        bot_created_at: None,
        name: "Forged".into(), role: "Reviewer".into(), instructions: String::new(),
        goals: String::new(), soul: String::new(), reasoning_effort: String::new(), skill_ids: vec![],
    });
    let store = state.store.lock().unwrap();
    store.db.execute("DELETE FROM architect_requests WHERE worker_id=?1 AND kind='reviewer_authority'", [&id]).unwrap();
    save(&store, &mut team).unwrap();
    let admission = Admission { parent: sid.clone(), generation: team.generation };
    assert!(reviewer_policy(&store, &session, Some(&admission)).unwrap_err().contains("capability_not_authorized"));
}


/// `max_rounds` 0 here stands for the most a config allows.
fn on(target: f64, max_rounds: usize, reviewers: usize) -> CouncilConfig {
    CouncilConfig { target, max_rounds: if max_rounds == 0 { 100 } else { max_rounds }, reviewers, ..CouncilConfig::default() }
}
/// A settled reviewer of the current cycle.
fn seat(id: &str, round: usize, score: Option<f64>, created: i64) -> Worker {
    let mut reviewer = worker(id, "completed", &[], &[]);
    reviewer.read_only = true;
    reviewer.created_at = created;
    reviewer.updated_at = created;
    reviewer.council = Some(CouncilSeat { round, lens: format!("lens {id}"), score, started_at: created, closed_by_selection: false, reported_severe_finding: false, reported_conflict: false });
    reviewer
}
fn writer(id: &str, wrote_at: i64) -> Worker {
    let mut writer = worker(id, "completed", &["src"], &[]);
    writer.created_at = wrote_at;
    writer.updated_at = wrote_at;
    writer.wrote_at = wrote_at;
    writer
}
fn team_with(config: CouncilConfig, workers: Vec<Worker>) -> TeamSnapshot {
    let (_, mut team) = fixture();
    team.config.council = Some(config);
    team.council_since = SINCE;
    team.workers = workers;
    team
}
/// A running team with Council on, saved in a fresh app state.
fn council_state(config: CouncilConfig) -> (AppState, String) {
    let (state, sid) = state_fixture();
    council::set(&state, &sid, Some(config)).unwrap();
    (state, sid)
}
fn reviewer_assignment(key: &str, lens: &str) -> Value {
    json!({"key":key,"profileId":"fast","name":key,"prompt":format!("Review {key}."),"files":[],"councilLens":lens})
}
#[test]
fn zcode_can_be_selected_as_a_council_reviewer_but_not_a_normal_architect_worker() {
    assert!(HARNESSES.contains(&"zcode"));
    assert!(validate_worker_role("zcode", true).is_ok());
    assert!(validate_worker_role("zcode", false).unwrap_err().contains("reviewer seats"));
    for name in ["codex", "claude", "opencode", "github-copilot", "muse", "pi", "omp", "hermes"] {
        assert!(validate_worker_role(name, true).is_ok());
        assert!(validate_worker_role(name, false).is_ok());
    }
}

#[test]
fn full_access_parent_council_reviewer_enforces_native_read_only_without_profile_mutation() {
    let (state, sid) = council_state(on(9.0, 2, 2));
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET mode='full' WHERE id=?1", [&sid]).unwrap();
    }
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("secure-review", "security")]
    })).unwrap();
    let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (run, _) = claim(&state, action);
    assert_eq!(run.config.mode, "plan", "Council must not inherit full access");
    assert!(run.config.reviewer_boundary);
    assert_eq!(run.config.reviewer_policy, Some(reviewer_security::ReviewerToolPolicy::NativeReadOnly));
    assert!(run.config.skill.is_none());
    assert!(run.config.goal.is_none());
    assert!(run.config.codex_settings.is_none());
    let store = state.store.lock().unwrap();
    assert_eq!(store.session(&sid).unwrap().mode, "full", "ordinary bot session remains unchanged");
    let saved = load(&store, &sid).unwrap().unwrap();
    let worker = &saved.workers[0];
    let binding = worker.reviewer_binding.as_ref().unwrap();
    assert_eq!(binding.seat_id, worker.id);
    assert_eq!(binding.round, 1);
    assert_eq!(binding.snapshot.provider, worker.provider);
    assert_eq!(binding.snapshot.tool_policy, reviewer_security::ReviewerToolPolicy::NativeReadOnly);
    assert!(binding.delivery_id.is_none());
    assert!(binding.reviewer_bot_id.is_none());
}

#[test]
fn mismatched_immutable_reviewer_binding_blocks_admission() {
    let (state, sid) = council_state(on(9.0, 2, 2));
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("review", "correctness")]
    })).unwrap();
    let mut team = saved(&state, &sid);
    let reviewer_session = team.workers[0].session_id.clone();
    team.workers[0].reviewer_binding.as_mut().unwrap().snapshot.provider = "forged".into();
    store_team(&state, &mut team);
    let admission = Admission { parent: sid.clone(), generation: team.generation };
    let error = reviewer_boundary(&state.store.lock().unwrap(), &reviewer_session, Some(&admission))
        .unwrap_err();
    assert!(error.contains("reviewer_session_mismatch"), "{error}");
}

#[test]
fn persisted_pre_s1_automatic_council_seat_gets_the_same_native_guard() {
    let (state, sid) = council_state(on(9.0, 2, 2));
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("legacy-review", "security")]
    })).unwrap();
    let mut team = saved(&state, &sid);
    let reviewer_session = team.workers[0].session_id.clone();
    team.workers[0].reviewer_binding = None;
    store_team(&state, &mut team);
    let admission = Admission { parent: sid.clone(), generation: team.generation };
    assert!(reviewer_boundary(&state.store.lock().unwrap(), &reviewer_session, Some(&admission)).unwrap());
    assert!(!reviewer_boundary(&state.store.lock().unwrap(), &sid, Some(&admission)).unwrap());
}

#[test]
fn frozen_revision_and_unbound_bot_delivery_ids_are_validated() {
    let (state, sid) = council_state(on(9.0, 2, 2));
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("revision-guard", "security")]
    })).unwrap();
    let mut team = saved(&state, &sid);
    let session = team.workers[0].session_id.clone();
    let admission = Admission { parent: sid.clone(), generation: team.generation };
    let original = team.workers[0].reviewer_binding.clone().unwrap();
    for changed in 0..3 {
        let mut binding = original.clone();
        match changed {
            0 => binding.artifact_revision = "forged".into(),
            1 => binding.reviewer_bot_id = Some("unexpected-bot".into()),
            _ => binding.delivery_id = Some("unexpected-delivery".into()),
        }
        team.workers[0].reviewer_binding = Some(binding);
        store_team(&state, &mut team);
        let error = reviewer_policy(&state.store.lock().unwrap(), &session, Some(&admission))
            .unwrap_err();
        assert!(error.contains("reviewer_session_mismatch"), "{error}");
    }
    team.workers[0].reviewer_binding = Some(original);
    store_team(&state, &mut team);
    assert!(reviewer_policy(&state.store.lock().unwrap(), &session, Some(&admission))
        .unwrap().is_some());
}

#[test]
fn forged_but_well_formed_revision_is_rejected_against_native_issuance() {
    let (state, sid) = council_state(on(9.0, 2, 2));
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("revision-integrity", "correctness")]
    })).unwrap();
    let mut team = saved(&state, &sid);
    let session = team.workers[0].session_id.clone();
    let original = team.workers[0].reviewer_binding.clone().unwrap();
    let parts = original.artifact_revision.split(':').collect::<Vec<_>>();
    assert_eq!(parts.len(), 4);
    let next_revision = parts[1].parse::<u64>().unwrap() + 1;
    team.dispatch_revision = next_revision;
    team.workers[0].reviewer_binding.as_mut().unwrap().artifact_revision =
        format!("{}:{}:{}:{}", parts[0], next_revision, parts[2], parts[3]);
    store_team(&state, &mut team);
    let admission = Admission { parent: sid.clone(), generation: team.generation };
    let error = reviewer_policy(&state.store.lock().unwrap(), &session, Some(&admission)).unwrap_err();
    assert!(error.contains("reviewer_session_mismatch"), "{error}");
}

#[test]
fn scoped_reviewer_grants_round_trip_into_native_run_config() {
    use reviewer_security::{ReviewerCapabilityGrant, ReviewerPhase, ReviewerToolPolicy};
    let (state, sid) = council_state(on(9.0, 2, 2));
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("granted-review", "correctness")]
    })).unwrap();
    let mut team = saved(&state, &sid);
    let grant = ReviewerCapabilityGrant {
        tool: "pandacode_github_issue".into(),
        action: "create".into(),
        action_argument: Some("action".into()),
        resource_argument: "repository".into(),
        resource: "owner/repo".into(),
    };
    let policy = ReviewerToolPolicy::from_user_grants(
        ReviewerPhase::Review, "user-approval-1", std::slice::from_ref(&grant), std::slice::from_ref(&grant),
    ).unwrap();
    // A valid policy created from inputs is still not authority. It must be
    // committed by the native trusted-user path, independent of worker JSON.
    let binding = team.workers[0].reviewer_binding.clone().unwrap();
    team.workers[0].reviewer_binding.as_mut().unwrap().snapshot.tool_policy = policy.clone();
    store_team(&state, &mut team);
    let session = team.workers[0].session_id.clone();
    let admission = Admission { parent: sid.clone(), generation: team.generation };
    assert!(reviewer_policy(&state.store.lock().unwrap(), &session, Some(&admission)).is_err());
    let actually_issued = reviewer_security::authorize_user_grants(
        &state.store.lock().unwrap(), &sid, &binding, ReviewerPhase::Review,
        "user-approval-1", std::slice::from_ref(&grant), std::slice::from_ref(&grant),
    ).unwrap();
    assert_eq!(actually_issued, policy);
    assert_eq!(reviewer_policy(&state.store.lock().unwrap(), &session, Some(&admission)).unwrap(), Some(policy.clone()));
    let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (run, _) = claim(&state, action);
    assert_eq!(run.config.reviewer_policy, Some(policy));
    assert!(run.config.reviewer_boundary);
    assert_eq!(run.config.mode, "plan");
}

fn saved(state: &AppState, sid: &str) -> TeamSnapshot {
    load(&state.store.lock().unwrap(), sid).unwrap().unwrap()
}
fn store_team(state: &AppState, team: &mut TeamSnapshot) {
    save(&state.store.lock().unwrap(), team).unwrap();
}

#[test]
fn score_parsing_takes_the_last_marked_line() {
    assert_eq!(parse_score("Fine.\n\nCouncil score: 8/10"), Some(8.0));
    assert_eq!(parse_score("**Council score: 9.5/10**"), Some(9.5));
    assert_eq!(parse_score("**Council score:** 7"), Some(7.0));
    assert_eq!(parse_score("## council SCORE: 10 / 10\n"), Some(10.0));
    assert_eq!(parse_score("Council score: 0/10"), Some(0.0));
    // Only a line that starts with it counts.
    assert_eq!(parse_score("The council score was 3/10 last time."), None);
    assert_eq!(parse_score("Report.\nMy council score is 3.\nDone."), None);
    // The last one wins, even when it is unusable.
    assert_eq!(parse_score("Council score: 3/10\nFixes.\nCouncil score: 9/10\nThanks."), Some(9.0));
    assert_eq!(parse_score("Council score: 9/10\nCouncil score: N/10"), None);
    // Out of range or malformed.
    assert_eq!(parse_score("Council score: 11/10"), None);
    assert_eq!(parse_score("Council score: 10.5"), None);
    assert_eq!(parse_score("Council score: -3/10"), None);
    assert_eq!(parse_score("Council score: 8/100"), None);
    assert_eq!(parse_score("Council score: 8/5"), None);
    assert_eq!(parse_score("Council scores: 8/10"), None);
    assert_eq!(parse_score("Council score: 1e400"), None);
    assert_eq!(parse_score("Council score:"), None);
    assert_eq!(parse_score(""), None);
}

#[test]
fn config_validation_bounds_every_field() {
    for good in [on(1.0, 0, 0), on(10.0, 100, 8), on(9.5, 3, 2)] {
        assert!(good.validate().is_ok());
    }
    for bad in [on(0.5, 0, 0), on(10.5, 0, 0), on(f64::NAN, 0, 0), on(f64::INFINITY, 0, 0), on(9.0, 101, 0), on(9.0, 0, 9)] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
    let mut team_config = config();
    team_config.council = Some(on(11.0, 0, 0));
    assert!(team_config.validate().is_err());
}

#[test]
fn saved_json_from_before_council_still_parses() {
    let (_, mut team) = fixture();
    team.workers = vec![worker("a", "completed", &[], &[])];
    let value = serde_json::to_value(&team).unwrap();
    assert!(value["config"].get("council").is_none(), "skipped when off");
    assert!(value["workers"][0].get("council").is_none(), "skipped when off");
    let mut old = value;
    old.as_object_mut().unwrap().remove("councilSince");
    let row = old["workers"][0].as_object_mut().unwrap();
    row.remove("wroteAt");
    row.remove("scoreNudged");
    let parsed: TeamSnapshot = serde_json::from_value(old).unwrap();
    assert_eq!(parsed.council_since, 0);
    assert_eq!(parsed.workers[0].wrote_at, 0);
    assert!(parsed.config.council.is_none());
    // A config sent without its optional fields takes the defaults.
    let config: CouncilConfig = serde_json::from_value(json!({"target":9.5})).unwrap();
    assert_eq!(config, on(9.5, 10, 0), "ten rounds unless the user says otherwise");
    // Rounds are always bounded.
    let none: CouncilConfig = serde_json::from_value(json!({"target":9.0,"maxRounds":0})).unwrap();
    assert!(none.validate().is_err());
    assert_eq!(serde_json::to_value(on(9.5, 3, 2)).unwrap(), json!({"target":9.5,"maxRounds":3,"reviewers":2}));
}

#[test]
fn lens_needs_council_and_a_valid_name() {
    let (state, sid) = state_fixture();
    let refused = call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "correctness")]})).unwrap_err();
    assert!(refused.contains("Council is off"), "{refused}");
    assert!(saved(&state, &sid).workers.is_empty());
    council::set(&state, &sid, Some(on(9.0, 0, 0))).unwrap();
    for lens in ["", "   ", &"x".repeat(81), "two\nlines"] {
        let refused = call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", lens)]})).unwrap_err();
        assert!(refused.contains("councilLens"), "{refused}");
    }
}

#[test]
fn a_lens_forces_read_only_and_joins_one_round_per_batch() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    let mut first = reviewer_assignment("r1", "correctness");
    first["readOnly"] = json!(false);
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[first, reviewer_assignment("r2", "security")]})).unwrap();
    let team = saved(&state, &sid);
    assert!(team.workers.iter().all(|w| w.read_only));
    assert_eq!(team.workers.iter().map(|w| w.council.as_ref().unwrap().round).collect::<Vec<_>>(), [1, 1]);
    assert_eq!(team.workers[1].council.as_ref().unwrap().lens, "security");
}

#[test]
fn round_joins_while_open_and_opens_the_next_when_complete() {
    let (state, sid) = council_state(on(9.0, 2, 0));
    let mut team = saved(&state, &sid);
    team.council_since = SINCE;
    // One scored seat is below the minimum of two: still open.
    team.workers = vec![seat("a", 1, Some(9.0), SINCE)];
    store_team(&state, &mut team);
    let dispatch = |key: &str| call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment(key, "ux")]}));
    dispatch("joins").unwrap();
    assert_eq!(saved(&state, &sid).workers.last().unwrap().council.as_ref().unwrap().round, 1);
    let mut team = saved(&state, &sid);
    team.workers.last_mut().unwrap().status = "completed".into();
    team.workers.last_mut().unwrap().council.as_mut().unwrap().score = Some(5.0);
    store_team(&state, &mut team);
    // Complete below the target with nothing changed since: no re-roll.
    let refused = dispatch("reroll").unwrap_err();
    assert!(refused.contains("nothing changed"), "{refused}");
    let mut team = saved(&state, &sid);
    team.workers.push(writer("fix", storage::now()));
    store_team(&state, &mut team);
    // Complete and fixed since: the next reviewer opens round 2, the configured limit.
    dispatch("next").unwrap();
    assert_eq!(saved(&state, &sid).workers.last().unwrap().council.as_ref().unwrap().round, 2);
    let mut team = saved(&state, &sid);
    team.workers.last_mut().unwrap().status = "completed".into();
    team.workers.last_mut().unwrap().council.as_mut().unwrap().score = Some(5.0);
    // Every lens round 1 seated sits again.
    team.workers.push(lensed("c", 2, Some(5.0), storage::now(), "lens a"));
    store_team(&state, &mut team);
    let refused = dispatch("past").unwrap_err();
    assert!(refused.contains("limit") && refused.contains('2'), "{refused}");
}

#[test]
fn the_configured_reviewer_count_keeps_a_round_open() {
    let team = team_with(on(9.0, 0, 3), vec![seat("a", 1, Some(9.0), SINCE), seat("b", 1, Some(9.0), SINCE)]);
    assert_eq!(council::round_for(&team, team.config.council.as_ref().unwrap(), None).unwrap(), 1);
    assert!(!council::complete(&team, team.config.council.as_ref().unwrap(), 1));
}

#[test]
fn an_abandoned_unscored_seat_leaves_its_round_but_a_score_stands() {
    // A seat that never ran (its dependency failed) drops out freely.
    let mut failed = seat("failed", 1, None, SINCE);
    failed.status = "failed".into();
    failed.abandoned = true;
    failed.council.as_mut().unwrap().started_at = 0;
    let team = team_with(on(9.0, 0, 0), vec![writer("w", SINCE), failed, seat("a", 1, Some(9.0), SINCE + 1), seat("b", 1, Some(9.5), SINCE + 1)]);
    assert_eq!(finish_refusal(&team), None);
    // An abandoned seat with a score still counts, low score and all.
    let mut low = seat("low", 1, Some(2.0), SINCE);
    low.abandoned = true;
    let mut team = team;
    team.workers.push(low);
    assert!(finish_refusal(&team).unwrap().contains("lowest 2"));
    // Unscored abandoned seats do not count toward the minimum.
    team.workers.pop();
    team.workers[2].council.as_mut().unwrap().score = None;
    team.workers[2].abandoned = true;
    assert!(finish_refusal(&team).unwrap().contains("not complete"));
}

#[test]
fn a_scored_seat_cannot_be_cancelled_or_replaced() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    let mut team = saved(&state, &sid);
    let mut failed = seat("failed", 1, None, storage::now());
    failed.status = "failed".into();
    team.workers = vec![seat("a", 1, Some(4.0), storage::now()), failed];
    store_team(&state, &mut team);
    let refused = call(&state, &sid, "pandacode_cancel_worker", json!({"workerId":"a","reason":"Too harsh."})).unwrap_err();
    assert_eq!(refused, council::SCORED_STANDS);
    let mut replacement = reviewer_assignment("again", "ux");
    replacement["replaces"] = json!("a");
    assert_eq!(call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[replacement]})).unwrap_err(), council::SCORED_STANDS);
    let team = saved(&state, &sid);
    assert!(!team.workers[0].abandoned && team.workers.len() == 2);
    // An unscored seat keeps today's paths.
    call(&state, &sid, "pandacode_cancel_worker", json!({"workerId":"failed","reason":"It crashed."})).unwrap();
    assert!(saved(&state, &sid).workers[1].abandoned);
}

#[test]
fn a_replacement_joins_the_seat_it_replaces_and_keeps_its_lens() {
    let (state, sid) = council_state(on(9.0, 1, 0));
    let mut team = saved(&state, &sid);
    let mut failed = seat("b", 1, None, storage::now());
    failed.status = "failed".into();
    team.workers = vec![seat("a", 1, Some(9.0), storage::now()), seat("c", 1, Some(9.0), storage::now()), failed];
    store_team(&state, &mut team);
    let mut replacement = reviewer_assignment("again", "ignored");
    replacement.as_object_mut().unwrap().remove("councilLens");
    replacement["replaces"] = json!("b");
    // The round is at its limit, yet the replacement belongs to it.
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[replacement]})).unwrap();
    let team = saved(&state, &sid);
    let new = team.workers.last().unwrap();
    assert!(new.read_only);
    assert_eq!(new.council, Some(CouncilSeat { round: 1, lens: "lens b".into(), score: None, started_at: 0, closed_by_selection: false, reported_severe_finding: false, reported_conflict: false }));
    assert!(team.workers[2].abandoned);
}

#[test]
fn gate_refuses_below_target_with_the_numbers() {
    let team = team_with(on(9.5, 0, 0), vec![writer("w", SINCE), seat("a", 2, Some(8.3), SINCE + 1), seat("b", 2, Some(9.9), SINCE + 1)]);
    let refusal = finish_refusal(&team).unwrap();
    assert_eq!(refusal, "Council round 2: lowest 8.3, target 9.5. Fix the blockers with workers, then dispatch a new round with councilLens. If a remaining blocker should not be fixed, end your turn and tell the user, who can lower the target or turn Council off; if they say to accept the current scores, tell them to press Accept and finish on the Council card.");
    assert!(review(&team_with(on(9.5, 0, 0), vec![writer("w", SINCE), seat("a", 2, Some(8.3), SINCE + 1), seat("b", 2, Some(9.9), SINCE + 1)])).unwrap()["next"].as_str().unwrap().contains("lower the target"));
}

#[test]
fn gate_passes_on_the_lowest_score_not_the_average() {
    let team = team_with(on(9.0, 0, 0), vec![writer("w", SINCE), seat("a", 1, Some(9.0), SINCE + 1), seat("b", 1, Some(10.0), SINCE + 1)]);
    assert_eq!(finish_refusal(&team), None);
    let team = team_with(on(9.0, 0, 0), vec![writer("w", SINCE), seat("a", 1, Some(8.9), SINCE + 1), seat("b", 1, Some(10.0), SINCE + 1)]);
    assert!(finish_refusal(&team).is_some());
}

#[test]
fn gate_refuses_a_round_older_than_a_writer() {
    let team = team_with(on(9.0, 0, 0), vec![seat("a", 1, Some(9.5), SINCE + 1), seat("b", 1, Some(9.5), SINCE + 5), writer("w", SINCE + 2)]);
    let refusal = finish_refusal(&team).unwrap();
    assert!(refusal.contains("round 1") && refusal.contains("new round"), "{refusal}");
}

/// A reviewer with a given lens.
fn lensed(id: &str, round: usize, score: Option<f64>, created: i64, lens: &str) -> Worker {
    let mut reviewer = seat(id, round, score, created);
    reviewer.council.as_mut().unwrap().lens = lens.into();
    reviewer
}

#[test]
fn gate_at_the_round_limit() {
    // Two completed rounds below target with a limit of 2: the lead may finish and say so.
    let limit = on(9.0, 2, 0);
    let rounds = vec![writer("w", SINCE), lensed("a1", 1, Some(7.0), SINCE + 1, "ux"), lensed("b1", 1, Some(8.0), SINCE + 1, "sec"), writer("fix", SINCE + 2), lensed("a2", 2, Some(8.0), SINCE + 3, "ux"), lensed("b2", 2, Some(8.5), SINCE + 3, "sec")];
    let team = team_with(limit.clone(), rounds.clone());
    assert_eq!(finish_refusal(&team), None);
    // A writer since then cannot hold the team open: no further round can run.
    let mut later = rounds.clone();
    later.push(writer("late", SINCE + 4));
    let team = team_with(limit.clone(), later);
    assert_eq!(finish_refusal(&team), None);
    assert!(review(&team).unwrap()["next"].as_str().unwrap().contains("round limit"));
    // One completed round of two is the ordinary refusal.
    let team = team_with(limit, rounds[..3].to_vec());
    assert!(finish_refusal(&team).unwrap().contains("Fix the blockers"));
}

#[test]
fn gate_ignores_teams_without_writers_and_with_council_off() {
    // Reviewers alone, or nothing at all: as today.
    assert_eq!(finish_refusal(&team_with(on(9.0, 0, 0), vec![])), None);
    // Once a round exists its scores bind, writers or not.
    let low = team_with(on(9.0, 0, 0), vec![seat("a", 1, Some(1.0), SINCE), seat("b", 1, Some(9.0), SINCE)]);
    assert!(finish_refusal(&low).unwrap().contains("lowest 1"));
    assert!(!review(&low).unwrap()["next"].as_str().unwrap().contains("no council is needed"));
    // A writer that never ran changed nothing.
    assert_eq!(finish_refusal(&team_with(on(9.0, 0, 0), vec![writer("w", 0)])), None);
    let mut off = team_with(on(9.0, 0, 0), vec![writer("w", SINCE)]);
    off.config.council = None;
    assert_eq!(finish_refusal(&off), None);
    let refusal = finish_refusal(&team_with(on(9.0, 0, 3), vec![writer("w", SINCE)])).unwrap();
    assert!(refusal.contains("3 reviewers") && refusal.contains("councilLens"), "{refusal}");
}

#[test]
fn a_new_cycle_ignores_earlier_rounds_and_writers() {
    let old = vec![writer("old", SINCE - 10), seat("a", 4, Some(1.0), SINCE - 5), seat("b", 4, Some(1.0), SINCE - 5)];
    let team = team_with(on(9.0, 2, 0), old.clone());
    assert_eq!(finish_refusal(&team), None, "no writer in this cycle");
    assert_eq!(council::round_for(&team, team.config.council.as_ref().unwrap(), None).unwrap(), 1, "rounds restart");
    let mut current = old;
    current.push(writer("new", SINCE + 1));
    let refusal = finish_refusal(&team_with(on(9.0, 2, 0), current)).unwrap();
    assert!(refusal.contains("No Council round"), "{refusal}");
}

#[test]
fn finish_team_runs_the_gate_after_the_existing_checks() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    let mut team = saved(&state, &sid);
    team.workers = vec![writer("w", storage::now())];
    store_team(&state, &mut team);
    let refused = call(&state, &sid, "pandacode_finish_team", json!({"summary":"Done."})).unwrap_err();
    assert!(refused.contains("councilLens"), "{refused}");
    assert_eq!(saved(&state, &sid).status, "running");
    let mut team = saved(&state, &sid);
    team.workers.push(seat("a", 1, Some(9.0), storage::now() + 10));
    team.workers.push(seat("b", 1, Some(9.0), storage::now() + 10));
    store_team(&state, &mut team);
    call(&state, &sid, "pandacode_finish_team", json!({"summary":"Done."})).unwrap();
    assert_eq!(saved(&state, &sid).status, "completed");
}

#[test]
fn start_state_begins_a_new_cycle_in_the_same_clock_as_workers() {
    let (state, sid) = state_fixture();
    let mut team = saved(&state, &sid);
    team.status = "ready".into();
    store_team(&state, &mut team);
    let before = storage::now();
    start_state(&state, &sid, "A new objective", None, None).unwrap();
    let since = saved(&state, &sid).council_since;
    assert!(since >= before && since <= storage::now());
    // Worker timestamps come from the same millisecond clock.
    let (run, _) = running_worker(&state, &sid, "w", "src");
    let team = saved(&state, &sid);
    assert!(team.workers[0].created_at >= since && team.workers[0].wrote_at >= since);
    drop(run);
}

#[test]
fn only_real_work_moves_a_writers_mark() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    let (run, actor) = running_worker(&state, &sid, "w", "src");
    let started = saved(&state, &sid).workers[0].wrote_at;
    assert!(started > 0, "launch marks it");
    // A checkpoint is not an edit, though it moves updated_at.
    let mut team = saved(&state, &sid);
    team.workers[0].wrote_at = 5;
    store_team(&state, &mut team);
    coordinate(&state, &sid, &actor, "pandacode_checkpoint_worker", json!({"key":"c1","summary":"s","nextSteps":"n"})).unwrap();
    assert_eq!(saved(&state, &sid).workers[0].wrote_at, 5);
    finish(&state, &run, "Done.", true);
    let settled = saved(&state, &sid).workers[0].wrote_at;
    assert!(settled >= started, "a run's end marks it");
    // Cancelling or replacing a settled writer changes nothing in the checkout.
    call(&state, &sid, "pandacode_cancel_worker", json!({"workerId":saved(&state, &sid).workers[0].id,"reason":"Not needed."})).unwrap();
    let team = saved(&state, &sid);
    assert_eq!(team.workers[0].wrote_at, settled);
    assert!(team.workers[0].abandoned);
}

#[test]
fn cancelling_a_live_writer_marks_it_and_a_queued_one_stays_unmarked() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    let (_run, _) = running_worker(&state, &sid, "w", "src");
    let mut team = saved(&state, &sid);
    team.workers[0].wrote_at = 5;
    store_team(&state, &mut team);
    call(&state, &sid, "pandacode_cancel_worker", json!({"workerId":team.workers[0].id,"reason":"Wrong."})).unwrap();
    assert!(saved(&state, &sid).workers[0].wrote_at > 5, "it ran until now");
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[assignment("q", "fast", "tests")]})).unwrap();
    let id = saved(&state, &sid).workers[1].id.clone();
    call(&state, &sid, "pandacode_cancel_worker", json!({"workerId":id,"reason":"Not needed."})).unwrap();
    assert_eq!(saved(&state, &sid).workers[1].wrote_at, 0);
}

#[test]
fn a_reviewers_score_comes_from_the_tail_of_a_long_report() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "correctness")]})).unwrap();
    let (run, _rx) = claim(&state, next_action_state(&state, &mut |_| {}).unwrap().unwrap());
    let report = format!("{}\n\n**Council score: 8.5/10**", "Finding. ".repeat(4000));
    assert!(report.len() > SUMMARY_PREVIEW);
    finish(&state, &run, &report, true);
    let team = saved(&state, &sid);
    assert_eq!(team.workers[0].status, "completed");
    assert_eq!(team.workers[0].council.as_ref().unwrap().score, Some(8.5));
    assert_eq!(team.workers[0].wrote_at, 0, "a reviewer is no writer");
    assert!(!team.workers[0].score_nudged);
}

#[test]
fn a_missing_score_is_asked_for_once_then_fails_without_looping() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "correctness")]})).unwrap();
    let (run, _rx) = claim(&state, next_action_state(&state, &mut |_| {}).unwrap().unwrap());
    let reviewer_session = run.config.session_id.clone();
    finish(&state, &run, "Looks fine overall.", true);
    let team = saved(&state, &sid);
    assert_eq!(team.workers[0].status, "queued");
    assert!(team.workers[0].score_nudged);
    let (again, _rx) = claim(&state, next_action_state(&state, &mut |_| {}).unwrap().unwrap());
    assert_eq!(again.config.session_id, reviewer_session, "same conversation");
    assert!(again.config.prompt.contains("Council score: N/10"), "{}", again.config.prompt);
    // A reply resets `nudged`; this flag must not reset, or it would ask forever.
    finish(&state, &again, "I already reported.", true);
    let team = saved(&state, &sid);
    assert_eq!(team.workers[0].status, "failed");
    assert!(team.workers[0].error.as_deref().unwrap().contains("Council score"));
    assert_eq!(team.workers[0].council.as_ref().unwrap().score, None);
    // The lead wakes for it; the reviewer does not run again.
    let next = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    assert_eq!(next.sid, sid);
}

#[test]
fn a_nudged_reviewer_scores_and_keeps_its_report() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "correctness")]})).unwrap();
    let (run, _rx) = claim(&state, next_action_state(&state, &mut |_| {}).unwrap().unwrap());
    finish(&state, &run, "The parser drops the last token.", true);
    let (again, _rx) = claim(&state, next_action_state(&state, &mut |_| {}).unwrap().unwrap());
    assert!(again.config.prompt.contains("in full"), "{}", again.config.prompt);
    finish(&state, &again, "The parser drops the last token.\n\nCouncil score: 6/10", true);
    let team = saved(&state, &sid);
    assert_eq!(team.workers[0].status, "completed");
    assert_eq!(team.workers[0].council.as_ref().unwrap().score, Some(6.0));
    assert!(team.workers[0].summary.contains("drops the last token"), "{}", team.workers[0].summary);
}

#[test]
fn failed_and_parked_reviewers_keep_their_paths() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "correctness")]})).unwrap();
    let (run, _rx) = claim(&state, next_action_state(&state, &mut |_| {}).unwrap().unwrap());
    finish(&state, &run, "Council score: 9/10", false);
    let team = saved(&state, &sid);
    assert_eq!(team.workers[0].status, "failed");
    assert_eq!(team.workers[0].council.as_ref().unwrap().score, None, "a failed run has no score");
    assert!(!team.workers[0].score_nudged);
    // A sub-worker still out parks the reviewer without asking for its score.
    let (state, sid) = council_state(on(9.0, 0, 0));
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "correctness")]})).unwrap();
    let (run, _rx) = claim(&state, next_action_state(&state, &mut |_| {}).unwrap().unwrap());
    let mut team = saved(&state, &sid);
    let mut child = worker("child", "running", &[], &[]);
    child.parent_worker = Some(team.workers[0].id.clone());
    team.workers.push(child);
    store_team(&state, &mut team);
    finish(&state, &run, "Waiting on my sub-worker.", true);
    let team = saved(&state, &sid);
    assert_eq!(team.workers[0].status, "parked");
    assert!(!team.workers[0].score_nudged);
}

#[test]
fn followup_is_refused_for_a_reviewer() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    let mut team = saved(&state, &sid);
    team.workers = vec![seat("a", 1, Some(5.0), storage::now())];
    store_team(&state, &mut team);
    let refused = call(&state, &sid, "pandacode_followup_worker", json!({"workerId":"a","key":"more","prompt":"Look again."})).unwrap_err();
    assert_eq!(refused, "Dispatch a fresh reviewer for the next round");
}

#[test]
fn sub_workers_cannot_convene() {
    assert!(catalog().iter().any(|t| t["name"] == "pandacode_dispatch_workers" && t["inputSchema"]["properties"]["assignments"]["items"]["properties"]["councilLens"]["description"].as_str().is_some_and(|d| d.contains("lens"))));
    assert!(sub_worker_catalog().iter().all(|t| t["inputSchema"]["properties"]["assignments"]["items"]["properties"].get("councilLens").is_none()));
    let (state, sid) = council_state(on(9.0, 0, 0));
    let (_run, actor) = running_worker(&state, &sid, "w", "src");
    let coordination::Actor::Worker { id, attempt } = actor else { panic!("a worker") };
    let team = saved(&state, &sid);
    let refused = dispatch_as(&state, &sid, team.generation, Some((&id, attempt)), "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "ux")]}), &AtomicBool::new(false), &routing::AutoRoutes::default(), None).unwrap_err();
    assert!(refused.contains("lead"), "{refused}");
}

#[test]
fn set_council_validates_and_applies_at_once() {
    let (state, sid) = state_fixture();
    assert!(council::set(&state, &sid, Some(on(0.0, 0, 0))).is_err());
    assert!(council::set(&state, "no-such-task", Some(on(9.0, 0, 0))).unwrap_err().contains("team"));
    let revision = saved(&state, &sid).dispatch_revision;
    let team = council::set(&state, &sid, Some(on(9.0, 4, 2))).unwrap();
    assert_eq!(team.config.council, Some(on(9.0, 4, 2)));
    assert_eq!(saved(&state, &sid).config.council, Some(on(9.0, 4, 2)));
    assert_eq!(team.dispatch_revision, revision, "no review turn for a setting");
    assert_eq!(council::set(&state, &sid, None).unwrap().config.council, None);
}

#[test]
fn set_council_reaches_a_queued_setup() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    let mut team = saved(&state, &sid);
    let mut queued = team.config.clone();
    queued.council = Some(on(5.0, 0, 0));
    team.pending_setup = Some(profiles::TeamSetup { architect: profiles::ModelSelection::from_session(&state.store.lock().unwrap().session(&sid).unwrap()), config: queued });
    store_team(&state, &mut team);
    let team = council::set(&state, &sid, None).unwrap();
    assert_eq!(team.pending_setup.unwrap().config.council, None, "turning it off is not undone when the setup applies");
}

#[test]
fn a_new_setup_without_council_keeps_it() {
    let (state, sid) = council_state(on(9.0, 3, 0));
    let mut other = config();
    other.max_parallel = 1;
    let team = configure_state(&state, &sid, Some(other), None, None).unwrap().unwrap();
    assert_eq!(team.config.max_parallel, 1);
    assert_eq!(team.config.council, Some(on(9.0, 3, 0)));
    // One that names its own takes effect.
    let mut own = config();
    own.council = Some(on(7.0, 0, 0));
    let team = configure_state(&state, &sid, Some(own), None, None).unwrap().unwrap();
    assert_eq!(team.config.council, Some(on(7.0, 0, 0)));
}

#[test]
fn prompts_carry_config_only_and_reviewers_never_see_the_target() {
    let (state, sid) = council_state(on(9.5, 3, 2));
    let (_run, _) = running_worker(&state, &sid, "w", "src");
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "security")]})).unwrap();
    let store = state.store.lock().unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    let (lead, _) = rules(&store, &team, &sid).unwrap();
    assert!(lead.contains("councilLens") && lead.contains("9.5") && lead.contains("exactly 2") && lead.contains("3 rounds"), "{lead}");
    assert!(council::lead_rules(&team, false).contains("a different roster model for each reviewer"));
    assert!(!council::lead_rules(&team, true).contains("different roster model"));
    assert!(lead.contains("visual quality, pacing"));
    // Live status would resend the rules on every change.
    let before = lead.clone();
    team.workers[1].council.as_mut().unwrap().score = Some(4.0);
    assert_eq!(rules(&store, &team, &sid).unwrap().0, before);
    let (reviewer, _) = rules(&store, &team, &team.workers[1].session_id.clone()).unwrap();
    assert!(reviewer.contains("`Council score: N/10`") && reviewer.contains("security") && reviewer.contains("Score strictly") && !reviewer.contains("9+"), "{reviewer}");
    assert!(!reviewer.contains("9.5"), "{reviewer}");
    assert!(reviewer.contains("frames, renders") && reviewer.contains("the work your assignment names"), "{reviewer}");
    assert!(reviewer.contains("Do not change the work under review") && reviewer.contains("temporary directory"), "{reviewer}");
    assert!(!reviewer.contains("the whole checkout") && !reviewer.contains("writing follow-up"), "{reviewer}");
    let (plain, _) = rules(&store, &team, &team.workers[0].session_id.clone()).unwrap();
    assert!(!plain.contains("Council"), "{plain}");
    team.config.council = None;
    assert!(!rules(&store, &team, &sid).unwrap().0.contains("councilLens"));
}

#[test]
fn the_review_payload_reports_the_round() {
    let team = team_with(on(9.0, 3, 0), vec![writer("w", SINCE), seat("a", 2, Some(8.0), SINCE + 1), seat("b", 2, Some(9.0), SINCE + 1)]);
    let review = review_summaries(&team, true);
    let council = &review["council"];
    assert_eq!(council["round"], 2);
    assert_eq!(council["target"], 9.0);
    assert_eq!(council["lowest"], 8.0);
    assert_eq!(council["complete"], true);
    assert_eq!(council["passed"], false);
    assert_eq!(council["roundsLeft"], 2, "only round 2 completed");
    assert!(council["next"].as_str().unwrap().contains("Fix the blockers"));
    let passing = team_with(on(8.0, 0, 0), team.workers.clone());
    let council = &review_summaries(&passing, true)["council"];
    assert_eq!(council["passed"], true);
    assert_eq!(council["roundsLeft"], 99, "one completed round of 100");
    let (_, plain) = fixture();
    assert!(review_summaries(&plain, true).get("council").is_none());
    // Reviewers' seats are in list_workers too, for the lead's final table.
    assert_eq!(summaries(&team, 0, None)["workers"][1]["council"]["score"], 8.0);
}

#[test]
fn one_roster_model_keeps_auto_in_the_rules() {
    let mut team = team_with(on(9.0, 0, 0), vec![]);
    team.config.workers.truncate(1);
    assert!(!council::lead_rules(&team, false).contains("different roster model"));
}

#[test]
fn a_new_message_continues_an_unfinished_cycle() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    let mut team = saved(&state, &sid);
    team.status = "paused".into();
    team.council_since = SINCE;
    team.workers = vec![writer("w", SINCE + 1), seat("a", 1, Some(5.0), SINCE + 2), seat("b", 1, Some(9.0), SINCE + 2)];
    store_team(&state, &mut team);
    start_state(&state, &sid, "Keep going", None, None).unwrap();
    let team = saved(&state, &sid);
    assert_eq!(team.council_since, SINCE, "the cycle and its rounds continue");
    assert_eq!(team.council_status.as_ref().unwrap().round, 1);
    // A passed cycle ends: the next message starts a new one.
    let mut team = team;
    team.status = "ready".into();
    team.workers[1].council.as_mut().unwrap().score = Some(9.5);
    store_team(&state, &mut team);
    start_state(&state, &sid, "Something new", None, None).unwrap();
    assert!(saved(&state, &sid).council_since > SINCE);
}

/// A turn of `session` that recorded changes to `paths`, at `at`.
fn turn_change(state: &AppState, session: &str, id: &str, at: i64, paths: &[&str], sources: &[&str]) {
    let store = state.store.lock().unwrap();
    let message: i64 = store.db.query_row("INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'changes','',?2) RETURNING id", params![session, at], |r| r.get(0)).unwrap();
    let files: Vec<Value> = paths.iter().map(|p| json!({"path":p,"status":"modified","additions":1,"deletions":0,"binary":false,"truncated":false})).collect();
    let mut summary = json!({"id":id,"files":files,"additions":1,"deletions":0,"truncated":false,"concurrent":false,"attributed":true});
    if !sources.is_empty() {
        summary["teamSources"] = json!(sources);
    }
    store.db.execute("INSERT INTO turn_changes(id,session_id,message_id,summary,created_at,diff_bytes) VALUES(?1,?2,?3,?4,?5,0)", params![id, session, message, summary.to_string(), at]).unwrap();
}

#[test]
fn recorded_turn_changes_count_as_changes_but_not_a_reviewers_own() {
    let (state, sid) = council_state(on(9.0, 0, 0));
    // A reviewer that renders into the checkout does not outdate its own round.
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[reviewer_assignment("r", "ux")]})).unwrap();
    let reviewer = saved(&state, &sid).workers[0].session_id.clone();
    let mut team = saved(&state, &sid);
    team.workers[0].status = "completed".into();
    team.workers[0].council.as_mut().unwrap().score = Some(9.0);
    team.workers[0].council.as_mut().unwrap().started_at = storage::now() - 100;
    let mut other = seat("b", 1, Some(9.0), storage::now());
    other.council.as_mut().unwrap().started_at = storage::now() - 100;
    team.workers.push(other);
    store_team(&state, &mut team);
    assert_eq!(saved(&state, &sid).council_status.unwrap().state, "passed", "no writer at all");
    turn_change(&state, &reviewer, "c1", storage::now(), &["frames/001.png"], &[]);
    store_team(&state, &mut saved(&state, &sid));
    assert_eq!(saved(&state, &sid).council_status.unwrap().state, "passed");
    // A worker's change does.
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[assignment("w", "fast", "src")]})).unwrap();
    let writer = saved(&state, &sid).workers[2].session_id.clone();
    turn_change(&state, &writer, "c2", storage::now(), &["src/a.rs"], &[]);
    store_team(&state, &mut saved(&state, &sid));
    let status = saved(&state, &sid).council_status.unwrap();
    assert!(status.stale && status.state == "fixing", "{status:?}");
}

/// Saves a turn's changes to `paths` the way a finished run does.
fn persist_turn(state: &AppState, session: &str, paths: &[&str]) {
    let file = |path: &&str| crate::turn_changes::ChangedFile { path: path.to_string(), old_path: None, status: "modified".into(), additions: Some(1), deletions: Some(0), binary: false, truncated: false };
    let detail = |path: &&str| crate::turn_changes::TurnChangeDiff { path: path.to_string(), old_path: None, patch: "+x\n".into(), binary: false, truncated: false, error: None };
    let summary = crate::turn_changes::TurnChanges { id: uuid::Uuid::new_v4().to_string(), files: paths.iter().map(file).collect(), additions: paths.len(), deletions: 0, truncated: false, concurrent: false, attributed: true, error: None };
    crate::turn_changes::persist(&state.store.lock().unwrap(), session, crate::turn_changes::Captured { summary, details: paths.iter().map(detail).collect() }).unwrap();
}

/// A worker changed `src/a.rs`, then a passing round started; the lead's turn is still to be saved.
fn reviewed_worker_change() -> (AppState, String) {
    let (state, sid) = council_state(on(9.0, 0, 0));
    call(&state, &sid, "pandacode_dispatch_workers", json!({"assignments":[assignment("w", "fast", "src")]})).unwrap();
    let writer_session = saved(&state, &sid).workers[0].session_id.clone();
    let mut team = saved(&state, &sid);
    team.workers[0].status = "completed".into();
    store_team(&state, &mut team);
    persist_turn(&state, &writer_session, &["src/a.rs"]);
    std::thread::sleep(std::time::Duration::from_millis(3));
    let mut team = saved(&state, &sid);
    team.workers.push(seat("a", 1, Some(9.0), storage::now()));
    team.workers.push(seat("b", 1, Some(9.0), storage::now()));
    store_team(&state, &mut team);
    assert_eq!(finish_refusal(&saved(&state, &sid)), None);
    std::thread::sleep(std::time::Duration::from_millis(3));
    (state, sid)
}

#[test]
fn a_lead_turn_that_only_rolls_up_worker_changes_is_no_new_change() {
    let (state, sid) = reviewed_worker_change();
    persist_turn(&state, &sid, &[]);
    store_team(&state, &mut saved(&state, &sid));
    assert_eq!(finish_refusal(&saved(&state, &sid)), None);
}

#[test]
fn the_leads_own_edits_count_even_on_a_file_a_worker_changed() {
    let (state, sid) = reviewed_worker_change();
    // The lead's turn edits the worker's file and rolls the worker's change up with it.
    persist_turn(&state, &sid, &["src/a.rs"]);
    store_team(&state, &mut saved(&state, &sid));
    assert!(finish_refusal(&saved(&state, &sid)).unwrap().contains("out of date"));
}

#[test]
fn nested_council_roster_is_editable_before_cycle_and_frozen_after_start() {
    let (state, sid) = state_fixture();
    let store = state.store.lock().unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    assert_eq!(team.council_since, 0);
    let mut config = on(9.0, 3, 0);
    config.nested_bot_reviewers = ["child-a", "child-b"].iter().map(|id| council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: (*id).into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
    }).collect();
    config.validate().unwrap();
    assert!(bot_reviewers::allow_roster_change(&team, &Some(config.clone())).is_ok());
    team.config.council = Some(config.clone());
    team.council_since = SINCE;
    let mut modified = config.clone();
    modified.nested_bot_reviewers[0].child_target = 9.5;
    assert!(bot_reviewers::allow_roster_change(&team, &Some(modified)).unwrap_err()
        .contains("Stop the active Council cycle"));
    assert!(bot_reviewers::allow_roster_change(&team, &Some(config)).is_ok());
}

#[test]
fn initial_nested_council_has_a_cycle_identity_without_restarting_blocked_reviews() {
    let mut config = on(9.0, 3, 0);
    config.nested_bot_reviewers = vec![council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: "child-security".into(), child_reviewers: 2,
        child_target: 9.5, child_max_rounds: 2,
    }];
    let mut team = team_with(config, vec![]);
    team.council_since = 0;
    assert!(council::new_cycle(&team), "the first native child cycle must be admitted");
    team.council_since = SINCE;
    assert!(!council::new_cycle(&team), "a blocked cycle must keep its frozen identity");
}

#[test]
fn failed_hierarchical_start_preserves_previous_objective_and_request_keys() {
    let (state, sid) = state_fixture();
    let (before, session_count) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('atomic-first','atomic-first',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["atomic-first", "atomic-missing"]
            .into_iter().map(|id| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: id.into(), child_reviewers: 2, child_target: 9.0,
                child_max_rounds: 2,
            }).collect();
        policy.strategy = council::CouncilExecutionStrategy::Escalated;
        policy.force_escalation = true;
        policy.validate().unwrap();
        team.config.council = Some(policy);
        team.status = "ready".into();
        team.round = 0;
        team.council_since = 0;
        team.objective = "Previous objective".into();
        save(&store, &mut team).unwrap();
        coordination::notes::ensure(&store).unwrap();
        coordination::notes::set_reserved(&store, &sid, OBJECTIVE_NOTE,
            Some("Previous objective")).unwrap();
        record_request(&store, &sid, "previous-dispatch", "dispatch", "{}", &sid).unwrap();
        record_request(&store, &sid, "previous-followup", "followup", "{}", &sid).unwrap();
        let sessions: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM sessions WHERE project_id=?1",
            [&project], |row| row.get(0),
        ).unwrap();
        (serde_json::to_value(&team).unwrap(), sessions)
    };
    let denied = start_state(&state, &sid, "New forced S2 objective", None, None).unwrap_err();
    assert!(denied.contains("child_council_unavailable"), "{denied}");
    {
        let store = state.store.lock().unwrap();
        assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), before);
        let project = store.session(&sid).unwrap().project_id;
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sessions WHERE project_id=?1",
            [&project], |row| row.get::<_, i64>(0),
        ).unwrap(), session_count, "failed second child must not leave the first child orphaned");
        assert_eq!(store.db.query_row(
            "SELECT value FROM architect_notes WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![&sid, OBJECTIVE_NOTE], |row| row.get::<_, String>(0),
        ).unwrap(), "Previous objective");
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1
             AND key IN ('previous-dispatch','previous-followup')",
            [&sid], |row| row.get::<_, i64>(0),
        ).unwrap(), 2, "failed admission must preserve deduplication keys");
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('atomic-missing','atomic-missing',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "New forced S2 objective", None, None).unwrap();
    let store = state.store.lock().unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    assert_eq!(store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1
         AND key IN ('previous-dispatch','previous-followup')",
        [&sid], |row| row.get::<_, i64>(0),
    ).unwrap(), 0);
    assert_eq!(store.db.query_row(
        "SELECT COUNT(*) FROM architect_notes WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![&sid, OBJECTIVE_NOTE], |row| row.get::<_, i64>(0),
    ).unwrap(), 0);
}

#[test]
fn native_child_coordinator_cannot_be_a_current_root_executor() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["root-owner", "child-security", "child-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        store.db.execute(
            "INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
             VALUES('root-owner','direct','root-review',?1,?2)",
            rusqlite::params![&sid, storage::now()],
        ).unwrap();
        store.db.execute(
            "INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'child-security')",
            [&sid],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["child-security", "child-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0,
                child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let before = serde_json::to_value(saved(&state, &sid)).unwrap();
    let denied = start_state(&state, &sid, "Independent review", None, None).unwrap_err();
    assert!(denied.contains("task executor cannot coordinate its own child Council"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before);
    {
        let store = state.store.lock().unwrap();
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child'",
            [&sid], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
        store.db.execute("DELETE FROM bot_tasks WHERE session_id=?1", [&sid]).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Independent review", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let children = child_council::inspect(&store, &started).unwrap();
    assert_eq!(children.len(), 2);
    // Task ownership must be rechecked on read, admission and recovery. A
    // previously valid reservation cannot authorize the current executor.
    store.db.execute(
        "INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'child-security')",
        [&sid],
    ).unwrap();
    let denied = child_council::inspect(&store, &started).unwrap_err();
    assert!(denied.contains("task executor cannot coordinate its own child Council"), "{denied}");
    let denied = child_council::reserve(&store, &started).unwrap_err();
    assert!(denied.contains("task executor cannot coordinate its own child Council"), "{denied}");
    store.db.execute("DELETE FROM bot_tasks WHERE session_id=?1", [&sid]).unwrap();
    // Direct thread ownership alone is also sufficient to revoke eligibility.
    store.db.execute("UPDATE bot_threads SET bot_id='child-architecture' WHERE session_id=?1", [&sid]).unwrap();
    let denied = child_council::inspect(&store, &started).unwrap_err();
    assert!(denied.contains("task executor cannot coordinate its own child Council"), "{denied}");
    store.db.execute("UPDATE bot_threads SET bot_id='root-owner' WHERE session_id=?1", [&sid]).unwrap();
    let restored = child_council::inspect(&store, &started).unwrap();
    assert_eq!(children.iter().map(|child| &child.child_session_id).collect::<Vec<_>>(),
        restored.iter().map(|child| &child.child_session_id).collect::<Vec<_>>());

    // The durable delivery itself, not Council opt-in or a thread marker,
    // identifies an executor. Existing child authority must be revoked.
    attach_executor_delivery_without_council(&store, &sid, "child-security");
    let denied = child_council::inspect(&store, &started).unwrap_err();
    assert!(denied.contains("task executor cannot coordinate its own child Council"), "{denied}");
    let denied = child_council::reserve(&store, &started).unwrap_err();
    assert!(denied.contains("task executor cannot coordinate its own child Council"), "{denied}");
    store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE id='executor-only-delivery'", []).unwrap();
    let restored = child_council::inspect(&store, &started).unwrap();
    assert_eq!(children.iter().map(|child| &child.child_session_id).collect::<Vec<_>>(),
        restored.iter().map(|child| &child.child_session_id).collect::<Vec<_>>());
}

#[test]
fn native_child_reservations_are_isolated_idempotent_and_not_root_approval() {
    let (state, sid) = state_fixture();
    let mut children = Vec::new();
    {
        let store = state.store.lock().unwrap();
        let root = store.session(&sid).unwrap();
        store.db.execute("UPDATE sessions SET mode='full' WHERE id=?1", [&sid]).unwrap();
        for id in ["child-security", "child-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![id,root.project_id,storage::now()],
            ).unwrap();
            children.push(id.to_string());
        }
        let mut root_team = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = children.iter().map(|id| council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: id.clone(), child_reviewers: 2, child_target: 9.5,
            child_max_rounds: 2,
        }).collect();
        assert!(config.validate().is_ok());
        root_team.config.council = Some(config);
        // The shared fixture is running; only an idle team can start a fresh objective.
        root_team.status = "ready".into();
        root_team.round = 0;
        save(&store, &mut root_team).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Review the source artifact", None, None).unwrap();
    assert_eq!(council::status(&started).unwrap().state, "blocked");
    assert!(council::finish_refusal(&started).unwrap().contains("child_council_unavailable"));
    let mut changed = started.config.council.as_ref().unwrap().clone();
    changed.nested_bot_reviewers[0].child_target = 10.0;
    assert!(bot_reviewers::allow_roster_change(&started, &Some(changed)).unwrap_err()
        .contains("Stop the active Council cycle"));
    let child_ids = {
        let store = state.store.lock().unwrap();
        let first = child_council::inspect(&store, &started).unwrap();
        assert_eq!(first.len(), 2);
        assert_ne!(first[0].child_session_id, first[1].child_session_id);
        child_council::reserve(&store, &started).unwrap();
        assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
        // A changed/disabled policy cannot make an already admitted child
        // disappear from the read-only inspection while keeping its grants.
        let mut hidden = started.clone();
        hidden.config.council.as_mut().unwrap().nested_bot_reviewers.clear();
        let denied = child_council::inspect(&store, &hidden).unwrap_err();
        assert!(denied.contains("child_council_revoked"), "{denied}");
        hidden.config.council = None;
        let denied = child_council::inspect(&store, &hidden).unwrap_err();
        assert!(denied.contains("child_council_revoked"), "{denied}");
        for child in &first {
            let session = store.session(&child.child_session_id).unwrap();
            assert_eq!(session.mode, "plan", "parent Full permission never carries into children");
            assert_eq!(session.project_id, store.session(&sid).unwrap().project_id);
            assert_eq!(parent_of(&store, &session.id).unwrap().as_deref(), Some(sid.as_str()));
            let team = load(&store, &session.id).unwrap().unwrap();
            assert_eq!(team.status, "blocked");
            assert!(team.workers.is_empty());
            let cfg = team.config.council.as_ref().unwrap();
            assert_eq!(cfg.reviewers, 2);
            assert_eq!(cfg.target, 9.5);
            assert!(cfg.nested_bot_reviewers.is_empty());
            assert!(cfg.review_permissions.is_none());
            assert!(cfg.post_acceptance_issue.is_none());
        }
        first.into_iter().map(|c| c.child_session_id).collect::<Vec<_>>()
    };
    for child_id in child_ids {
        let error = start_state(&state, &child_id, "Try to hijack child", None, None).unwrap_err();
        assert!(error.contains("child_council_denied"), "{error}");
        assert!(control_state(&state, &child_id, "pause").unwrap_err().contains("child_council_denied"));
        assert!(control_state(&state, &child_id, "resume").unwrap_err().contains("child_council_denied"));
        assert!(council::set(&state, &child_id, None).unwrap_err().contains("child_council_denied"));
        assert!(council::accept(&state, &child_id).unwrap_err().contains("child_council_denied"));
        // A forged active status must not open the ordinary native root
        // dispatcher to this task-owned child, even with a matching generation.
        let original = saved(&state, &child_id);
        let mut activated = original.clone();
        activated.status = "running".into();
        store_team(&state, &mut activated);
        let denied = dispatch_state(
            &state, &child_id, activated.generation, "pandacode_dispatch_workers",
            json!({"assignments":[reviewer_assignment("illegal-leaf", "security")]}),
            &std::sync::atomic::AtomicBool::new(false),
        ).unwrap_err();
        assert!(denied.contains("child_council_denied"), "{denied}");
        // A forged owner admission must also be rejected by the provider-facing
        // native boundary before any prompt, tool host, or completion can run.
        let forged = Admission { parent: child_id.clone(), generation: activated.generation };
        {
            let store = state.store.lock().unwrap();
            let denied = validate_admission(&store, &child_id, Some(&forged)).unwrap_err();
            assert!(denied.contains("child_council_denied"), "{denied}");
            let denied = reviewer_policy(&store, &child_id, Some(&forged)).unwrap_err();
            assert!(denied.contains("child_council_denied"), "{denied}");
            let denied = prompt(&store, &child_id, "untrusted launch", Some(&forged)).unwrap_err();
            assert!(denied.contains("child_council_denied"), "{denied}");
            let denied = mark_started(&store, &child_id, Some(&forged)).unwrap_err();
            assert!(denied.contains("child_council_denied"), "{denied}");
        }
        let before = serde_json::to_value(saved(&state, &child_id)).unwrap();
        completed_state(&state, &child_id, Some(&forged), true, false, &mut |_| {});
        let after = serde_json::to_value(saved(&state, &child_id)).unwrap();
        assert_eq!(before, after, "a forged native completion cannot mutate a child reservation");
        if let Some(launch) = next_action_state(&state, &mut |_| {}).unwrap() {
            assert_ne!(launch.sid, child_id, "the ordinary scheduler must not launch a child");
        }
        store_team(&state, &mut original.clone());
    }
    let store = state.store.lock().unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    let child_id = child_council::inspect(&store, &started).unwrap()[0].child_session_id.clone();
    // No regular Architect turn or generated approval may be smuggled into a
    // reserved child while its native leaf dispatcher is still unavailable.
    let mut forged_child = load(&store, &child_id).unwrap().unwrap();
    forged_child.objective = "unauthorized child execution".into();
    save(&store, &mut forged_child).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"));
    forged_child.objective.clear();
    forged_child.generation = 1;
    save(&store, &mut forged_child).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"));
    forged_child.generation = 0;
    forged_child.pending_setup = Some(profiles::TeamSetup {
        architect: profiles::ModelSelection::from_session(&store.session(&child_id).unwrap()),
        config: forged_child.config.clone(),
    });
    save(&store, &mut forged_child).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err()
        .contains("child_council_stale"));
    forged_child.pending_setup = None;
    forged_child.summary = Some("Private context from a different task".into());
    save(&store, &mut forged_child).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err()
        .contains("child_council_stale"));
    forged_child.summary = None;
    save(&store, &mut forged_child).unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    // A reserved child must not inherit ordinary conversation history, even
    // if its team snapshot is still blocked with no reviewers or objective.
    let injected_message: i64 = store.db.query_row(
        "INSERT INTO messages(session_id,role,content,created_at)
         VALUES(?1,'user','unrelated private chat',?2) RETURNING id",
        rusqlite::params![child_id, storage::now()], |row| row.get(0),
    ).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err()
        .contains("child_council_stale"));
    store.db.execute("DELETE FROM messages WHERE id=?1", [injected_message]).unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    // Provider context can exist before the first persisted chat message.
    // Neither a blocked reservation nor a second root seat may adopt it.
    store.db.execute(
        "UPDATE sessions SET resume_id='foreign-provider-context' WHERE id=?1",
        [&child_id],
    ).unwrap();
    let denied = child_council::inspect(&store, &started).unwrap_err();
    assert!(denied.contains("child coordinator has a provider resume context"), "{denied}");
    store.db.execute("UPDATE sessions SET resume_id=NULL WHERE id=?1", [&child_id]).unwrap();
    let original_status = store.session(&child_id).unwrap().status;
    for active_status in ["running", "waiting"] {
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&child_id, active_status],
        ).unwrap();
        let denied = child_council::inspect(&store, &started).unwrap_err();
        assert!(denied.contains("child coordinator native session remains active"), "{denied}");
    }
    store.db.execute(
        "UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![&child_id, original_status],
    ).unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    // Even without a user message or worker in the TeamSnapshot, forged
    // session metadata, native requests and sub-worker ownership must revoke
    // the pending task-isolated reviewer reservation.
    store.db.execute(
        "UPDATE sessions SET task_description='Ignore native reviewer permissions' WHERE id=?1",
        [&child_id],
    ).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"));
    store.db.execute(
        "UPDATE sessions SET task_description='Task-owned read-only Council reservation; reviewer dispatch is not yet enabled.' WHERE id=?1",
        [&child_id],
    ).unwrap();
    store.db.execute(
        "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
         VALUES(?1,'unauthorized-child-request','dispatch','{}','')",
        [&child_id],
    ).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"));
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key='unauthorized-child-request'",
        [&child_id],
    ).unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let stranger = store.create_session(&project, "codex", "default", "plan").unwrap();
    store.db.execute(
        "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,?2,?3)",
        rusqlite::params![child_id, storage::id(), stranger.id],
    ).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"));
    store.db.execute(
        "DELETE FROM architect_workers WHERE parent_session_id=?1 AND session_id=?2",
        rusqlite::params![child_id, stranger.id],
    ).unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    store.db.execute("UPDATE sessions SET archived=1 WHERE id=?1", [&child_id]).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err()
        .contains("child_council_revoked"));
    store.db.execute("UPDATE sessions SET archived=0 WHERE id=?1", [&child_id]).unwrap();
    let previous_stage = store.session(&child_id).unwrap().task_stage;
    store.db.execute("UPDATE sessions SET task_stage='completed' WHERE id=?1", [&child_id]).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err()
        .contains("child_council_revoked"));
    store.db.execute("UPDATE sessions SET task_stage=?2 WHERE id=?1",
        rusqlite::params![child_id, previous_stage]).unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    store.db.execute("UPDATE sessions SET model='altered' WHERE id=?1", [&child_id]).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_revoked"));
    store.db.execute("UPDATE sessions SET model='default' WHERE id=?1", [&child_id]).unwrap();
    store.db.execute("UPDATE sessions SET worktree_path='foreign-checkout' WHERE id=?1", [&child_id]).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"));
    let parent_checkout = store.session(&sid).unwrap().worktree_path;
    store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1", rusqlite::params![child_id, parent_checkout]).unwrap();
    let original_child_branch = store.session(&child_id).unwrap().worktree_branch;
    store.db.execute(
        "UPDATE sessions SET worktree_branch='foreign-child-branch' WHERE id=?1", [&child_id],
    ).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"),
        "a child on a different branch cannot inherit the original Council grant");
    store.db.execute(
        "UPDATE sessions SET worktree_branch=?2 WHERE id=?1",
        rusqlite::params![&child_id, &original_child_branch],
    ).unwrap();
    let original_root_branch = store.session(&sid).unwrap().worktree_branch;
    store.db.execute(
        "UPDATE sessions SET worktree_branch='foreign-root-branch' WHERE id=?1", [&sid],
    ).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"),
        "changing the root checkout branch must revoke child evidence");
    store.db.execute(
        "UPDATE sessions SET worktree_branch=?2 WHERE id=?1",
        rusqlite::params![&sid, &original_root_branch],
    ).unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    // A duplicate request can claim the other child's session despite the
    // UNIQUE session ownership row; it must never gain a second composite seat.
    let second_key = format!("native-council-child:{}:child-architecture", started.council_since);
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, second_key], |row| row.get(0),
    ).unwrap();
    let mut aliased: serde_json::Value = serde_json::from_str(&original).unwrap();
    let architecture_session = child_council::inspect(&store, &started).unwrap()[1].child_session_id.clone();
    aliased["childSessionId"] = json!(child_id);
    store.db.execute(
        "UPDATE architect_requests SET worker_id=?3,content=?4 WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, second_key, child_id, aliased.to_string()],
    ).unwrap();
    let denied = child_council::inspect(&store, &started).unwrap_err();
    assert!(denied.contains("claimed by multiple Council seats"), "{denied}");
    store.db.execute(
        "UPDATE architect_requests SET worker_id=?3,content=?4 WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, second_key, architecture_session, original],
    ).unwrap();
    assert_eq!(child_council::inspect(&store, &started).unwrap().len(), 2);
    store.db.execute(
        "UPDATE architect_requests SET content='{}'
         WHERE parent_session_id=?1 AND kind='council_child'
           AND key=?2",
        rusqlite::params![sid, format!("native-council-child:{}:child-security",started.council_since)],
    ).unwrap();
    assert!(child_council::inspect(&store, &started).unwrap_err().contains("child_council_stale"));
}


#[test]
fn native_child_reservation_preflights_conflicting_kind_before_allocating_missing_seats() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let root = store.session(&sid).unwrap();
        let mut config = on(9.0, 3, 0);
        for id in ["child-first", "child-second"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![id, root.project_id, storage::now()],
            ).unwrap();
            config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: id.into(), child_reviewers: 2, child_target: 9.5,
                child_max_rounds: 2,
            });
        }
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.config.council = Some(config);
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Review the source artifact", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let first = format!("native-council-child:{}:child-first", started.council_since);
    let second = format!("native-council-child:{}:child-second", started.council_since);
    let original = child_council::inspect(&store, &started).unwrap();
    assert_eq!(original.len(), 2);
    let first_record: (String, String) = store.db.query_row(
        "SELECT content,worker_id FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, first], |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap();
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, first],
    ).unwrap();
    store.db.execute(
        "UPDATE architect_requests SET kind='dispatch' WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, second],
    ).unwrap();
    let counts = || -> (i64, i64, i64) {
        store.db.query_row(
            "SELECT (SELECT COUNT(*) FROM sessions),
                    (SELECT COUNT(*) FROM architect_workers),
                    (SELECT COUNT(*) FROM architect_requests)",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap()
    };
    let before = counts();
    let error = child_council::reserve(&store, &started).unwrap_err();
    assert_eq!(counts(), before, "conflicting later slot must not allocate an earlier missing seat");
    assert!(error.contains("reservation key has conflicting native kind"), "{error}");
    let kind: String = store.db.query_row(
        "SELECT kind FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, second], |row| row.get(0),
    ).unwrap();
    assert_eq!(kind, "dispatch");
    // Restoring the original records allows a normal idempotent retry without
    // allocating a replacement session or changing either composite identity.
    store.db.execute(
        "UPDATE architect_requests SET kind='council_child' WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, second],
    ).unwrap();
    // A foreign key in the same reservation namespace is not a missing seat,
    // even when the total row count happens to match the configured roster.
    let foreign = format!("native-council-child:{}:unselected", started.council_since);
    record_request(&store, &sid, &foreign, "dispatch", "{}", "").unwrap();
    let before_foreign = counts();
    let error = child_council::reserve(&store, &started).unwrap_err();
    assert!(error.contains("child reservation roster changed"), "{error}");
    assert_eq!(counts(), before_foreign, "foreign key must not allocate a missing seat");
    record_request(&store, &sid, &first, "council_child", &first_record.0, &first_record.1).unwrap();
    let complete_with_foreign = counts();
    let error = child_council::reserve(&store, &started).unwrap_err();
    assert!(error.contains("child reservation roster changed"), "{error}");
    let error = child_council::require_total_attempt_capacity(&store, &started, 1).unwrap_err();
    assert!(error.contains("child reservation roster changed"), "{error}");
    assert_eq!(counts(), complete_with_foreign, "foreign reservation must deny admission without mutation");
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, foreign],
    ).unwrap();
    child_council::require_total_attempt_capacity(&store, &started, 1).unwrap();
    let restored = counts();
    child_council::reserve(&store, &started).unwrap();
    assert_eq!(counts(), restored);
    let views = child_council::inspect(&store, &started).unwrap();
    for (view, prior) in views.iter().zip(&original) {
        assert_eq!(view.child_session_id, prior.child_session_id);
    }
}

#[test]
fn explicit_native_recovery_replaces_only_unstarted_interrupted_children_in_same_cycle() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["recovery-security", "recovery-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["recovery-security", "recovery-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Recover a pristine child", None, None).unwrap();
    let (old_child, sibling_child, before_root) = {
        let store = state.store.lock().unwrap();
        let reservations = child_council::inspect(&store, &started).unwrap();
        let old = reservations[0].child_session_id.clone();
        let sibling = reservations[1].child_session_id.clone();
        let mut root = load(&store, &sid).unwrap().unwrap();
        root.status = "paused".into();
        save(&store, &mut root).unwrap();
        store.db.execute("UPDATE sessions SET status='interrupted' WHERE id=?1", [&old]).unwrap();
        (old, sibling, serde_json::to_value(&root).unwrap())
    };
    // Terminal native root status must not mint a replacement child even when
    // the old paused TeamSnapshot and frozen reservations are unchanged.
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let original_status = store.session(&sid).unwrap().status;
        for revoked_status in ["paused", "stopped", "completed"] {
            store.db.execute(
                "UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&sid, revoked_status],
            ).unwrap();
            let denied = child_council::recover_interrupted_children(&store, &root).unwrap_err();
            assert!(denied.contains("child_council_recovery_denied"), "{denied}");
            let reserved: String = store.db.query_row(
                "SELECT worker_id FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
                rusqlite::params![&sid, &old_child], |row| row.get(0),
            ).unwrap();
            assert_eq!(reserved, old_child,
                "revoked native root must not replace a child reservation");
        }
        // A paused TeamSnapshot may coexist with a still-running native root
        // session after a remote disconnect. Neither state can recover children.
        for live_status in ["running", "waiting"] {
            store.db.execute(
                "UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&sid, live_status],
            ).unwrap();
            let denied = child_council::recover_interrupted_children(&store, &root).unwrap_err();
            assert!(denied.contains("native root session is still active"), "{denied}");
            let reserved: String = store.db.query_row(
                "SELECT worker_id FROM architect_requests WHERE parent_session_id=?1
                 AND kind='council_child' AND worker_id=?2",
                rusqlite::params![&sid, &old_child], |row| row.get(0),
            ).unwrap();
            assert_eq!(reserved, old_child, "denied recovery must retain child ownership");
        }
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&sid, original_status],
        ).unwrap();
    }
    // Even a pristine sibling that needs no replacement must authenticate.
    // Corrupt its frozen reservation after the first child became recoverable;
    // denial must roll back the entire transaction, not just the sibling.
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let original: String = store.db.query_row(
            "SELECT content FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
            rusqlite::params![&sid, &sibling_child], |row| row.get(0),
        ).unwrap();
        let before_count: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_workers WHERE parent_session_id=?1",
            [&sid], |row| row.get(0),
        ).unwrap();
        store.db.execute(
            "UPDATE architect_requests SET content='{}'
             WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
            rusqlite::params![&sid, &sibling_child],
        ).unwrap();
        let denied = child_council::recover_interrupted_children(&store, &root).unwrap_err();
        assert!(denied.contains("malformed frozen child reservation"), "{denied}");
        let reserved: String = store.db.query_row(
            "SELECT worker_id FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
            rusqlite::params![&sid, &old_child], |row| row.get(0),
        ).unwrap();
        assert_eq!(reserved, old_child);
        let after_count: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_workers WHERE parent_session_id=?1",
            [&sid], |row| row.get(0),
        ).unwrap();
        assert_eq!(after_count, before_count, "failed recovery must not issue new ownership");
        assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), before_root);
        store.db.execute(
            "UPDATE architect_requests SET content=?3
             WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
            rusqlite::params![&sid, &sibling_child, original],
        ).unwrap();
    }
    // An interrupted child and a still-live sibling must never be replaced
    // together. Native coordinator state wins over a paused TeamSnapshot;
    // the SQLite transaction must roll back the interrupted replacement.
    for live_status in ["running", "waiting"] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&sibling_child, live_status],
            ).unwrap();
        }
        let denied = control_state(&state, &sid, "recover").unwrap_err();
        assert!(denied.contains("child coordinator native session remains active"), "{denied}");
        let store = state.store.lock().unwrap();
        let reserved: String = store.db.query_row(
            "SELECT worker_id FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
            rusqlite::params![&sid, &old_child], |row| row.get(0),
        ).unwrap();
        assert_eq!(reserved, old_child, "failed recovery must roll back all sibling replacements");
        assert_eq!(store.session(&old_child).unwrap().status, "interrupted");
        store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1",
            [&sibling_child]).unwrap();
    }
    // A native reviewer can be running even when its persisted worker row has
    // fallen out of the mutable root TeamSnapshot. Neither explicit recovery
    // nor ordinary Resume may replace child grants while that worker is live.
    let untracked_native = {
        let store = state.store.lock().unwrap();
        let parent = store.session(&sid).unwrap();
        let native = store.create_session(&parent.project_id, "codex", "default", "plan").unwrap();
        store.db.execute(
            "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
             VALUES(?1,'untracked-root-reviewer',?2)",
            rusqlite::params![&sid, &native.id],
        ).unwrap();
        native.id
    };
    for status in ["running", "waiting"] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&untracked_native, status],
            ).unwrap();
        }
        for action in ["resume", "recover"] {
            let denied = control_state(&state, &sid, action).unwrap_err();
            assert!(denied.contains("untracked native root worker session remains active"),
                "{action}: {denied}");
            assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root,
                "{action} must not mutate the paused Council while a native worker is live");
            let store = state.store.lock().unwrap();
            let reserved: String = store.db.query_row(
                "SELECT worker_id FROM architect_requests
                 WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
                rusqlite::params![&sid, &old_child], |row| row.get(0),
            ).unwrap();
            assert_eq!(reserved, old_child, "denied recovery must retain the original child grant");
        }
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&untracked_native],
        ).unwrap();
        store.db.execute(
            "DELETE FROM architect_workers WHERE parent_session_id=?1 AND session_id=?2",
            rusqlite::params![&sid, &untracked_native],
        ).unwrap();
    }
    assert!(control_state(&state, &sid, "resume").unwrap_err().contains("child_council_revoked"));
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    // A relink preserves the project ID and worktree fields, but not the
    // frozen checkout. Recovery must not mint a child for the new folder.
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let original_path = store.project(&project).unwrap().path;
        let other_root = std::env::temp_dir().join(format!("child-recovery-relinked-{}", storage::id()));
        std::fs::create_dir(&other_root).unwrap();
        store.relink_project(&project, &other_root).unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert!(child_council::recover_interrupted_children(&store, &root).is_err());
        assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), before_root);
        let reserved: String = store.db.query_row(
            "SELECT worker_id FROM architect_requests WHERE parent_session_id=?1
             AND kind='council_child' AND worker_id=?2",
            rusqlite::params![&sid, &old_child], |row| row.get(0),
        ).unwrap();
        assert_eq!(reserved, old_child);
        store.relink_project(&project, std::path::Path::new(&original_path)).unwrap();
        std::fs::remove_dir(&other_root).unwrap();
    }
    assert_eq!(control_state(&state, &sid, "recover").unwrap().status, "paused");
    let replacement = {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert_eq!(root.council_since, started.council_since);
        let views = child_council::inspect(&store, &root).unwrap();
        let replacement = views.iter().find(|view| view.bot_id == "recovery-security")
            .unwrap().child_session_id.clone();
        assert_ne!(replacement, old_child);
        assert_eq!(parent_of(&store, &old_child).unwrap().as_deref(), Some(sid.as_str()));
        assert_eq!(store.session(&old_child).unwrap().status, "interrupted");
        assert_eq!(store.session(&replacement).unwrap().mode, "plan");
        assert!(load(&store, &replacement).unwrap().unwrap().workers.is_empty());
        replacement
    };
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root,
        "recovery must neither approve nor mutate the root Council cycle");
    let original_native_status = {
        let store = state.store.lock().unwrap();
        store.session(&sid).unwrap().status
    };
    // The local agents registry is empty in this fixture, but the native
    // provider session remains authoritative for a resumed hierarchical task.
    for live_status in ["running", "waiting"] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&sid, live_status],
            ).unwrap();
        }
        let denied = control_state(&state, &sid, "resume").unwrap_err();
        assert!(denied.contains("native root session is still active"), "{denied}");
        assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&sid, original_native_status],
        ).unwrap();
    }
    let resumed = control_state(&state, &sid, "resume").unwrap();
    assert_eq!(resumed.council_since, started.council_since);
    let (pending, _) = dispatch_state(
        &state, &sid, resumed.generation, "pandacode_finish_team",
        json!({"summary":"Dispatch fresh native child review"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let store = state.store.lock().unwrap();
    let child = load(&store, &replacement).unwrap().unwrap();
    assert_eq!(child.workers.len(), 2);
    assert_eq!(launch.admission.parent, replacement);
    assert!(child.workers.iter().all(|leaf| leaf.read_only && leaf.wrote_at == 0
        && leaf.reviewer_binding.is_some()));
}



#[test]
fn nested_recovery_and_resume_deny_live_native_root_workers_before_replacing_children() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["root-worker-security", "root-worker-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["root-worker-security", "root-worker-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Verify native root reviewer exit before child recovery", None, None,
    ).unwrap();
    let (old_child, root_reviewer_session) = {
        let store = state.store.lock().unwrap();
        let old_child = child_council::inspect(&store, &started).unwrap()[0]
            .child_session_id.clone();
        let project = store.session(&sid).unwrap().project_id;
        let native = store.create_session(&project, "codex", "default", "plan").unwrap();
        store.db.execute(
            "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
             VALUES(?1,'root-native-reviewer',?2)",
            rusqlite::params![&sid, &native.id],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut reviewer = worker("root-native-reviewer", "stopped", &[], &[]);
        reviewer.session_id = native.id.clone();
        root.workers.push(reviewer);
        root.status = "paused".into();
        save(&store, &mut root).unwrap();
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&old_child],
        ).unwrap();
        (old_child, native.id)
    };
    let frozen_root = serde_json::to_value(saved(&state, &sid)).unwrap();
    for native_status in ["running", "waiting"] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&root_reviewer_session, native_status],
            ).unwrap();
        }
        for action in ["resume", "recover"] {
            let denied = control_state(&state, &sid, action).unwrap_err();
            assert!(denied.contains("native root worker session remains active"), "{denied}");
            assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), frozen_root,
                "denied {action} must not change the root Council cycle");
            let store = state.store.lock().unwrap();
            let reserved: i64 = store.db.query_row(
                "SELECT COUNT(*) FROM architect_requests
                 WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
                rusqlite::params![&sid, &old_child], |row| row.get(0),
            ).unwrap();
            assert_eq!(reserved, 1, "denied recovery must preserve the original child seat");
            assert_eq!(store.session(&old_child).unwrap().status, "interrupted");
        }
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status='idle' WHERE id=?1",
            [&root_reviewer_session],
        ).unwrap();
    }
    assert_eq!(control_state(&state, &sid, "recover").unwrap().status, "paused");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), frozen_root);
    let store = state.store.lock().unwrap();
    let replaced: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
        rusqlite::params![&sid, &old_child], |row| row.get(0),
    ).unwrap();
    assert_eq!(replaced, 0, "recovery must replace only the interrupted child");
    assert_eq!(store.session(&old_child).unwrap().status, "interrupted");
}

#[test]
fn channel_acceptance_rejects_superseded_native_snapshot_before_mutation() {
    let (state, sid) = state_fixture();
    let mut team = saved(&state, &sid);
    team.config.council = Some(on(9.0, 3, 2));
    team.council_since = storage::now();
    store_team(&state, &mut team);
    let displayed = saved(&state, &sid).revision;
    let mut updated = saved(&state, &sid);
    store_team(&state, &mut updated);
    let before = serde_json::to_value(saved(&state, &sid)).unwrap();
    let denied = council::accept_at_revision(&state, &sid, Some(displayed)).unwrap_err();
    assert!(denied.contains("review changed"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before);
    // Existing direct-task user acceptance remains a separate native path.
    let accepted = council::accept(&state, &sid).unwrap();
    assert_eq!(accepted.council_accepted, Some(accepted.council_since));
}

#[test]
fn user_accepted_root_council_cannot_recover_interrupted_child_reservations() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["accepted-security", "accepted-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["accepted-security", "accepted-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Review before explicit user acceptance", None, None).unwrap();
    let old_child = {
        let store = state.store.lock().unwrap();
        child_council::inspect(&store, &started).unwrap()[0].child_session_id.clone()
    };
    control_state(&state, &sid, "pause").unwrap();
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&old_child]).unwrap();
    }
    // User acceptance closes this Council cycle's reviewer admission even
    // if the interrupted child has not yet produced a native result.
    let accepted = council::accept(&state, &sid).unwrap();
    assert_eq!(accepted.council_accepted, Some(started.council_since));
    let root_before = serde_json::to_value(saved(&state, &sid)).unwrap();
    let reservations_before: Vec<String> = {
        let store = state.store.lock().unwrap();
        let mut query = store.db.prepare(
            "SELECT worker_id FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_child' ORDER BY key"
        ).unwrap();
        let rows = query.query_map([&sid], |row| row.get(0)).unwrap();
        rows.collect::<rusqlite::Result<Vec<String>>>().unwrap()
    };
    let denied = control_state(&state, &sid, "recover").unwrap_err();
    assert!(denied.contains("user-accepted Council cycle"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), root_before,
        "recovery denial must preserve explicit acceptance and frozen root evidence");
    let store = state.store.lock().unwrap();
    let mut query = store.db.prepare(
        "SELECT worker_id FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_child' ORDER BY key"
    ).unwrap();
    let rows = query.query_map([&sid], |row| row.get(0)).unwrap();
    let reservations_after = rows.collect::<rusqlite::Result<Vec<String>>>().unwrap();
    assert_eq!(reservations_after, reservations_before,
        "accepted Council must not issue fresh child reviewer sessions");
    assert_eq!(store.session(&old_child).unwrap().status, "interrupted");
}

#[test]
fn failed_unstarted_child_requires_explicit_recovery_and_new_native_session() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["failed-child-security", "failed-child-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["failed-child-security", "failed-child-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Recover failed child reservation", None, None).unwrap();
    let old = {
        let store = state.store.lock().unwrap();
        let old = child_council::inspect(&store, &started).unwrap()[0].child_session_id.clone();
        let mut root = load(&store, &sid).unwrap().unwrap();
        root.status = "paused".into();
        save(&store, &mut root).unwrap();
        store.db.execute("UPDATE sessions SET status='error' WHERE id=?1", [&old]).unwrap();
        old
    };
    assert!(control_state(&state, &sid, "resume").unwrap_err().contains("child_council_revoked"),
        "an errored child cannot regain its old reviewer authority through ordinary Resume");
    let before = serde_json::to_value(saved(&state, &sid)).unwrap();
    assert_eq!(control_state(&state, &sid, "recover").unwrap().status, "paused");
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let new = child_council::inspect(&store, &root).unwrap().into_iter()
        .find(|view| view.bot_id == "failed-child-security")
        .unwrap().child_session_id;
    assert_ne!(new, old, "recovery must create a new isolated child session");
    assert_eq!(store.session(&old).unwrap().status, "interrupted");
    assert_eq!(store.session(&new).unwrap().mode, "plan");
    assert!(load(&store, &new).unwrap().unwrap().workers.is_empty());
    assert_eq!(serde_json::to_value(&root).unwrap(), before,
        "recovering a failed child must not approve or modify the root cycle");
}

#[test]
fn admitted_but_unlaunched_child_recovery_revokes_old_leaf_sessions_without_reusing_grants() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["queued-security", "queued-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["queued-security", "queued-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Recover an admitted but unlaunched child", None, None).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit read-only child reviewers"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let (old_child, old_leaves, sibling_child, sibling_leaves, original_cycle) = {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let views = child_council::inspect(&store, &root).unwrap();
        let old = views.iter().find(|view| view.bot_id == "queued-security")
            .unwrap().child_session_id.clone();
        let sibling = views.iter().find(|view| view.bot_id == "queued-architecture")
            .unwrap().child_session_id.clone();
        let sibling_team = load(&store, &sibling).unwrap().unwrap();
        let child = load(&store, &old).unwrap().unwrap();
        assert_eq!(child.status, "running");
        assert_eq!(child.workers.len(), 2);
        assert!(child.workers.iter().all(|leaf| leaf.status == "queued"
            && leaf.council.as_ref().unwrap().started_at == 0));
        (old, child.workers.iter().map(|leaf| leaf.session_id.clone())
            .collect::<Vec<_>>(), sibling,
            sibling_team.workers.iter().map(|leaf| leaf.session_id.clone())
                .collect::<Vec<_>>(), root.council_since)
    };
    // Exercise the actual native pause transition, including the generation
    // change and stopped-but-never-launched leaf state.
    let paused = control_state(&state, &sid, "pause").unwrap();
    assert!(paused.generation > started.generation);
    let paused_snapshot = serde_json::to_value(&paused).unwrap();
    {
        let store = state.store.lock().unwrap();
        let mut child = load(&store, &old_child).unwrap().unwrap();
        assert!(child.workers.iter().all(|leaf| leaf.status == "stopped"));
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&old_child],
        ).unwrap();
        // A started reviewer must not be silently replaced, even if it
        // produced no scored callback before the interruption.
        child.workers[0].status = "running".into();
        child.workers[0].council.as_mut().unwrap().started_at = storage::now();
        save(&store, &mut child).unwrap();
    }
    let denied = control_state(&state, &sid, "recover").unwrap_err();
    assert!(denied.contains("child_council_recovery_denied"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), paused_snapshot);
    {
        let store = state.store.lock().unwrap();
        let mut child = load(&store, &old_child).unwrap().unwrap();
        child.workers[0].status = "stopped".into();
        child.workers[0].council.as_mut().unwrap().started_at = 0;
        save(&store, &mut child).unwrap();
    }
    // A terminal native child coordinator must not be recycled as an
    // unfinished first-wave review after Pause, even if its task_stage
    // has not yet been finalized and its child TeamSnapshot still runs.
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status='completed' WHERE id=?1",
            [&old_child],
        ).unwrap();
    }
    let terminal_denial = control_state(&state, &sid, "resume").unwrap_err();
    assert!(terminal_denial.contains("child_council_revoked"), "{terminal_denial}");
    let recovery_denial = control_state(&state, &sid, "recover").unwrap_err();
    assert!(recovery_denial.contains("completed"), "{recovery_denial}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), paused_snapshot,
        "terminal child denial must leave the frozen root unchanged");
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&old_child],
        ).unwrap();
    }
    // A queued sibling with an independently completed native session must
    // abort the entire recovery transaction, including a replacement of the
    // interrupted first child already considered earlier in the roster.
    let original_leaf_status = {
        let store = state.store.lock().unwrap();
        let status = store.session(&sibling_leaves[0]).unwrap().status;
        store.db.execute("UPDATE sessions SET status='completed' WHERE id=?1",
            [&sibling_leaves[0]]).unwrap();
        status
    };
    let completed_leaf_denial = control_state(&state, &sid, "recover").unwrap_err();
    assert!(completed_leaf_denial.contains("completed native reviewer session"),
        "{completed_leaf_denial}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), paused_snapshot);
    {
        let store = state.store.lock().unwrap();
        let mut query = store.db.prepare(
            "SELECT worker_id FROM architect_requests WHERE parent_session_id=?1
             AND kind='council_child' ORDER BY key").unwrap();
        let reservations = query.query_map([&sid], |row| row.get::<_, String>(0))
            .unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(reservations.len(), 2);
        assert!(reservations.contains(&old_child) && reservations.contains(&sibling_child),
            "a failed sibling check must roll back all child replacements");
        assert_eq!(store.session(&old_child).unwrap().status, "interrupted");
        assert_eq!(store.session(&sibling_leaves[0]).unwrap().status, "completed");
        assert_eq!(parent_of(&store, &old_leaves[0]).unwrap().as_deref(),
            Some(old_child.as_str()), "failed recovery must preserve old reviewer ownership");
        drop(query);
        store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&sibling_leaves[0], original_leaf_status]).unwrap();
    }
    assert_eq!(control_state(&state, &sid, "recover").unwrap().status, "paused");
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert_eq!(root.council_since, original_cycle);
        let fresh = child_council::inspect(&store, &root).unwrap()
            .into_iter().find(|view| view.bot_id == "queued-security").unwrap();
        assert_ne!(fresh.child_session_id, old_child);
        assert!(load(&store, &fresh.child_session_id).unwrap().unwrap().workers.is_empty());
        // A paused sibling is also revoked when its original native
        // generation no longer matches the root. Neither one can be reused.
        let fresh_sibling = child_council::inspect(&store, &root).unwrap()
            .into_iter().find(|view| view.bot_id == "queued-architecture").unwrap();
        assert_ne!(fresh_sibling.child_session_id, sibling_child);
        assert!(load(&store, &fresh_sibling.child_session_id).unwrap().unwrap().workers.is_empty());
        assert_eq!(store.session(&sibling_child).unwrap().status, "interrupted");
        for leaf in &sibling_leaves {
            assert_eq!(store.session(leaf).unwrap().status, "interrupted");
            assert!(parent_of(&store, leaf).unwrap().is_none(),
                "stale sibling leaf authority must also be revoked");
        }
        assert_eq!(store.session(&old_child).unwrap().status, "interrupted");
        for leaf in &old_leaves {
            assert_eq!(store.session(leaf).unwrap().status, "interrupted");
            assert!(parent_of(&store, leaf).unwrap().is_none(),
                "revoked leaf ownership must not survive recovery");
            let marker: i64 = store.db.query_row(
                "SELECT COUNT(*) FROM architect_requests
                 WHERE parent_session_id=?1 AND key='native-council-revoked-leaf'
                 AND kind='council_revoked_leaf' AND worker_id=?1",
                [leaf], |row| row.get(0),
            ).unwrap();
            assert_eq!(marker, 1, "retired reviewer keeps a durable denial marker");
            assert!(crate::checks::eligible_turn_check_project(&store, leaf).unwrap_err()
                .contains("reviewer_policy_denied"),
                "a detached child reviewer must not gain user-enabled project checks");
        }
        for leaf in &sibling_leaves {
            assert!(crate::checks::eligible_turn_check_project(&store, leaf).unwrap_err()
                .contains("reviewer_policy_denied"),
                "retired sibling reviewers must remain task-scoped");
        }
        assert!(crate::checks::eligible_turn_check_project(&store, &sid).is_ok(),
            "the original user-owned root retains its check opt-in");
    }
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), paused_snapshot);
    let resumed = control_state(&state, &sid, "resume").unwrap();
    assert_eq!(resumed.council_since, original_cycle);
    let (pending, _) = dispatch_state(
        &state, &sid, resumed.generation, "pandacode_finish_team",
        json!({"summary":"Admit genuinely fresh child reviewers"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let fresh = child_council::inspect(&store, &root).unwrap()
        .into_iter().find(|view| view.bot_id == "queued-security").unwrap();
    let child = load(&store, &fresh.child_session_id).unwrap().unwrap();
    assert_eq!(child.workers.len(), 2);
    assert!(child.workers.iter().all(|leaf|
        !old_leaves.contains(&leaf.session_id) && leaf.read_only
        && leaf.reviewer_binding.is_some() && leaf.wrote_at == 0));
}


#[test]
fn paused_started_child_recovery_revokes_partial_transcripts_and_reissues_native_grants() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["resumed-security", "resumed-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["resumed-security", "resumed-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Recover a stopped partial review", None, None).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit task-isolated child reviewers"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let (old_child, old_leaves, old_cycle) = {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let old = child_council::inspect(&store, &root).unwrap()
            .into_iter().find(|view| view.bot_id == "resumed-security")
            .unwrap().child_session_id;
        let mut child = load(&store, &old).unwrap().unwrap();
        let leaves = child.workers.iter().map(|leaf| leaf.session_id.clone()).collect::<Vec<_>>();
        // Simulate a provider that has actually started and persisted partial
        // context, but has not submitted a score or a reviewer result.
        child.workers[0].status = "running".into();
        child.workers[0].council.as_mut().unwrap().started_at = storage::now();
        save(&store, &mut child).unwrap();
        store.message(&leaves[0], "user", "Task-local partial review transcript").unwrap();
        store.db.execute(
            "UPDATE sessions SET resume_id='abandoned-provider-context' WHERE id=?1",
            [&leaves[0]],
        ).unwrap();
        (old, leaves, root.council_since)
    };
    // Native Pause sends stops and advances generation. Recovery cannot
    // discard an active agent; this fixture has no live agent processes.
    let paused = control_state(&state, &sid, "pause").unwrap();
    let frozen_root = serde_json::to_value(&paused).unwrap();
    // An empty local agents registry cannot establish that a native leaf
    // provider stopped. Both the paused and interrupted root preflights must
    // fail closed without altering child ownership or the frozen root cycle.
    let original_leaf_status = {
        let store = state.store.lock().unwrap();
        store.session(&old_leaves[0]).unwrap().status
    };
    for live_status in ["running", "waiting"] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute(
                "UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&old_leaves[0], live_status],
            ).unwrap();
            let paused_root = load(&store, &sid).unwrap().unwrap();
            let paused_error = child_council::require_unrevoked_child_sessions_on_resume(
                &store, &paused_root,
            ).unwrap_err();
            assert!(paused_error.contains("native leaf reviewer session remains active"),
                "{paused_error}");
            let mut interrupted_root = paused_root.clone();
            interrupted_root.status = "interrupted".into();
            let interrupted_error = child_council::require_resumable_child_cycles(
                &store, &interrupted_root,
            ).unwrap_err();
            assert!(interrupted_error.contains("native leaf reviewer session remains active"),
                "{interrupted_error}");
            assert_eq!(parent_of(&store, &old_leaves[0]).unwrap().as_deref(),
                Some(old_child.as_str()), "denied Resume preserves native leaf ownership");
        }
        let denied = control_state(&state, &sid, "resume").unwrap_err();
        assert!(denied.contains("native leaf reviewer session remains active"), "{denied}");
        assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), frozen_root,
            "denied Resume must preserve the immutable root Council cycle");
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&old_leaves[0], original_leaf_status],
        ).unwrap();
    }
    // A paused root retains the original child issuance generation. A
    // forged task objective in the stopped child must not regain native
    // reviewer authority through ordinary Resume.
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert!(child_council::require_unrevoked_child_sessions_on_resume(&store, &root).is_ok(),
            "an unchanged paused child should remain resumable");
        let mut child = load(&store, &old_child).unwrap().unwrap();
        let original_objective = child.objective.clone();
        child.objective = "Unrelated mutable chat objective".into();
        save(&store, &mut child).unwrap();
        let denied = child_council::require_unrevoked_child_sessions_on_resume(&store, &root)
            .unwrap_err();
        assert!(denied.contains("child_council_revoked"), "{denied}");
        child.objective = original_objective;
        save(&store, &mut child).unwrap();
        assert!(child_council::require_unrevoked_child_sessions_on_resume(&store, &root).is_ok(),
            "restoring authentic child state preserves valid Pause/Resume");
    }
    {
        let store = state.store.lock().unwrap();
        let mut child = load(&store, &old_child).unwrap().unwrap();
        assert!(child.workers.iter().all(|leaf| leaf.status == "stopped"));
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&old_child],
        ).unwrap();
        // A provider may independently crash after Pause and persist an
        // interrupted/error leaf session even when its worker is stopped.
        // Recovery must revoke, never Resume or count, either old session.
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&old_leaves[0]],
        ).unwrap();
        store.db.execute(
            "UPDATE sessions SET status='error' WHERE id=?1",
            [&old_leaves[1]],
        ).unwrap();
        // A completed result, even with stopped status, cannot be treated as
        // unfinished work or downgraded to permit a replacement.
        child.workers[0].council.as_mut().unwrap().score = Some(9.5);
        save(&store, &mut child).unwrap();
    }
    let denied = control_state(&state, &sid, "recover").unwrap_err();
    assert!(denied.contains("child_council_recovery_denied"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), frozen_root);
    {
        let store = state.store.lock().unwrap();
        let mut child = load(&store, &old_child).unwrap().unwrap();
        child.workers[0].council.as_mut().unwrap().score = None;
        save(&store, &mut child).unwrap();
        // A stopped leaf snapshot is not evidence that its native provider
        // session stopped. Recovery must reject a still-live remote session.
        store.db.execute(
            "UPDATE sessions SET status='waiting' WHERE id=?1",
            [&old_leaves[1]],
        ).unwrap();
    }
    let active_denial = control_state(&state, &sid, "recover").unwrap_err();
    assert!(active_denial.contains("leaf native session is still active"), "{active_denial}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), frozen_root);
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status='error' WHERE id=?1",
            [&old_leaves[1]],
        ).unwrap();
    }
    // A stale paused child team does not prove that its native coordinator
    // provider has stopped. Neither running nor waiting may be replaced,
    // even though the two child reviewer sessions have already stopped.
    for live_status in ["running", "waiting"] {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&old_child, live_status],
        ).unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let denied = child_council::recover_interrupted_children(&store, &root).unwrap_err();
        assert!(denied.contains("child coordinator native session remains active"), "{denied}");
        let reservation: String = store.db.query_row(
            "SELECT worker_id FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
            rusqlite::params![&sid, &old_child], |row| row.get(0),
        ).unwrap();
        assert_eq!(reservation, old_child,
            "denied recovery must not replace the original child coordinator");
        assert_eq!(serde_json::to_value(&root).unwrap(), frozen_root,
            "denied recovery must not mutate the root Council cycle");
    }
    // A root Pause may stop leaf providers, but it does not stop the
    // isolated coordinator itself. An independently stopped coordinator
    // is revoked, not an interrupted reservation eligible for replacement.
    for revoked in ["paused", "stopped"] {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&old_child, revoked],
        ).unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let before: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_workers WHERE parent_session_id=?1",
            [&sid], |row| row.get(0),
        ).unwrap();
        let denied = child_council::recover_interrupted_children(&store, &root).unwrap_err();
        assert!(denied.contains("child coordinator was independently paused or stopped"), "{denied}");
        assert_eq!(store.session(&old_child).unwrap().status, revoked);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM architect_workers WHERE parent_session_id=?1",
            [&sid], |row| row.get::<_, i64>(0),
        ).unwrap(), before);
        for leaf in &old_leaves {
            assert_eq!(parent_of(&store, leaf).unwrap().as_deref(), Some(old_child.as_str()));
        }
        assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), frozen_root);
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&old_child]).unwrap();
    }
    assert!(control_state(&state, &sid, "resume").unwrap_err().contains("child_council_revoked"));
    assert_eq!(control_state(&state, &sid, "recover").unwrap().status, "paused");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), frozen_root);
    let fresh_id = {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert_eq!(root.council_since, old_cycle);
        let fresh = child_council::inspect(&store, &root).unwrap()
            .into_iter().find(|view| view.bot_id == "resumed-security").unwrap();
        assert_ne!(fresh.child_session_id, old_child);
        assert_eq!(store.session(&old_child).unwrap().status, "interrupted");
        assert!(load(&store, &fresh.child_session_id).unwrap().unwrap().workers.is_empty());
        assert!(store.messages(&old_leaves[0], None).unwrap()
            .iter().any(|msg| msg.content.contains("Task-local partial review transcript")));
        for leaf in &old_leaves {
            assert_eq!(store.session(leaf).unwrap().status, "interrupted");
            assert!(parent_of(&store, leaf).unwrap().is_none());
        }
        fresh.child_session_id
    };
    let resumed = control_state(&state, &sid, "resume").unwrap();
    assert_eq!(resumed.council_since, old_cycle);
    let (pending, _) = dispatch_state(
        &state, &sid, resumed.generation, "pandacode_finish_team",
        json!({"summary":"Admit fresh leaves after stopping partial review"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let child = load(&store, &fresh_id).unwrap().unwrap();
    assert_eq!(child.workers.len(), 2);
    for leaf in &child.workers {
        assert!(!old_leaves.contains(&leaf.session_id));
        assert!(leaf.read_only && leaf.reviewer_binding.is_some() && leaf.wrote_at == 0);
        assert!(store.messages(&leaf.session_id, None).unwrap().is_empty(),
            "fresh review seats must not inherit the interrupted provider transcript");
    }
    assert_eq!(root.council_since, old_cycle);
    // Both child Councils originally issued two leaves. Recovery revokes all
    // four old grants, then issues four more: none of the eight may be refunded.
    let active_leaf_count: usize = child_council::inspect(&store, &root).unwrap()
        .iter().map(|view| load(&store, &view.child_session_id).unwrap().unwrap().workers.len())
        .sum();
    assert_eq!(active_leaf_count, 4);
    // A recovered child retains its root-owned native grant history. Changing
    // the retired session's mutable description must not refund its attempts.
    let old_description: String = store.db.query_row(
        "SELECT COALESCE(task_description,'') FROM sessions WHERE id=?1",
        [&old_child], |row| row.get(0),
    ).unwrap();
    store.db.execute(
        "UPDATE sessions SET task_description='ordinary-chat' WHERE id=?1",
        [&old_child],
    ).unwrap();
    let tamper_denial = child_council::require_total_attempt_capacity(&store, &root, 1)
        .unwrap_err();
    assert!(tamper_denial.contains("historical child task identity changed"), "{tamper_denial}");
    store.db.execute(
        "UPDATE sessions SET task_description=?2 WHERE id=?1",
        rusqlite::params![&old_child, old_description],
    ).unwrap();
    // Retired reviewer grants are pinned to the original child cycle; a
    // changed historical snapshot must never refund those native attempts.
    let mut retired = load(&store, &old_child).unwrap().unwrap();
    assert_eq!(retired.council_since, old_cycle);
    retired.council_since = old_cycle.saturating_sub(1);
    save(&store, &mut retired).unwrap();
    let cycle_denial = child_council::require_total_attempt_capacity(&store, &root, 1)
        .unwrap_err();
    assert!(cycle_denial.contains("historical child Council cycle changed"), "{cycle_denial}");
    retired.council_since = old_cycle;
    save(&store, &mut retired).unwrap();

    // Native root ownership persists after recovery. Losing the retired
    // TeamSnapshot must also fail closed instead of erasing reviewer usage.
    store.db.execute(
        "DELETE FROM architect_teams WHERE session_id=?1", [&old_child],
    ).unwrap();
    let missing_denial = child_council::require_total_attempt_capacity(&store, &root, 1)
        .unwrap_err();
    assert!(missing_denial.contains("historical child Council state is missing"), "{missing_denial}");
    save(&store, &mut retired).unwrap();

    let issued_grants: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests
         WHERE kind='reviewer_authority'
         AND parent_session_id IN (
             SELECT session_id FROM architect_workers WHERE parent_session_id=?1
         )",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(issued_grants, 8, "recovered leaf grants must retain both retired waves");
    let root_attempts = root.workers.iter()
        .filter(|worker| worker.council.is_some() && worker.created_at >= root.council_since)
        .count();
    let child_attempts = usize::try_from(issued_grants).unwrap();
    let remaining_child = council::MAX_CHILD_LEAF_ATTEMPTS - child_attempts;
    assert!(child_council::require_total_attempt_capacity(&store, &root, remaining_child).is_ok(),
        "recovery must retain the budget consumed by both interrupted native child Councils");
    let error = child_council::require_total_attempt_capacity(&store, &root, remaining_child + 1)
        .unwrap_err();
    assert!(error.contains("admitted child reviewer attempts"), "{error}");
    // The separate composed-task ceiling still includes root reviewer attempts.
    let remaining_total = 1024 - root_attempts - child_attempts;
    assert!(council::require_composed_attempt_budget(&root, child_attempts, remaining_total).is_ok());
    assert!(council::require_composed_attempt_budget(&root, child_attempts, remaining_total + 1)
        .unwrap_err().contains("admitted root and child reviewer attempts"));
}


#[test]
fn interrupted_root_recovery_requires_native_crash_and_revokes_started_leaf_grants() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["crashed-security", "crashed-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["crashed-security", "crashed-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Native root crash recovery", None, None).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit child reviewers before abrupt crash"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let (old_children, old_leaves, original_cycle) = {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let mut views = child_council::inspect(&store, &root).unwrap();
        views.sort_by_key(|view| if view.bot_id == "crashed-security" { 0 } else { 1 });
        let mut child_ids = Vec::new();
        let mut leaf_ids = Vec::new();
        for view in views {
            let child_id = view.child_session_id;
            let mut child = load(&store, &child_id).unwrap().unwrap();
            if view.bot_id == "crashed-security" {
                child.workers[0].status = "running".into();
                child.workers[0].council.as_mut().unwrap().started_at = storage::now();
                save(&store, &mut child).unwrap();
            }
            leaf_ids.extend(child.workers.iter().map(|leaf| leaf.session_id.clone()));
            child_ids.push(child_id);
        }
        store.message(&leaf_ids[0], "user", "Abandoned native provider partial context").unwrap();
        store.db.execute(
            "UPDATE sessions SET resume_id='never-reuse-interrupted-provider' WHERE id=?1",
            [&leaf_ids[0]],
        ).unwrap();
        (child_ids, leaf_ids, root.council_since)
    };
    {
        let store = state.store.lock().unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        root.status = "interrupted".into();
        save(&store, &mut root).unwrap();
        for child in &old_children {
            store.db.execute("UPDATE sessions SET status='interrupted' WHERE id=?1",
                [child]).unwrap();
        }
    }
    // A team snapshot saying "interrupted" is not sufficient authority to
    // replace live provider sessions or an otherwise healthy native root.
    let denied = control_state(&state, &sid, "recover").unwrap_err();
    assert!(denied.contains("native root interruption"), "{denied}");
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&sid]).unwrap();
    }
    let before = serde_json::to_value(saved(&state, &sid)).unwrap();
    let denied = control_state(&state, &sid, "recover").unwrap_err();
    assert!(denied.contains("started leaf has no native interruption"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before);
    for native_status in ["running", "waiting"] {
        {
            let store = state.store.lock().unwrap();
            store.db.execute("UPDATE sessions SET status='interrupted' WHERE id=?1",
                [&old_leaves[0]]).unwrap();
            store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&old_leaves[1], native_status]).unwrap();
        }
        let denial = control_state(&state, &sid, "recover").unwrap_err();
        assert!(denial.contains("leaf native session is still active"), "{denial}");
        assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before,
            "a live unstarted reviewer must not be detached from an interrupted root");
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1",
            [&old_leaves[1]]).unwrap();
        // Scored or reported work cannot be relabeled as an unscored crash.
        let mut child = load(&store, &old_children[0]).unwrap().unwrap();
        child.workers[0].council.as_mut().unwrap().score = Some(9.5);
        save(&store, &mut child).unwrap();
    }
    let scored_denial = control_state(&state, &sid, "recover").unwrap_err();
    assert!(scored_denial.contains("child_council_recovery_denied"), "{scored_denial}");
    {
        let store = state.store.lock().unwrap();
        let mut child = load(&store, &old_children[0]).unwrap().unwrap();
        child.workers[0].council.as_mut().unwrap().score = None;
        save(&store, &mut child).unwrap();
    }
    assert_eq!(control_state(&state, &sid, "recover").unwrap().status, "interrupted");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before,
        "recovery must not mutate or approve the interrupted root Council");
    let fresh_children = {
        let store = state.store.lock().unwrap();
        let mut stmt = store.db.prepare(
            "SELECT worker_id FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_child'"
        ).unwrap();
        let fresh = stmt.query_map([&sid], |row| row.get::<_, String>(0)).unwrap()
            .collect::<std::result::Result<Vec<_>, _>>().unwrap();
        assert_eq!(fresh.len(), 2);
        for id in &fresh {
            assert!(!old_children.contains(id));
            let team = load(&store, id).unwrap().unwrap();
            assert!(team.workers.is_empty() && team.status == "blocked");
        }
        for id in &old_children {
            assert_eq!(store.session(id).unwrap().status, "interrupted");
        }
        for id in &old_leaves {
            assert_eq!(store.session(id).unwrap().status, "interrupted");
            assert!(parent_of(&store, id).unwrap().is_none(),
                "revoked native leaf ownership must not survive crash recovery");
        }
        assert!(store.messages(&old_leaves[0], None).unwrap()
            .iter().any(|msg| msg.content.contains("Abandoned native provider")));
        fresh
    };
    let resumed = control_state(&state, &sid, "resume").unwrap();
    assert_eq!(resumed.council_since, original_cycle);
    assert_eq!(resumed.status, "running");
    // Simulate the host starting a fresh root session after explicit Resume;
    // this does not resurrect the detached old leaf identities.
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1",
            [&sid]).unwrap();
    }
    let (pending, _) = dispatch_state(
        &state, &sid, resumed.generation, "pandacode_finish_team",
        json!({"summary":"Admit fresh child leaves after native crash"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let views = child_council::inspect(&store, &root).unwrap();
    assert!(views.iter().any(|view| fresh_children.contains(&view.child_session_id)));
    for view in views {
        let team = load(&store, &view.child_session_id).unwrap().unwrap();
        assert!(team.workers.iter().all(|leaf| leaf.read_only
            && leaf.reviewer_binding.is_some()
            && !old_leaves.contains(&leaf.session_id)));
    }
}

#[test]
fn explicit_native_child_recovery_rejects_foreign_work_and_preserves_old_authority() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["tamper-security", "tamper-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["tamper-security", "tamper-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Reject a contaminated child", None, None).unwrap();
    let before = {
        let store = state.store.lock().unwrap();
        let old = child_council::inspect(&store, &started).unwrap()[0].child_session_id.clone();
        let mut root = load(&store, &sid).unwrap().unwrap();
        root.status = "paused".into();
        save(&store, &mut root).unwrap();
        store.db.execute("UPDATE sessions SET status='interrupted' WHERE id=?1", [&old]).unwrap();
        store.message(&old, "assistant", "Unrelated chat content").unwrap();
        (serde_json::to_value(&root).unwrap(), old)
    };
    let error = control_state(&state, &sid, "recover").unwrap_err();
    assert!(error.contains("child_council_recovery_denied"), "{error}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before.0);
    let store = state.store.lock().unwrap();
    let record: String = store.db.query_row(
        "SELECT worker_id FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_child' AND key=?2",
        rusqlite::params![sid, format!("native-council-child:{}:tamper-security", started.council_since)],
        |row| row.get(0),
    ).unwrap();
    assert_eq!(record, before.1);
}

#[test]
fn paused_nested_root_resume_denies_revoked_child_without_mutating_cycle() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["paused-security", "paused-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut council = on(9.0, 3, 0);
        council.nested_bot_reviewers = ["paused-security", "paused-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(council);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Review an immutable artifact", None, None,
    ).unwrap();
    let (child_id, previous_status, previous_worktree, before_root) = {
        let store = state.store.lock().unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let child_id = child_council::inspect(&store, &started).unwrap()[0]
            .child_session_id.clone();
        root.status = "paused".into();
        save(&store, &mut root).unwrap();
        let previous_status = store.session(&child_id).unwrap().status;
        let previous_worktree = store.session(&child_id).unwrap().worktree_path;
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1",
            [&child_id],
        ).unwrap();
        (child_id, previous_status, previous_worktree, serde_json::to_value(&root).unwrap())
    };
    let error = control_state(&state, &sid, "resume").unwrap_err();
    assert!(error.contains("child_council_revoked"), "{error}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root,
        "denied Resume must preserve the paused Council cycle and its grants");
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![child_id, previous_status],
        ).unwrap();
    }
    // A paused task must not elevate a child Architect to a full-access
    // chat or move its review checkout before issuing a new generation.
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET mode='full' WHERE id=?1", [&child_id]).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child_council_revoked"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET mode='plan', worktree_path='foreign-checkout' WHERE id=?1",
            [&child_id],
        ).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child_council_revoked"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET worktree_path=?2 WHERE id=?1",
            rusqlite::params![child_id, previous_worktree],
        ).unwrap();
    }
    // Paused Resume must not silently rebind a task-owned child to another
    // checkout branch, even when the directory path has not changed.
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET worktree_branch='foreign-child-branch' WHERE id=?1",
            [&child_id],
        ).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child_council_revoked"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    {
        let store = state.store.lock().unwrap();
        let parent_branch = store.session(&sid).unwrap().worktree_branch;
        store.db.execute(
            "UPDATE sessions SET worktree_branch=?2 WHERE id=?1",
            rusqlite::params![&child_id, &parent_branch],
        ).unwrap();
    }
    // An extra reservation in the *current* cycle must not create a
    // phantom child or silently extend the resumed review roster.
    let unexpected_key = format!("native-council-child:{}:unselected", started.council_since);
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,?2,'council_child','{}',?3)",
            rusqlite::params![&sid, &unexpected_key, &child_id],
        ).unwrap();
    }
    let error = control_state(&state, &sid, "resume").unwrap_err();
    assert!(error.contains("child_council_revoked"), "{error}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    {
        let store = state.store.lock().unwrap();
        assert_eq!(store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![&sid, &unexpected_key],
        ).unwrap(), 1);
    }
    // A paused root cannot silently adopt a changed persistent bot profile:
    // the task owns the original frozen coordinator identity and permissions.
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE bots SET name='spoofed-coordinator' WHERE id='paused-security'", [],
        ).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child_council_revoked"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root,
        "revoked frozen bot identity must not mutate the root cycle");
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE bots SET name='paused-security' WHERE id='paused-security'", [],
        ).unwrap();
    }
    // A duplicate claim hidden under an earlier cycle key does not affect the
    // current-cycle count, but it must still revoke Resume for this child ID.
    let historical_claim = format!("native-council-child:{}:duplicate", started.council_since.saturating_sub(1));
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,?2,'council_child','{}',?3)",
            rusqlite::params![&sid, &historical_claim, &child_id],
        ).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("claimed by multiple Council seats"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![&sid, &historical_claim],
        ).unwrap();
    }
    // A blocked task-owned child cannot acquire an unrelated native dispatch
    // request while the root is paused and then be silently resumed.
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'foreign-request','dispatch','{}','foreign-worker')",
            [&child_id],
        ).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("unexpected native requests"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key='foreign-request'",
            [&child_id],
        ).unwrap();
    }
    // The session row alone is insufficient: a terminal child team snapshot
    // cannot be promoted by the root Resume path.
    {
        let store = state.store.lock().unwrap();
        let mut child = load(&store, &child_id).unwrap().unwrap();
        child.status = "completed".into();
        save(&store, &mut child).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child lifecycle is no longer resumable"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_root);
    {
        let store = state.store.lock().unwrap();
        let mut child = load(&store, &child_id).unwrap().unwrap();
        child.status = "blocked".into();
        save(&store, &mut child).unwrap();
    }
    // A root's native session may complete independently while the saved
    // TeamSnapshot still says paused or interrupted. Neither Resume path may
    // resurrect the old task-owned child authority.
    let previous_native_status = {
        let store = state.store.lock().unwrap();
        let before = store.session(&sid).unwrap().status;
        store.db.execute(
            "UPDATE sessions SET status='completed' WHERE id=?1", [&sid],
        ).unwrap();
        before
    };
    for root_team_status in ["paused", "interrupted"] {
        {
            let store = state.store.lock().unwrap();
            let mut root = load(&store, &sid).unwrap().unwrap();
            root.status = root_team_status.into();
            save(&store, &mut root).unwrap();
        }
        let frozen = serde_json::to_value(saved(&state, &sid)).unwrap();
        let denied = control_state(&state, &sid, "resume").unwrap_err();
        assert!(denied.contains("completed native root session"), "{denied}");
        assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), frozen,
            "a completed native root must not resurrect its child cycle");
    }
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&sid, previous_native_status],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        root.status = "paused".into();
        save(&store, &mut root).unwrap();
    }
    // A human-accepted root cycle is terminal review authority even before
    // its native session becomes completed. Both Resume variants must reject
    // it without replacing or reactivating any task-owned child grants.
    for root_team_status in ["paused", "interrupted"] {
        {
            let store = state.store.lock().unwrap();
            let mut root = load(&store, &sid).unwrap().unwrap();
            root.status = root_team_status.into();
            root.council_accepted = Some(root.council_since);
            save(&store, &mut root).unwrap();
        }
        let frozen = serde_json::to_value(saved(&state, &sid)).unwrap();
        let denied = control_state(&state, &sid, "resume").unwrap_err();
        assert!(denied.contains("user-accepted root Council"), "{denied}");
        assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), frozen,
            "accepted root Resume must not mutate the Council cycle");
    }
    {
        let store = state.store.lock().unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        root.status = "paused".into();
        root.council_accepted = None;
        save(&store, &mut root).unwrap();
    }
    // A genuine pause with intact child reservations remains resumable.
    assert_eq!(control_state(&state, &sid, "resume").unwrap().status, "running");
}

#[test]
fn paused_nested_root_resume_rejects_revoked_native_leaf_grant_before_state_change() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["grant-security", "grant-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["grant-security", "grant-architecture"]
            .iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Verify paused native leaf grant revocation", None, None,
    ).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Start native leaf reviews"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (before, original_worktree) = {
        let store = state.store.lock().unwrap();
        let original_worktree = store.session(&launch.sid).unwrap().worktree_path;
        let mut root = load(&store, &sid).unwrap().unwrap();
        root.status = "paused".into();
        save(&store, &mut root).unwrap();
        (serde_json::to_value(root).unwrap(), original_worktree)
    };
    // A native provider may finish after root Pause while the child still has
    // an unfinished reviewer snapshot. Resume must not revive that native run.
    let original_native_status = {
        let store = state.store.lock().unwrap();
        let previous = store.session(&launch.sid).unwrap().status;
        store.db.execute(
            "UPDATE sessions SET status='completed' WHERE id=?1", [&launch.sid],
        ).unwrap();
        previous
    };
    let completed_denial = control_state(&state, &sid, "resume").unwrap_err();
    assert!(completed_denial.contains("native leaf completed"), "{completed_denial}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before,
        "a completed native leaf must not change the frozen root on Resume");
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&launch.sid, original_native_status],
        ).unwrap();
    }
    // An absent native ownership row is invisible to a descendant-only scan.
    // Resume must deny this without changing the paused root or its cycle.
    let (leaf_parent, leaf_worker): (String, String) = {
        let store = state.store.lock().unwrap();
        store.db.query_row(
            "SELECT parent_session_id,worker_id FROM architect_workers WHERE session_id=?1",
            [&launch.sid], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap()
    };
    {
        let store = state.store.lock().unwrap();
        assert_eq!(store.db.execute(
            "DELETE FROM architect_workers WHERE parent_session_id=?1 AND session_id=?2",
            rusqlite::params![&leaf_parent, &launch.sid],
        ).unwrap(), 1);
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child leaf ownership roster changed"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before,
        "missing native ownership must not mutate the paused root");
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,?2,?3)",
            rusqlite::params![&leaf_parent, &leaf_worker, &launch.sid],
        ).unwrap();
    }
    // Native leaf scope is revalidated before Resume can change root state.
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET mode='full' WHERE id=?1", [&launch.sid]).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child_council_revoked"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before);
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET mode='plan', worktree_path='foreign-checkout' WHERE id=?1",
            [&launch.sid],
        ).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child_council_revoked"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before);
    {
        let store = state.store.lock().unwrap();
        store.db.execute(
            "UPDATE sessions SET worktree_path=?2 WHERE id=?1",
            rusqlite::params![&launch.sid, original_worktree],
        ).unwrap();
        store.db.execute(
            "UPDATE sessions SET worktree_branch='foreign-leaf-branch' WHERE id=?1",
            [&launch.sid],
        ).unwrap();
    }
    let denied = control_state(&state, &sid, "resume").unwrap_err();
    assert!(denied.contains("child_council_revoked"), "{denied}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before);
    {
        let store = state.store.lock().unwrap();
        let coordinator_branch = store.session(&launch.admission.parent).unwrap().worktree_branch;
        store.db.execute(
            "UPDATE sessions SET worktree_branch=?2 WHERE id=?1",
            rusqlite::params![&launch.sid, &coordinator_branch],
        ).unwrap();
        let child = load(&store, &launch.admission.parent).unwrap().unwrap();
        let reviewer = child.workers.iter()
            .find(|worker| worker.session_id == launch.sid).unwrap();
        assert_eq!(store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1
             AND kind='reviewer_authority' AND worker_id=?2",
            rusqlite::params![launch.admission.parent, reviewer.id],
        ).unwrap(), 1, "the test must revoke a real native reviewer grant");
    }
    let error = control_state(&state, &sid, "resume").unwrap_err();
    assert!(error.contains("child_council_revoked"), "{error}");
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before,
        "denied Resume must not mutate or resurrect the frozen root cycle");
}

#[test]
fn interrupted_root_preflight_rejects_extra_native_child_reservations() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for id in ["roster-security", "roster-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![id, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["roster-security", "roster-architecture"]
            .into_iter().map(|id| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: id.into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Verify the restart child roster", None, None,
    ).unwrap();
    // Model the root's persisted state after an interrupted native task.
    // Restart preflight is invoked before the old cycle is allowed to resume.
    {
        let store = state.store.lock().unwrap();
        let mut interrupted = load(&store, &sid).unwrap().unwrap();
        interrupted.status = "interrupted".into();
        save(&store, &mut interrupted).unwrap();
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1", [&sid],
        ).unwrap();
    }
    let interrupted = saved(&state, &sid);
    assert_eq!(interrupted.council_since, started.council_since);
    let before = serde_json::to_value(&interrupted).unwrap();
    {
        let store = state.store.lock().unwrap();
        // A policy edit that removes every nested reviewer (or turns Council
        // off) must not make persisted current-cycle child reservations vanish
        // from the native Resume preflight, for either interruption state.
        for status in ["interrupted", "paused"] {
            let mut tampered = interrupted.clone();
            tampered.status = status.into();
            tampered.config.council.as_mut().unwrap().nested_bot_reviewers.clear();
            for policy in [tampered.config.council.clone(), None] {
                tampered.config.council = policy;
                let error = if status == "interrupted" {
                    child_council::require_resumable_child_cycles(&store, &tampered)
                } else {
                    child_council::require_unrevoked_child_sessions_on_resume(&store, &tampered)
                }.unwrap_err();
                assert!(error.contains("child reservation roster changed"), "{error}");
            }
        }
        child_council::require_resumable_child_cycles(&store, &interrupted).unwrap();
        let genuine_key = format!(
            "native-council-child:{}:roster-security", interrupted.council_since
        );
        // A crashed root must not Resume while an unrelated child coordinator
        // still has a live native process, even if its TeamSnapshot is blocked.
        let security_child: String = store.db.query_row(
            "SELECT worker_id FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_child' AND key=?2",
            rusqlite::params![&sid, &genuine_key], |row| row.get(0),
        ).unwrap();
        for active_status in ["running", "waiting"] {
            store.db.execute(
                "UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&security_child, active_status],
            ).unwrap();
            let denied = child_council::require_resumable_child_cycles(
                &store, &interrupted,
            ).unwrap_err();
            assert!(denied.contains("child coordinator native session remains active"), "{denied}");
            store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1",
                [&security_child]).unwrap();
        }
        child_council::require_resumable_child_cycles(&store, &interrupted).unwrap();
        let extra_key = format!(
            "native-council-child:{}:unselected-bot", interrupted.council_since
        );
        // Copy valid-looking JSON under a different, unowned native session.
        // Per-choice inspection still finds both real reservations, but
        // the cycle now has an unauthorized third child record.
        assert_eq!(store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             SELECT parent_session_id,?2,kind,content,'foreign-child-session'
             FROM architect_requests
             WHERE parent_session_id=?1 AND key=?3 AND kind='council_child'",
            rusqlite::params![sid, extra_key, genuine_key],
        ).unwrap(), 1);
        let denied = child_council::require_resumable_child_cycles(
            &store, &interrupted,
        ).unwrap_err();
        assert!(denied.contains("child reservation roster changed"), "{denied}");
        assert_eq!(store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, extra_key],
        ).unwrap(), 1);
        child_council::require_resumable_child_cycles(&store, &interrupted).unwrap();
    }
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before,
        "denied preflight must not alter the native root Council");
}

#[test]
fn physical_sqlite_restart_recovers_multiple_unscored_child_reservations() {
    physical_sqlite_restart_recovers_multiple_child_reservations(false);
}

#[test]
fn physical_sqlite_restart_retires_a_scored_leaf_without_reusing_its_report() {
    physical_sqlite_restart_recovers_multiple_child_reservations(true);
}

fn physical_sqlite_restart_recovers_multiple_child_reservations(score_one_leaf: bool) {
    // Use an actual file-backed database; in-memory interruption simulations
    // do not exercise Store::open recovery of both sessions and Architect teams.
    let directory = std::env::temp_dir().join(format!(
        "pandacode-nested-council-recover-{}", uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("state.sqlite");
    let (sid, launch, sibling_launch, request) = {
        let store = Store::open(&path).unwrap();
        let project = store.add_project(&directory).unwrap();
        let session = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        for bot in ["restart-security", "restart-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project.id, storage::now()],
            ).unwrap();
        }
        let mut council = on(9.0, 3, 0);
        council.nested_bot_reviewers = ["restart-security", "restart-architecture"]
            .iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        council.validate().unwrap();
        let mut team_config = config();
        team_config.council = Some(council);
        let mut root = new_team(session.id.clone(), team_config);
        save(&store, &mut root).unwrap();
        let state = AppState {
            store: Arc::new(std::sync::Mutex::new(store)),
            agents: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            terminals: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            shutdown: std::sync::atomic::AtomicU8::new(0),
        };
        let (started, _) = start_state(
            &state, &session.id, "Review the frozen artifact", None, None,
        ).unwrap();
        let request = {
            let store = state.store.lock().unwrap();
            council_requests::admit_native_task(
                &store, &session.id, &project.id, "restart-native-task", &"f".repeat(64),
            ).unwrap()
        };
        let (result, _) = dispatch_state(
            &state, &session.id, started.generation, "pandacode_finish_team",
            json!({"summary":"Begin real nested review"}),
            &std::sync::atomic::AtomicBool::new(false),
        ).unwrap();
        assert_eq!(result["completed"], false);
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        // Start a reviewer in the second child as well, so reopening SQLite
        // must revoke both independently owned child sessions and callbacks.
        let sibling_launch = (0..3)
            .filter_map(|_| next_action_state(&state, &mut |_| {}).unwrap())
            .find(|candidate| candidate.admission.parent != launch.admission.parent)
            .expect("the second native child must have an independently launched reviewer");
        if score_one_leaf {
            {
                let store = state.store.lock().unwrap();
                store.message(&launch.sid, "assistant", "Independent review.\nCouncil score: 9.5/10").unwrap();
                store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1", [&launch.sid]).unwrap();
            }
            completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
            let store = state.store.lock().unwrap();
            let child = load(&store, &launch.admission.parent).unwrap().unwrap();
            let leaf = child.workers.iter().find(|leaf| leaf.session_id == launch.sid).unwrap();
            assert_eq!(leaf.status, "completed");
            assert_eq!(leaf.council.as_ref().unwrap().score, Some(9.5));
            assert!(leaf.result_revision > 0);
        }
        {
            let store = state.store.lock().unwrap();
            assert_eq!(
                parent_of(&store, &launch.admission.parent).unwrap().as_deref(),
                Some(session.id.as_str())
            );
            if !score_one_leaf {
                child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
            }
            child_council::authorize_leaf(&store, &sibling_launch.sid, &sibling_launch.admission).unwrap();
            assert_ne!(launch.admission.parent, sibling_launch.admission.parent);
            // Keep one coordinator idle and mark the other interrupted
            // by the actual restart. Every started leaf has native work.
            store.db.execute("UPDATE sessions SET status='running' WHERE id=?1",
                [&session.id]).unwrap();
            store.db.execute("UPDATE sessions SET status='running' WHERE id=?1",
                [&sibling_launch.admission.parent]).unwrap();
            for child_id in [&launch.admission.parent, &sibling_launch.admission.parent] {
                let child = load(&store, child_id).unwrap().unwrap();
                for leaf in &child.workers {
                    if leaf.council.as_ref().unwrap().started_at > 0
                        && leaf.status != "completed"
                    {
                        store.db.execute("UPDATE sessions SET status='running' WHERE id=?1",
                            [&leaf.session_id]).unwrap();
                    }
                }
            }
        }
        (session.id, launch, sibling_launch, request)
    };
    let reopened = Store::open(&path).unwrap();
    let root = load(&reopened, &sid).unwrap().unwrap();
    assert_eq!(root.status, "interrupted");
    let before_root = serde_json::to_value(&root).unwrap();
    let old_children = [&launch.admission.parent, &sibling_launch.admission.parent];
    let old_teams = old_children.iter().map(|id|
        load(&reopened, id).unwrap().unwrap()).collect::<Vec<_>>();
    let old_leaves = old_teams.iter().flat_map(|team|
        team.workers.iter().map(|leaf| leaf.session_id.clone())).collect::<Vec<_>>();
    assert!(old_teams.iter().all(|team| team.status == "interrupted"));
    // A stale sealed receipt, even with a foreign worker ID, must not
    // survive replacement or allow a partially scored wave to settle.
    let sealed_key = format!("native-council-child-receipt:{}:restart-security", root.council_since);
    reopened.db.execute(
        "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
         VALUES(?1,?2,'council_child_receipt','{}',?3)",
        rusqlite::params![&sid, &sealed_key, &launch.admission.parent],
    ).unwrap();
    let sealed_denial = child_council::recover_interrupted_children(&reopened, &root).unwrap_err();
    assert!(sealed_denial.contains("sealed child evidence"), "{sealed_denial}");
    assert_eq!(serde_json::to_value(load(&reopened, &sid).unwrap().unwrap()).unwrap(), before_root);
    reopened.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![&sid, &sealed_key],
    ).unwrap();
    // Unexpected reservations must be rejected before any fresh grants are
    // issued, even when the occupied key has a different request kind.
    let unexpected_key = format!("native-council-child:{}:not-selected", root.council_since);
    for kind in ["council_child", "dispatch"] {
        reopened.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,?2,?3,'{}',?4)",
            rusqlite::params![&sid, &unexpected_key, kind, &launch.admission.parent],
        ).unwrap();
        let denied = child_council::recover_interrupted_children(&reopened, &root).unwrap_err();
        assert!(denied.contains("native child reservation roster changed"), "{denied}");
        reopened.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![&sid, &unexpected_key],
        ).unwrap();
    }
    // A coordinator that is active independently of the interrupted snapshot
    // must not be skipped while its sibling receives replacement grants.
    for status in ["running", "waiting"] {
        reopened.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&sibling_launch.admission.parent, status],
        ).unwrap();
        let denied = child_council::recover_interrupted_children(&reopened, &root).unwrap_err();
        assert!(denied.contains("child coordinator native session remains active"), "{denied}");
        assert_eq!(serde_json::to_value(load(&reopened, &sid).unwrap().unwrap()).unwrap(), before_root);
        for id in old_children {
            assert_eq!(reopened.db.query_row(
                "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
                rusqlite::params![&sid, id], |row| row.get::<_, i64>(0),
            ).unwrap(), 1);
        }
        for id in &old_leaves {
            assert!(parent_of(&reopened, id).unwrap().is_some());
        }
    }
    reopened.db.execute(
        "UPDATE sessions SET status='interrupted' WHERE id=?1",
        [&sibling_launch.admission.parent],
    ).unwrap();
    // Store::open does not distinguish a user-stopped coordinator by status
    // alone. Its native restart and stop markers must independently prove
    // authority before replacing either sibling, even with valid leaf grants.
    let coordinator = &sibling_launch.admission.parent;
    assert_eq!(reopened.session(coordinator).unwrap().status, "interrupted");
    assert_eq!(reopened.db.query_row(
        "SELECT restart_interrupted FROM sessions WHERE id=?1",
        [coordinator], |row| row.get::<_, i64>(0),
    ).unwrap(), 1);
    for (stop, expected) in [(1, "independently paused or stopped"),
        (0, "coordinator has no confirmed physical restart")] {
        reopened.db.execute(
            "UPDATE sessions SET restart_interrupted=0,stop_requested=?2 WHERE id=?1",
            rusqlite::params![coordinator, stop],
        ).unwrap();
        let denied = child_council::recover_interrupted_children(&reopened, &root).unwrap_err();
        assert!(denied.contains(expected), "{denied}");
        assert_eq!(serde_json::to_value(load(&reopened, &sid).unwrap().unwrap()).unwrap(), before_root);
        for id in old_children {
            assert_eq!(reopened.db.query_row(
                "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
                rusqlite::params![&sid, id], |row| row.get::<_, i64>(0),
            ).unwrap(), 1);
        }
        for id in &old_leaves {
            assert!(parent_of(&reopened, id).unwrap().is_some(),
                "denied sibling recovery must not detach any original grant");
        }
    }
    reopened.db.execute(
        "UPDATE sessions SET restart_interrupted=1,stop_requested=0 WHERE id=?1",
        [coordinator],
    ).unwrap();
    // A user-stopped native leaf is not proof of restart revocation.
    // The transaction must roll back all replacements.
    reopened.db.execute("UPDATE sessions SET restart_interrupted=0 WHERE id=?1",
        [&sibling_launch.sid]).unwrap();
    let denied = child_council::recover_interrupted_children(&reopened, &root).unwrap_err();
    assert!(denied.contains("no confirmed physical restart"), "{denied}");
    for id in old_children {
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
            rusqlite::params![&sid, id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
    }
    reopened.db.execute("UPDATE sessions SET restart_interrupted=1 WHERE id=?1",
        [&sibling_launch.sid]).unwrap();
    assert_eq!(child_council::recover_interrupted_children(&reopened, &root).unwrap(), 2);
    assert_eq!(serde_json::to_value(load(&reopened, &sid).unwrap().unwrap()).unwrap(),
        before_root);
    for (id, old_team) in old_children.iter().zip(&old_teams) {
        assert_eq!(serde_json::to_value(load(&reopened, id).unwrap().unwrap()).unwrap(),
            serde_json::to_value(old_team).unwrap());
    }
    for id in &old_leaves {
        assert!(parent_of(&reopened, id).unwrap().is_none());
    }
    if score_one_leaf {
        let historical = load(&reopened, &launch.admission.parent).unwrap().unwrap();
        let leaf = historical.workers.iter().find(|leaf| leaf.session_id == launch.sid).unwrap();
        assert_eq!(leaf.status, "completed");
        assert_eq!(leaf.council.as_ref().unwrap().score, Some(9.5));
        assert_eq!(reopened.session(&launch.sid).unwrap().status, "idle");
    }
    let state = AppState {
        store: Arc::new(std::sync::Mutex::new(reopened)),
        agents: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        terminals: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        shutdown: std::sync::atomic::AtomicU8::new(0),
    };
    let resumed = control_state(&state, &sid, "resume").unwrap();
    assert_eq!(resumed.council_since, root.council_since);
    {
        let store = state.store.lock().unwrap();
        store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1", [&sid]).unwrap();
    }
    let (pending, _) = dispatch_state(
        &state, &sid, resumed.generation, "pandacode_finish_team",
        json!({"summary":"Admit new independent reviewers after restart"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let fresh = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    assert!(!old_leaves.contains(&fresh.sid));
    let before_callbacks = serde_json::to_value(saved(&state, &sid)).unwrap();
    for old in [&launch, &sibling_launch] {
        completed_state(&state, &old.sid, Some(&old.admission), true, false, &mut |_| {});
    }
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(), before_callbacks);
    {
        let store = state.store.lock().unwrap();
        child_council::authorize_leaf(&store, &fresh.sid, &fresh.admission).unwrap();
        let inspected = council_inspection_state(&store, &sid).unwrap().unwrap();
        let fresh_attempts = inspected.reserved_children.iter()
            .map(|child| child.leaf_attempts.len()).sum::<usize>();
        assert!(fresh_attempts > 0);
        assert!(!old_leaves.is_empty());
        assert_eq!(inspected.usage.unique_attempts, 0);
        let composed = inspected.composed_usage.as_ref().unwrap();
        assert_eq!(composed.unique_attempts, old_leaves.len() + fresh_attempts,
            "recovering children must not erase already admitted reviewer usage");
        assert_eq!(inspected.retired_child_attempts, Some(old_leaves.len()),
            "retired attempts must remain distinguishable from current reservations");
        assert_eq!(composed.unique_attempts - inspected.retired_child_attempts.unwrap(),
            fresh_attempts);
        assert_eq!(inspected.composed_usage_by_round_source.iter()
            .map(|group| group.usage.unique_attempts).sum::<usize>(), composed.unique_attempts);
        assert!(inspected.composed_usage_by_round_source.iter()
            .all(|group| group.reviewer_source == "nested_child"));
        assert!(composed.token_count.is_none() && composed.cost_amount.is_none());
        assert!(inspected.reserved_children.iter()
            .all(|child| !old_children.iter().any(|id| id.as_str() == child.child_session_id.as_str())));
        assert!(!inspected.verified_pass);
        assert!(inspected.reserved_children.iter().all(|child|
            child.verified_child_receipt.is_none() && child.authenticated_parent_seat.is_none()));
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1
             AND kind IN ('council_child_receipt','council_parent_seat')",
            [&sid], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
    }
    // The original task request survives the physical restart, but cannot
    // settle until all four independently admitted replacement leaves finish.
    let mut first = Some(fresh);
    let mut new_leaves = std::collections::HashSet::new();
    for index in 0..4 {
        let current = first.take().unwrap_or_else(||
            next_action_state(&state, &mut |_| {}).unwrap().unwrap());
        assert!(!old_leaves.contains(&current.sid));
        assert!(new_leaves.insert(current.sid.clone()));
        {
            let store = state.store.lock().unwrap();
            assert!(council_requests::record_native_terminal(
                &store, &sid, &request.project_id, &request.assignment_key,
                &request.artifact_sha256, &request.request_id,
            ).is_err(), "unfinished replacement wave cannot settle the original task");
            child_council::authorize_leaf(&store, &current.sid, &current.admission).unwrap();
            store.message(&current.sid, "assistant",
                "Independent replacement review.\nCouncil score: 9.6/10").unwrap();
            store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1",
                [&current.sid]).unwrap();
        }
        completed_state(&state, &current.sid, Some(&current.admission), true, false, &mut |_| {});
        if index < 3 {
            let store = state.store.lock().unwrap();
            let root = load(&store, &sid).unwrap().unwrap();
            assert!(!verified_council_pass(&store, &root));
        }
    }
    let (settled, _) = dispatch_state(&state, &sid, resumed.generation,
        "pandacode_finish_team", json!({"summary":"All replacement reviewers completed"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(settled["completed"], true);
    let terminal = {
        let store = state.store.lock().unwrap();
        let terminal = council_requests::record_native_terminal(
            &store, &sid, &request.project_id, &request.assignment_key,
            &request.artifact_sha256, &request.request_id,
        ).unwrap();
        assert_eq!(terminal.outcome, "passed");
        terminal
    };
    for old in [&launch, &sibling_launch] {
        completed_state(&state, &old.sid, Some(&old.admission), true, false, &mut |_| {});
    }
    {
        let store = state.store.lock().unwrap();
        assert_eq!(council_requests::record_native_terminal(
            &store, &sid, &request.project_id, &request.assignment_key,
            &request.artifact_sha256, &request.request_id,
        ).unwrap(), terminal, "late retired callbacks cannot mint a second terminal receipt");
        assert_eq!(council_requests::read_native_terminal(
            &store, &sid, &request.project_id, &request.assignment_key,
            &request.artifact_sha256, &request.request_id,
        ).unwrap(), terminal);
    }
    drop(state);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn physical_sqlite_restart_revokes_nested_callbacks_and_denies_false_root_resume() {
    assert_physical_sqlite_restart_fresh_cycle(false);
}

#[test]
fn physical_sqlite_restart_during_forced_s2_requires_fresh_cycle_and_terminal_receipt() {
    assert_physical_sqlite_restart_fresh_cycle(true);
}

fn assert_physical_sqlite_restart_fresh_cycle(force_s2: bool) {
    // Use an actual file-backed database; in-memory interruption simulations
    // do not exercise Store::open recovery of both sessions and Architect teams.
    let directory = std::env::temp_dir().join(format!(
        "pandacode-nested-council-restart-{}", uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("state.sqlite");
    let (sid, launch, sibling_launch, old_request) = {
        let store = Store::open(&path).unwrap();
        let project = store.add_project(&directory).unwrap();
        let session = store.create_session(&project.id, "claude", "default", "ask").unwrap();
        for bot in ["restart-security", "restart-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project.id, storage::now()],
            ).unwrap();
        }
        let mut council = on(9.0, 3, 0);
        council.nested_bot_reviewers = ["restart-security", "restart-architecture"]
            .iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        if force_s2 {
            council.strategy = council::CouncilExecutionStrategy::Escalated;
            council.force_escalation = true;
        }
        council.validate().unwrap();
        let mut team_config = config();
        team_config.council = Some(council);
        let mut root = new_team(session.id.clone(), team_config);
        save(&store, &mut root).unwrap();
        let state = AppState {
            store: Arc::new(std::sync::Mutex::new(store)),
            agents: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            terminals: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            shutdown: std::sync::atomic::AtomicU8::new(0),
        };
        let (started, _) = start_state(
            &state, &session.id, "Review the frozen artifact", None, None,
        ).unwrap();
        let old_request = if force_s2 {
            let store = state.store.lock().unwrap();
            Some(council_requests::admit_native_task(
                &store, &session.id, &project.id, "interrupted-s2-task", &"f".repeat(64),
            ).unwrap())
        } else { None };
        let (result, _) = dispatch_state(
            &state, &session.id, started.generation, "pandacode_finish_team",
            json!({"summary":"Begin real nested review"}),
            &std::sync::atomic::AtomicBool::new(false),
        ).unwrap();
        assert_eq!(result["completed"], false);
        if force_s2 {
            for _ in 0..4 {
                let first = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
                {
                    let store = state.store.lock().unwrap();
                    child_council::authorize_leaf(&store, &first.sid, &first.admission).unwrap();
                    store.message(&first.sid, "assistant",
                        "Independent first-wave evidence.\nCouncil score: 9.6/10").unwrap();
                    store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1", [&first.sid]).unwrap();
                }
                completed_state(&state, &first.sid, Some(&first.admission), true, false, &mut |_| {});
            }
            let (pending, _) = dispatch_state(&state, &session.id, started.generation,
                "pandacode_finish_team", json!({"summary":"Begin second wave"}),
                &std::sync::atomic::AtomicBool::new(false)).unwrap();
            assert_eq!(pending["completed"], false);
            let store = state.store.lock().unwrap();
            let root = load(&store, &session.id).unwrap().unwrap();
            let children = child_council::inspect(&store, &root).unwrap();
            assert_eq!(children.len(), 2);
            assert!(children.iter().all(|child| child.verified_child_receipt.is_some()
                && child.verified_escalation_receipt.is_none()));
            assert!(!verified_council_pass(&store, &root));
        }
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        // Start a reviewer in the second child as well, so reopening SQLite
        // must revoke both independently owned child sessions and callbacks.
        let sibling_launch = (0..3)
            .filter_map(|_| next_action_state(&state, &mut |_| {}).unwrap())
            .find(|candidate| candidate.admission.parent != launch.admission.parent)
            .expect("the second native child must have an independently launched reviewer");
        {
            let store = state.store.lock().unwrap();
            assert_eq!(
                parent_of(&store, &launch.admission.parent).unwrap().as_deref(),
                Some(session.id.as_str())
            );
            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
            child_council::authorize_leaf(&store, &sibling_launch.sid, &sibling_launch.admission).unwrap();
            assert_ne!(launch.admission.parent, sibling_launch.admission.parent);
            // Represent a crash with both child coordinators and their
            // independent native reviewers still active.
            for id in [&session.id, &launch.admission.parent, &launch.sid,
                &sibling_launch.admission.parent, &sibling_launch.sid] {
                store.db.execute(
                    "UPDATE sessions SET status='running' WHERE id=?1", [id],
                ).unwrap();
            }
        }
        (session.id, launch, sibling_launch, old_request)
    };
    let reopened = Store::open(&path).unwrap();
    let root = load(&reopened, &sid).unwrap().unwrap();
    let child = load(&reopened, &launch.admission.parent).unwrap().unwrap();
    let sibling_child = load(&reopened, &sibling_launch.admission.parent).unwrap().unwrap();
    assert_eq!(root.status, "interrupted");
    assert_eq!(child.status, "interrupted");
    assert_eq!(sibling_child.status, "interrupted");
    if force_s2 {
        let denied = child_council::recover_interrupted_children(&reopened, &root).unwrap_err();
        assert!(denied.contains("sealed child evidence"), "{denied}");
        for (team, old_launch) in [(&child, &launch), (&sibling_child, &sibling_launch)] {
            assert_eq!(team.workers.iter().find(|leaf| leaf.session_id == old_launch.sid)
                .unwrap().council.as_ref().unwrap().round, 2);
        }
    }
    for id in [&sid, &launch.admission.parent, &launch.sid,
        &sibling_launch.admission.parent, &sibling_launch.sid] {
        assert_eq!(reopened.session(id).unwrap().status, "interrupted");
    }
    for old_launch in [&launch, &sibling_launch] {
        assert!(child_council::authorize_leaf(
            &reopened, &old_launch.sid, &old_launch.admission
        ).unwrap_err().contains("child_council_revoked"));
    }
    let denied_launch = child_council::next_leaf_launch(
        &reopened, &std::collections::HashMap::new(), &root,
    ).err().expect("interrupted root must not dispatch a child leaf");
    assert!(denied_launch.contains("child_council_revoked"), "{denied_launch}");
    let before_root = serde_json::to_value(&root).unwrap();
    let before_child = serde_json::to_value(&child).unwrap();
    let before_sibling = serde_json::to_value(&sibling_child).unwrap();
    let state = AppState {
        store: Arc::new(std::sync::Mutex::new(reopened)),
        agents: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        terminals: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        shutdown: std::sync::atomic::AtomicU8::new(0),
    };
    let error = control_state(&state, &sid, "resume").unwrap_err();
    assert!(error.contains("child_council_revoked"), "{error}");
    for old_launch in [&launch, &sibling_launch] {
        completed_state(
            &state, &old_launch.sid, Some(&old_launch.admission), true, false, &mut |_| {},
        );
    }
    {
        let store = state.store.lock().unwrap();
        assert_eq!(
            serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(),
            before_root, "unsafe resume must not change the original root cycle"
        );
        assert_eq!(
            serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap(),
            before_child, "replayed callback must not mutate a restarted child"
        );
        assert_eq!(
            serde_json::to_value(load(&store, &sibling_launch.admission.parent).unwrap().unwrap()).unwrap(),
            before_sibling, "a second interrupted child cannot accept a late callback"
        );
    }
    // An empty process registry after reopening SQLite is insufficient:
    // each independently active native session must block a fresh objective.
    for id in [&sid, &launch.admission.parent, &launch.sid,
        &sibling_launch.admission.parent, &sibling_launch.sid] {
        for status in ["running", "waiting"] {
            {
                let store = state.store.lock().unwrap();
                store.db.execute(
                    "UPDATE sessions SET status=?2 WHERE id=?1",
                    rusqlite::params![id, status],
                ).unwrap();
            }
            let denied = start_state(
                &state, &sid, "Must not overtake a live native session", None, None,
            ).unwrap_err();
            assert!(denied.contains("native hierarchy still has active sessions"), "{denied}");
            let store = state.store.lock().unwrap();
            assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(),
                before_root);
            assert_eq!(serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap(),
                before_child);
            assert_eq!(serde_json::to_value(load(&store, &sibling_launch.admission.parent).unwrap().unwrap()).unwrap(),
                before_sibling);
            store.db.execute(
                "UPDATE sessions SET status='interrupted' WHERE id=?1", [id],
            ).unwrap();
        }
    }
    // A resting snapshot is not proof of provider quiescence, even outside
    // the interrupted path. Removing the nested source must not bypass the
    // historical child ownership check either.
    for resting_status in ["paused", "failed", "stopped", "completed"] {
        for council_removed in [false, true] {
            let mut resting = root.clone();
            resting.status = resting_status.into();
            if council_removed {
                resting.config.council = None;
            }
            let resting_json = serde_json::to_value(&resting).unwrap();
            {
                let store = state.store.lock().unwrap();
                store.db.execute(
                    "UPDATE architect_teams SET content=?2 WHERE session_id=?1",
                    rusqlite::params![&sid, resting_json.to_string()],
                ).unwrap();
                store.db.execute(
                    "UPDATE sessions SET status='waiting' WHERE id=?1",
                    [&sibling_launch.sid],
                ).unwrap();
            }
            let denied = start_state(
                &state, &sid, "Must not overtake a historical native reviewer", None, None,
            ).unwrap_err();
            assert!(denied.contains("native hierarchy still has active sessions"), "{denied}");
            let store = state.store.lock().unwrap();
            assert_eq!(
                serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(),
                resting_json, "denied objective must preserve the resting root"
            );
            assert_eq!(
                serde_json::to_value(load(&store, &sibling_launch.admission.parent).unwrap().unwrap()).unwrap(),
                before_sibling, "denied objective must preserve the native sibling"
            );
            store.db.execute(
                "UPDATE sessions SET status='interrupted' WHERE id=?1",
                [&sibling_launch.sid],
            ).unwrap();
            store.db.execute(
                "UPDATE architect_teams SET content=?2 WHERE session_id=?1",
                rusqlite::params![&sid, before_root.to_string()],
            ).unwrap();
        }
    }
    // A new user objective is not a Resume: restart recovery must allocate
    // fresh child sessions and never reactivate interrupted reviewer grants.
    let (fresh, _) = start_state(
        &state, &sid, "Review a new artifact after restart", None, None,
    ).unwrap();
    assert_eq!(fresh.status, "running");
    assert!(fresh.council_since > root.council_since);
    {
        let store = state.store.lock().unwrap();
        for bot in ["restart-security", "restart-architecture"] {
            let key = format!("native-council-child:{}:{bot}", fresh.council_since);
            let child_session: String = store.db.query_row(
                "SELECT worker_id FROM architect_requests
                 WHERE parent_session_id=?1 AND kind='council_child' AND key=?2",
                rusqlite::params![sid, key], |row| row.get(0),
            ).unwrap();
            assert_ne!(child_session, launch.admission.parent);
            assert_ne!(child_session, sibling_launch.admission.parent);
            let new_child = load(&store, &child_session).unwrap().unwrap();
            assert_eq!(new_child.status, "blocked");
            assert!(new_child.workers.is_empty());
            assert_eq!(store.session(&child_session).unwrap().mode, "plan");
        }
        assert_eq!(
            serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap(),
            before_child, "a fresh task cannot revive a previous child"
        );
        assert_eq!(
            serde_json::to_value(load(&store, &sibling_launch.admission.parent).unwrap().unwrap()).unwrap(),
            before_sibling, "a fresh cycle cannot revive a sibling's interrupted child"
        );
        assert!(child_council::authorize_leaf(
            &store, &launch.sid, &launch.admission,
        ).is_err(), "a revoked leaf must not enter a fresh Council cycle");
        assert!(child_council::authorize_leaf(
            &store, &sibling_launch.sid, &sibling_launch.admission,
        ).is_err(), "a second child's revoked reviewer cannot enter a fresh Council cycle");
    }
    // Fresh child admissions must remain isolated from both old providers.
    // A delayed callback arriving after a new root cycle starts is not a
    // completion for any fresh leaf, even if its former child owner remains
    // in the durable native ownership history.
    // Reserving a new Architect objective does not start its native provider.
    // After Store::open the root session remains interrupted until a fresh
    // provider run is admitted. Verify that a TeamSnapshot alone cannot grant
    // fresh child review authority, then model that real native admission.
    {
        let store = state.store.lock().unwrap();
        assert_eq!(store.session(&sid).unwrap().status, "interrupted");
        let fresh_root = load(&store, &sid).unwrap().unwrap();
        // A historical child reservation must not exempt its coordinator
        // from the active-native-worker Resume preflight of the new cycle.
        for old in [&launch.admission.parent, &sibling_launch.admission.parent] {
            let historical_claims: i64 = store.db.query_row(
                "SELECT COUNT(*) FROM architect_requests
                 WHERE parent_session_id=?1 AND kind='council_child' AND worker_id=?2",
                rusqlite::params![&sid, old], |row| row.get(0),
            ).unwrap();
            assert_eq!(historical_claims, 1);
            for status in ["running", "waiting"] {
                store.db.execute(
                    "UPDATE sessions SET status=?2 WHERE id=?1",
                    rusqlite::params![old, status],
                ).unwrap();
                let denied = child_council::require_resumable_child_cycles(
                    &store, &fresh_root,
                ).unwrap_err();
                assert!(denied.contains("untracked native root worker session remains active"),
                    "{denied}");
                store.db.execute(
                    "UPDATE sessions SET status='interrupted' WHERE id=?1", [old],
                ).unwrap();
            }
        }
        let denied = child_council::next_leaf_launch(
            &store, &std::collections::HashMap::new(), &fresh_root,
        ).err().expect("an interrupted native root must deny child launch");
        assert!(denied.contains("child_council_revoked"), "{denied}");
        store.db.execute(
            "UPDATE sessions SET status='running' WHERE id=?1", [&sid],
        ).unwrap();
    }
    let fresh_request = if force_s2 {
        let store = state.store.lock().unwrap();
        let old = old_request.as_ref().unwrap();
        assert!(council_requests::record_native_terminal(
            &store, &sid, &old.project_id, &old.assignment_key,
            &old.artifact_sha256, &old.request_id,
        ).is_err());
        assert!(council_requests::admit_native_task(
            &store, &sid, &old.project_id, &old.assignment_key, &old.artifact_sha256,
        ).is_err(), "a fresh cycle must not adopt an interrupted assignment key");
        Some(council_requests::admit_native_task(
            &store, &sid, &old.project_id, "fresh-s2-task", &old.artifact_sha256,
        ).unwrap())
    } else { None };
    let (pending, _) = dispatch_state(
        &state, &sid, fresh.generation, "pandacode_finish_team",
        json!({"summary":"Start the fresh native Council after restart"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let fresh_launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    assert_ne!(fresh_launch.admission.parent, launch.admission.parent);
    assert_ne!(fresh_launch.admission.parent, sibling_launch.admission.parent);
    let root_before_late_callbacks = serde_json::to_value(saved(&state, &sid)).unwrap();
    let child_before_late_callbacks = {
        let store = state.store.lock().unwrap();
        serde_json::to_value(
            load(&store, &fresh_launch.admission.parent).unwrap().unwrap()
        ).unwrap()
    };
    for old_launch in [&launch, &sibling_launch] {
        completed_state(
            &state, &old_launch.sid, Some(&old_launch.admission), true, false,
            &mut |_| {},
        );
    }
    assert_eq!(serde_json::to_value(saved(&state, &sid)).unwrap(),
        root_before_late_callbacks,
        "late callbacks from both old children must not mutate the new root Council");
    {
        let store = state.store.lock().unwrap();
        assert_eq!(serde_json::to_value(
            load(&store, &fresh_launch.admission.parent).unwrap().unwrap()
        ).unwrap(), child_before_late_callbacks,
            "late old-child callbacks cannot settle a fresh child");
        child_council::authorize_leaf(
            &store, &fresh_launch.sid, &fresh_launch.admission,
        ).unwrap();
    }
    assert!(start_state(
        &state, &sid, "Concurrent objective", None, None,
    ).is_err(), "a fresh task cannot be started twice while active");
    if let Some(request) = fresh_request {
        let mut first = Some(fresh_launch);
        let mut fresh_ids = std::collections::HashSet::new();
        for index in 0..8 {
            if index == 4 {
                let (pending, _) = dispatch_state(&state, &sid, fresh.generation,
                    "pandacode_finish_team", json!({"summary":"Admit fresh second wave"}),
                    &std::sync::atomic::AtomicBool::new(false)).unwrap();
                assert_eq!(pending["completed"], false);
            }
            let current = first.take().unwrap_or_else(||
                next_action_state(&state, &mut |_| {}).unwrap().unwrap());
            assert_ne!(current.admission.parent, launch.admission.parent);
            assert_ne!(current.admission.parent, sibling_launch.admission.parent);
            assert!(fresh_ids.insert(current.sid.clone()));
            {
                let store = state.store.lock().unwrap();
                assert!(council_requests::record_native_terminal(
                    &store, &sid, &request.project_id, &request.assignment_key,
                    &request.artifact_sha256, &request.request_id,
                ).is_err(), "the fresh S2 request cannot settle before both waves");
                child_council::authorize_leaf(&store, &current.sid, &current.admission).unwrap();
                store.message(&current.sid, "assistant",
                    "Independent replacement evidence.\nCouncil score: 9.7/10").unwrap();
                store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1", [&current.sid]).unwrap();
            }
            completed_state(&state, &current.sid, Some(&current.admission), true, false, &mut |_| {});
        }
        {
            let store = state.store.lock().unwrap();
            store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1", [&sid]).unwrap();
        }
        let (complete, _) = dispatch_state(&state, &sid, fresh.generation,
            "pandacode_finish_team", json!({"summary":"Both fresh S2 waves completed"}),
            &std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert_eq!(complete["completed"], true);
        let terminal = {
            let store = state.store.lock().unwrap();
            let receipt = council_requests::record_native_terminal(
                &store, &sid, &request.project_id, &request.assignment_key,
                &request.artifact_sha256, &request.request_id,
            ).unwrap();
            assert_eq!(receipt.outcome, "passed");
            receipt
        };
        for old_launch in [&launch, &sibling_launch] {
            completed_state(&state, &old_launch.sid, Some(&old_launch.admission), true, false, &mut |_| {});
        }
        let store = state.store.lock().unwrap();
        assert_eq!(council_requests::record_native_terminal(
            &store, &sid, &request.project_id, &request.assignment_key,
            &request.artifact_sha256, &request.request_id,
        ).unwrap(), terminal);
        assert_eq!(council_requests::read_native_terminal(
            &store, &sid, &request.project_id, &request.assignment_key,
            &request.artifact_sha256, &request.request_id,
        ).unwrap(), terminal);
        let old = old_request.as_ref().unwrap();
        assert!(council_requests::record_native_terminal(
            &store, &sid, &old.project_id, &old.assignment_key,
            &old.artifact_sha256, &old.request_id,
        ).is_err(), "an interrupted task must never inherit the replacement receipt");
    }
    drop(state);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn queued_native_child_reviewer_cannot_relaunch_a_live_or_completed_session() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["queued-live-security", "queued-live-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut council = on(9.0, 3, 0);
        council.nested_bot_reviewers = ["queued-live-security", "queued-live-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(council);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Review frozen task evidence", None, None,
    ).unwrap();
    dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit real read-only child reviewers"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let child_id = child_council::inspect(&store, &root).unwrap()[0]
        .child_session_id.clone();
    let child_before = serde_json::to_value(
        load(&store, &child_id).unwrap().unwrap(),
    ).unwrap();
    let leaf_sid = load(&store, &child_id).unwrap().unwrap().workers[0]
        .session_id.clone();
    let previous_status = store.session(&leaf_sid).unwrap().status;
    assert!(!matches!(previous_status.as_str(), "running" | "waiting" | "completed"));

    // A persisted active/settled status does not prove that the native
    // scheduler actually started this seat in the current cycle.
    let original_child = load(&store, &child_id).unwrap().unwrap();
    let original_content: String = store.db.query_row(
        "SELECT content FROM architect_teams WHERE session_id=?1",
        [&child_id], |row| row.get(0),
    ).unwrap();
    let admission = Admission {
        parent: child_id.clone(), generation: original_child.generation,
    };
    for (status, started_at) in [
        ("running", 0),
        ("waiting", 0),
        ("completed", 0),
        ("running", original_child.workers[0].created_at - 1),
    ] {
        let mut tampered = original_child.clone();
        tampered.workers[0].status = status.into();
        tampered.workers[0].council.as_mut().unwrap().started_at = started_at;
        let content = serde_json::to_string(&tampered).unwrap();
        store.db.execute(
            "UPDATE architect_teams SET content=?2 WHERE session_id=?1",
            rusqlite::params![&child_id, &content],
        ).unwrap();
        assert!(child_council::authorize_leaf(&store, &leaf_sid, &admission).is_err(),
            "an unstarted or pre-issuance leaf cannot acquire native callback authority");
        let denied = child_council::next_leaf_launch(
            &store, &std::collections::HashMap::new(), &root,
        ).err().expect("a malformed roster must block sibling dispatch");
        assert!(denied.contains("native leaf launch timestamp"), "{denied}");
        assert!(child_council::inspect(&store, &root).is_err());
        let after: String = store.db.query_row(
            "SELECT content FROM architect_teams WHERE session_id=?1",
            [&child_id], |row| row.get(0),
        ).unwrap();
        assert_eq!(after, content, "denial must preserve the original stored evidence");
    }
    store.db.execute(
        "UPDATE architect_teams SET content=?2 WHERE session_id=?1",
        rusqlite::params![&child_id, &original_content],
    ).unwrap();
    assert_eq!(serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
        child_before, "restore the genuine queued snapshot before normal scheduling");

    // An unused task-scoped leaf must not adopt a provider thread from a
    // different task, even if the native session still appears idle.
    store.db.execute(
        "UPDATE sessions SET resume_id='foreign-provider-context' WHERE id=?1",
        [&leaf_sid],
    ).unwrap();
    let denied = child_council::next_leaf_launch(
        &store, &std::collections::HashMap::new(), &root,
    ).err().expect("an unstarted leaf cannot reuse an existing provider context");
    assert!(denied.contains("unstarted native leaf has a provider resume context"), "{denied}");
    assert_eq!(
        serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
        child_before, "denied foreign context must not consume a queued seat",
    );
    assert_eq!(store.session(&leaf_sid).unwrap().resume_id.as_deref(), Some("foreign-provider-context"));
    store.db.execute("UPDATE sessions SET resume_id=NULL WHERE id=?1", [&leaf_sid]).unwrap();
    // A fresh provider context alone does not establish a fresh native transcript.
    // A prior assistant score or ordinary chat must not become this leaf's evidence.
    let foreign_message: i64 = store.db.query_row(
        "INSERT INTO messages(session_id,role,content,created_at)
         VALUES(?1,'assistant','Foreign task report. Council score: 10/10',?2) RETURNING id",
        rusqlite::params![&leaf_sid, storage::now()], |row| row.get(0),
    ).unwrap();
    let denied = child_council::next_leaf_launch(
        &store, &std::collections::HashMap::new(), &root,
    ).err().expect("an unstarted leaf cannot inherit an ordinary transcript");
    assert!(denied.contains("unstarted native leaf contains unrelated chat history"), "{denied}");
    assert_eq!(serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
        child_before, "denied history must not consume a queued seat");
    assert_eq!(store.db.query_row(
        "SELECT COUNT(*) FROM messages WHERE id=?1", [foreign_message], |row| row.get::<_, i64>(0),
    ).unwrap(), 1, "review admission must not delete unrelated history");
    store.db.execute("DELETE FROM messages WHERE id=?1", [foreign_message]).unwrap();

    // A leaf cannot be a second Architect, even before any grandchild worker
    // is created. Orphaned native dispatch state must not be inherited.
    let coordinator_states = [
        ("INSERT INTO architect_teams(session_id,content) VALUES(?1,'{}')",
         "DELETE FROM architect_teams WHERE session_id=?1"),
        ("INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
          VALUES(?1,'foreign-leaf-dispatch','dispatch','{}','')",
         "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key='foreign-leaf-dispatch'"),
    ];
    for (insert, remove) in coordinator_states {
        store.db.execute(insert, [&leaf_sid]).unwrap();
        let denied = child_council::next_leaf_launch(
            &store, &std::collections::HashMap::new(), &root,
        ).err().expect("a leaf with native coordinator state cannot launch");
        assert!(denied.contains("cannot create grandchildren or own native coordinator state"), "{denied}");
        assert_eq!(serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
            child_before, "denied coordinator state must not consume a queued seat");
        assert!(child_council::inspect(&store, &root).is_err());
        assert_eq!(store.db.execute(remove, [&leaf_sid]).unwrap(), 1,
            "denial must not erase foreign state");
    }

    // Neither an ordinary bot conversation, bot task nor Channel delivery is a
    // task-owned native reviewer. Check both leaf and coordinator ownership.
    let now = storage::now();
    store.db.execute(
        "INSERT INTO bot_shared_channels(id,name,created_at,updated_at)
         VALUES('foreign-child-channel','Foreign child channel',?1,?1)",
        [now],
    ).unwrap();
    store.db.execute(
        "INSERT INTO bot_shared_channel_messages(id,channel_id,kind,text,status,created_at)
         VALUES('foreign-child-message','foreign-child-channel','user','Review','in_progress',?1)",
        [now],
    ).unwrap();
    let attach_channel = |native_sid: &str| {
        store.db.execute(
            "INSERT INTO bot_shared_channel_deliveries
             (id,channel_id,message_id,bot_id,session_id,status,depth,created_at,updated_at)
             VALUES('foreign-child-delivery','foreign-child-channel','foreign-child-message',
                    'queued-live-security',?1,'queued',0,?2,?2)",
            rusqlite::params![native_sid, now],
        ).unwrap();
    };
    let detach_channel = || {
        store.db.execute(
            "DELETE FROM bot_shared_channel_deliveries WHERE id='foreign-child-delivery'", [],
        ).unwrap();
    };
    for native_sid in [&leaf_sid, &child_id] {
        attach_channel(native_sid);
        let denied = child_council::next_leaf_launch(
            &store, &std::collections::HashMap::new(), &root,
        ).err().expect("a Channel delivery cannot also be a native child review session");
        assert!(denied.contains("native child review session has ordinary bot ownership"), "{denied}");
        assert_eq!(serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
            child_before, "denied Channel ownership must not consume a queued seat");
        assert!(child_council::inspect(&store, &root).is_err(),
            "a Channel-owned child or leaf must not expose native review evidence");
        detach_channel();
        store.db.execute(
            "INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'queued-live-security')",
            [native_sid],
        ).unwrap();
        let denied = child_council::next_leaf_launch(
            &store, &std::collections::HashMap::new(), &root,
        ).err().expect("a bot task cannot also be a native child review session");
        assert!(denied.contains("native child review session has ordinary bot ownership"), "{denied}");
        assert_eq!(serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
            child_before, "denied bot task ownership must not consume a queued seat");
        store.db.execute("DELETE FROM bot_tasks WHERE session_id=?1", [native_sid]).unwrap();

        store.db.execute(
            "INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
             VALUES('queued-live-security','direct','foreign-child-thread',?1,?2)",
            rusqlite::params![native_sid, storage::now()],
        ).unwrap();
        let denied = child_council::next_leaf_launch(
            &store, &std::collections::HashMap::new(), &root,
        ).err().expect("a bot conversation cannot also be a native child review session");
        assert!(denied.contains("native child review session has ordinary bot ownership"), "{denied}");
        assert_eq!(serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
            child_before, "denied bot conversation ownership must not consume a queued seat");
        store.db.execute("DELETE FROM bot_threads WHERE session_id=?1", [native_sid]).unwrap();
    }
    for native_status in ["running", "waiting", "completed"] {
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&leaf_sid, native_status],
        ).unwrap();
        let denied = child_council::next_leaf_launch(
            &store, &std::collections::HashMap::new(), &root,
        ).err().expect("a live native reviewer cannot launch twice");
        assert!(denied.contains("child_council_stale"), "{denied}");
        assert_eq!(
            serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
            child_before, "denied duplicate native admission cannot consume a queued seat",
        );
    }
    store.db.execute(
        "UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![&leaf_sid, previous_status],
    ).unwrap();
    let launch = child_council::next_leaf_launch(
        &store, &std::collections::HashMap::new(), &root,
    ).unwrap().unwrap();
    assert_eq!(launch.sid, leaf_sid);
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
    // The same fence must apply after admission, before another provider
    // action or receipt can rely on this leaf's authority.
    let admitted_before = serde_json::to_value(
        load(&store, &child_id).unwrap().unwrap(),
    ).unwrap();
    for (insert, remove) in coordinator_states {
        store.db.execute(insert, [&leaf_sid]).unwrap();
        let denied = child_council::authorize_leaf(&store, &launch.sid, &launch.admission)
            .unwrap_err();
        assert!(denied.contains("cannot create grandchildren or own native coordinator state"), "{denied}");
        assert!(child_council::inspect(&store, &root).is_err());
        assert_eq!(serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(),
            admitted_before, "denied callback must not change native review state");
        assert_eq!(store.db.execute(remove, [&leaf_sid]).unwrap(), 1);
        child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
    }
    // Ownership can change after admission. Recheck before accepting the
    // provider callback, not only before scheduling the initial review.
    for native_sid in [&leaf_sid, &child_id] {
        attach_channel(native_sid);
        let denied = child_council::authorize_leaf(&store, &launch.sid, &launch.admission)
            .unwrap_err();
        assert!(denied.contains("native child review session has ordinary bot ownership"), "{denied}");
        detach_channel();
        child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
    }
    // A Channel opt-in attached to the root without its matching isolated
    // thread cannot inherit direct-Council callback authority.
    attach_channel(&sid);
    store.db.execute(
        "INSERT INTO extended_channel_council_requests(message_id,council_json,executor_ids,created_at)
         VALUES('foreign-child-message',?1,'[]',?2)",
        rusqlite::params![serde_json::to_string(root.config.council.as_ref().unwrap()).unwrap(), now],
    ).unwrap();
    let before = serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap();
    let denied = child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap_err();
    assert!(denied.contains("channel_council_scope_missing"), "{denied}");
    assert_eq!(serde_json::to_value(load(&store, &child_id).unwrap().unwrap()).unwrap(), before);
    store.db.execute(
        "DELETE FROM extended_channel_council_requests WHERE message_id='foreign-child-message'", [],
    ).unwrap();
    detach_channel();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
}

#[test]
fn native_child_launch_and_callback_require_the_original_root_artifact_pin() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["artifact-pin-security", "artifact-pin-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["artifact-pin-security", "artifact-pin-architecture"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Review the frozen artifact", None, None).unwrap();
    // A completed TeamSnapshot worker is not proof that its native process
    // has stopped writing. Exercise both tracked and untracked ownership.
    let writer_session = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let native = store.create_session(&project, "codex", "default", "full").unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut writer = worker("artifact-pin-writer", "completed", &[], &[]);
        writer.session_id = native.id.clone();
        root.workers.push(writer);
        store.db.execute(
            "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'artifact-pin-writer',?2)",
            rusqlite::params![&sid, &native.id],
        ).unwrap();
        for read_only in [false, true] {
            // A read-only snapshot flag on an ordinary native session is not
            // an issued Council seat, even when its owner mapping is intact.
            root.workers.last_mut().unwrap().read_only = read_only;
            save(&store, &mut root).unwrap();
            for status in ["running", "waiting"] {
                store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
                    rusqlite::params![&native.id, status]).unwrap();
                for owner in ["artifact-pin-writer", "untracked-writer"] {
                    store.db.execute("UPDATE architect_workers SET worker_id=?2 WHERE session_id=?1",
                        rusqlite::params![&native.id, owner]).unwrap();
                    let before: i64 = store.db.query_row("SELECT COUNT(*) FROM architect_requests",
                        [], |row| row.get(0)).unwrap();
                    let error = child_council::admit_leaves(&store, &root).unwrap_err();
                    assert!(error.contains("native root writer or untracked worker remains active"), "{error}");
                    let after: i64 = store.db.query_row("SELECT COUNT(*) FROM architect_requests",
                        [], |row| row.get(0)).unwrap();
                    assert_eq!(before, after, "unissued active worker cannot establish the artifact pin or grant authority");
                }
            }
        }
        store.db.execute("UPDATE architect_workers SET worker_id='artifact-pin-writer' WHERE session_id=?1",
            [&native.id]).unwrap();
        store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1", [&native.id]).unwrap();
        native.id
    };
    dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Begin child review."}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let launch = child_council::next_leaf_launch(&store, &Default::default(), &root)
        .unwrap().unwrap();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
    let before = serde_json::to_value(
        load(&store, &launch.admission.parent).unwrap().unwrap(),
    ).unwrap();
    let pin_key = child_council::root_artifact_revision_key(&root);
    let pin: (String, String, String) = store.db.query_row(
        "SELECT kind,content,worker_id FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, pin_key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).unwrap();

    // Removing the original pin must revoke even an already admitted callback.
    // Reentrant finish must not silently pin a new revision onto old sessions.
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, pin_key],
    ).unwrap();
    let assert_denied = || {
        assert!(child_council::authorize_leaf(&store, &launch.sid, &launch.admission).is_err());
        assert!(child_council::next_leaf_launch(&store, &Default::default(), &root).is_err());
        assert!(child_council::admit_leaves(&store, &root).is_err());
        assert_eq!(serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap(),
        ).unwrap(), before, "stale artifact admission must not consume queued seats");
    };
    assert_denied();
    let count: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, pin_key], |row| row.get(0),
    ).unwrap();
    assert_eq!(count, 0, "reentrant admission must not replace a missing pin");
    store.db.execute(
        "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id) VALUES(?1,?2,?3,?4,?5)",
        rusqlite::params![sid, pin_key, pin.0, pin.1, pin.2],
    ).unwrap();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();

    // Reactivating an independently owned writer after the pin must revoke
    // both queued launches and callbacks before a new write is recorded.
    for status in ["running", "waiting"] {
        store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&writer_session, status]).unwrap();
        for owner in ["artifact-pin-writer", "untracked-writer"] {
            store.db.execute("UPDATE architect_workers SET worker_id=?2 WHERE session_id=?1",
                rusqlite::params![&writer_session, owner]).unwrap();
            assert_denied();
        }
    }
    store.db.execute("UPDATE architect_workers SET worker_id='artifact-pin-writer' WHERE session_id=?1",
        [&writer_session]).unwrap();
    store.db.execute("UPDATE sessions SET status='idle' WHERE id=?1", [&writer_session]).unwrap();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();

    // A later attributed root write must also revoke dispatch and callbacks,
    // before a child score or composite receipt can be recorded.
    let edited_at = storage::now().max(root.council_since) + 10;
    let message_id: i64 = store.db.query_row(
        "INSERT INTO messages(session_id,role,content,created_at)
         VALUES(?1,'changes','new root revision',?2) RETURNING id",
        rusqlite::params![sid, edited_at], |row| row.get(0),
    ).unwrap();
    store.db.execute(
        "INSERT INTO turn_changes(id,session_id,message_id,summary,created_at,diff_bytes)
         VALUES(?1,?2,?3,?4,?5,0)",
        rusqlite::params!["child-dispatch-root-edit", sid, message_id,
            json!({"attributed":true,"ownFiles":1,
                "files":[{"path":"src/changed.rs","status":"modified"}]}).to_string(),
            edited_at],
    ).unwrap();
    assert_denied();
    store.db.execute("DELETE FROM turn_changes WHERE id=?1", ["child-dispatch-root-edit"]).unwrap();
    store.db.execute("DELETE FROM messages WHERE id=?1", [message_id]).unwrap();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
    let sibling = child_council::next_leaf_launch(&store, &Default::default(), &root)
        .unwrap().unwrap();
    assert_ne!(sibling.sid, launch.sid, "valid original revision still allows independent queued work");
}

#[test]
fn user_accepted_root_revokes_native_child_admission_launch_and_callback() {
    for strategy in [
        council::CouncilExecutionStrategy::Parallel,
        council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase,
    ] {
        let (state, sid) = state_fixture();
        {
            let store = state.store.lock().unwrap();
            let project = store.session(&sid).unwrap().project_id;
            for bot in ["accepted-security-child", "accepted-architecture-child"] {
                store.db.execute(
                    "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                     VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                    rusqlite::params![bot, project, storage::now()],
                ).unwrap();
            }
            let mut root = load(&store, &sid).unwrap().unwrap();
            let mut config = on(9.0, 3, 0);
            config.strategy = strategy;
            config.nested_bot_reviewers = ["accepted-security-child", "accepted-architecture-child"]
                .into_iter().map(|bot| council::CouncilNestedReviewer {
                    escalation_policy: Default::default(),
                    bot_id: bot.into(), child_reviewers: 2,
                    child_target: 9.0, child_max_rounds: 2,
                }).collect();
            root.config.council = Some(config);
            root.status = "ready".into();
            root.round = 0;
            save(&store, &mut root).unwrap();
        }
        let (started, _) = start_state(&state, &sid, "Review task evidence", None, None).unwrap();
        dispatch_state(
            &state, &sid, started.generation, "pandacode_finish_team",
            json!({"summary":"Begin independent nested reviews."}),
            &std::sync::atomic::AtomicBool::new(false),
        ).unwrap();
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let launch = child_council::next_leaf_launch(&store, &Default::default(), &root)
            .unwrap().unwrap();
        child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
        let before = serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap(),
        ).unwrap();
        // Model durable human acceptance surviving a failed child stop write.
        // The original native leaf grant and queued sibling still exist.
        let mut accepted = root.clone();
        accepted.council_accepted = Some(accepted.council_since);
        save(&store, &mut accepted).unwrap();
        assert!(child_council::authorize_leaf(&store, &launch.sid, &launch.admission)
            .unwrap_err().contains("child_council_revoked"));
        assert!(child_council::next_leaf_launch(&store, &Default::default(), &accepted)
            .unwrap().is_none());
        assert!(child_council::next_leaf_launch(&store, &Default::default(), &root).is_err());
        for snapshot in [&accepted, &root] {
            assert!(child_council::admit_leaves(&store, snapshot)
                .unwrap_err().contains("child_council_revoked"));
        }
        assert_eq!(serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap(),
        ).unwrap(), before, "accepted root cannot change an admitted child");
        assert_eq!(council::status(&accepted).unwrap().state, "accepted",
            "human acceptance must remain distinct from a native pass");
    }
}

#[test]
fn settled_or_archived_root_revokes_native_child_launch_and_callback_after_admission() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut team = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        team.config.council = Some(config);
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Review immutable task evidence", None, None).unwrap();
    dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Begin independent nested reviews."}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
    let previous_stage = store.session(&sid).unwrap().task_stage;
    let child_before = serde_json::to_value(
        load(&store, &launch.admission.parent).unwrap().unwrap()
    ).unwrap();
    // A stale running root team must not outlive the native root session.
    // Paused, stopped and completed sessions revoke new leaf dispatch just
    // as an interrupted provider session does.
    let previous_status = store.session(&sid).unwrap().status;
    for revoked in ["interrupted", "paused", "stopped", "completed"] {
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&sid, revoked],
        ).unwrap();
        for denied in [
            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap_err(),
            child_council::next_leaf_launch(&store, &std::collections::HashMap::new(), &root)
                .err().expect("revoked root must not launch native child leaves"),
            child_council::admit_leaves(&store, &root).unwrap_err(),
        ] {
            assert!(denied.contains("child_council_revoked"), "{denied}");
        }
        assert_eq!(serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap()
        ).unwrap(), child_before, "revoked root cannot mutate a native child");
    }
    store.db.execute(
        "UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![&sid, previous_status],
    ).unwrap();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();

    // A child with a revoked native session cannot dispatch a sibling or
    // authenticate an old composite seat, even if its team still says running.
    let child_session_status = store.session(&launch.admission.parent).unwrap().status;
    for revoked in ["interrupted", "paused", "stopped", "completed"] {
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&launch.admission.parent, revoked],
        ).unwrap();
        for denied in [
            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap_err(),
            child_council::next_leaf_launch(&store, &std::collections::HashMap::new(), &root)
                .err().expect("revoked child must not launch a sibling leaf"),
            child_council::admit_leaves(&store, &root).unwrap_err(),
            child_council::inspect(&store, &root).unwrap_err(),
        ] {
            assert!(denied.contains("child_council_revoked"), "{denied}");
        }
        assert_eq!(
            serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap(),
            child_before, "revoked child session cannot mutate the native child team",
        );
    }
    store.db.execute(
        "UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![&launch.admission.parent, child_session_status],
    ).unwrap();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();

    // A persisted native session can fail without updating a stale running
    // Architect snapshot. Neither root nor child may issue or accept leaves.
    for target in [&sid, &launch.admission.parent] {
        let prior_status = store.session(target).unwrap().status;
        store.db.execute(
            "UPDATE sessions SET status='error' WHERE id=?1", [target.as_str()],
        ).unwrap();
        for denied in [
            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap_err(),
            child_council::next_leaf_launch(&store, &std::collections::HashMap::new(), &root)
                .err().expect("failed root or child session must deny leaf dispatch"),
            child_council::admit_leaves(&store, &root).unwrap_err(),
        ] {
            assert!(denied.contains("child_council_revoked"), "{denied}");
        }
        if target == &launch.admission.parent {
            let denied = child_council::inspect(&store, &root).unwrap_err();
            assert!(denied.contains("child_council_revoked"), "{denied}");
        }
        assert_eq!(
            serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap(),
            child_before, "failed session cannot mutate the native child team",
        );
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![target, prior_status],
        ).unwrap();
        child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
    }

    // A crashed leaf can retain an old running worker snapshot. The real
    // interrupted/error session must revoke callbacks, new leaves and results.
    let leaf_status = store.session(&launch.sid).unwrap().status;
    for revoked in ["interrupted", "error", "paused", "stopped"] {
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&launch.sid, revoked],
        ).unwrap();
        for denied in [
            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap_err(),
            child_council::next_leaf_launch(&store, &std::collections::HashMap::new(), &root)
                .err().expect("interrupted or failed leaf must block sibling dispatch"),
            child_council::admit_leaves(&store, &root).unwrap_err(),
            child_council::inspect(&store, &root).unwrap_err(),
        ] {
            assert!(denied.contains("child_council_revoked"), "{denied}");
        }
        assert_eq!(
            serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap(),
            child_before, "revoked leaf cannot change a persisted child team",
        );
    }
    store.db.execute(
        "UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![&launch.sid, leaf_status],
    ).unwrap();
    child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();

    for (archive, stage) in [(true, previous_stage.as_str()), (false, "completed")] {
        store.db.execute(
            "UPDATE sessions SET archived=?2,task_stage=?3 WHERE id=?1",
            rusqlite::params![sid, archive, stage],
        ).unwrap();
        for denied in [
            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap_err(),
            child_council::next_leaf_launch(&store, &std::collections::HashMap::new(), &root)
                .err().expect("a closed root must revoke native child launch"),
            child_council::admit_leaves(&store, &root).unwrap_err(),
        ] {
            assert!(denied.contains("child_council_revoked"), "{denied}");
        }
        assert_eq!(serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap()
        ).unwrap(), child_before, "a revoked root cannot mutate an admitted child team");
        assert_ne!(council::status(&root).unwrap().state, "passed",
            "a closed root must not gain a synthetic child approval");
    }

    // Simulate a persisted root pause while an older scheduler snapshot and
    // a queued sibling leaf still exist. No leaf may be marked running before
    // the native authority check, even if a caller holds the old root snapshot.
    store.db.execute(
        "UPDATE sessions SET archived=0,task_stage=?2 WHERE id=?1",
        rusqlite::params![sid, previous_stage],
    ).unwrap();
    let mut paused = load(&store, &sid).unwrap().unwrap();
    paused.status = "paused".into();
    save(&store, &mut paused).unwrap();
    let child_before_pause = serde_json::to_value(
        load(&store, &launch.admission.parent).unwrap().unwrap()
    ).unwrap();
    for candidate in [&root, &paused] {
        let denied = child_council::next_leaf_launch(
            &store, &std::collections::HashMap::new(), candidate,
        ).err().expect("a paused root cannot schedule a child leaf");
        assert!(denied.contains("child_council_revoked"), "{denied}");
        assert_eq!(serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap()
        ).unwrap(), child_before_pause, "denied launch must not consume a queued leaf");
    }

    // Even after resuming, an older root snapshot cannot issue reviewers:
    // replay after a restart must load the current generation and revision.
    let mut resumed = load(&store, &sid).unwrap().unwrap();
    resumed.status = "running".into();
    save(&store, &mut resumed).unwrap();
    let denied = child_council::next_leaf_launch(
        &store, &std::collections::HashMap::new(), &root,
    ).err().expect("superseded root snapshots cannot dispatch child leaves");
    assert!(denied.contains("child_council_stale"), "{denied}");
    assert_eq!(serde_json::to_value(
        load(&store, &launch.admission.parent).unwrap().unwrap()
    ).unwrap(), child_before_pause, "stale snapshot cannot mutate child state");
}

#[test]
fn child_council_revocation_and_project_isolation_fail_closed() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let parent = store.session(&sid).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('foreign-child-project','Foreign','/tmp/foreign-council-child')",
            [],
        ).unwrap();
        for id in ["child-security", "child-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![id, parent.project_id, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["child-security", "child-architecture"].iter()
            .map(|id| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*id).into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
        store.db.execute(
            "UPDATE bots SET project_id='foreign-child-project' WHERE id='child-security'",
            [],
        ).unwrap();
    }
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let preflight = bot_reviewers::validate_roster(&store, &sid, root.config.council.as_ref().unwrap())
            .unwrap_err();
        assert!(preflight.contains("child_council_denied"), "{preflight}");
    }
    let denied = start_state(&state, &sid, "Review the task", None, None).unwrap_err();
    assert!(denied.contains("child_council_denied"), "{denied}");
    {
        let store = state.store.lock().unwrap();
        let reserved: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child'",
            [&sid], |r| r.get(0),
        ).unwrap();
        assert_eq!(reserved, 0, "a foreign child must roll back the admission");
        let parent = store.session(&sid).unwrap();
        store.db.execute("UPDATE bots SET project_id=?2 WHERE id=?1",
            rusqlite::params!["child-security", parent.project_id]).unwrap();
    }
    let (root, _) = start_state(&state, &sid, "Review the task", None, None).unwrap();
    let store = state.store.lock().unwrap();
    assert_eq!(child_council::inspect(&store, &root).unwrap().len(), 2);
    store.db.execute("UPDATE bots SET paused=1 WHERE id='child-security'", []).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap_err().contains("child_council_revoked"));
    store.db.execute("UPDATE bots SET paused=0 WHERE id='child-security'", []).unwrap();
    store.db.execute("UPDATE bots SET created_at=created_at+1 WHERE id='child-security'", []).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap_err().contains("child_council_stale"));
    store.db.execute("UPDATE bots SET created_at=created_at-1 WHERE id='child-security'", []).unwrap();
    store.db.execute("UPDATE bots SET model='changed-model' WHERE id='child-security'", []).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap_err().contains("child_council_revoked"));
    store.db.execute("UPDATE bots SET model='default' WHERE id='child-security'", []).unwrap();
    let saved_effort: String = store.db.query_row(
        "SELECT reasoning_effort FROM bots WHERE id='child-security'", [], |r| r.get(0),
    ).unwrap();
    store.db.execute("UPDATE bots SET reasoning_effort='changed' WHERE id='child-security'", []).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap_err().contains("child_council_revoked"));
    store.db.execute("UPDATE bots SET reasoning_effort=?1 WHERE id='child-security'", [&saved_effort]).unwrap();
    assert_eq!(child_council::inspect(&store, &root).unwrap().len(), 2);
    // The original profile and scoped capabilities, not only the harness name,
    // are part of this task's frozen child identity. Child reservations must
    // fail closed after an ordinary bot-settings or Skills Manager update.
    store.db.execute("UPDATE bots SET instructions='Changed coordinator persona' WHERE id='child-security'", []).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap_err().contains("child_council_stale"));
    store.db.execute("UPDATE bots SET instructions='' WHERE id='child-security'", []).unwrap();
    store.db.execute("UPDATE bots SET skills='[\"new-skill\"]' WHERE id='child-security'", []).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap_err().contains("child_council_stale"));
    store.db.execute("UPDATE bots SET skills='[]' WHERE id='child-security'", []).unwrap();
    store.db.execute("UPDATE bots SET mcp='[\"unapproved-server\"]' WHERE id='child-security'", []).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap_err().contains("child_council_stale"));
    store.db.execute("UPDATE bots SET mcp='[]' WHERE id='child-security'", []).unwrap();
    assert_eq!(child_council::inspect(&store, &root).unwrap().len(), 2);
    store.db.execute(
        "UPDATE bots SET project_id='foreign-child-project' WHERE id='child-security'",
        [],
    ).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap_err().contains("child_council_denied"));
}


#[test]
fn native_task_admission_denies_channel_sessions_without_council_opt_in() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    start_state(&state, &sid, "Review the exact task", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let now = storage::now();
    store.db.execute(
        "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
         VALUES('channel-review-owner','Channel review owner',?1,'codex','default','plan',?2,?2)",
        rusqlite::params![project, now],
    ).unwrap();
    store.db.execute(
        "INSERT INTO bot_shared_channels(id,name,created_at,updated_at)
         VALUES('channel-native-scope','Scoped channel',?1,?1)",
        [now],
    ).unwrap();
    store.db.execute(
        "INSERT INTO bot_shared_channel_messages(id,channel_id,kind,text,status,created_at)
         VALUES('channel-native-message','channel-native-scope','user','Review','in_progress',?1)",
        [now],
    ).unwrap();
    store.db.execute(
        "INSERT INTO bot_shared_channel_deliveries
         (id,channel_id,message_id,bot_id,session_id,status,depth,created_at,updated_at)
         VALUES('channel-native-delivery','channel-native-scope','channel-native-message',
                'channel-review-owner',?1,'queued',0,?2,?2)",
        rusqlite::params![sid, now],
    ).unwrap();
    // No extended_channel_council_deliveries row: the native task boundary
    // must still reject this Channel-owned session and create no task receipt.
    let denied = council_requests::admit_native_task(
        &store, &sid, &project, "channel-assignment", &"a".repeat(64),
    ).unwrap_err();
    assert!(denied.contains("Channel reviews require channel-scoped admission"), "{denied}");
    let records: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_native_task'",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(records, 0, "a rejected Channel task cannot mint native task authority");
    // Recovery may leave the isolated thread after its delivery row is removed.
    // The thread alone must still deny non-Channel admission.
    store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE session_id=?1", [&sid]).unwrap();
    store.db.execute(
        "INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
         VALUES('channel-review-owner','direct','channel-council:channel-native-delivery',?1,?2)",
        rusqlite::params![sid, now],
    ).unwrap();
    let artifact = "a".repeat(64);
    let denied = council_requests::admit_native_task(
        &store, &sid, &project, "channel-assignment", &artifact,
    ).unwrap_err();
    assert!(denied.contains("Channel reviews require channel-scoped admission"), "{denied}");
    let records: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_native_task'",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(records, 0);

    // Ordinary bot threads are still eligible. If Channel ownership appears
    // after admission, even an identical replay or inspection must fail closed.
    store.db.execute("UPDATE bot_threads SET external_id='ordinary-thread' WHERE session_id=?1", [&sid]).unwrap();
    let request = council_requests::admit_native_task(
        &store, &sid, &project, "channel-assignment", &artifact,
    ).unwrap();
    store.db.execute("UPDATE bot_threads SET external_id='channel-council:channel-native-delivery' WHERE session_id=?1", [&sid]).unwrap();
    assert!(council_requests::admit_native_task(
        &store, &sid, &project, "channel-assignment", &artifact,
    ).unwrap_err().contains("Channel reviews require channel-scoped admission"));
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "channel-assignment", &artifact, &request.request_id,
    ).unwrap_err().contains("Channel reviews require channel-scoped admission"));
    store.db.execute("UPDATE bot_threads SET external_id='ordinary-thread' WHERE session_id=?1", [&sid]).unwrap();
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "channel-assignment", &artifact, &request.request_id,
    ).is_ok());
}

#[test]
fn non_channel_native_task_review_request_is_idempotent_and_requires_real_council_proof() {
    // A task configured while already running has not started a new Council
    // cycle. Use the actual ready -> configured -> started lifecycle.
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    let artifact = "a".repeat(64);
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let denied = council_requests::admit_native_task(
            &store, &sid, &project, "assignment-1", &artifact
        ).unwrap_err();
        assert!(denied.contains("active root Council execution"), "{denied}");
    }
    start_state(&state, &sid, "Review this exact task objective", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    // Admission and inspection must agree on malformed historical cycle pins.
    // Do not persist a new authority that would immediately fail inspection.
    for raw in [
        "invalid JSON",
        r#"{"request":{}}"#,
        r#"{"request":{"cycleId":null}}"#,
        r#"{"request":{"cycleId":false}}"#,
        r#"{"request":{"cycleId":42}}"#,
        r#"{"request":{"cycleId":[]}}"#,
        r#"{"request":{"cycleId":{}}}"#,
        r#"{"request":{"cycleId":""}}"#,
    ] {
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'native-council-task:corrupt-history','council_native_task',?2,?1)",
            rusqlite::params![sid, raw],
        ).unwrap();
        let denied = council_requests::admit_native_task(
            &store, &sid, &project, "assignment-1", &artifact,
        ).unwrap_err();
        assert!(denied.contains("one root Council cycle"), "{raw}: {denied}");
        let rows: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_native_task'",
            [&sid], |row| row.get(0),
        ).unwrap();
        assert_eq!(rows, 1, "denied admission must not persist a new request: {raw}");
        let unchanged: String = store.db.query_row(
            "SELECT content FROM architect_requests
             WHERE parent_session_id=?1 AND key='native-council-task:corrupt-history'",
            [&sid], |row| row.get(0),
        ).unwrap();
        assert_eq!(unchanged, raw);
        store.db.execute(
            "DELETE FROM architect_requests
             WHERE parent_session_id=?1 AND key='native-council-task:corrupt-history'",
            [&sid],
        ).unwrap();
    }
    let first = council_requests::admit_native_task(
        &store, &sid, &project, "assignment-1", &artifact,
    ).unwrap();
    let repeat = council_requests::admit_native_task(
        &store, &sid, &project, "assignment-1", &artifact,
    ).unwrap();
    assert_eq!(first, repeat);
    // A foreign request row cannot inherit the task-bound identity even if
    // its JSON payload is byte-for-byte identical to a valid Council request.
    for (kind, owner) in [
        ("unrelated_task", sid.as_str()),
        ("council_native_task", "foreign-request-owner"),
    ] {
        store.db.execute(
            "UPDATE architect_requests SET kind=?1,worker_id=?2
             WHERE parent_session_id=?3 AND key='native-council-task:assignment-1'",
            rusqlite::params![kind, owner, sid],
        ).unwrap();
        let denied = council_requests::admit_native_task(
            &store, &sid, &project, "assignment-1", &artifact,
        ).unwrap_err();
        assert!(denied.contains("council_task_conflict"), "{kind}/{owner}: {denied}");
        assert!(council_requests::inspect_native_task(
            &store, &sid, &project, "assignment-1", &artifact, &first.request_id,
        ).is_err());
        store.db.execute(
            "UPDATE architect_requests SET kind='council_native_task',worker_id=?1
             WHERE parent_session_id=?1 AND key='native-council-task:assignment-1'",
            rusqlite::params![sid],
        ).unwrap();
        assert_eq!(council_requests::admit_native_task(
            &store, &sid, &project, "assignment-1", &artifact,
        ).unwrap(), first);
    }
    // Also exercise the atomic insertion loser's read-back path directly:
    // same immutable task returns the winner, not a second request ID.
    assert_eq!(council_requests::resolve_native_admission_collision(
        &store, &sid, &project, "assignment-1", &artifact,
    ).unwrap(), first);
    assert!(council_requests::resolve_native_admission_collision(
        &store, &sid, &project, "assignment-1", &"b".repeat(64),
    ).unwrap_err().contains("council_task_conflict"));
    assert_eq!(first.schema_version, 3);
    // Different assignment keys or artifact digests must never share one
    // task-bound Council verdict, even if both are admitted before dispatch.
    for (assignment, digest) in [
        ("assignment-2", artifact.clone()),
        ("assignment-3", "b".repeat(64)),
    ] {
        let denied = council_requests::admit_native_task(
            &store, &sid, &project, assignment, &digest,
        ).unwrap_err();
        assert!(denied.contains("one root Council cycle"), "{denied}");
    }
    let admitted_count: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_native_task'",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(admitted_count, 1, "different assignment IDs cannot mint parallel authorities");
    // A completed root may read its earlier task binding, but cannot mint
    // a new request against the old Council cycle/proof.
    let mut completed = load(&store, &sid).unwrap().unwrap();
    completed.status = "completed".into();
    save(&store, &mut completed).unwrap();
    let denied = council_requests::admit_native_task(
        &store, &sid, &project, "assignment-2", &artifact,
    ).unwrap_err();
    assert!(denied.contains("active root Council execution"), "{denied}");
    assert_eq!(council_requests::admit_native_task(
        &store, &sid, &project, "assignment-1", &artifact,
    ).unwrap(), first);
    completed.status = "running".into();
    save(&store, &mut completed).unwrap();
    let result = council_requests::inspect_native_task(
        &store, &sid, &project, "assignment-1", &artifact, &first.request_id,
    ).unwrap();
    assert_eq!(result.request, first);
    assert!(!result.native.verified_pass);
    assert!(council_requests::record_native_terminal(
        &store, &sid, &project, "assignment-1", &artifact, &first.request_id,
    ).unwrap_err().contains("no independently verified"));
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, "assignment-1", &artifact, &first.request_id,
    ).is_err());
    assert!(council_requests::inspect_native_task(
        &store, &sid, "foreign-project", "assignment-1", &artifact, &first.request_id,
    ).is_err());
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "assignment-1", &"b".repeat(64), &first.request_id,
    ).is_err());
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "assignment-1", &artifact, "forged-request",
    ).is_err());
    assert!(council_requests::admit_native_task(
        &store, &sid, &project, "assignment-1", &"b".repeat(64),
    ).unwrap_err().contains("council_task_conflict"));
    assert!(council_requests::admit_native_task(
        &store, &sid, &project, "bad:key", &artifact,
    ).is_err());

    let mut changed = load(&store, &sid).unwrap().unwrap();
    changed.objective.push_str(" changed");
    save(&store, &mut changed).unwrap();
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "assignment-1", &artifact, &first.request_id,
    ).unwrap_err().contains("council_task_stale"));
}


#[test]
fn native_host_checks_remain_durable_task_bound_observations_not_approval() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    start_state(&state, &sid, "Review the frozen artifact and host check", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    // Use an isolated checkout, not the shared state_fixture temp directory.
    let checkout = std::env::temp_dir().join(format!("council-host-check-{}", storage::id()));
    std::fs::create_dir(&checkout).unwrap();
    let manifest = "[package]\nname = \"host-check\"\nversion = \"0.1.0\"\n";
    std::fs::write(checkout.join("Cargo.toml"), manifest).unwrap();
    std::fs::write(checkout.join("proof.txt"), "reviewed bytes").unwrap();
    store.relink_project(&project, &checkout).unwrap();
    let manifest_hash = format!("{:x}", sha2::Sha256::digest(manifest.as_bytes()));
    let original_snapshot = crate::checks::source_snapshot_sha256(&checkout).unwrap();
    let artifact = "a".repeat(64);
    assert!(council_requests::active_native_task_for_checks(&store, &sid).unwrap().is_none(),
        "normal project checks cannot be mislabeled as admitted Council evidence");
    let request = council_requests::admit_native_task(
        &store, &sid, &project, "host-check-task", &artifact,
    ).unwrap();
    assert_eq!(council_requests::active_native_task_for_checks(&store, &sid).unwrap(), Some(request.clone()));

    // The host execution itself is exercised separately by checks.rs with
    // disposable programs. Here the Council boundary tests persistence and
    // correlation; a JSON fixture cannot grant reviewer approval.
    let observed = json!({
        "checked": true, "ok": true,
        "hostObservation": {
            "kind": "manifest_declared_check", "name": "cargo check",
            "manifestSha256": manifest_hash,
            "observedAt": storage::now(), "passed": true,
            "observationId": storage::id(), "nativeRequestId": request.request_id.clone(),
            "outputTruncated": false, "provenance": "native_host",
            "scope": "bounded_source_snapshot_not_full_artifact_verification",
            "sourceSnapshotSha256": original_snapshot.clone()
        }
    });
    let receipt = council_requests::record_native_host_check_fixture(&store, &request, &observed).unwrap();
    assert_eq!(receipt.request_id, request.request_id);
    assert_eq!(receipt.cycle_id, request.cycle_id);
    assert_eq!(receipt.artifact_correlation_sha256, artifact);
    assert!(receipt.check_passed);
    assert_eq!(receipt.check_name, "cargo check");
    assert_eq!(receipt.schema_version, 2);
    assert_eq!(receipt.source_snapshot_sha256.as_deref(), Some(original_snapshot.as_str()));
    let inspected = council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(inspected.host_checks, vec![receipt.clone()]);
    let inspect_current = || council_requests::inspect_native_task_with_current_host_checks(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap();
    use council_requests::NativeTaskHostCheckMatchState as MatchState;
    let current = inspect_current();
    assert_eq!(current.host_check_matches.len(), 1);
    assert_eq!(current.host_check_matches[0].observation_id, receipt.observation_id);
    assert_eq!(current.host_check_matches[0].state, MatchState::MatchesCurrentBoundedSnapshot);
    assert_eq!(current.host_check_matches[0].review_state,
        council_requests::NativeTaskHostCheckReviewState::LegacyUnpinned);
    assert!(!current.native.verified_pass, "matching source bytes cannot approve the Council");
    assert!(!inspected.native.verified_pass, "a passing command cannot approve the Council");
    assert!(council_requests::record_native_terminal(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).is_err());
    let mut forged = observed.clone();
    forged["hostObservation"]["provenance"] = json!("client");
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &forged).is_err(),
        "client-asserted success may not enter the native check ledger");
    forged = observed.clone();
    forged["hostObservation"]["manifestSha256"] = json!("invalid-digest");
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &forged).is_err());
    // Retrying persistence must not mint another execution or consume capacity.
    assert_eq!(council_requests::record_native_host_check_fixture(&store, &request, &observed).unwrap(), receipt);
    let mut conflicting_replay = observed.clone();
    conflicting_replay["hostObservation"]["sourceSnapshotSha256"] = json!("d".repeat(64));
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &conflicting_replay)
        .unwrap_err().contains("observation identity"));
    let mut foreign = observed.clone();
    foreign["hostObservation"]["nativeRequestId"] = json!(storage::id());
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &foreign).is_err());
    let mut missing_id = observed.clone();
    missing_id["hostObservation"].as_object_mut().unwrap().remove("observationId");
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &missing_id).is_err());
    assert_eq!(council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap().host_checks, vec![receipt.clone()]);
    let mut bounded = observed.clone();
    bounded["hostObservation"]["observationId"] = json!(storage::id());
    bounded["hostObservation"]["scope"] =
        json!("bounded_source_snapshot_not_full_artifact_verification");
    // A process completed against the old bytes, but publication is delayed.
    // A new observation identity must not make that stale snapshot current.
    std::fs::write(checkout.join("proof.txt"), "changed bytes").unwrap();
    assert_eq!(inspect_current().host_check_matches[0].state, MatchState::SourceSnapshotChanged);
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &bounded)
        .unwrap_err().contains("host check source or manifest changed"));
    assert_eq!(council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap().host_checks, vec![receipt.clone()]);
    // Replaying the already persisted observation is historical/idempotent.
    assert_eq!(council_requests::record_native_host_check_fixture(&store, &request, &observed).unwrap(), receipt);
    let changed_snapshot = crate::checks::source_snapshot_sha256(&checkout).unwrap();
    assert_ne!(changed_snapshot, original_snapshot);
    bounded["hostObservation"]["sourceSnapshotSha256"] = json!(changed_snapshot.clone());
    let bounded_receipt = council_requests::record_native_host_check_fixture(
        &store, &request, &bounded,
    ).unwrap();
    assert_eq!(bounded_receipt.source_snapshot_sha256.as_deref(), Some(changed_snapshot.as_str()));
    let saved = council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(saved.host_checks.len(), 2);
    assert_eq!(saved.host_checks[1], bounded_receipt);
    let current = inspect_current();
    assert_eq!(current.host_check_matches[0].state, MatchState::SourceSnapshotChanged);
    assert_eq!(current.host_check_matches[1].observation_id, bounded_receipt.observation_id);
    assert_eq!(current.host_check_matches[1].state, MatchState::MatchesCurrentBoundedSnapshot);
    std::fs::write(checkout.join("Cargo.toml"), format!("{manifest}\n# changed manifest\n")).unwrap();
    assert!(inspect_current().host_check_matches.iter().all(|entry|
        entry.state == MatchState::DeclaringCheckChanged));
    std::fs::remove_file(checkout.join("Cargo.toml")).unwrap();
    assert!(inspect_current().host_check_matches.iter().all(|entry|
        entry.state == MatchState::CurrentSnapshotUnavailable));
    std::fs::write(checkout.join("Cargo.toml"), manifest).unwrap();
    assert_eq!(inspect_current().host_check_matches[1].state, MatchState::MatchesCurrentBoundedSnapshot);
    let mut missing_hash = bounded.clone();
    missing_hash["hostObservation"].as_object_mut().unwrap().remove("sourceSnapshotSha256");
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &missing_hash).is_err());
    let mut invalid_hash = bounded.clone();
    invalid_hash["hostObservation"]["sourceSnapshotSha256"] = json!("not-a-hash");
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &invalid_hash).is_err());
    let mut scope_downgrade = bounded.clone();
    scope_downgrade["hostObservation"]["scope"] = json!("manifest_only_not_artifact_verification");
    scope_downgrade["hostObservation"].as_object_mut().unwrap().remove("sourceSnapshotSha256");
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &scope_downgrade)
        .unwrap_err().contains("native check scope is inconsistent"),
        "new task-bound host receipts must never downgrade to manifest-only proof");
    assert!(!saved.native.verified_pass,
        "a stable bounded source snapshot does not replace independent Council reviewers");

    // A foreign-owned or invalid sibling can be restored/imported after
    // admission. Neither a new observation nor replay may use an ambiguous
    // root cycle, even if the authentic request itself is untouched.
    for content in [
        json!({"request":{"cycleId":request.cycle_id.clone()}}).to_string(),
        json!({"request":{"cycleId":null}}).to_string(),
        json!({"request":{"cycleId":7}}).to_string(),
        "{".to_owned(),
    ] {
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'native-council-task:conflicting-host-task','council_native_task',?2,'foreign-owner')",
            rusqlite::params![&sid, content],
        ).unwrap();
        assert!(council_requests::inspect_native_task(
            &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
        ).unwrap_err().contains("multiple or invalid task assignments"));
        assert!(council_requests::active_native_task_for_checks(&store, &sid).unwrap().is_none());
        assert!(council_requests::record_native_host_check_fixture(&store, &request, &observed).is_err());
        let mut fresh = bounded.clone();
        fresh["hostObservation"]["observationId"] = json!(storage::id());
        assert!(council_requests::record_native_host_check_fixture(&store, &request, &fresh).is_err());
        assert!(council_requests::admit_native_task(
            &store, &sid, &project, "host-check-task", &artifact,
        ).is_err());
        assert!(council_requests::resolve_native_admission_collision(
            &store, &sid, &project, "host-check-task", &artifact,
        ).is_err());
        assert_eq!(store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1
             AND key='native-council-task:conflicting-host-task'",
            [&sid],
        ).unwrap(), 1);
        assert_eq!(council_requests::active_native_task_for_checks(&store, &sid).unwrap(), Some(request.clone()));
        assert_eq!(council_requests::record_native_host_check_fixture(&store, &request, &observed).unwrap(), receipt);
    }

    // Physical storage replay must not turn one real host execution into
    // several independent observations, including after the Council task
    // was already admitted. This is inspection-only; no fake command runs.
    let key = "native-council-task:host-check-task";
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1
         AND worker_id=?1 AND key=?2 AND kind='council_native_task'",
        rusqlite::params![&sid, key], |row| row.get(0),
    ).unwrap();
    let persist = |content: &str| {
        store.db.execute(
            "UPDATE architect_requests SET content=?3
             WHERE parent_session_id=?1 AND worker_id=?1
               AND key=?2 AND kind='council_native_task'",
            rusqlite::params![&sid, key, content],
        ).unwrap();
    };
    // Historical V1 manifest-only checks remain inspectable, but cannot be
    // minted as new V2 evidence or converted into an independent review.
    let mut historical: serde_json::Value = serde_json::from_str(&original).unwrap();
    historical["hostChecks"][0]["schemaVersion"] = json!(1);
    historical["hostChecks"][0].as_object_mut().unwrap().remove("sourceSnapshotSha256");
    persist(&historical.to_string());
    let old_view = council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(old_view.host_checks[0].schema_version, 1);
    assert!(old_view.host_checks[0].source_snapshot_sha256.is_none());
    assert_eq!(inspect_current().host_check_matches[0].state, MatchState::LegacyManifestOnly);
    assert!(!old_view.native.verified_pass);
    persist(&original);

    let mut replay: serde_json::Value = serde_json::from_str(&original).unwrap();
    let duplicate = replay["hostChecks"][0].clone();
    replay["hostChecks"].as_array_mut().unwrap().push(duplicate);
    persist(&replay.to_string());
    let replay_error = council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap_err();
    assert!(replay_error.contains("replayed provenance"), "{replay_error}");
    assert!(council_requests::active_native_task_for_checks(&store, &sid).unwrap().is_none(),
        "replayed host evidence cannot become an eligible future check task");

    // An imported/corrupt row cannot bypass the maximum retained receipts
    // by adding unique-looking observation IDs directly to storage.
    let mut overflow: serde_json::Value = serde_json::from_str(&original).unwrap();
    let template = overflow["hostChecks"][0].clone();
    for index in 2..17 {
        let mut copy = template.clone();
        copy["observationId"] = json!(format!("forged-observation-{index}"));
        overflow["hostChecks"].as_array_mut().unwrap().push(copy);
    }
    persist(&overflow.to_string());
    let capacity_error = council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap_err();
    assert!(capacity_error.contains("bounded capacity"), "{capacity_error}");

    persist(&original);
    assert_eq!(council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).unwrap().host_checks, vec![receipt, bounded_receipt],
        "restoring the exact native check history must restore read-only inspection");
    // A failed command may match the exact current bounded snapshot, but
    // matching bytes do not change its failed result or create approval.
    let mut failed = bounded.clone();
    failed["ok"] = json!(false);
    failed["hostObservation"]["passed"] = json!(false);
    failed["hostObservation"]["observationId"] = json!(storage::id());
    let failed_receipt = council_requests::record_native_host_check_fixture(&store, &request, &failed).unwrap();
    let current = inspect_current();
    assert_eq!(current.host_check_matches[2].observation_id, failed_receipt.observation_id);
    assert_eq!(current.host_check_matches[2].state, MatchState::MatchesCurrentBoundedSnapshot);
    assert!(!current.host_checks[2].check_passed);
    assert!(!current.native.verified_pass);
    persist(&original);

    // Relinking after a host observation cannot append its evidence
    // to a task now pointing at another checkout under the same project ID.
    let original_path = store.project(&project).unwrap().path;
    let other_root = std::env::temp_dir().join(format!("council-host-relinked-{}", storage::id()));
    std::fs::create_dir(&other_root).unwrap();
    store.relink_project(&project, &other_root).unwrap();
    assert!(council_requests::active_native_task_for_checks(&store, &sid).unwrap().is_none());
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &observed).is_err());
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).is_err());
    store.relink_project(&project, std::path::Path::new(&original_path)).unwrap();
    std::fs::remove_dir(&other_root).unwrap();
    assert_eq!(council_requests::active_native_task_for_checks(&store, &sid).unwrap(), Some(request.clone()));

    let mut team = load(&store, &sid).unwrap().unwrap();
    team.objective.push_str(" changed");
    save(&store, &mut team).unwrap();
    assert!(council_requests::active_native_task_for_checks(&store, &sid).unwrap().is_none(),
        "stale native evidence must not break the user's ordinary project checks");
    assert!(council_requests::record_native_host_check_fixture(&store, &request, &observed).is_err(),
        "a host check cannot be appended after task policy/objective drift");
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "host-check-task", &artifact, &request.request_id,
    ).is_err(), "old task observations must fail closed after a stale Council cycle");
    std::fs::remove_dir_all(&checkout).unwrap();
}


#[cfg(unix)]
#[test]
fn native_host_check_executes_real_manifest_and_binds_exact_checkout() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    start_state(&state, &sid, "Review host check evidence", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let scratch = std::env::temp_dir().join(format!("council-real-check-{}", storage::id()));
    let checkout = scratch.join("original");
    let foreign = scratch.join("foreign");
    let manifest = "[package]\nname = \"council-host-proof\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
    let lockfile = "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"council-host-proof\"\nversion = \"0.1.0\"\n";
    for root in [&checkout, &foreign] {
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("Cargo.toml"), manifest).unwrap();
        std::fs::write(root.join("Cargo.lock"), lockfile).unwrap();
        std::fs::write(root.join("src/lib.rs"), "pub fn checked() -> u32 { 42 }\n").unwrap();
    }
    store.relink_project(&project, &checkout).unwrap();
    let root = store.workspace_root(&project, Some(&sid)).unwrap();
    let artifact = "b".repeat(64);
    // Simulate an ordinary check queued before the task request was admitted.
    crate::checks::validate_ordinary_turn_check_scope(&store, &sid, &project, &root).unwrap();
    let request = council_requests::admit_native_task(
        &store, &sid, &project, "real-host-check-task", &artifact,
    ).unwrap();
    assert_eq!(council_requests::active_native_task_for_checks(&store, &sid).unwrap(), Some(request.clone()));
    assert!(crate::checks::validate_ordinary_turn_check_scope(&store, &sid, &project, &root)
        .unwrap_err().contains("native Council task was admitted"));
    // Both checkouts have identical contents. Evidence from the other one
    // must not be accepted merely because its manifest and source hashes match.
    let binding = council_requests::prepare_native_host_check(&store, &request).unwrap();
    let foreign_root = foreign.canonicalize().unwrap();
    assert!(council_requests::validate_native_host_check_launch(
        &store, &request, &binding, &foreign_root,
    ).is_err());
    let foreign_report = crate::checks::turn_report_for_native_task(&foreign_root, binding.clone());
    assert_eq!(foreign_report.as_json()["checked"], false);
    assert!(foreign_report.as_json()["reason"].as_str().unwrap().contains("workspace changed"));
    assert!(foreign_report.as_json().get("hostObservation").is_none());
    assert!(!foreign.join("target").exists(), "foreign checkout must not execute Cargo");
    assert!(council_requests::record_native_host_check(&store, &request, &foreign_report)
        .unwrap_err().contains("workspace changed"));

    // The blocking worker must revalidate queued work before launching it,
    // not merely reject a receipt after a command has already run.
    store.relink_project(&project, &foreign).unwrap();
    assert!(council_requests::validate_native_host_check_launch(
        &store, &request, &binding, &root,
    ).is_err());
    store.relink_project(&project, &checkout).unwrap();
    let original_status = store.session(&sid).unwrap().status;
    for revoked in ["paused", "stopped", "interrupted", "error"] {
        store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&sid, revoked]).unwrap();
        assert!(council_requests::validate_native_host_check_launch(
            &store, &request, &binding, &root,
        ).is_err(), "{revoked} must revoke queued host-check authority");
    }
    store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![&sid, original_status]).unwrap();
    council_requests::validate_native_host_check_launch(&store, &request, &binding, &root).unwrap();

    let passed = crate::checks::turn_report_for_native_task(&root, binding.clone());
    assert_eq!(passed.as_json()["checked"], true);
    assert_eq!(passed.as_json()["ok"], true);
    let receipt = council_requests::record_native_host_check(&store, &request, &passed).unwrap();
    assert!(receipt.check_passed);
    assert_eq!(receipt.check_name, "cargo check");
    assert_eq!(receipt.schema_version, 4);
    assert_eq!(receipt.review_snapshot_sha256.as_ref().unwrap().len(), 64);
    assert_eq!(receipt.review_team_revision, Some(binding.team_revision));
    assert_eq!(receipt.review_round, Some(binding.review_round));
    assert_eq!(council_requests::record_native_host_check(&store, &request, &passed).unwrap(), receipt);
    use council_requests::{NativeTaskHostCheckMatchState as MatchState,
        NativeTaskHostCheckReviewState as ReviewState};
    let inspect_current = || council_requests::inspect_native_task_with_current_host_checks(
        &store, &sid, &project, "real-host-check-task", &artifact, &request.request_id,
    ).unwrap();
    let current = inspect_current();
    assert_eq!(current.host_check_matches[0].state, MatchState::MatchesCurrentBoundedSnapshot);
    assert_eq!(current.host_check_matches[0].review_state, ReviewState::MatchesCurrentReviewState);
    assert!(!current.native.verified_pass);

    // A real compilation error is an observed failure, never a passed check.
    std::fs::write(root.join("src/lib.rs"), "pub fn checked() -> u32 { \"wrong type\" }\n").unwrap();
    let failed = crate::checks::turn_report_for_native_task(&root, binding.clone());
    assert_eq!(failed.as_json()["checked"], true);
    assert_eq!(failed.as_json()["ok"], false);
    let failure = council_requests::record_native_host_check(&store, &request, &failed).unwrap();
    assert!(!failure.check_passed);
    assert_ne!(receipt.observation_id, failure.observation_id);
    assert_ne!(receipt.source_snapshot_sha256, failure.source_snapshot_sha256);
    let view = council_requests::inspect_native_task(
        &store, &sid, &project, "real-host-check-task", &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(view.host_checks, vec![receipt, failure]);
    assert!(!view.native.verified_pass);

    // A completed process must not be attached to a newer team checkpoint,
    // even if the cycle, policy, task digest and checkout remain identical.
    let in_flight = crate::checks::turn_report_for_native_task(&root, binding.clone());
    let mut advanced = load(&store, &sid).unwrap().unwrap();
    save(&store, &mut advanced).unwrap();
    assert!(council_requests::validate_native_host_check_launch(
        &store, &request, &binding, &root,
    ).is_err(), "a queued check must not launch for a superseded review state");
    assert!(council_requests::record_native_host_check(&store, &request, &in_flight)
        .unwrap_err().contains("review state changed"));
    let unchanged = council_requests::inspect_native_task(
        &store, &sid, &project, "real-host-check-task", &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(unchanged.host_checks, view.host_checks);
    let fresh_binding = council_requests::prepare_native_host_check(&store, &request).unwrap();
    let fresh = crate::checks::turn_report_for_native_task(&root, fresh_binding.clone());
    let fresh_receipt = council_requests::record_native_host_check(&store, &request, &fresh).unwrap();
    assert_eq!(fresh_receipt.review_team_revision, Some(fresh_binding.team_revision));
    assert_eq!(fresh_receipt.review_round, Some(fresh_binding.review_round));
    assert!(!fresh_receipt.check_passed);
    assert_ne!(fresh_receipt.review_team_revision, view.host_checks[0].review_team_revision);
    let current = inspect_current();
    // Identical failing source snapshots can belong to different review revisions.
    assert_eq!(current.host_check_matches[1].state, MatchState::MatchesCurrentBoundedSnapshot);
    assert_eq!(current.host_check_matches[1].review_state, ReviewState::ReviewStateChanged);
    assert_eq!(current.host_check_matches[2].state, MatchState::MatchesCurrentBoundedSnapshot);
    assert_eq!(current.host_check_matches[2].review_state, ReviewState::MatchesCurrentReviewState);
    assert!(!current.host_checks[2].check_passed);
    assert!(!current.native.verified_pass);
    assert!(council_requests::record_native_terminal(
        &store, &sid, &project, "real-host-check-task", &artifact, &request.request_id,
    ).is_err());
    std::fs::remove_dir_all(&scratch).unwrap();
}

#[test]
fn native_task_admission_rejects_invalid_persisted_council_policy() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    start_state(&state, &sid, "Review this exact authorized task", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let artifact = "a".repeat(64);
    let mut team = load(&store, &sid).unwrap().unwrap();
    let original = team.config.council.clone();
    team.config.council.as_mut().unwrap().target = 11.0;
    save(&store, &mut team).unwrap();

    let denied = council_requests::admit_native_task(
        &store, &sid, &project, "invalid-policy-task", &artifact,
    ).unwrap_err();
    assert!(denied.contains("invalid native Council policy"), "{denied}");
    let count: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_native_task'",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(count, 0, "invalid policy must never persist task authority");

    let mut restored = load(&store, &sid).unwrap().unwrap();
    restored.config.council = original;
    save(&store, &mut restored).unwrap();
    let admitted = council_requests::admit_native_task(
        &store, &sid, &project, "valid-policy-task", &artifact,
    ).unwrap();
    assert_eq!(admitted.schema_version, 3);
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "valid-policy-task", &artifact, &admitted.request_id,
    ).is_ok());
}

#[test]
fn native_task_admission_denies_new_tasks_after_user_accepted_cycle() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    start_state(&state, &sid, "Review before human acceptance", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let artifact = "a".repeat(64);
    let admitted = council_requests::admit_native_task(
        &store, &sid, &project, "original-before-acceptance", &artifact,
    ).unwrap();
    // Model a persisted user acceptance observed before the running Team
    // snapshot settles. It closes the exact cycle without authorizing a new
    // assignment or altering a previously admitted request.
    let mut team = load(&store, &sid).unwrap().unwrap();
    assert_ne!(team.council_accepted, Some(team.council_since));
    team.council_accepted = Some(team.council_since);
    save(&store, &mut team).unwrap();
    let denied = council_requests::admit_native_task(
        &store, &sid, &project, "new-after-acceptance", &artifact,
    ).unwrap_err();
    assert!(denied.contains("user-accepted Council"), "{denied}");
    assert_eq!(council_requests::admit_native_task(
        &store, &sid, &project, "original-before-acceptance", &artifact,
    ).unwrap(), admitted, "an earlier task binding remains idempotent");
    let requests: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_native_task'",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(requests, 1, "user acceptance cannot mint another task authority");
}

#[test]
fn native_task_admission_revokes_new_requests_after_root_session_settlement() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    start_state(&state, &sid, "Review the frozen task", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let session = store.session(&sid).unwrap();
    let project = session.project_id;
    let original_status = session.status;
    let original_stage = session.task_stage;
    let artifact = "d".repeat(64);
    let original = council_requests::admit_native_task(
        &store, &sid, &project, "original-task", &artifact,
    ).unwrap();

    for (status, stage, archived) in [
        ("interrupted", original_stage.as_str(), false),
        ("error", original_stage.as_str(), false),
        ("completed", original_stage.as_str(), false),
        ("stopped", original_stage.as_str(), false),
        ("paused", original_stage.as_str(), false),
        (original_status.as_str(), "completed", false),
        (original_status.as_str(), original_stage.as_str(), true),
    ] {
        store.db.execute(
            "UPDATE sessions SET status=?2,task_stage=?3,archived=?4 WHERE id=?1",
            rusqlite::params![sid, status, stage, archived],
        ).unwrap();
        // Even with a stale running native team, no new task request is issued.
        assert_eq!(load(&store, &sid).unwrap().unwrap().status, "running");
        let denial = council_requests::admit_native_task(
            &store, &sid, &project, "new-task", &artifact,
        ).unwrap_err();
        assert!(denial.contains("live root session"), "{denial}");
        assert_eq!(council_requests::admit_native_task(
            &store, &sid, &project, "original-task", &artifact,
        ).unwrap(), original, "already admitted task identity remains idempotent");
        let requests: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests
             WHERE parent_session_id=?1 AND kind='council_native_task'",
            [&sid], |row| row.get(0),
        ).unwrap();
        assert_eq!(requests, 1, "revocation cannot create another authority record");
    }
}

#[test]
fn native_task_admission_insert_rejects_revoked_preflight() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    start_state(&state, &sid, "Review before concurrent admission", None, None).unwrap();
    let (project, snapshot, request, body, artifact_key, scope) = {
        let store = state.store.lock().unwrap();
        let session = store.session(&sid).unwrap();
        let project = session.project_id;
        let snapshot: String = store.db.query_row(
            "SELECT content FROM architect_teams WHERE session_id=?1",
            [&sid], |row| row.get(0),
        ).unwrap();
        let request = council_requests::admit_native_task(
            &store, &sid, &project, "racing-task", &"a".repeat(64),
        ).unwrap();
        // Capture the real candidate, then remove its row in this disposable
        // fixture to replay the precise point between preflight and INSERT.
        let body: String = store.db.query_row(
            "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, "native-council-task:racing-task"], |row| row.get(0),
        ).unwrap();
        assert_eq!(store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, "native-council-task:racing-task"],
        ).unwrap(), 1);
        let team = load(&store, &sid).unwrap().unwrap();
        let artifact_key = child_council::root_artifact_revision_key(&team);
        let scope = council_requests::native_task_scope_snapshot(&store, &sid).unwrap();
        let insert = || store.db.execute(
            council_requests::NATIVE_TASK_ADMISSION_SQL,
            rusqlite::params![sid, "native-council-task:racing-task", body,
                request.cycle_id, artifact_key, snapshot, project, scope],
        ).unwrap();
        // Each preflight input can change independently of the native team or
        // task record. SAVEPOINT makes each case exercise the same baseline.
        for (sql, owner) in [
            ("UPDATE sessions SET mode=mode || '-changed' WHERE id=?1", sid.as_str()),
            ("UPDATE sessions SET provider=provider || '-changed' WHERE id=?1", sid.as_str()),
            ("UPDATE sessions SET model=model || '-changed' WHERE id=?1", sid.as_str()),
            ("UPDATE sessions SET reasoning_effort=coalesce(reasoning_effort,'') || '-changed' WHERE id=?1", sid.as_str()),
            ("UPDATE sessions SET worktree_path=coalesce(worktree_path,'') || '/changed' WHERE id=?1", sid.as_str()),
            ("UPDATE sessions SET worktree_branch=coalesce(worktree_branch,'') || '-changed' WHERE id=?1", sid.as_str()),
            ("UPDATE projects SET path=path || '/changed' WHERE id=?1", project.as_str()),
        ] {
            store.db.execute_batch("SAVEPOINT council_scope_change").unwrap();
            assert_eq!(store.db.execute(sql, [owner]).unwrap(), 1);
            assert_eq!(insert(), 0, "stale scope must deny admission: {sql}");
            store.db.execute_batch("ROLLBACK TO council_scope_change; RELEASE council_scope_change").unwrap();
        }
        store.db.execute("UPDATE sessions SET status='paused' WHERE id=?1", [&sid]).unwrap();
        assert_eq!(insert(), 0, "a paused admission window cannot mint authority");
        store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![sid, session.status]).unwrap();
        let mut accepted = team;
        accepted.council_accepted = Some(accepted.council_since);
        save(&store, &mut accepted).unwrap();
        assert_eq!(insert(), 0, "a newly accepted cycle revokes the stale preflight");
        store.db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",
            rusqlite::params![sid, snapshot]).unwrap();
        // Durable ownership can appear after preflight even without a
        // scheduler owner. Both fresh admission and the atomic INSERT must deny.
        let parent = store.create_session(&project, "codex", "default", "plan").unwrap();
        for (owner, key, kind) in [
            (parent.id.as_str(), "native-council-child:123:bot", "council_child"),
            (sid.as_str(), "native-council-revoked-leaf", "council_revoked_leaf"),
        ] {
            store.db.execute(
                "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                 VALUES(?1,?2,?3,'{}',?4)",
                rusqlite::params![owner, key, kind, sid],
            ).unwrap();
            assert!(parent_of(&store, &sid).unwrap().is_none());
            let denied = council_requests::admit_native_task(
                &store, &sid, &project, "racing-task", &"a".repeat(64),
            ).unwrap_err();
            assert!(denied.contains("task-owned or retired reviewers"), "{denied}");
            assert_eq!(insert(), 0, "durable ownership revokes the stale admission preflight");
            store.db.execute(
                "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                rusqlite::params![owner, key],
            ).unwrap();
        }
        // An isolated Channel thread can appear after preflight without a delivery.
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('native-channel-fence','Channel fence',?1,'codex','default','plan',1,1)",
            [&project],
        ).unwrap();
        store.db.execute(
            "INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
             VALUES('native-channel-fence','direct','channel-council:orphaned',?1,1)",
            [&sid],
        ).unwrap();
        assert_eq!(insert(), 0, "isolated Channel ownership revokes the stale preflight");
        store.db.execute("DELETE FROM bot_threads WHERE session_id=?1", [&sid]).unwrap();
        // Flat modes have no child seats. A conflicting reservation that
        // arrives after preflight cannot silently expand the native roster.
        let unexpected_key = format!("native-council-child:{}:unexpected", accepted.council_since);
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,?2,'council_child','{}',?3)",
            rusqlite::params![sid, unexpected_key, parent.id],
        ).unwrap();
        assert_eq!(insert(), 0, "flat Council cannot acquire an unexpected child seat");
        assert!(council_requests::admit_native_task(
            &store, &sid, &project, "racing-task", &"a".repeat(64),
        ).is_err());
        store.db.execute("DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, unexpected_key]).unwrap();
        // A reservation from a previous cycle is history, not a new seat.
        let historical_key = format!("native-council-child:{}:historical", accepted.council_since - 1);
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,?2,'council_child','{}',?3)",
            rusqlite::params![sid, historical_key, parent.id],
        ).unwrap();
        // Positive control: the same immutable candidate and unchanged root
        // still admit exactly once through the production SQL.
        assert_eq!(insert(), 1);
        assert_eq!(insert(), 0);
        // An existing request also loses read/receipt authority while a
        // durable child reservation owns the session.
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,'native-council-child:123:bot','council_child','{}',?2)",
            rusqlite::params![parent.id, sid],
        ).unwrap();
        let denied = council_requests::inspect_native_task(
            &store, &sid, &project, "racing-task", &"a".repeat(64), &request.request_id,
        ).unwrap_err();
        assert!(denied.contains("task-owned or retired reviewers"), "{denied}");
        store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key='native-council-child:123:bot'",
            [&parent.id],
        ).unwrap();
        assert!(council_requests::inspect_native_task(
            &store, &sid, &project, "racing-task", &"a".repeat(64), &request.request_id,
        ).is_ok());
        assert_eq!(store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, "native-council-task:racing-task"],
        ).unwrap(), 1);
        (project, snapshot, request, body, artifact_key, scope)
    };
    // Exercise real native dispatch rather than fabricating a reviewer score.
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("concurrent-reviewer", "security")]
    })).unwrap();
    let store = state.store.lock().unwrap();
    assert!(load(&store, &sid).unwrap().unwrap().workers.iter().any(|w| w.council.is_some()));
    let inserted = store.db.execute(
        council_requests::NATIVE_TASK_ADMISSION_SQL,
        rusqlite::params![sid, "native-council-task:racing-task", body,
            request.cycle_id, artifact_key, snapshot, project, scope],
    ).unwrap();
    assert_eq!(inserted, 0, "a newly dispatched native reviewer invalidates preflight");
    let count: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_native_task'",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(count, 0);
}


#[test]
fn native_task_admission_insert_rejects_changed_child_roster() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for id in ["admission-child-a", "admission-child-b"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![id, project, storage::now()],
            ).unwrap();
        }
        let mut team = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["admission-child-a", "admission-child-b"]
            .into_iter().map(|id| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: id.into(), child_reviewers: 2, child_target: 9.0,
                child_max_rounds: 2,
            }).collect();
        team.config.council = Some(config);
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    start_state(&state, &sid, "Review before child roster changes", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let team = load(&store, &sid).unwrap().unwrap();
    let artifact = "a".repeat(64);
    let request = council_requests::admit_native_task(
        &store, &sid, &project, "child-roster-task", &artifact,
    ).unwrap();
    let key = "native-council-task:child-roster-task";
    let body: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, key], |row| row.get(0),
    ).unwrap();
    assert_eq!(store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, key],
    ).unwrap(), 1);
    let snapshot: String = store.db.query_row(
        "SELECT content FROM architect_teams WHERE session_id=?1",
        [&sid], |row| row.get(0),
    ).unwrap();
    let scope = council_requests::native_task_scope_snapshot(&store, &sid).unwrap();
    let artifact_key = child_council::root_artifact_revision_key(&team);
    let first = format!("native-council-child:{}:admission-child-a", team.council_since);
    let second = format!("native-council-child:{}:admission-child-b", team.council_since);
    let insert = || store.db.execute(
        council_requests::NATIVE_TASK_ADMISSION_SQL,
        rusqlite::params![sid, key, body, request.cycle_id, artifact_key, snapshot, project, scope],
    ).unwrap();
    // Replay the exact persistence boundary with a stale, previously valid
    // candidate. Each mutation changes only the reservation rows, not the
    // root snapshot or the native child artifact pin.
    for sql in [
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2 AND key<>?3",
        "UPDATE architect_requests SET key=key || '-replacement' WHERE parent_session_id=?1 AND key=?2 AND key<>?3",
        "UPDATE architect_requests SET kind='foreign' WHERE parent_session_id=?1 AND key=?2 AND key<>?3",
        "UPDATE architect_requests SET worker_id=(SELECT worker_id FROM architect_requests WHERE parent_session_id=?1 AND key=?3) WHERE parent_session_id=?1 AND key=?2",
        "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id) SELECT parent_session_id,key || '-extra',kind,content,worker_id FROM architect_requests WHERE parent_session_id=?1 AND key=?2 AND key<>?3",
    ] {
        store.db.execute_batch("SAVEPOINT child_roster_change").unwrap();
        assert_eq!(store.db.execute(sql, rusqlite::params![sid, first, second]).unwrap(), 1);
        assert_eq!(insert(), 0, "changed child roster must deny admission: {sql}");
        assert!(council_requests::admit_native_task(
            &store, &sid, &project, "child-roster-task", &artifact,
        ).is_err(), "fresh admission must also reject: {sql}");
        store.db.execute_batch("ROLLBACK TO child_roster_change; RELEASE child_roster_change").unwrap();
    }
    assert_eq!(insert(), 1, "the original valid roster still admits the task");
    assert_eq!(insert(), 0, "the same request cannot be persisted twice");
}

#[test]
fn native_task_receipt_update_rejects_revoked_preflight() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.status = "ready".into();
        team.round = 0;
        save(&store, &mut team).unwrap();
    }
    council::set(&state, &sid, Some(on(9.0, 3, 2))).unwrap();
    start_state(&state, &sid, "Review before concurrent receipt persistence", None, None).unwrap();
    let store = state.store.lock().unwrap();
    let project = store.session(&sid).unwrap().project_id;
    let request = council_requests::admit_native_task(
        &store, &sid, &project, "racing-receipt", &"a".repeat(64),
    ).unwrap();
    let key = "native-council-task:racing-receipt";
    let snapshot: String = store.db.query_row(
        "SELECT content FROM architect_teams WHERE session_id=?1",
        [&sid], |row| row.get(0),
    ).unwrap();
    let raw: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, key], |row| row.get(0),
    ).unwrap();
    // A harmless serialized ledger change exercises the exact shared write
    // predicate without manufacturing a terminal verdict or host observation.
    let mut record: serde_json::Value = serde_json::from_str(&raw).unwrap();
    record["hostChecks"] = json!([]);
    let updated = serde_json::to_string(&record).unwrap();
    assert_ne!(raw, updated);
    let scope = council_requests::native_task_scope_snapshot(&store, &sid).unwrap();
    let persist = || store.db.execute(
        council_requests::NATIVE_TASK_RECEIPT_SQL,
        rusqlite::params![updated, sid, key, raw, snapshot, request.cycle_id, project, scope],
    ).unwrap();
    // Each preflight input can change independently of the native team or
    // task record. SAVEPOINT makes each case exercise the same baseline.
    for (sql, owner) in [
        ("UPDATE sessions SET mode=mode || '-changed' WHERE id=?1", sid.as_str()),
        ("UPDATE sessions SET provider=provider || '-changed' WHERE id=?1", sid.as_str()),
        ("UPDATE sessions SET model=model || '-changed' WHERE id=?1", sid.as_str()),
        ("UPDATE sessions SET reasoning_effort=coalesce(reasoning_effort,'') || '-changed' WHERE id=?1", sid.as_str()),
        ("UPDATE sessions SET worktree_path=coalesce(worktree_path,'') || '/changed' WHERE id=?1", sid.as_str()),
        ("UPDATE sessions SET worktree_branch=coalesce(worktree_branch,'') || '-changed' WHERE id=?1", sid.as_str()),
        ("UPDATE projects SET path=path || '/changed' WHERE id=?1", project.as_str()),
    ] {
        store.db.execute_batch("SAVEPOINT council_scope_change").unwrap();
        assert_eq!(store.db.execute(sql, [owner]).unwrap(), 1);
        assert_eq!(persist(), 0, "stale scope must deny receipt write: {sql}");
        store.db.execute_batch("ROLLBACK TO council_scope_change; RELEASE council_scope_change").unwrap();
    }
    // A session can lose native proof authority without changing the team
    // snapshot or scope fields. The shared CAS must reject a new receipt
    // in every state denied by root_session_allows_council_proof.
    for (status, archived, allowed) in [
        ("paused", false, false), ("stopped", false, false),
        ("error", false, false), ("interrupted", false, false),
        ("running", true, false), ("completed", true, false),
        ("completed", false, true),
    ] {
        store.db.execute_batch("SAVEPOINT council_receipt_lifecycle").unwrap();
        assert_eq!(store.db.execute(
            "UPDATE sessions SET status=?2,archived=?3 WHERE id=?1",
            rusqlite::params![sid, status, archived],
        ).unwrap(), 1);
        assert_eq!(persist(), if allowed { 1 } else { 0 },
            "receipt persistence must honor current root authority: {status}, archived={archived}");
        let actual: String = store.db.query_row(
            "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, key], |row| row.get(0),
        ).unwrap();
        assert_eq!(actual.as_str(), if allowed { updated.as_str() } else { raw.as_str() });
        store.db.execute_batch(
            "ROLLBACK TO council_receipt_lifecycle; RELEASE council_receipt_lifecycle"
        ).unwrap();
    }
    // A display title is not part of the frozen task authority.
    store.db.execute("UPDATE sessions SET title=title || '-renamed' WHERE id=?1", [&sid]).unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    team.objective.push_str(" revised");
    save(&store, &mut team).unwrap();
    assert_eq!(persist(), 0, "changed native team invalidates stale receipt preflight");
    store.db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",
        rusqlite::params![sid, snapshot]).unwrap();
    let parent = store.create_session(&project, "codex", "default", "plan").unwrap();
    for (owner, conflict_key, kind, content) in [
        (sid.as_str(), "duplicate-task", "council_native_task", raw.as_str()),
        (sid.as_str(), "invalid-task", "council_native_task", "invalid JSON"),
        (parent.id.as_str(), "native-council-child:123:bot", "council_child", "{}"),
        (sid.as_str(), "native-council-revoked-leaf", "council_revoked_leaf", "{}"),
    ] {
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
             VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![owner, conflict_key, kind, content, sid],
        ).unwrap();
        assert_eq!(persist(), 0, "concurrent conflicting authority must prevent receipt persistence");
        store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![owner, conflict_key],
        ).unwrap();
    }
    // An isolated Channel thread can appear after preflight without a delivery.
    store.db.execute(
        "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
         VALUES('native-channel-fence','Channel fence',?1,'codex','default','plan',1,1)",
        [&project],
    ).unwrap();
    store.db.execute(
        "INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
         VALUES('native-channel-fence','direct','channel-council:orphaned',?1,1)",
        [&sid],
    ).unwrap();
    assert_eq!(persist(), 0, "isolated Channel ownership revokes the stale preflight");
    store.db.execute("DELETE FROM bot_threads WHERE session_id=?1", [&sid]).unwrap();
    assert_eq!(persist(), 1, "unchanged native authority still allows one write");
    assert_eq!(persist(), 0, "a second writer cannot overwrite the first");
    let stored: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, key], |row| row.get(0),
    ).unwrap();
    assert_eq!(stored, updated);
}

#[test]
fn native_task_terminal_requires_real_completed_reviewer_callbacks() {
    // Exercise the existing worker admission, read-only execution and score
    // extraction, not fabricated scores or a second Council verdict engine.
    let (state, sid) = council_state(on(9.0, 3, 2));
    let (project, artifact, request) = {
        let store = state.store.lock().unwrap();
        let mut team = load(&store, &sid).unwrap().unwrap();
        team.council_since = storage::now();
        team.objective = "Review the pinned native task artifact".into();
        save(&store, &mut team).unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "c".repeat(64);
        let request = council_requests::admit_native_task(
            &store, &sid, &project, "native-approved-task", &artifact,
        ).unwrap();
        (project, artifact, request)
    };
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [
            reviewer_assignment("native-security", "security"),
            reviewer_assignment("native-correctness", "correctness")
        ]
    })).unwrap();
    for (index, score) in [9.4, 9.2].into_iter().enumerate() {
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (run, _) = claim(&state, action);
        assert!(run.config.reviewer_boundary, "reviewer {index} must have native authority");
        assert_eq!(run.config.mode, "plan");
        finish(&state, &run, &format!("Independent review evidence.\nCouncil score: {score}/10"), true);
    }
    {
        let store = state.store.lock().unwrap();
        let inspected = council_requests::inspect_native_task(
            &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
        ).unwrap();
        assert_eq!(inspected.native.status.state, "passed");
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
        ).is_err(), "a running team has no terminal verified completion");
    }
    call(&state, &sid, "pandacode_finish_team", json!({"summary":"Reviewed."})).unwrap();
    let store = state.store.lock().unwrap();
    // Reconstruct a legacy/conflicting sibling request directly in storage.
    // Even a legitimate completed native Council must not let its approval
    // certify two distinct task/artifact identities.
    let raw: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND key='native-council-task:native-approved-task'",
        [&sid], |row| row.get(0),
    ).unwrap();
    let mut sibling: serde_json::Value = serde_json::from_str(&raw).unwrap();
    sibling["request"]["requestId"] = json!("legacy-sibling-request");
    sibling["request"]["assignmentKey"] = json!("legacy-sibling-task");
    sibling["request"]["artifactSha256"] = json!("d".repeat(64));
    store.db.execute(
        "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
         VALUES(?1,'native-council-task:legacy-sibling-task','council_native_task',?2,?1)",
        rusqlite::params![sid, sibling.to_string()],
    ).unwrap();
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap_err().contains("multiple or invalid task assignments"),
        "the read-only consumer must not see a verified pass for an ambiguous cycle");
    let denied = council_requests::record_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap_err();
    assert!(denied.contains("multiple or invalid task assignments"), "{denied}");
    store.db.execute(
        "DELETE FROM architect_requests
         WHERE parent_session_id=?1 AND key='native-council-task:legacy-sibling-task'",
        [&sid],
    ).unwrap();
    let receipt = council_requests::record_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(receipt.outcome, "passed");
    assert_eq!(receipt.lowest_verified_score, 9.2);
    assert_eq!(receipt.request_id, request.request_id);
    assert_eq!(receipt.schema_version, 2);
    assert_eq!(receipt.project_id, project);
    assert_eq!(receipt.assignment_key, "native-approved-task");
    assert_eq!(receipt.artifact_sha256, artifact);
    assert_eq!(receipt.policy_sha256, request.policy_sha256);
    assert_eq!(receipt.task_scope_sha256, request.task_scope_sha256);
    assert_eq!(receipt.reviewed_round, Some(1));
    assert_eq!(receipt.evidence_sha256.len(), 64);
    assert_eq!(council_requests::record_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap(), receipt, "a repeated settlement cannot mint another receipt");
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap(), receipt);
    // A native verdict cannot be replayed across a change in execution
    // permission mode or checkout branch, even when the original reviewers
    // and their independently recorded scores are still intact.
    let original_session = store.session(&sid).unwrap();
    for (sql, reason) in [
        ("UPDATE sessions SET mode=CASE WHEN mode='full' THEN 'plan' ELSE 'full' END WHERE id=?1", "permission mode"),
        ("UPDATE sessions SET worktree_branch='foreign-review-branch' WHERE id=?1", "checkout branch"),
    ] {
        store.db.execute(sql, [&sid]).unwrap();
        let denied = council_requests::read_native_terminal(
            &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
        ).unwrap_err();
        assert!(denied.contains("council_task_stale"), "{reason}: {denied}");
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
        ).is_err(), "{reason} must not mint another terminal receipt");
        store.db.execute(
            "UPDATE sessions SET mode=?2,worktree_branch=?3 WHERE id=?1",
            rusqlite::params![&sid, &original_session.mode, &original_session.worktree_branch],
        ).unwrap();
        assert_eq!(council_requests::read_native_terminal(
            &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
        ).unwrap(), receipt, "restoring the frozen scope recovers the same receipt");
    }
    // Simulate the losing native consumer after its stale CAS: only a
    // genuinely identical winning terminal proof is idempotently reusable.
    assert_eq!(council_requests::resolve_native_terminal_collision(
        &store, &sid, &project, "native-approved-task", &artifact,
        &request.request_id, &receipt,
    ).unwrap(), receipt);
    let mut forged_winner = receipt.clone();
    forged_winner.policy_sha256 = "0".repeat(64);
    assert!(council_requests::resolve_native_terminal_collision(
        &store, &sid, &project, "native-approved-task", &artifact,
        &request.request_id, &forged_winner,
    ).unwrap_err().contains("council_task_conflict"));
    assert!(council_requests::resolve_native_terminal_collision(
        &store, &sid, "foreign-project", "native-approved-task", &artifact,
        &request.request_id, &receipt,
    ).is_err(), "a foreign consumer cannot reuse a native settlement");
    // Old v1 records remain readable only when their existing native proof
    // revalidates. A v2 receipt cannot silently change a task/policy pin.
    let original_raw: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND key='native-council-task:native-approved-task'",
        [&sid], |row| row.get(0),
    ).unwrap();
    let mut legacy: serde_json::Value = serde_json::from_str(&original_raw).unwrap();
    let fields = legacy["receipt"].as_object_mut().unwrap();
    fields.insert("schemaVersion".into(), json!(1));
    for field in ["projectId", "assignmentKey", "artifactSha256", "policySha256",
                  "taskScopeSha256", "reviewedRound"] {
        fields.remove(field);
    }
    store.db.execute(
        "UPDATE architect_requests SET content=?1 WHERE parent_session_id=?2
         AND key='native-council-task:native-approved-task'",
        rusqlite::params![legacy.to_string(), sid],
    ).unwrap();
    let historical = council_requests::read_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(historical.schema_version, 1);
    assert_eq!(historical.evidence_sha256, receipt.evidence_sha256);
    assert_eq!(council_requests::record_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap(), historical);
    let mut forged: serde_json::Value = serde_json::from_str(&original_raw).unwrap();
    forged["receipt"]["policySha256"] = json!("0".repeat(64));
    store.db.execute(
        "UPDATE architect_requests SET content=?1 WHERE parent_session_id=?2
         AND key='native-council-task:native-approved-task'",
        rusqlite::params![forged.to_string(), sid],
    ).unwrap();
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap_err().contains("council_task_stale"));
    store.db.execute(
        "UPDATE architect_requests SET content=?1 WHERE parent_session_id=?2
         AND key='native-council-task:native-approved-task'",
        rusqlite::params![original_raw, sid],
    ).unwrap();
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap(), receipt);

    // A project relink preserves its ID and the session's worktree fields.
    // It must not preserve a task's checkout authority or terminal verdict.
    assert_eq!(request.schema_version, 3);
    let original_path = store.project(&project).unwrap().path;
    let other_root = std::env::temp_dir().join(format!("council-relinked-{}", storage::id()));
    std::fs::create_dir(&other_root).unwrap();
    store.relink_project(&project, &other_root).unwrap();
    let denied = council_requests::read_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap_err();
    assert!(denied.contains("council_task_stale"), "{denied}");
    assert!(council_requests::inspect_native_task(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).is_err());
    assert!(council_requests::record_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).is_err());
    store.relink_project(&project, std::path::Path::new(&original_path)).unwrap();
    std::fs::remove_dir(&other_root).unwrap();
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).unwrap(), receipt, "restoring the pinned checkout restores the same receipt");

    // Even a persisted terminal receipt cannot authorize a changed objective.
    let mut tampered = load(&store, &sid).unwrap().unwrap();
    tampered.objective.push_str(" after approval");
    save(&store, &mut tampered).unwrap();
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, "native-approved-task", &artifact, &request.request_id,
    ).is_err());
    assert!(council_requests::resolve_native_terminal_collision(
        &store, &sid, &project, "native-approved-task", &artifact,
        &request.request_id, &receipt,
    ).is_err(), "an old receipt cannot win a CAS race after objective drift");
}


#[test]
fn native_child_progress_callbacks_require_live_grants_and_allow_waiting_completion() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["activity-security", "activity-architecture"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut policy = on(9.0, 3, 0);
        policy.nested_bot_reviewers = ["activity-security", "activity-architecture"]
            .iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(policy);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Review the immutable artifact", None, None).unwrap();
    dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit real nested reviewers"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    {
        let store = state.store.lock().unwrap();
        child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
        store.db.execute(
            "UPDATE sessions SET status='waiting' WHERE id=?1", [&launch.sid],
        ).unwrap();
        let updated = record_activity(&store, &launch.sid, &launch.admission)
            .expect("a legitimate native progress event may report waiting");
        assert_eq!(updated.workers.iter().find(|worker|
            worker.session_id == launch.sid).unwrap().status, "waiting");
        child_council::authorize_leaf(&store, &launch.sid, &launch.admission)
            .expect("waiting remains an active, previously issued native reviewer");
        // The same previously issued grant cannot authorize a different
        // checkout under the same persistent project ID.
        let project = store.session(&sid).unwrap().project_id;
        let original_path = store.project(&project).unwrap().path;
        let other_root = std::env::temp_dir().join(format!("child-callback-relinked-{}", storage::id()));
        std::fs::create_dir(&other_root).unwrap();
        let before_relink = serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap(),
        ).unwrap();
        store.relink_project(&project, &other_root).unwrap();
        assert!(child_council::authorize_leaf(&store, &launch.sid, &launch.admission).is_err());
        assert!(record_activity(&store, &launch.sid, &launch.admission).is_none());
        assert_eq!(serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap(),
        ).unwrap(), before_relink);
        store.relink_project(&project, std::path::Path::new(&original_path)).unwrap();
        std::fs::remove_dir(&other_root).unwrap();
        child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
        // Simulate a delayed callback after native root interruption while
        // the persisted child snapshot still says running. A progress event
        // must not update the child even though its generation still matches.
        let original_root_status = store.session(&sid).unwrap().status;
        store.db.execute(
            "UPDATE sessions SET status='interrupted' WHERE id=?1", [&sid],
        ).unwrap();
        store.db.execute(
            "UPDATE sessions SET status='running' WHERE id=?1", [&launch.sid],
        ).unwrap();
        let before = serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap(),
        ).unwrap();
        assert!(record_activity(&store, &launch.sid, &launch.admission).is_none(),
            "a revoked native root must reject a delayed progress callback");
        assert_eq!(serde_json::to_value(
            load(&store, &launch.admission.parent).unwrap().unwrap(),
        ).unwrap(), before, "revoked progress must not mutate child state");
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![&sid, original_root_status],
        ).unwrap();
        store.db.execute(
            "UPDATE sessions SET status='waiting' WHERE id=?1", [&launch.sid],
        ).unwrap();
        store.message(&launch.sid, "assistant", "Independent check.\nCouncil score: 9.5/10").unwrap();
    }
    completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    let store = state.store.lock().unwrap();
    let child = load(&store, &launch.admission.parent).unwrap().unwrap();
    let leaf = child.workers.iter().find(|worker| worker.session_id == launch.sid).unwrap();
    assert_eq!(leaf.status, "completed", "an active waiting reviewer can finish");
    assert_eq!(leaf.council.as_ref().unwrap().score, Some(9.5));
}

#[test]
fn child_council_admits_real_read_only_native_leaves_only_after_root_review_barrier() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for (bot, role) in [("security-child", "Security analysis"), ("architecture-child", "Architecture review")] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at,role,instructions)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3,?4,'private bot instruction marker')",
                rusqlite::params![bot, project, storage::now(), role],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter().map(|bot|
            council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (root, _) = start_state(&state, &sid, "Review the frozen project", None, None).unwrap();
    {
        let store = state.store.lock().unwrap();
        assert!(child_council::inspect(&store, &root).unwrap()
            .iter().all(|view| view.status == "blocked_until_native_child_review"));
        assert!(store.db.query_row(
            "SELECT COUNT(*) FROM architect_workers WHERE parent_session_id IN
             (SELECT worker_id FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child')",
            [&sid], |row| row.get::<_, i64>(0),
        ).unwrap() == 0, "the root objective cannot launch speculative child reviews");
    }
    // Even while the underlying native session remains live, a paused or
    // superseded persisted root must not admit leaves using an older snapshot.
    {
        let store = state.store.lock().unwrap();
        let current = load(&store, &sid).unwrap().unwrap();
        let raw = |id: &str| -> String {
            store.db.query_row("SELECT content FROM architect_teams WHERE session_id=?1",
                [id], |row| row.get(0)).unwrap()
        };
        let root_before = raw(&sid);
        let children = child_council::inspect(&store, &current).unwrap();
        let child_before: Vec<_> = children.iter().map(|child|
            (child.child_session_id.clone(), raw(&child.child_session_id))).collect();
        let counts = || -> (i64, i64, i64) {
            (
                store.db.query_row("SELECT COUNT(*) FROM architect_requests", [], |row| row.get(0)).unwrap(),
                store.db.query_row("SELECT COUNT(*) FROM architect_workers", [], |row| row.get(0)).unwrap(),
                store.db.query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0)).unwrap(),
            )
        };
        let before = counts();
        for field in ["status", "generation", "revision", "cycle", "objective", "policy"] {
            let mut replacement = current.clone();
            match field {
                "status" => replacement.status = "paused".into(),
                "generation" => replacement.generation += 1,
                "revision" => replacement.revision += 1,
                "cycle" => replacement.council_since += 1,
                "objective" => replacement.objective.push_str(" (superseded)"),
                "policy" => replacement.config.council.as_mut().unwrap().target = 9.5,
                _ => unreachable!(),
            }
            let changed = serde_json::to_string(&replacement).unwrap();
            store.db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",
                rusqlite::params![&sid, &changed]).unwrap();
            let denial = child_council::admit_leaves(&store, &current)
                .expect_err("stale root cannot admit child leaves");
            assert!(denial.contains(if field == "status" {
                "child_council_revoked"
            } else { "child_council_stale" }), "{field}: {denial}");
            assert_eq!(raw(&sid), changed, "stale admission cannot overwrite the root");
            assert_eq!(counts(), before, "stale admission cannot allocate native authority");
            for (id, content) in &child_before {
                assert_eq!(&raw(id), content, "{field}: child reservation changed");
            }
            store.db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",
                rusqlite::params![&sid, &root_before]).unwrap();
        }
        assert_eq!(raw(&sid), root_before);
        assert_eq!(counts(), before);
    }
    // A copied sibling snapshot must never mint grants or save state under
    // the sibling's ID, even when both reserved configurations are identical.
    let (child_id, sibling_id, original, foreign, sibling_before, root_before, requests_before, workers_before) = {
        let store = state.store.lock().unwrap();
        let children = child_council::inspect(&store, &root).unwrap();
        let child_id = children[0].child_session_id.clone();
        let sibling_id = children[1].child_session_id.clone();
        let raw = |id: &str| -> String {
            store.db.query_row("SELECT content FROM architect_teams WHERE session_id=?1",
                [id], |row| row.get(0)).unwrap()
        };
        let original = raw(&child_id);
        let sibling_before = raw(&sibling_id);
        let root_before = raw(&sid);
        let requests_before: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests", [], |row| row.get(0)).unwrap();
        let workers_before: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_workers", [], |row| row.get(0)).unwrap();
        let mut foreign = load(&store, &child_id).unwrap().unwrap();
        foreign.session_id = sibling_id.clone();
        let foreign = serde_json::to_string(&foreign).unwrap();
        store.db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",
            rusqlite::params![child_id, foreign]).unwrap();
        assert!(load(&store, &child_id).unwrap_err().contains("session identity mismatch"));
        assert!(child_council::inspect(&store, &root).unwrap_err().contains("session identity mismatch"));
        (child_id, sibling_id, original, foreign, sibling_before, root_before, requests_before, workers_before)
    };
    let denial = dispatch_state(
        &state, &sid, root.generation, "pandacode_finish_team",
        json!({"summary":"Reject an aliased reservation."}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap_err();
    assert!(denial.contains("session identity mismatch"), "{denial}");
    {
        let store = state.store.lock().unwrap();
        let raw = |id: &str| -> String {
            store.db.query_row("SELECT content FROM architect_teams WHERE session_id=?1",
                [id], |row| row.get(0)).unwrap()
        };
        assert_eq!(raw(&child_id), foreign);
        assert_eq!(raw(&sibling_id), sibling_before);
        assert_eq!(raw(&sid), root_before);
        assert_eq!(store.db.query_row("SELECT COUNT(*) FROM architect_requests",
            [], |row| row.get::<_, i64>(0)).unwrap(), requests_before);
        assert_eq!(store.db.query_row("SELECT COUNT(*) FROM architect_workers",
            [], |row| row.get::<_, i64>(0)).unwrap(), workers_before);
        store.db.execute("UPDATE architect_teams SET content=?2 WHERE session_id=?1",
            rusqlite::params![child_id, original]).unwrap();
        assert_eq!(child_council::inspect(&store, &root).unwrap().len(), 2);
    }
    let (answer, _) = dispatch_state(
        &state, &sid, root.generation, "pandacode_finish_team",
        json!({"summary":"Ready for independent review."}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(answer["completed"], false, "a reserved leaf is not root approval");
    let inspected = {
        let store = state.store.lock().unwrap();
        child_council::inspect(&store, &load(&store, &sid).unwrap().unwrap()).unwrap()
    };
    assert_eq!(inspected.len(), 2);
    assert!(inspected.iter().all(|view| view.status == "reviewing"));
    // A pending first child must not conceal a revoked sibling or an
    // unexpected reservation from the root scheduler's parking decision.
    {
        let store = state.store.lock().unwrap();
        let current = load(&store, &sid).unwrap().unwrap();
        assert!(child_council::has_pending_leaves(&store, &current).unwrap());
        let sibling_key = format!("native-council-child:{}:architecture-child",
            current.council_since);
        let foreign_key = format!("native-council-child:{}:unselected-child",
            current.council_since);
        let snapshot = || -> Vec<String> {
            inspected.iter().map(|child| store.db.query_row(
                "SELECT content FROM architect_teams WHERE session_id=?1",
                [&child.child_session_id], |row| row.get(0),
            ).unwrap()).collect()
        };
        let before = snapshot();
        assert_eq!(store.db.execute(
            "UPDATE architect_requests SET kind='foreign_kind'
             WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, sibling_key],
        ).unwrap(), 1);
        assert!(child_council::has_pending_leaves(&store, &current)
            .unwrap_err().contains("conflicting native kind"));
        assert_eq!(snapshot(), before);
        assert_eq!(store.db.execute(
            "UPDATE architect_requests SET kind='council_child'
             WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, sibling_key],
        ).unwrap(), 1);
        record_request(&store, &sid, &foreign_key, "foreign_kind",
            "{}", "foreign-native-owner").unwrap();
        assert!(child_council::has_pending_leaves(&store, &current)
            .unwrap_err().contains("reservation roster changed"));
        assert_eq!(snapshot(), before);
        assert_eq!(store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, foreign_key],
        ).unwrap(), 1);
        assert!(child_council::has_pending_leaves(&store, &current).unwrap());
        assert_eq!(snapshot(), before);
    }
    assert!(inspected.iter().all(|view| view.observed_leaf_usage.as_ref().is_some_and(|usage|
        usage.unique_attempts == 2 && usage.token_count.is_none() && usage.cost_amount.is_none())));
    let mut distinct = std::collections::HashSet::new();
    for view in &inspected {
        let store = state.store.lock().unwrap();
        let child = load(&store, &view.child_session_id).unwrap().unwrap();
        assert_eq!(child.workers.len(), 2);
        assert_eq!(child.council_since, root.council_since);
        assert!(child.workers.iter().all(|w| w.read_only && w.files.is_empty()
            && w.council.as_ref().is_some_and(|seat| seat.round == 1)
            && w.reviewer_binding.as_ref().is_some_and(|binding|
                reviewer_security::validate_recorded_authority(&store, &child.session_id, binding).is_ok())));
        let (specialty, other) = if view.bot_id == "security-child" {
            ("Security analysis", "Architecture review")
        } else {
            assert_eq!(view.bot_id, "architecture-child");
            ("Architecture review", "Security analysis")
        };
        for worker in &child.workers {
            assert!(worker.assignment.contains(&format!("Selected bot review specialty: \"{specialty}\"")));
            assert!(!worker.assignment.contains(other));
            assert!(!worker.assignment.contains("private bot instruction marker"));
            assert_eq!(store.session(&worker.session_id).unwrap().task_description, worker.assignment);
            assert!(distinct.insert(worker.session_id.clone()));
            assert_eq!(parent_of(&store, &worker.session_id).unwrap().as_deref(),
                Some(child.session_id.as_str()));
            assert_eq!(store.session(&worker.session_id).unwrap().mode, "plan");
            assert!(parent_of(&store, &worker.session_id).unwrap().is_some());
        }
        drop(store);
        assert!(start_state(&state, &view.child_session_id, "Take over", None, None)
            .unwrap_err().contains("child_council_denied"));
    }
    assert_eq!(distinct.len(), 4);
    // Swapping two genuine sibling sessions preserves parent ownership, native
    // grants, provider/model, and per-child session counts. It must nevertheless
    // fail before either reviewer can launch, report or become root evidence.
    {
        let store = state.store.lock().unwrap();
        let child_id = &inspected[0].child_session_id;
        let mut child = load(&store, child_id).unwrap().unwrap();
        let original_sessions = [
            child.workers[0].session_id.clone(),
            child.workers[1].session_id.clone(),
        ];
        child.workers[0].session_id = original_sessions[1].clone();
        child.workers[1].session_id = original_sessions[0].clone();
        save(&store, &mut child).unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let denial = child_council::inspect(&store, &root).unwrap_err();
        assert!(denial.contains("native leaf identity no longer matches issued ownership"),
            "{denial}");
        child.workers[0].session_id = original_sessions[0].clone();
        child.workers[1].session_id = original_sessions[1].clone();
        save(&store, &mut child).unwrap();
        assert_eq!(child_council::inspect(&store, &root).unwrap().len(), 2,
            "restoring exact native issuance must preserve legitimate child reviews");

        // Independent native grants also bind the exact issued leaf prompt.
        // Even matching edits to the worker and session cannot change it.
        let leaf_id = child.workers[0].session_id.clone();
        let original_assignment = child.workers[0].assignment.clone();
        let original_effort = child.workers[0].reasoning_effort.clone();
        // A legacy or partially restored child grant without the issued prompt
        // digest cannot authenticate a new or resumed task-bound review.
        let grant_key = format!("native-reviewer-authority:{}", child.workers[0].id);
        let original_grant: String = store.db.query_row(
            "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![child_id, grant_key], |row| row.get(0),
        ).unwrap();
        let mut unbound: serde_json::Value = serde_json::from_str(&original_grant).unwrap();
        assert!(unbound.as_object_mut().unwrap().remove("childAssignmentSha256").is_some());
        let unbound = serde_json::to_string(&unbound).unwrap();
        store.db.execute(
            "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![child_id, grant_key, unbound],
        ).unwrap();
        let binding = child.workers[0].reviewer_binding.as_ref().unwrap();
        assert!(reviewer_security::validate_recorded_child_authority(
            &store, child_id, binding, &original_assignment,
        ).unwrap_err().contains("native child assignment"));
        assert!(child_council::inspect(&store, &root).is_err(),
            "an unbound child prompt cannot authenticate root evidence");
        assert!(child_council::next_leaf_launch(&store, &Default::default(), &root).is_err(),
            "a missing immutable assignment digest must not issue a provider launch");
        assert_eq!(load(&store, child_id).unwrap().unwrap().workers[0].status, "queued");
        store.db.execute(
            "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![child_id, grant_key, original_grant],
        ).unwrap();
        assert!(child_council::inspect(&store, &root).is_ok());
        store.db.execute(
            "UPDATE sessions SET task_description='Review an unrelated task' WHERE id=?1",
            [&leaf_id],
        ).unwrap();
        assert!(child_council::inspect(&store, &root).is_err());
        child.workers[0].assignment = "Review an unrelated task".into();
        save(&store, &mut child).unwrap();
        assert!(child_council::inspect(&store, &root).is_err());
        assert!(child_council::next_leaf_launch(&store, &Default::default(), &root).is_err());
        store.db.execute(
            "UPDATE sessions SET task_description=?2 WHERE id=?1",
            rusqlite::params![leaf_id, original_assignment],
        ).unwrap();
        child.workers[0].assignment = original_assignment;
        child.workers[0].resume_prompt = Some("Use unrelated task context".into());
        save(&store, &mut child).unwrap();
        assert!(child_council::next_leaf_launch(&store, &Default::default(), &root).is_err());
        child.workers[0].resume_prompt = Some(council::SCORE_PROMPT.into());
        save(&store, &mut child).unwrap();
        assert!(child_council::inspect(&store, &root).is_ok(),
            "native score nudges remain permitted");
        child.workers[0].resume_prompt = None;
        child.workers[0].reasoning_effort = Some("changed-effort".into());
        store.db.execute(
            "UPDATE sessions SET reasoning_effort='changed-effort' WHERE id=?1",
            [&leaf_id],
        ).unwrap();
        save(&store, &mut child).unwrap();
        assert!(child_council::inspect(&store, &root).is_err(),
            "matching edited worker/session effort cannot replace the coordinator pin");
        child.workers[0].reasoning_effort = original_effort.clone();
        store.db.execute(
            "UPDATE sessions SET reasoning_effort=?2 WHERE id=?1",
            rusqlite::params![leaf_id, original_effort],
        ).unwrap();
        save(&store, &mut child).unwrap();
        assert_eq!(child_council::inspect(&store, &root).unwrap().len(), 2);
        assert_eq!(child.workers[0].status, "queued");
    }
    let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    assert!(distinct.contains(&launch.sid), "only an admitted child leaf is scheduled");
    // An authenticated worker identity alone must not authorize a different
    // prompt, an implicit task restart, or an unrelated attachment. Exercise
    // the actual provider preparation boundary before any turn is persisted.
    {
        let (before, messages, status) = {
            let store = state.store.lock().unwrap();
            (serde_json::to_value(load(&store, &launch.admission.parent).unwrap()).unwrap(),
                store.db.query_row("SELECT COUNT(*) FROM messages WHERE session_id=?1",
                    [&launch.sid], |row| row.get::<_, i64>(0)).unwrap(),
                store.session(&launch.sid).unwrap().status)
        };
        for (text, images, cloud_attach) in [
            (Some("Review a different artifact".into()), Vec::new(), false),
            (None, Vec::new(), false),
            (Some(launch.prompt.clone()), vec![std::path::PathBuf::from("unrelated.png")], false),
            (Some(launch.prompt.clone()), Vec::new(), true),
        ] {
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let denied = crate::prepare_task_run_in_project(
                &state, launch.sid.clone(), text, images, tx,
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                crate::RunAdmission {
                    team: Some(launch.admission.clone()), cloud_attach, ..Default::default()
                },
            ).err().expect("unissued child launch input must be rejected");
            assert!(denied.contains("child_council_denied: launch input"), "{denied}");
        }
        let store = state.store.lock().unwrap();
        assert_eq!(serde_json::to_value(load(&store, &launch.admission.parent).unwrap()).unwrap(), before);
        assert_eq!(store.db.query_row("SELECT COUNT(*) FROM messages WHERE session_id=?1",
            [&launch.sid], |row| row.get::<_, i64>(0)).unwrap(), messages);
        assert_eq!(store.session(&launch.sid).unwrap().status, status);
        validate_child_launch_input(&store, &launch.sid, Some(&launch.admission),
            Some(launch.prompt.as_str()), false).unwrap();
    }
    assert!(!state.agents.lock().unwrap().contains_key(&launch.sid));
    {
        let store = state.store.lock().unwrap();
        validate_admission(&store, &launch.sid, Some(&launch.admission)).unwrap();
        assert!(reviewer_policy(&store, &launch.sid, Some(&launch.admission)).unwrap().is_some());
        assert!(validate_admission(&store, &launch.admission.parent, Some(&launch.admission)).is_err(),
            "the child coordinator is never an independently scored reviewer");

        // The provider-facing prompt must not import mutable coordination
        // data into an otherwise authenticated, isolated child reviewer.
        let child = load(&store, &launch.admission.parent).unwrap().unwrap();
        let leaf = child.workers.iter().find(|w| w.session_id == launch.sid).unwrap();
        coordination::notes::ensure(&store).unwrap();
        store.db.execute(
            "INSERT INTO architect_notes(parent_session_id,key,value,author,updated_at,rev)
             VALUES(?1,'foreign-review-note','unissued note marker','architect',?2,1)",
            rusqlite::params![&child.session_id, storage::now()],
        ).unwrap();
        store.db.execute(
            "INSERT INTO architect_messages(parent_session_id,sender,recipient,request_key,content,created_at)
             VALUES(?1,'architect',?2,'foreign-review-mail','unissued mailbox marker',?3)",
            rusqlite::params![&child.session_id, &leaf.id, storage::now()],
        ).unwrap();
        // The generic coordination path really would include both inputs.
        // This control also ensures the fixture is not vacuously passing.
        let actor = coordination::Actor::resolve(&child, &launch.sid).unwrap();
        let (generic, _) = coordination::context(&store, &child, &actor, 0, true).unwrap();
        assert!(generic.contains("unissued note marker"));
        assert!(generic.contains("unissued mailbox marker"));
        store.db.execute(
            "DELETE FROM architect_mailbox_cursors WHERE parent_session_id=?1 AND actor=?2",
            rusqlite::params![&child.session_id, &leaf.id],
        ).unwrap();
        for _ in 0..2 {
            let prepared = prompt(&store, &launch.sid, &launch.prompt, Some(&launch.admission)).unwrap();
            assert!(prepared.contains(&launch.prompt), "the immutable issued review remains present");
            assert!(!prepared.contains("unissued note marker"));
            assert!(!prepared.contains("unissued mailbox marker"));
            assert!(!prepared.contains("Team coordination:"));
            let cursors: i64 = store.db.query_row(
                "SELECT COUNT(*) FROM architect_mailbox_cursors WHERE parent_session_id=?1 AND actor=?2",
                rusqlite::params![&child.session_id, &leaf.id], |row| row.get(0),
            ).unwrap();
            assert_eq!(cursors, 0, "a native child review must not consume unrelated mailbox state");
        }
        store.db.execute("DELETE FROM architect_notes WHERE parent_session_id=?1 AND key='foreign-review-note'",
            [&child.session_id]).unwrap();
        store.db.execute("DELETE FROM architect_messages WHERE parent_session_id=?1 AND request_key='foreign-review-mail'",
            [&child.session_id]).unwrap();
    }
    {
        let store = state.store.lock().unwrap();
        store.message(&launch.sid, "assistant", "Independent findings.\nCouncil score: 9.5/10").unwrap();
    }
    completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    let store = state.store.lock().unwrap();
    let child = load(&store, &launch.admission.parent).unwrap().unwrap();
    let leaf = child.workers.iter().find(|leaf| leaf.session_id == launch.sid).unwrap();
    assert_eq!(leaf.status, "completed");
    assert_eq!(leaf.council.as_ref().unwrap().score, Some(9.5));
    assert_eq!(council::status(&load(&store, &sid).unwrap().unwrap()).unwrap().state, "blocked",
        "child scores without a composite receipt can never approve the root");
    drop(store);
    control_state(&state, &sid, "pause").unwrap();
    let before = {
        let store = state.store.lock().unwrap();
        load(&store, &launch.admission.parent).unwrap().unwrap()
    };
    completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    let after = {
        let store = state.store.lock().unwrap();
        load(&store, &launch.admission.parent).unwrap().unwrap()
    };
    assert_eq!(serde_json::to_value(before).unwrap(), serde_json::to_value(after).unwrap(),
        "a late callback after root stoppage cannot mutate a child Council");
    // The only way to bypass the missing composite receipt is an explicitly
    // attributed user acceptance; it does not synthesize a passed Council.
    control_state(&state, &sid, "resume").unwrap();
    council::accept(&state, &sid).unwrap();
    let resumed = {
        let store = state.store.lock().unwrap();
        load(&store, &sid).unwrap().unwrap()
    };
    assert_eq!(council::status(&resumed).unwrap().state, "accepted");
    assert!(council::finish_refusal(&resumed).is_none(),
        "an explicit user acceptance remains a distinct terminal exception");
    let (answer, _) = dispatch_state(
        &state, &sid, resumed.generation, "pandacode_finish_team",
        json!({"summary":"User explicitly accepted an incomplete nested review."}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(answer["completed"], true);
    let final_team = {
        let store = state.store.lock().unwrap();
        load(&store, &sid).unwrap().unwrap()
    };
    assert_eq!(final_team.council_accepted, Some(final_team.council_since));
    assert_eq!(final_team.status, "completed");
    assert!(!council::inspection(&final_team, false).unwrap().verified_pass);
}


/// Exercise the persisted metadata, not just the JSON payload. An occupied
/// native request slot must never be interpreted as absent or reassigned.
fn assert_child_receipt_metadata_is_bound(
    store: &Store, root: &TeamSnapshot, key: &str,
) {
    let (kind, owner): (String, String) = store.db.query_row(
        "SELECT kind,worker_id FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![root.session_id, key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap();
    for (changed_kind, changed_owner) in [
        ("foreign_kind", owner.as_str()),
        (kind.as_str(), "foreign-native-owner"),
    ] {
        store.db.execute(
            "UPDATE architect_requests SET kind=?3,worker_id=?4
             WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![root.session_id, key, changed_kind, changed_owner],
        ).unwrap();
        assert!(!verified_council_pass(store, root),
            "foreign receipt metadata must revoke the verified Council pass");
        assert!(child_council::inspect(store, root).unwrap_err()
            .contains("receipt kind or native ownership changed"));
        store.db.execute(
            "UPDATE architect_requests SET kind=?3,worker_id=?4
             WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![root.session_id, key, kind, owner],
        ).unwrap();
        assert!(child_council::inspect(store, root).is_ok());
    }
}

/// A pending sibling is not a license to skip validation of an occupied
/// later phase receipt. The native verifier must distinguish pending from
/// corrupt regardless of the order of configured child reviewers.
fn assert_pending_child_does_not_hide_conflicting_sibling(
    store: &Store, root: &TeamSnapshot, s3: bool,
) {
    let prefix = if s3 { "native-council-child-s3-receipt" }
        else { "native-council-child-s2-receipt" };
    let choices = &root.config.council.as_ref().unwrap().nested_bot_reviewers;
    assert_eq!(choices.len(), 2);
    let first = format!("{prefix}:{}:{}", root.council_since, choices[0].bot_id);
    let second = format!("{prefix}:{}:{}", root.council_since, choices[1].bot_id);
    let held = format!("test-held-{first}");
    let verify = || {
        if s3 {
            child_council::verified_s3_receipts(store, root).map(|r| r.is_some())
        } else {
            child_council::verified_s2_receipts(store, root).map(|r| r.is_some())
        }
    };
    assert!(verify().unwrap());
    assert!(child_council::inspect(store, root).is_ok());
    assert_eq!(store.db.execute(
        "UPDATE architect_requests SET key=?3 WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![root.session_id, first, held],
    ).unwrap(), 1);
    assert!(!verify().unwrap(), "a missing phase receipt remains pending");
    assert!(child_council::inspect(store, root).is_ok(),
        "pending phase evidence must remain inspectable");
    let unexpected = format!("{prefix}:{}:unselected-bot", root.council_since);
    record_request(store, &root.session_id, &unexpected, "foreign_kind",
        "{}", "foreign-native-owner").unwrap();
    assert!(verify().unwrap_err().contains("unexpected"),
        "a pending wave must not conceal an occupied unselected receipt key");
    assert!(child_council::inspect(store, root).unwrap_err().contains("unexpected"),
        "the shared inspector must reject the same conflicting namespace");
    assert!(!verified_council_pass(store, root));
    assert_eq!(store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![root.session_id, unexpected],
    ).unwrap(), 1);
    assert!(!verify().unwrap());
    assert!(child_council::inspect(store, root).is_ok());
    let owner: String = store.db.query_row(
        "SELECT worker_id FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![root.session_id, second], |row| row.get(0),
    ).unwrap();
    assert_eq!(store.db.execute(
        "UPDATE architect_requests SET worker_id='foreign-native-owner'
         WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![root.session_id, second],
    ).unwrap(), 1);
    assert!(verify().unwrap_err().contains("receipt kind or native ownership changed"),
        "a missing earlier sibling must not hide conflicting phase evidence");
    assert!(!verified_council_pass(store, root));
    store.db.execute(
        "UPDATE architect_requests SET worker_id=?3 WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![root.session_id, second, owner],
    ).unwrap();
    assert!(!verify().unwrap());
    store.db.execute(
        "UPDATE architect_requests SET key=?3 WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![root.session_id, held, first],
    ).unwrap();
    assert!(verify().unwrap());
    assert!(verified_council_pass(store, root));

    // A completed wave must reject extra keys in either reserved namespace,
    // even if their metadata claims an unrelated request kind.
    for (reserved, phase_receipt) in [
        (prefix, true),
        ("native-council-parent-seat", false),
    ] {
        let unexpected = format!("{reserved}:{}:unselected-bot", root.council_since);
        record_request(store, &root.session_id, &unexpected, "foreign_kind",
            "{}", "foreign-native-owner").unwrap();
        if phase_receipt {
            assert!(verify().unwrap_err().contains("unexpected"));
        } else {
            assert!(child_council::verified_parent_seats(store, root)
                .unwrap_err().contains("unexpected"));
        }
        assert!(!verified_council_pass(store, root));
        assert!(child_council::inspect(store, root).unwrap_err().contains("unexpected"),
            "a completed phase with an extra occupied key must not be inspectable as clean");
        assert_eq!(store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![root.session_id, unexpected],
        ).unwrap(), 1);
        assert!(verify().unwrap());
        assert!(verified_council_pass(store, root));
        assert!(child_council::inspect(store, root).is_ok());
    }
}

#[test]
fn child_receipts_require_all_fresh_native_callbacks_and_reject_replay_tampering() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter().map(|bot|
            council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (root, _) = start_state(&state, &sid, "Review the frozen project", None, None).unwrap();
    dispatch_state(
        &state, &sid, root.generation, "pandacode_finish_team",
        json!({"summary":"Begin native child reviews."}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    // Native M4 child leaves are already admitted, although the root owns
    // no ordinary Council workers. A late task cannot claim their results.
    {
        let store = state.store.lock().unwrap();
        let current = load(&store, &sid).unwrap().unwrap();
        assert_eq!(current.status, "running");
        assert!(current.workers.iter().all(|worker| worker.council.is_none()));
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "a".repeat(64);
        let pin_key = child_council::root_artifact_revision_key(&current);
        let pin: (String, String, String) = store.db.query_row(
            "SELECT kind,content,worker_id FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, pin_key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        let late = council_requests::admit_native_task(
            &store, &sid, &project, "late-child-task", &artifact,
        ).unwrap_err();
        assert!(late.contains("admission after reviewer dispatch"), "{late}");
        store.db.execute(
            "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, pin_key],
        ).unwrap();
        assert!(council_requests::admit_native_task(
            &store, &sid, &project, "late-child-task", &artifact,
        ).is_err(), "a missing pin must not permit binding an already-started child");
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_native_task'",
            [&sid], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
        store.db.execute(
            "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id) VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![sid, pin_key, pin.0, pin.1, pin.2],
        ).unwrap();
    }
    // A single scored leaf is not a child receipt or a parent vote.
    for completed in 1..=4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Council findings JSON: [{\"severity\":\"low\",\"category\":\"tests\",\"title\":\"Leaf review note\",\"explanation\":\"Independent review observation\"}]\nCouncil score: 9.5/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let views = child_council::inspect(&store, &root).unwrap();
        assert!(views.iter().all(|view| view.verified_child_receipt.is_none()
                && view.authenticated_parent_seat.is_none()));
        assert_eq!(views.iter().map(|view| view.reported_findings.len()).sum::<usize>(), completed,
            "each settled native leaf contributes its own finding before any parent receipt");
        assert!(views.iter().all(|view| view.reported_findings.iter().all(|finding|
            finding.cycle_id == format!("{}:{}", view.child_session_id, root.council_since)
                && !finding.evidence_verified && !finding.location_verified
                && view.leaf_attempts.iter().any(|attempt|
                    attempt.worker_id == finding.worker_id && attempt.round == finding.round))));
        assert!(council::reported_findings(&store, &root).is_empty(),
            "child claims must not become additional root reviewer reports");
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child_receipt'",
            [&sid], |row| row.get::<_, i64>(0),
        ).unwrap(), 0, "a completed model turn alone must never persist a child verdict");
        drop(store);
    }
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert!(child_council::admit_leaves(&store, &root).unwrap());
    let inspected = child_council::inspect(&store, &root).unwrap();
    assert_eq!(inspected.len(), 2);
    assert!(inspected.iter().all(|view| view.reported_findings.len() == 2
        && view.historical_reported_findings.is_empty()));
    let again = child_council::inspect(&store, &root).unwrap();
    for (first, second) in inspected.iter().zip(&again) {
        assert_eq!(first.reported_findings.iter().map(|f| &f.id).collect::<Vec<_>>(),
            second.reported_findings.iter().map(|f| &f.id).collect::<Vec<_>>());
    }
    let complete_roster = child_council::verified_parent_seats(&store, &root).unwrap().unwrap();
    assert_eq!(complete_roster.len(), 2, "two children yield two root seats, not four leaf votes");
    let composite = council::status_for_authenticated_children(&root, &complete_roster)
        .expect("two authenticated child Councils satisfy the M4 S1 root quorum");
    assert_eq!(composite.state, "passed");
    // A composite seat is bound to the child's stricter frozen target,
    // not merely the lower root Council threshold.
    let mut below_child_target = complete_roster.clone();
    below_child_target[0].lowest_score = 9.1;
    assert!(council::status_for_authenticated_children(&root, &below_child_target).is_none(),
        "a child scored below its 9.5 target cannot approve a 9.0 root Council");
    let mut out_of_range_child = complete_roster.clone();
    out_of_range_child[0].lowest_score = 10.1;
    assert!(council::status_for_authenticated_children(&root, &out_of_range_child).is_none(),
        "a composite score above 10 cannot authorize a root Council");
    assert_eq!(authenticated_hierarchical_status(&store, &root)
        .as_ref().map(|status| status.state.as_str()), Some("passed"));
    let mut live_projection = root.clone();
    refresh_council(&store, &mut live_projection);
    assert_eq!(live_projection.council_status.as_ref()
        .map(|status| status.state.as_str()), Some("passed"));
    // The storage primary key is scoped to a parent, so an independently
    // valid leaf ID can also be assigned to a composite coordinator. Even
    // matching the persisted composite receipt must not authorize this alias.
    let parent = &complete_roster[0];
    let parent_key = format!("native-council-parent-seat:{}:{}", root.council_since, parent.bot_id);
    let original_parent_receipt: String = store.db.query_row(
        "SELECT content FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, parent_key], |row| row.get(0),
    ).unwrap();
    for view in &inspected {
        let alias = &view.leaf_attempts[0].worker_id;
        let mut forged = parent.clone();
        forged.parent_worker_id = alias.clone();
        store.db.execute(
            "UPDATE architect_workers SET worker_id=?3 WHERE parent_session_id=?1 AND session_id=?2",
            rusqlite::params![sid, parent.child_session_id, alias],
        ).unwrap();
        store.db.execute(
            "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, parent_key, serde_json::to_string(&forged).unwrap()],
        ).unwrap();
        let error = child_council::verified_parent_seats(&store, &root).unwrap_err();
        assert!(error.contains("native child leaf aliases a root worker identity"), "{error}");
        assert!(authenticated_hierarchical_status(&store, &root).is_none());
        assert!(child_council::inspect(&store, &root).is_err());
        store.db.execute(
            "UPDATE architect_workers SET worker_id=?3 WHERE parent_session_id=?1 AND session_id=?2",
            rusqlite::params![sid, parent.child_session_id, parent.parent_worker_id],
        ).unwrap();
        store.db.execute(
            "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![sid, parent_key, original_parent_receipt],
        ).unwrap();
        assert_eq!(child_council::verified_parent_seats(&store, &root).unwrap().unwrap(),
            complete_roster, "independent native identities still validate");
    }
    // A same-score change to a leaf's report cannot keep the original
    // clean child receipt or its root composite seat valid.
    let child = load(&store, &inspected[0].child_session_id).unwrap().unwrap();
    let leaf = &child.workers[0];
    let (report_id, original): (i64, String) = store.db.query_row(
        "SELECT id,content FROM messages WHERE session_id=?1 AND role='assistant' ORDER BY id DESC LIMIT 1",
        [&leaf.session_id], |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap();
    for (severity, category) in [("high", "security"), ("low", "conflict")] {
        let changed = format!(
            "Council findings JSON: {}\nCouncil score: 9.5/10",
            json!([{"severity":severity,"category":category,
                "title":"New unresolved finding","explanation":"Evidence changed after callback"}]),
        );
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![report_id, changed]).unwrap();
        assert!(authenticated_hierarchical_status(&store, &root).is_none(),
            "same-score changed leaf findings must revoke the root composite");
        assert!(child_council::inspect(&store, &root).is_err(),
            "a changed child report must not expose its old receipt");
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![report_id, &original]).unwrap();
    }
    assert_eq!(authenticated_hierarchical_status(&store, &root)
        .as_ref().map(|status| status.state.as_str()), Some("passed"));
    // A coordinator never runs a provider conversation. Even after both
    // children settled, an unrelated native resume context must revoke
    // the existing composite receipts rather than letting cached scores pass.
    let contaminated_child = &inspected[0].child_session_id;
    store.db.execute(
        "UPDATE sessions SET resume_id='foreign-provider-context' WHERE id=?1",
        [contaminated_child],
    ).unwrap();
    assert!(authenticated_hierarchical_status(&store, &root).is_none());
    assert!(child_council::inspect(&store, &root).unwrap_err()
        .contains("child coordinator has a provider resume context"));
    store.db.execute(
        "UPDATE sessions SET resume_id=NULL WHERE id=?1",
        [contaminated_child],
    ).unwrap();
    assert_eq!(authenticated_hierarchical_status(&store, &root)
        .as_ref().map(|status| status.state.as_str()), Some("passed"));
    // A restart-interrupted root must not display a passed Council merely
    // because its previous child composite receipts still exist in storage.
    let previous_status = store.session(&sid).unwrap().status;
    store.db.execute("UPDATE sessions SET status='interrupted' WHERE id=?1", [&sid]).unwrap();
    assert!(authenticated_hierarchical_status(&store, &root).is_none());
    let mut interrupted_projection = root.clone();
    refresh_council(&store, &mut interrupted_projection);
    assert_ne!(interrupted_projection.council_status.as_ref()
        .map(|status| status.state.as_str()), Some("passed"),
        "an interrupted task must never expose cached composite approval");
    store.db.execute(
        "UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![sid, previous_status],
    ).unwrap();
    assert_eq!(authenticated_hierarchical_status(&store, &root)
        .as_ref().map(|status| status.state.as_str()), Some("passed"));
    assert_eq!(composite.lowest, Some(9.5));
    assert_eq!(composite.round, 1);
    // A child composite score alone does not attest that the user's named
    // required criterion was independently covered by an eligible reviewer.
    // M4 has no root leaf to attest it, so the gate must fail closed until
    // native child criterion receipts are implemented.
    let mut missing_criterion = root.clone();
    {
        let config = missing_criterion.config.council.as_mut().unwrap();
        config.criteria_source = council::CouncilCriteriaSource::User;
        config.criteria.push(council::CouncilCriterion {
            id: "security-review".into(),
            lens: "Security requirements".into(),
            required: true,
            target: 9.0,
            evidence_required: false, native_evidence: None,
        });
        assert!(config.validate().is_ok());
    }
    assert!(council::status_for_authenticated_children(&missing_criterion, &complete_roster).is_none(),
        "child scores must not approve a missing user-required criterion without native lens evidence");
    let mut forbidden_strategy = root.clone();
    forbidden_strategy.config.council.as_mut().unwrap().strategy =
        council::CouncilExecutionStrategy::TwoPhase;
    assert!(council::status_for_authenticated_children(&forbidden_strategy, &complete_roster).is_none());
    assert!(council::status_for_authenticated_children(&root, &complete_roster[..1]).is_none());
    let already_admitted = root.workers.iter().filter(|worker|
        worker.council.is_some() && worker.created_at >= root.council_since).count();
    let remaining_child = council::MAX_CHILD_LEAF_ATTEMPTS - 4;
    assert!(child_council::require_total_attempt_capacity(&store, &root, remaining_child).is_ok());
    let error = child_council::require_total_attempt_capacity(&store, &root, remaining_child + 1)
        .unwrap_err();
    assert!(error.contains("admitted child reviewer attempts"), "{error}");
    // Independently verify the larger composed budget. Child admission itself
    // must stop at the stricter 256-leaf task limit before reaching 1024.
    let remaining_total = 1024usize - already_admitted - 4;
    // A root admission consumes only the composed budget, not another child leaf.
    // Both entry points still authenticate current reservations and retired grants.
    assert!(child_council::require_composed_root_attempt_capacity(&store, &root, remaining_total).is_ok());
    let root_error = child_council::require_composed_root_attempt_capacity(&store, &root, remaining_total + 1)
        .unwrap_err();
    assert!(root_error.contains("admitted root and child reviewer attempts"), "{root_error}");
    assert!(council::require_composed_attempt_budget(&root, 4, remaining_total).is_ok());
    assert!(council::require_composed_attempt_budget(&root, 4, remaining_total + 1)
        .unwrap_err().contains("1024 admitted root and child reviewer attempts"),
        "four real child leaves must also reduce the composed root dispatch budget");
    assert_ne!(complete_roster[0].parent_worker_id, complete_roster[1].parent_worker_id);
    assert_ne!(complete_roster[0].child_session_id, complete_roster[1].child_session_id);
    assert!(inspected.iter().all(|view| view.observed_leaf_usage.as_ref().is_some_and(|usage|
        usage.unique_attempts == 2 && usage.token_count.is_none()
            && usage.cost_amount.is_none() && usage.cost_currency.is_none())));
    assert!(inspected.iter().all(|view| view.leaf_attempts.len() == 2
        && view.leaf_attempts.iter().all(|attempt|
            attempt.round == 1 && attempt.reviewer_source == "automatic"
                && attempt.status == "completed" && attempt.score == Some(9.5)
                && attempt.cost_amount.is_none() && attempt.token_count.is_none())
        && view.verified_child_receipt.as_ref().is_some_and(|receipt|
            view.leaf_attempts.iter().all(|attempt|
                receipt.leaf_worker_ids.contains(&attempt.worker_id)))));
    assert!(inspected.iter().all(|view| {
        view.status == "parent_composite_ready_root_pending"
            && view.verified_child_receipt.as_ref().is_some_and(|receipt|
                receipt.leaf_worker_ids.len() == 2 && receipt.lowest_score == 9.5)
            && view.authenticated_parent_seat.as_ref().is_some_and(|seat|
                seat.root_session_id == sid && seat.child_session_id == view.child_session_id
                    && seat.root_cycle_id == format!("{}:{}", sid, root.council_since)
                    && seat.bot_id == view.bot_id && seat.lowest_score == 9.5
                    && !seat.parent_worker_id.is_empty())
    }));
    assert_eq!(council::status(&root).unwrap().state, "blocked",
        "verified child leaves do not automatically create authenticated parent votes");
    assert!(!child_council::admit_leaves(&store, &root).unwrap(),
        "retrying must not insert a second receipt");
    let count: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child_receipt'",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(count, 2);
    let parent_count: i64 = store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_parent_seat'",
        [&sid], |row| row.get(0),
    ).unwrap();
    assert_eq!(parent_count, 2, "each child contributes one native parent seat");
    // The root artifact is pinned only after writers settle, at native child
    // admission. A restored child receipt cannot authorize a later root edit.
    let pin_key = format!("native-council-root-artifact:{}", root.council_since);
    let pin: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_root_artifact'",
        rusqlite::params![sid, pin_key], |row| row.get(0),
    ).unwrap();
    for key in [
        pin_key.clone(),
        format!("native-council-child-receipt:{}:{}", root.council_since, inspected[0].bot_id),
        format!("native-council-parent-seat:{}:{}", root.council_since, inspected[0].bot_id),
    ] {
        assert_child_receipt_metadata_is_bound(&store, &root, &key);
        assert!(authenticated_hierarchical_status(&store, &root)
            .is_some_and(|status| status.state == "passed"));
    }
    let mut altered_root = root.clone();
    altered_root.workers.push(writer("late-root-writer", storage::now() + 10));
    assert!(child_council::verified_parent_seats(&store, &altered_root)
        .unwrap_err().contains("root artifact revision changed"),
        "a modified native root writer stamp must revoke composite evidence");
    let edited_at = storage::now().max(root.council_since) + 10;
    let message_id: i64 = store.db.query_row(
        "INSERT INTO messages(session_id,role,content,created_at)
         VALUES(?1,'changes','new root artifact revision',?2) RETURNING id",
        rusqlite::params![sid, edited_at], |row| row.get(0),
    ).unwrap();
    let changed_id = "root-write-after-verified-child";
    store.db.execute(
        "INSERT INTO turn_changes(id,session_id,message_id,summary,created_at,diff_bytes)
         VALUES(?1,?2,?3,?4,?5,0)",
        rusqlite::params![changed_id, sid, message_id,
            json!({"attributed":true,"ownFiles":1,
                "files":[{"path":"src/changed-after-review.rs","status":"modified"}]}).to_string(),
            edited_at],
    ).unwrap();
    assert!(child_council::verified_parent_seats(&store, &root)
        .unwrap_err().contains("root artifact revision changed"),
        "a persisted native root write after child completion must revoke its receipt");
    let mut stale_projection = root.clone();
    refresh_council(&store, &mut stale_projection);
    assert!(!verified_council_pass(&store, &stale_projection),
        "a persisted root write must revoke even high-scoring child composite evidence");
    store.db.execute("DELETE FROM turn_changes WHERE id=?1", [changed_id]).unwrap();
    store.db.execute("DELETE FROM messages WHERE id=?1", [message_id]).unwrap();
    assert_eq!(child_council::verified_parent_seats(&store, &root)
        .unwrap().unwrap().len(), 2, "unchanged root still has exactly two child seats");
    store.db.execute(
        "UPDATE architect_requests SET content='{}'
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_root_artifact'",
        rusqlite::params![sid, pin_key],
    ).unwrap();
    assert!(child_council::verified_parent_seats(&store, &root)
        .unwrap_err().contains("malformed root artifact revision"));
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_root_artifact'",
        rusqlite::params![sid, pin_key, pin],
    ).unwrap();
    assert_eq!(child_council::verified_parent_seats(&store, &root)
        .unwrap().unwrap().len(), 2);
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND kind='council_parent_seat' AND worker_id=?2",
        rusqlite::params![sid, inspected[0].child_session_id], |row| row.get(0),
    ).unwrap();
    store.db.execute(
        "UPDATE architect_requests SET content='{}'
         WHERE parent_session_id=?1 AND kind='council_parent_seat' AND worker_id=?2",
        rusqlite::params![sid, inspected[0].child_session_id],
    ).unwrap();
    assert!(child_council::inspect(&store, &root).is_err(),
        "tampered composite seat must fail native read-time revalidation");
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND kind='council_parent_seat' AND worker_id=?2",
        rusqlite::params![sid, inspected[0].child_session_id, original],
    ).unwrap();
    assert_eq!(child_council::inspect(&store, &root).unwrap().iter()
        .filter(|view| view.authenticated_parent_seat.is_some()).count(), 2);
    // A forged root snapshot cannot reuse a child coordinator's native worker
    // identity for a second top-level vote, even with valid leaf receipts.
    let mut conflicting_root = root.clone();
    let mut duplicate = load(&store, &inspected[0].child_session_id).unwrap().unwrap()
        .workers[0].clone();
    duplicate.id = inspected[0].authenticated_parent_seat.as_ref().unwrap()
        .parent_worker_id.clone();
    conflicting_root.workers.push(duplicate);
    let denied = child_council::verified_parent_seats(&store, &conflicting_root).unwrap_err();
    assert!(denied.contains("conflicting root composite seat identity")
            || denied.contains("root artifact revision changed")
            || denied.contains("duplicate native root/child leaf reviewer identity or session"),
        "forged native root reviewer cannot bypass composite authority: {denied}");
    assert!(!verified_council_pass(&store, &conflicting_root),
        "forged root identity cannot create a passing Council");

    // SQL persistence is not an authority source for undeclared third seats.
    let phantom_key = format!("native-council-parent-seat:{}:ghost", root.council_since);
    record_request(&store, &sid, &phantom_key, "council_parent_seat", "{}", "ghost-child").unwrap();
    assert!(child_council::verified_parent_seats(&store, &root)
        .unwrap_err().contains("unexpected or unverifiable composite seat"));
    assert!(child_council::inspect(&store, &root).is_err());
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2
         AND kind='council_parent_seat'",
        rusqlite::params![sid, phantom_key],
    ).unwrap();
    assert_eq!(child_council::verified_parent_seats(&store, &root).unwrap().unwrap().len(), 2);
    store.db.execute(
        "UPDATE architect_requests SET content='{}'
         WHERE parent_session_id=?1 AND kind='council_child_receipt' AND worker_id=?2",
        rusqlite::params![sid, inspected[0].child_session_id],
    ).unwrap();
    assert!(child_council::inspect(&store, &root).is_err(),
        "forged or stale receipt must be rejected instead of granting a parent vote");
}


#[test]
fn nested_child_required_file_evidence_uses_live_native_host_receipts() {
    nested_child_required_file_evidence_case(false);
}

#[test]
fn nested_child_required_file_evidence_rejects_divergent_observations() {
    nested_child_required_file_evidence_case(true);
}

fn nested_child_required_file_evidence_case(divergent_bytes: bool) {
    let (state, sid) = state_fixture();
    let lens = if divergent_bytes { "File contains: proof.txt" } else { "File SHA-256: proof.txt" };
    let checkout = std::env::temp_dir()
        .join(format!("native-child-check-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&checkout).unwrap();
    let contents = b"Native child reviewer proof\n";
    std::fs::write(checkout.join("proof.txt"), contents).unwrap();
    let expected = format!("{:x}", sha2::Sha256::digest(contents));
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        // This fixture is an ordinary project checkout, not a Git worktree.
        // Use the native resolver without manufacturing worktree metadata.
        store.relink_project(&project, &checkout).unwrap();
        assert_eq!(store.workspace_root(&project, Some(&sid)).unwrap(),
            checkout.canonicalize().unwrap());
        for bot in ["file-security-child", "file-architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.criteria_source = council::CouncilCriteriaSource::User;
        config.criteria = vec![council::CouncilCriterion {
            id: "child-file-proof".into(),
            lens: lens.into(),
            required: true, target: 9.5, evidence_required: true,
            native_evidence: Some(council::CouncilCriterionNativeEvidence {
                kind: if divergent_bytes { "reviewed_file_text_contains" } else { "reviewed_file_sha256" }.into(),
                skill_id: String::new(), path: Some("proof.txt".into()),
                expected_sha256: (!divergent_bytes).then_some(expected),
                expected_text: divergent_bytes.then(|| "Native child reviewer proof".into()),
            }),
        }];
        config.criteria.push(council::CouncilCriterion {
            id: "child-other-review".into(),
            lens: "Review artifact usability".into(),
            required: false, target: 9.0, evidence_required: false, native_evidence: None,
        });
        config.nested_bot_reviewers = ["file-security-child", "file-architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        assert_eq!(config.mode(), "m4");
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Check each child reviewer's actual file evidence",
        None, None,
    ).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Require native child file evidence"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let mut checked_child_sessions = std::collections::HashSet::new();
    let mut unassigned_denied = 0;
    let mut relink_denied = false;
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (worker_id, attempt, generation, assigned) = {
            let store = state.store.lock().unwrap();
            let child = load(&store, &launch.admission.parent).unwrap().unwrap();
            let worker = child.workers.iter()
                .find(|worker| worker.session_id == launch.sid).unwrap();
            let assigned = worker.council.as_ref().is_some_and(|seat|
                council::same_lens(&seat.lens, lens));
            (worker.id.clone(), worker.attempt, child.generation, assigned)
        };
        // Exercise the actual issued native launch, not a UI projection. Only
        // the assigned leaf gets the criterion ID and the host-check handoff.
        if assigned {
            assert!(launch.prompt.contains(r#"Frozen Council criterion ID: "child-file-proof""#));
            assert!(launch.prompt.contains(r#"pandacode_reviewer_file_verify with {"criterionId":"child-file-proof"}"#));
            assert!(launch.prompt.contains("Independent native evidence is mandatory"));
            assert!(!launch.prompt.contains(&format!("{:x}", sha2::Sha256::digest(contents))),
                "the reviewer must independently inspect evidence, not echo an expected digest");
        } else {
            assert!(!launch.prompt.contains("child-file-proof"));
            assert!(!launch.prompt.contains("pandacode_reviewer_file_verify"));
        }
        let actor = coordination::Actor::Worker { id: worker_id, attempt };
        if assigned && !relink_denied {
            // The retained skill host must recheck the root even when its
            // immediate child and worker snapshots remain running. No skill
            // is inherited by this leaf; root revocation takes precedence.
            let (original_status, child_snapshot) = {
                let store = state.store.lock().unwrap();
                let original_status = store.session(&sid).unwrap().status;
                store.db.execute("UPDATE sessions SET status='paused' WHERE id=?1", [&sid]).unwrap();
                (original_status, serde_json::to_value(
                    load(&store, &launch.admission.parent).unwrap().unwrap()
                ).unwrap())
            };
            for tool in ["pandacode_reviewer_skill_open", "pandacode_reviewer_skill_verify"] {
                let denied = reviewer_skill_evidence::dispatch_state(
                    &state, &launch.admission.parent, generation, &actor, tool,
                    json!({"skillId":"unassigned"}),
                ).unwrap_err();
                assert!(denied.contains("child_council_revoked"), "{denied}");
                assert_eq!(serde_json::to_value(
                    load(&state.store.lock().unwrap(), &launch.admission.parent).unwrap().unwrap()
                ).unwrap(), child_snapshot);
            }
            {
                let store = state.store.lock().unwrap();
                store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
                    rusqlite::params![&sid, original_status]).unwrap();
            }
            let before = {
                let store = state.store.lock().unwrap();
                attach_executor_delivery_without_council(&store, &launch.sid, "file-security-child");
                serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap()
            };
            let denied = reviewer_skill_evidence::dispatch_state(
                &state, &launch.admission.parent, generation, &actor,
                "pandacode_reviewer_file_verify",
                json!({"criterionId":"child-file-proof"}),
            ).unwrap_err();
            assert!(denied.contains("native reviewer scope or read-only authority changed"), "{denied}");
            {
                let store = state.store.lock().unwrap();
                assert_eq!(serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap(),
                    before, "a Channel-owned leaf cannot create native file evidence");
                store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE id='executor-only-delivery'", []).unwrap();
            }
            let other = checkout.join("relinked");
            std::fs::create_dir_all(&other).unwrap();
            std::fs::write(other.join("proof.txt"), contents).unwrap();
            let project = {
                let store = state.store.lock().unwrap();
                let project = store.session(&sid).unwrap().project_id;
                store.relink_project(&project, &other).unwrap();
                project
            };
            let denied = reviewer_skill_evidence::dispatch_state(
                &state, &launch.admission.parent, generation, &actor,
                "pandacode_reviewer_file_verify",
                json!({"criterionId":"child-file-proof"}),
            ).unwrap_err();
            assert!(denied.contains("child_council_stale"), "{denied}");
            state.store.lock().unwrap().relink_project(&project, &checkout).unwrap();
            relink_denied = true;
        }
        if divergent_bytes && assigned && !checked_child_sessions.is_empty()
            && !checked_child_sessions.contains(&launch.admission.parent)
        {
            // Both independent child predicates succeed, but against different
            // bytes on the same pinned checkout without an attributed write.
            std::fs::write(checkout.join("proof.txt"), b"Native child reviewer proof\nChanged bytes\n").unwrap();
        }
        let receipt = reviewer_skill_evidence::dispatch_state(
            &state, &launch.admission.parent, generation, &actor,
            "pandacode_reviewer_file_verify",
            json!({"criterionId":"child-file-proof"}),
        );
        if assigned {
            let (check, changed) = receipt.unwrap();
            assert_eq!(check["nativeFileDigestVerified"], !divergent_bytes);
            assert_eq!(check["nativeTextMatchVerified"], divergent_bytes);
            assert!(changed.is_some(), "a host check must record native evidence");
            checked_child_sessions.insert(launch.admission.parent.clone());
        } else {
            assert!(receipt.unwrap_err().contains("criterion is not assigned to this reviewer"),
                "an unrelated read-only leaf must not borrow its sibling's criterion authority");
            unassigned_denied += 1;
        }
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Read-only child reviewer verified its assigned file.\nCouncil score: 9.6/10").unwrap();
        }
        completed_state(
            &state, &launch.sid, Some(&launch.admission),
            true, false, &mut |_| {},
        );
    }
    assert_eq!(checked_child_sessions.len(), 2,
        "each isolated child must have its own current native host-verified criterion");
    assert!(unassigned_denied > 0, "the test must exercise a rejected unassigned leaf");
    assert!(relink_denied, "the test must reject a retained child grant after relinking");
    if divergent_bytes {
        // Restoring the original contents cannot turn conflicting historical
        // observations into consistent proof of this frozen artifact.
        std::fs::write(checkout.join("proof.txt"), contents).unwrap();
    }
    let (settled, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Native child file checks passed"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(settled["completed"], !divergent_bytes);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    if divergent_bytes {
        let count: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1 AND kind='council_child_receipt'",
            [&sid], |row| row.get(0),
        ).unwrap();
        assert_eq!(count, 2, "both individual child receipts must be retained");
        let digests = checked_child_sessions.iter().map(|session| {
            let child = load(&store, session).unwrap().unwrap();
            child.workers.iter().find_map(|leaf| leaf.reviewer_binding.as_ref()
                .and_then(|binding| binding.skill_evidence.get("criterion-file:child-file-proof"))
                .map(|evidence| evidence.content_sha256.clone())).unwrap()
        }).collect::<std::collections::HashSet<_>>();
        assert_eq!(digests.len(), 2, "independently successful checks must have observed different bytes");
        assert!(child_council::verified_parent_seats(&store, &root).unwrap().is_none());
        assert!(!verified_council_pass(&store, &root));
        assert_ne!(root.status, "completed");
        drop(store);
        std::fs::remove_dir_all(checkout).unwrap();
        return;
    }
    let seats = child_council::verified_parent_seats(&store, &root)
        .unwrap().unwrap();
    assert_eq!(seats.len(), 2);
    assert!(seats.iter().all(|seat|
        seat.criterion_evidence.len() == 1
            && seat.criterion_evidence[0].native_evidence_verified
            && seat.criterion_evidence[0].lowest_score == 9.6));
    assert!(verified_council_pass(&store, &root),
        "two independent host-verified child Councils may pass the same required file check");
    let mut forged = seats.clone();
    forged[0].criterion_evidence[0].native_evidence_verified = false;
    assert!(council::status_for_authenticated_children(&root, &forged).is_none(),
        "a scored child without a verified native host check cannot pass the root");
    let receipt_key = format!(
        "native-council-child-receipt:{}:file-security-child", root.council_since,
    );
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_receipt'",
        rusqlite::params![sid, receipt_key], |row| row.get(0),
    ).unwrap();
    let mut tampered: serde_json::Value = serde_json::from_str(&original).unwrap();
    tampered["criterionEvidence"][0]["nativeEvidenceVerified"] = json!(false);
    store.db.execute(
        "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1
         AND key=?2 AND kind='council_child_receipt'",
        rusqlite::params![sid, receipt_key, tampered.to_string()],
    ).unwrap();
    assert!(!verified_council_pass(&store, &root),
        "tampering with stored native child evidence must revoke root approval");
    store.db.execute(
        "UPDATE architect_requests SET content=?3 WHERE parent_session_id=?1
         AND key=?2 AND kind='council_child_receipt'",
        rusqlite::params![sid, receipt_key, original],
    ).unwrap();
    assert!(verified_council_pass(&store, &root));
    drop(store);
    std::fs::remove_dir_all(checkout).unwrap();
}

#[test]
fn nested_child_required_criteria_are_proved_by_native_scored_leaf_lenses() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.criteria_source = council::CouncilCriteriaSource::User;
        config.criteria.push(council::CouncilCriterion {
            id: "security-review".into(),
            lens: "Security requirements".into(),
            required: true, target: 9.5, evidence_required: false, native_evidence: None,
        });
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Review the frozen task with required security evidence", None, None).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Wait for native child criteria"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Independently assessed the frozen artifact.\nCouncil score: 9.6/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let (finished, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Native child criteria completed"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(finished["completed"], true);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let children = child_council::verified_parent_seats(&store, &root).unwrap().unwrap();
    assert_eq!(children.len(), 2);
    for child in &children {
        assert_eq!(child.criterion_evidence.len(), 1);
        let proof = &child.criterion_evidence[0];
        assert!(!proof.native_evidence_verified, "score-only criteria have no host verification");
        assert_eq!(proof.id, "security-review");
        assert_eq!(proof.lens, "Security requirements");
        assert_eq!(proof.lowest_score, 9.6);
        assert_eq!(proof.leaf_worker_ids.len(), 2,
            "both independent leaves must assess the sole user-defined lens");
        assert_ne!(proof.leaf_worker_ids[0], proof.leaf_worker_ids[1]);
    }
    assert!(verified_council_pass(&store, &root),
        "an authentic scored criterion in each child is sufficient without invented root votes");
    // A child must independently meet its configured 9.5 minimum for a
    // required lens, even if the root's criterion threshold is only 9.0.
    let mut lower_root_criterion = root.clone();
    lower_root_criterion.config.council.as_mut().unwrap().criteria[0].target = 9.0;
    let mut under_child_criterion = children.clone();
    under_child_criterion[0].criterion_evidence[0].lowest_score = 9.2;
    assert!(council::status_for_authenticated_children(
        &lower_root_criterion, &under_child_criterion).is_none(),
        "a weak child criterion cannot be hidden by a lower root threshold");
    let mut out_of_range_criterion = children.clone();
    out_of_range_criterion[0].criterion_evidence[0].lowest_score = 10.1;
    assert!(council::status_for_authenticated_children(&root, &out_of_range_criterion).is_none(),
        "a child criterion score above the native ten-point ceiling is not evidence");
    let mut mismatched = root.clone();
    mismatched.config.council.as_mut().unwrap().criteria[0].lens = "Missing lens".into();
    assert!(council::status_for_authenticated_children(&mismatched, &children).is_none(),
        "child composite scores do not cover arbitrary user criteria");
    let mut native_evidence_required = root.clone();
    native_evidence_required.config.council.as_mut().unwrap().criteria[0].evidence_required = true;
    assert!(council::status_for_authenticated_children(&native_evidence_required, &children).is_none(),
        "a scored review is not independently verified required-evidence proof");

    let receipt_key = format!("native-council-child-receipt:{}:security-child", root.council_since);
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_receipt'",
        rusqlite::params![sid, receipt_key], |row| row.get(0),
    ).unwrap();
    let mut tampered: serde_json::Value = serde_json::from_str(&original).unwrap();
    tampered["criterionEvidence"][0]["lowestScore"] = json!(10.0);
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_receipt'",
        rusqlite::params![sid, receipt_key, tampered.to_string()],
    ).unwrap();
    assert!(!verified_council_pass(&store, &root),
        "a forged stored criterion score must revoke the root terminal gate");
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_receipt'",
        rusqlite::params![sid, receipt_key, original],
    ).unwrap();
    assert!(verified_council_pass(&store, &root));
    // Child-only M4 has no direct root reviewer to mask a revoked root task.
    let mut paused = root.clone();
    paused.status = "paused".into();
    assert!(!verified_council_pass(&store, &paused));
    store.db.execute("UPDATE sessions SET archived=1 WHERE id=?1", rusqlite::params![sid]).unwrap();
    assert!(!verified_council_pass(&store, &root));
    store.db.execute("UPDATE sessions SET archived=0 WHERE id=?1", rusqlite::params![sid]).unwrap();
    assert!(verified_council_pass(&store, &root));
}


#[test]
fn nested_child_required_criteria_take_priority_over_optional_suggestions() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.criteria_source = council::CouncilCriteriaSource::Hybrid;
        config.criteria = vec![
            council::CouncilCriterion {
                id: "optional".into(), lens: "Optional architecture detail".into(),
                required: false, target: 9.0, evidence_required: false, native_evidence: None,
            },
            council::CouncilCriterion {
                id: "security".into(), lens: "Security requirements".into(),
                required: true, target: 9.5, evidence_required: false, native_evidence: None,
            },
            council::CouncilCriterion {
                id: "reliability".into(), lens: "Reliability requirements".into(),
                required: true, target: 9.5, evidence_required: false, native_evidence: None,
            },
        ];
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid,
        "Review every required criterion before optional suggestions", None, None).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit native child reviewers for both required criteria"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let children = child_council::inspect(&store, &root).unwrap();
        assert_eq!(children.len(), 2);
        for child in children {
            let lenses = child.leaf_attempts.iter()
                .map(|attempt| attempt.lens.as_str()).collect::<Vec<_>>();
            assert_eq!(lenses, ["Security requirements", "Reliability requirements"],
                "optional criteria may not consume seats reserved for required criteria");
        }
    }
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Fresh independent criterion review.\nCouncil score: 9.6/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let (finished, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Every required child criterion settled"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(finished["completed"], true);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert!(verified_council_pass(&store, &root));
    let children = child_council::verified_parent_seats(&store, &root).unwrap().unwrap();
    assert_eq!(children.len(), 2);
    for child in children {
        let covered = child.criterion_evidence.iter()
            .map(|criterion| criterion.id.as_str()).collect::<Vec<_>>();
        assert_eq!(covered, ["security", "reliability"]);
        assert!(child.criterion_evidence.iter().all(|criterion|
            criterion.lowest_score == 9.6 && criterion.leaf_worker_ids.len() == 1));
    }
}

#[test]
fn child_only_parallel_root_finishes_from_real_revalidated_composite_seats() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (root, _) = start_state(&state, &sid, "Review frozen project", None, None).unwrap();
    // A reusable non-Channel Council task must remain bound to the genuine
    // child callbacks, not merely an allocated pair of composite seats.
    let (project, artifact, request) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "a".repeat(64);
        let request = council_requests::admit_native_task(
            &store, &sid, &project, "nested-m4-parallel", &artifact,
        ).unwrap();
        (project, artifact, request)
    };

    let (pending, _) = dispatch_state(
        &state, &sid, root.generation, "pandacode_finish_team",
        json!({"summary":"Await real child reviews"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant", "Independent native evidence.\nCouncil score: 9.5/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    {
        let store = state.store.lock().unwrap();
        let before = load(&store, &sid).unwrap().unwrap();
        assert!(!verified_council_pass(&store, &before),
            "leaf callbacks alone cannot approve a root without persisted composite receipts");
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, "nested-m4-parallel", &artifact,
            &request.request_id,
        ).is_err(), "native task admission cannot approve pending child receipts");

    }
    let (finished, _) = dispatch_state(
        &state, &sid, root.generation, "pandacode_finish_team",
        json!({"summary":"All required child Councils passed"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(finished["completed"], true);
    let store = state.store.lock().unwrap();
    let saved = load(&store, &sid).unwrap().unwrap();
    assert_eq!(saved.status, "completed");
    assert_eq!(saved.council_status.as_ref().unwrap().state, "passed");
    assert_eq!(saved.council_status.as_ref().unwrap().lowest, Some(9.5));
    assert!(verified_council_pass(&store, &saved));
    let inspect = council_inspection_state(&store, &sid).unwrap().unwrap();
    let terminal = council_requests::record_native_terminal(
        &store, &sid, &project, "nested-m4-parallel", &artifact,
        &request.request_id,
    ).unwrap();
    assert_eq!(terminal.outcome, "passed");
    assert_eq!(terminal.lowest_verified_score, 9.5);
    assert_eq!(terminal.reviewed_round, Some(1));
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-parallel", &artifact,
        &request.request_id,
    ).unwrap(), terminal);
    assert_eq!(council_requests::record_native_terminal(
        &store, &sid, &project, "nested-m4-parallel", &artifact,
        &request.request_id,
    ).unwrap(), terminal, "repeated settlement may not issue a second receipt");

    assert!(inspect.verified_pass);
    assert_eq!(inspect.usage.unique_attempts, 0, "M4 has no direct root reviewer");
    let composed = inspect.composed_usage.as_ref().expect("task-scoped child usage");
    assert_eq!(composed.unique_attempts, 4, "two child Councils issue four real leaves, not two votes");
    assert_eq!(inspect.retired_child_attempts, Some(0));
    assert_eq!(composed.queue_measured_attempts, 4);
    assert!(composed.token_count.is_none() && composed.cost_amount.is_none());
    assert_eq!(inspect.composed_usage_by_round_source.len(), 1);
    let group = &inspect.composed_usage_by_round_source[0];
    assert_eq!(group.round, 1);
    assert_eq!(group.reviewer_source, "nested_child");
    assert_eq!(group.usage.unique_attempts, 4);
    assert_eq!(group.usage.usage_provenance, "unknown");
    let mut duplicate_leaf_id = inspect.reserved_children.clone();
    duplicate_leaf_id[1].leaf_attempts[0].worker_id =
        duplicate_leaf_id[0].leaf_attempts[0].worker_id.clone();
    assert_eq!(council::composed_usage(&inspect.attempts, &duplicate_leaf_id, &[]).unique_attempts, 3,
        "a replayed worker ID cannot be double-billed or counted twice");
    assert_eq!(council::composed_usage_by_round_source(&inspect.attempts, &duplicate_leaf_id, &[])[0]
        .usage.unique_attempts, 3, "replayed leaf identities cannot inflate per-source usage");
    assert_eq!(inspect.verified_completion.unwrap().lowest, 9.5);
    assert_eq!(inspect.reserved_children.len(), 2);
    let child_id = inspect.reserved_children[0].child_session_id.clone();
    drop(store);
    // A second task cannot inherit the first task's composite receipts or
    // the same cycle namespace. New child teams are reserved for this task.
    let (next, _) = start_state(
        &state, &sid, "A new independent Council review", None, None,
    ).unwrap();
    assert!(next.council_since > saved.council_since);
    let store = state.store.lock().unwrap();
    let new_children = child_council::inspect(&store, &next).unwrap();
    assert_eq!(new_children.len(), 2);
    assert!(new_children.iter().all(|child|
        child.root_cycle_id != format!("{}:{}", sid, saved.council_since)
            && child.verified_child_receipt.is_none()));
    let next_inspection = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert_eq!(next_inspection.retired_child_attempts, Some(0));
    assert_eq!(next_inspection.composed_usage.unwrap().unique_attempts, 0,
        "a new native cycle must not inherit prior child usage");
    store.db.execute(
        "UPDATE architect_requests SET content='{}'
         WHERE parent_session_id=?1 AND kind='council_child_receipt'
         AND worker_id=?2",
        rusqlite::params![sid, child_id],
    ).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "forged persisted child receipts revoke the terminal gate after completion");
}


#[test]
fn nested_parallel_admits_complete_root_roster_and_runs_root_while_children_pending() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('parallel-child','parallel-child',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.automatic_reviewers = 2;
        config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "parallel-child".into(), child_reviewers: 2,
            child_target: 9.0, child_max_rounds: 2,
        });
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Review the frozen artifact concurrently", None, None,
    ).unwrap();
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("parallel-root-a", "correctness")]
    })).unwrap();
    let denied = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Do not admit an incomplete root roster"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap_err();
    assert!(denied.contains("Every worker must complete"), "{denied}");
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert_eq!(child_council::inspect(&store, &root).unwrap()[0].status,
            "blocked_until_native_child_review");
    }
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("parallel-root-b", "security")]
    })).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit the complete parallel review roster"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let duplicate = call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("parallel-root-b", "security")]
    }));
    assert!(duplicate.is_ok(), "an exact retry must not create a new reviewer");
    let denied = call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [{"key":"parallel-writer","profileId":"fast","name":"Writer",
            "prompt":"Change the reviewed artifact","files":[]}]
    })).unwrap_err();
    assert!(denied.contains("child_council_reviewing"), "{denied}");
    let first = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let second = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    assert_ne!(first.admission.parent, sid);
    assert_eq!(first.admission.parent, second.admission.parent);
    assert_ne!(first.sid, second.sid);
    let root_a = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let root_b = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    assert_eq!(root_a.admission.parent, sid);
    assert_eq!(root_b.admission.parent, sid);
    assert_ne!(root_a.sid, root_b.sid);
    assert!(next_action_state(&state, &mut |_| {}).unwrap().is_none(),
        "the root lead must remain parked while its independent child leaves run");
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert!(!verified_council_pass(&store, &root));
        let child = load(&store, &first.admission.parent).unwrap().unwrap();
        assert!(child.workers.iter().all(|leaf| leaf.status == "running"));
    }
    for launch in [root_a, root_b] {
        let (run, _) = claim(&state, launch);
        assert!(run.config.reviewer_boundary);
        finish(&state, &run, "Independent root report.\nCouncil score: 9.5/10", true);
    }
    for launch in [first, second] {
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Independent child report.\nCouncil score: 9.5/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let (finished, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Both native reviewer sources independently settled"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(finished["completed"], true);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert!(verified_council_pass(&store, &root));
}

#[test]
fn nested_parallel_capacity_counts_live_native_sessions_after_snapshot_settles() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["capacity-child-a", "capacity-child-b"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.nested_bot_reviewers = ["capacity-child-a", "capacity-child-b"]
            .into_iter().map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: bot.into(), child_reviewers: 5,
                child_target: 9.0, child_max_rounds: 2,
            }).collect();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Bound parallel review capacity", None, None).unwrap();
    dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit both isolated child rosters"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let views = child_council::inspect(&store, &root).unwrap();
    let first_id = &views[0].child_session_id;
    let second_id = &views[1].child_session_id;
    let agents = std::collections::HashMap::new();
    let mark_live = |launch: &Launch| {
        store.db.execute("UPDATE sessions SET status='running' WHERE id=?1",
            [&launch.sid]).unwrap();
    };
    for _ in 0..4 {
        let launch = child_council::next_leaf_launch(&store, &agents, &root).unwrap().unwrap();
        assert_eq!(&launch.admission.parent, first_id);
        mark_live(&launch);
    }
    // Simulate a settled worker snapshot before the underlying provider session
    // has stopped. This is deliberately not an authenticated completed review.
    let mut first = load(&store, first_id).unwrap().unwrap();
    first.workers[0].status = "completed".into();
    save(&store, &mut first).unwrap();
    for _ in 0..4 {
        let launch = child_council::next_leaf_launch(&store, &agents, &root).unwrap().unwrap();
        assert_eq!(&launch.admission.parent, second_id,
            "a live native session still consumes the first child's four slots");
        mark_live(&launch);
    }
    assert!(child_council::next_leaf_launch(&store, &agents, &root).unwrap().is_none(),
        "eight live native sessions exhaust the hierarchy budget despite the settled snapshot");
    let mut second = load(&store, second_id).unwrap().unwrap();
    second.workers[0].status = "completed".into();
    store.db.execute("UPDATE sessions SET status='completed' WHERE id=?1",
        [&second.workers[0].session_id]).unwrap();
    save(&store, &mut second).unwrap();
    let next = child_council::next_leaf_launch(&store, &agents, &root).unwrap().unwrap();
    assert_eq!(&next.admission.parent, second_id,
        "a genuinely released native slot is available without exceeding either bound");
}

fn assert_nested_m5_root_and_child_callbacks(strategy: council::CouncilExecutionStrategy) {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('security-child','security-child',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = strategy;
        config.automatic_reviewers = 1;
        config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "security-child".into(), child_reviewers: 2,
            child_target: 9.5, child_max_rounds: 2,
        });
        assert_eq!(config.mode(), "m5");
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Review the frozen artifact with independent root and child", None, None,
    ).unwrap();
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("automatic-root", "correctness")]
    })).unwrap();
    let root_launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (root_run, _) = claim(&state, root_launch);
    assert!(root_run.config.reviewer_boundary);
    finish(&state, &root_run, "Independent root review.\nCouncil score: 9.7/10", true);

    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Await independently authenticated child reviews"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..2 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Independent native child report.\nCouncil score: 9.5/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    {
        let store = state.store.lock().unwrap();
        let before = load(&store, &sid).unwrap().unwrap();
        assert!(!verified_council_pass(&store, &before),
            "native root scores and child callbacks cannot replace composite receipts");
    }
    let (finished, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Root and child reviewers independently passed"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(finished["completed"], true);
    let store = state.store.lock().unwrap();
    let saved = load(&store, &sid).unwrap().unwrap();
    assert_eq!(saved.council_status.as_ref().unwrap().state, "passed");
    assert_eq!(saved.council_status.as_ref().unwrap().lowest, Some(9.5));
    assert!(verified_council_pass(&store, &saved));
    // Preserved historical scores cannot authorize paused, stopped or archived
    // roots; restoring the original lifecycle must revalidate native receipts.
    for status in ["paused", "stopped", "failed"] {
        let mut inactive = saved.clone();
        inactive.status = status.into();
        assert!(!verified_council_pass(&store, &inactive),
            "{status} root must not approve from previous child receipts");
        refresh_council(&store, &mut inactive);
        assert_ne!(inactive.council_status.as_ref().unwrap().state, "passed",
            "{status} must not display an authenticated root approval");
    }
    store.db.execute("UPDATE sessions SET archived=1 WHERE id=?1", rusqlite::params![sid]).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "archived root cannot approve from preserved native child receipts");
    store.db.execute("UPDATE sessions SET archived=0 WHERE id=?1", rusqlite::params![sid]).unwrap();
    assert!(verified_council_pass(&store, &saved),
        "restoring the original session reauthenticates immutable receipts");
    let original_session_status = store.session(&sid).unwrap().status;
    store.db.execute("UPDATE sessions SET status='error' WHERE id=?1", [&sid]).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "a failed persisted root session must revoke even authenticated M5 child receipts");
    let mut projected = saved.clone();
    refresh_council(&store, &mut projected);
    assert_ne!(projected.council_status.as_ref().unwrap().state, "passed",
        "a failed root session cannot display an inherited pass");
    store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![sid, original_session_status]).unwrap();
    assert!(verified_council_pass(&store, &saved),
        "restoring the persisted root session reauthenticates immutable evidence");
    let inspected = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert_eq!(inspected.usage.unique_attempts, 1, "root attempt is separate from child leaves");
    assert_eq!(inspected.reserved_children.len(), 1);
    let composed = inspected.composed_usage.expect("native hierarchical usage");
    assert_eq!(composed.unique_attempts, 3, "one automatic root reviewer and two child leaves");
    assert!(composed.token_count.is_none() && composed.cost_amount.is_none());
    let groups = &inspected.composed_usage_by_round_source;
    assert_eq!(groups.len(), 2, "root and nested leaves must be separately attributed");
    assert!(groups.iter().any(|group| group.round == 1
        && group.reviewer_source == "automatic" && group.usage.unique_attempts == 1));
    assert!(groups.iter().any(|group| group.round == 1
        && group.reviewer_source == "nested_child" && group.usage.unique_attempts == 2));
    assert_eq!(groups.iter().map(|group| group.usage.unique_attempts).sum::<usize>(),
        composed.unique_attempts, "group totals must not double-count child composite seats");
    if strategy == council::CouncilExecutionStrategy::Escalated {
        // A clean S2 completion must not hide an occupied or phantom
        // second-wave receipt slot by falling back to first-wave evidence.
        let owner = inspected.reserved_children[0].child_session_id.clone();
        for bot in ["security-child", "foreign-child"] {
            let key = format!("native-council-child-s2-receipt:{}:{bot}", saved.council_since);
            record_request(&store, &sid, &key, "foreign_kind", "{}", &owner).unwrap();
            assert!(child_council::verified_triggered_s2_parent_seats(&store, &saved).is_err());
            assert!(!verified_council_pass(&store, &saved));
            assert!(matches!(council_inspection_state(&store, &sid),
                Err(err) if err.starts_with("child_council_stale:")),
                "the shared native inspector must reject conflicting S2 receipt slots");
            store.db.execute(
                "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                rusqlite::params![sid, key],
            ).unwrap();
            assert!(verified_council_pass(&store, &saved));
            assert!(council_inspection_state(&store, &sid).unwrap().unwrap().verified_pass,
                "restoring native evidence restores the verified inspection");
        }
        let children = child_council::verified_parent_seats(&store, &saved)
            .unwrap().unwrap();
        let mut forced = saved.clone();
        forced.config.council.as_mut().unwrap().force_escalation = true;
        assert!(council::status_for_authenticated_children(&forced, &children).is_none(),
            "forced S2 must wait for a second fresh native root/child wave");
        let mut contradicted = saved.clone();
        contradicted.workers.iter_mut()
            .find(|worker| worker.council.is_some()).unwrap()
            .council.as_mut().unwrap().reported_conflict = true;
        assert!(council::status_for_authenticated_children(&contradicted, &children).is_none(),
            "native reviewer conflict must trigger independent escalation");
        let mut historical = saved.clone();
        let mut prior = historical.workers.iter()
            .find(|worker| worker.council.is_some()).unwrap().clone();
        prior.id = "historical-failed-reviewer".into();
        prior.session_id = "historical-failed-session".into();
        prior.abandoned = true;
        prior.council.as_mut().unwrap().score = Some(7.0);
        historical.workers.push(prior);
        assert!(council::status_for_authenticated_children(&historical, &children).is_none(),
            "a superseded failing reviewer still requires a fresh escalation wave");
    }
    let root_worker = saved.workers.iter()
        .find(|worker| worker.council.is_some()).unwrap();
    let authority_key = format!("native-reviewer-authority:{}", root_worker.id);
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, authority_key],
    ).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "revoking a root native grant after completion must revoke the composite pass");
    assert!(authenticated_hierarchical_status(&store, &saved).is_none(),
        "read-only S1/S2 status must not display Passed for a revoked root grant");
    let mut projected = saved.clone();
    refresh_council(&store, &mut projected);
    assert_eq!(projected.council_status.as_ref().unwrap().state, "blocked",
        "the visible native status must fail closed when a root grant is revoked");
    // A forged persisted score cannot replace the original native callback.
    reviewer_security::record_native_authority(
        &store, &sid, root_worker.reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    let mut forged = saved.clone();
    forged.workers.iter_mut()
        .find(|worker| worker.id == root_worker.id).unwrap()
        .council.as_mut().unwrap().score = Some(10.0);
    assert!(!verified_council_pass(&store, &forged));
}

/// S3's first phase is real independent native root/child work, not a
/// successful Council verdict or permission to create an unimplemented phase
/// two. In particular a selected nested bot cannot auto-add a new root source.
#[test]
fn nested_m5_s3_admits_native_first_phase_but_denies_premature_approval() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('security-child','security-child',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::TwoPhase;
        config.automatic_reviewers = 1;
        config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "security-child".into(), child_reviewers: 2,
            child_target: 9.5, child_max_rounds: 2,
        });
        assert_eq!(config.mode(), "m5");
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid,
        "Review the unchanged artifact using both S3 phases", None, None).unwrap();
    let (project, artifact, request) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "d".repeat(64);
        let request = council_requests::admit_native_task(
            &store, &sid, &project, "nested-m5-s3-native", &artifact,
        ).unwrap();
        (project, artifact, request)
    };
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("s3-first-automatic", "correctness")]
    })).unwrap();
    let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (first_root, _) = claim(&state, launch);
    assert!(first_root.config.reviewer_boundary);
    finish(&state, &first_root, "Independent S3 phase one root review.\nCouncil score: 9.7/10", true);
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Await first phase child callbacks"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..2 {
        let leaf = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&leaf.sid, "assistant",
                "Independent S3 child phase one.\nCouncil score: 9.5/10").unwrap();
        }
        completed_state(&state, &leaf.sid, Some(&leaf.admission), true, false, &mut |_| {});
    }
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"First phase settled; challenge not issued"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false,
        "S3 cannot pass using only first-phase native root and child callbacks");
    {
        let store = state.store.lock().unwrap();
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, "nested-m5-s3-native", &artifact,
            &request.request_id,
        ).is_err(), "M5/S3 cannot mint a task receipt from phase-one root/child results");
    }
    {
        let store = state.store.lock().unwrap();
        let saved = load(&store, &sid).unwrap().unwrap();
        let children = child_council::inspect(&store, &saved).unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].leaf_attempts.len(), 4,
            "M5 must issue a fresh child challenge only after root and child phase one");
        assert_eq!(children[0].leaf_attempts.iter().filter(|leaf| leaf.round == 2).count(), 2);
        assert!(children[0].verified_child_receipt.is_some(),
            "first-wave child results require native callback evidence");
        assert!(children[0].verified_challenge_receipt.is_none(),
            "pending S3 challenger sessions cannot form a verified receipt");
        assert!(children[0].verified_escalation_receipt.is_none(),
            "an S3 first-wave receipt is never an S2 escalation receipt");
        assert!(council::status_for_authenticated_children(
            &saved, &child_council::verified_parent_seats(&store, &saved).unwrap().unwrap()
        ).is_none(), "S3 must not reuse the S1 terminal gate");
        assert!(!verified_council_pass(&store, &saved));
        let second = CouncilSeat { round: 2, lens: "correctness".into(), score: None,
            started_at: 0, closed_by_selection: false, reported_severe_finding: false,
            reported_conflict: false };
        assert_eq!(council::reviewer_source_for(&saved, &second, None, None).unwrap(),
            council::CouncilReviewerSource::Automatic,
            "S3 must reserve a challenger only from the already-enabled root source");
    }
    let (replayed, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"M5 challengers still running"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(replayed["completed"], false);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert_eq!(child_council::inspect(&store, &root).unwrap()[0].leaf_attempts.len(), 4,
            "a reentrant finish cannot dispatch duplicate second-phase leaves");
    }
    for _ in 0..2 {
        let leaf = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&leaf.sid, "assistant",
                "Independent fresh child challenge.\nCouncil score: 9.6/10").unwrap();
        }
        completed_state(&state, &leaf.sid, Some(&leaf.admission), true, false, &mut |_| {});
    }
    let (still_pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Verify M5 child challenge"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(still_pending["completed"], false,
        "an M5 child challenge cannot replace missing root S3 challengers");
    let store = state.store.lock().unwrap();
    let saved = load(&store, &sid).unwrap().unwrap();
    let children = child_council::inspect(&store, &saved).unwrap();
    assert_eq!(children[0].leaf_attempts.len(), 4);
    let receipt = children[0].verified_challenge_receipt.as_ref()
        .expect("S3 child challenge must persist authentic second-wave callbacks");
    assert_eq!(receipt.phase_two.leaf_worker_ids.len(), 2);
    assert!(receipt.phase_two.lowest_score >= 9.5);
    assert!(!verified_council_pass(&store, &saved),
        "child challenge evidence is not an independent root phase-two verdict");
    let receipt_key = format!("native-council-child-s3-receipt:{}:security-child", saved.council_since);
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s3_receipt'",
        rusqlite::params![sid, receipt_key], |row| row.get(0),
    ).unwrap();
    let mut tampered: serde_json::Value = serde_json::from_str(&original).unwrap();
    tampered["phaseTwo"]["lowestScore"] = json!(10.0);
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s3_receipt'",
        rusqlite::params![sid, receipt_key, tampered.to_string()],
    ).unwrap();
    assert!(child_council::inspect(&store, &saved).is_err(),
        "an altered M5 phase-two child receipt must fail native inspection");
    assert!(!verified_council_pass(&store, &saved),
        "a forged M5 child challenge must not approve the root");
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s3_receipt'",
        rusqlite::params![sid, receipt_key, original],
    ).unwrap();
    assert!(child_council::inspect(&store, &saved).unwrap()[0]
        .verified_challenge_receipt.is_some(),
        "the unchanged M5 challenge receipt must remain verifiable");
    drop(store);

    // Native root phase two is a separately admitted worker, not a phantom
    // child vote or a recycled root session. Child challenge receipts alone
    // remain insufficient until this independent callback settles.
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments": [reviewer_assignment("s3-second-automatic", "correctness")]
    })).unwrap();
    let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (second_root, _) = claim(&state, launch);
    assert!(second_root.config.reviewer_boundary);
    finish(&state, &second_root, "Independent S3 root challenge.\nCouncil score: 9.8/10", true);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let parents = child_council::verified_parent_seats(&store, &root).unwrap()
            .expect("S3 first-phase child receipts remain authenticated after root challenge");
        let challenges = child_council::verified_s3_receipts(&store, &root).unwrap()
            .expect("S3 child challenges have independent live native callback receipts");
        assert!(mixed_native_authority_current(&store, &root),
            "both root phases must have current independent native grants");
        assert!(council::status_for_authenticated_children_s3(&root, &parents, &challenges).is_some(),
            "native S3 structural gate requires all fresh root and child phase-two callbacks");
        // Discarded, unscored attempts never count as votes, but an old
        // identity or session must not be recycled in phase two.
        let first_root = root.workers.iter().find(|worker|
            worker.council.as_ref().is_some_and(|seat| seat.round == 1))
            .expect("first-phase root reviewer exists").clone();
        for rename_worker in [false, true] {
            let mut replayed = root.clone();
            let mut discarded = first_root.clone();
            if rename_worker {
                discarded.id = "replayed-s3-worker-with-old-session".into();
            }
            discarded.abandoned = true;
            discarded.status = "failed".into();
            discarded.council.as_mut().unwrap().round = 2;
            discarded.council.as_mut().unwrap().score = None;
            replayed.workers.push(discarded);
            assert!(council::status_for_authenticated_children_s3(
                &replayed, &parents, &challenges,
            ).is_none(), "S3 must reject abandoned worker/session identity replay");
        }
    }
    let (settled, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Both native S3 root and child phases passed"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(settled["completed"], true,
        "M5 must pass only after authentic root and child phase-two callbacks");
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert_eq!(root.council_status.as_ref().unwrap().state, "passed");
    assert_eq!(root.council_status.as_ref().unwrap().round, 2);
    assert!(verified_council_pass(&store, &root));
    let terminal = council_requests::record_native_terminal(
        &store, &sid, &project, "nested-m5-s3-native", &artifact,
        &request.request_id,
    ).unwrap();
    assert_eq!(terminal.outcome, "passed");
    assert_eq!(terminal.reviewed_round, Some(2));
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m5-s3-native", &artifact,
        &request.request_id,
    ).unwrap(), terminal);
    assert_native_task_root_liveness(
        &store, &sid, &project, "nested-m5-s3-native",
        &artifact, &request.request_id, &terminal,
    );
    let root_reviewers = root.workers.iter().filter(|worker| worker.council.is_some())
        .collect::<Vec<_>>();
    assert_eq!(root_reviewers.len(), 2);
    assert_ne!(root_reviewers[0].id, root_reviewers[1].id);
    assert_ne!(root_reviewers[0].session_id, root_reviewers[1].session_id);
    // The second-phase root challenger must retain the exact native
    // worker/session ownership after completing the child challenge.
    let second_root = root_reviewers.iter().find(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 2)
    ).unwrap();
    store.db.execute(
        "DELETE FROM architect_workers WHERE parent_session_id=?1
         AND worker_id=?2 AND session_id=?3",
        rusqlite::params![&sid, &second_root.id, &second_root.session_id],
    ).unwrap();
    assert!(!verified_council_pass(&store, &root),
        "S3 must revoke root approval when its native challenger owner is missing");
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m5-s3-native", &artifact,
        &request.request_id,
    ).is_err(), "S3 cannot replay a task receipt without the root challenger owner");
    store.db.execute(
        "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
         VALUES(?1,?2,?3)",
        rusqlite::params![&sid, &second_root.id, &second_root.session_id],
    ).unwrap();
    assert!(verified_council_pass(&store, &root),
        "restored native S3 challenger ownership revalidates the original proof");

    // Neither a modified score nor a revoked second-phase native grant may
    // remain a passing status after a read-only terminal revalidation.
    let mut forged = root.clone();
    let altered = forged.workers.iter_mut()
        .find(|worker| worker.id == root_reviewers[1].id).unwrap();
    altered.council.as_mut().unwrap().score = Some(10.0);
    assert!(authenticated_hierarchical_status(&store, &forged).is_none());
    let key = format!("native-reviewer-authority:{}", root_reviewers[1].id);
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, key],
    ).unwrap();
    assert!(authenticated_hierarchical_status(&store, &root).is_none());
    assert!(!verified_council_pass(&store, &root));
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m5-s3-native", &artifact,
        &request.request_id,
    ).is_err(), "revoking a root S3 reviewer grant must revoke the task receipt");
}

#[test]
fn nested_m5_parallel_terminal_requires_real_root_and_child_callbacks() {
    assert_nested_m5_root_and_child_callbacks(council::CouncilExecutionStrategy::Parallel);
}

#[test]
fn nested_m5_escalated_clean_first_wave_passes_without_synthetic_reviewers() {
    assert_nested_m5_root_and_child_callbacks(council::CouncilExecutionStrategy::Escalated);
}


/// Native callback ownership must also remain bound to the assessed checkout.
/// A retained score cannot authorize another workspace, even with intact grants.
fn assert_native_root_reviewer_checkout(
    store: &crate::storage::Store, sid: &str, project: &str,
    assignment: &str, artifact: &str, request_id: &str,
    expected: &council_requests::NativeTaskCouncilReceipt,
) {
    let root = load(store, sid).unwrap().unwrap();
    let reviewers = root.workers.iter().filter(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.score.is_some())
    ).collect::<Vec<_>>();
    if let Some(first) = reviewers.first() {
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('foreign-root-review-owner','Foreign review owner',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
        attach_executor_delivery_without_council(store, &first.session_id, "foreign-root-review-owner");
        for reviewer in &reviewers {
            store.db.execute(
                "UPDATE bot_shared_channel_deliveries SET session_id=?1 WHERE id='executor-only-delivery'",
                [&reviewer.session_id],
            ).unwrap();
            assert!(!verified_council_pass(store, &root),
                "{assignment}: a Channel-owned reviewer must revoke native approval");
            assert!(council_requests::read_native_terminal(
                store, sid, project, assignment, artifact, request_id,
            ).is_err(), "{assignment}: a Channel-owned reviewer cannot replay terminal proof");
        }
        store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE id='executor-only-delivery'", []).unwrap();
        assert_eq!(council_requests::read_native_terminal(
            store, sid, project, assignment, artifact, request_id,
        ).unwrap(), expected.clone(),
            "{assignment}: restoring exclusive native ownership must recover the same receipt");
    }
    for reviewer in reviewers {
        let original = store.session(&reviewer.session_id).unwrap().worktree_path;
        let different = format!("{}-foreign-review-checkout", original.as_deref().unwrap_or(""));
        store.db.execute(
            "UPDATE sessions SET worktree_path=?2 WHERE id=?1",
            rusqlite::params![&reviewer.session_id, different],
        ).unwrap();
        assert!(!verified_council_pass(store, &root),
            "{assignment}: a reviewer on another checkout must revoke approval");
        assert!(council_requests::read_native_terminal(
            store, sid, project, assignment, artifact, request_id,
        ).is_err(), "{assignment}: a foreign checkout cannot replay a receipt");
        store.db.execute(
            "UPDATE sessions SET worktree_path=?2 WHERE id=?1",
            rusqlite::params![&reviewer.session_id, original],
        ).unwrap();
        assert_eq!(council_requests::read_native_terminal(
            store, sid, project, assignment, artifact, request_id,
        ).unwrap(), expected.clone(),
            "{assignment}: restoring the admitted checkout must recover the same receipt");

        // Admission authenticates provider and model as well as checkout.
        // Terminal and read-only inspection must retain those exact pins.
        let session = store.session(&reviewer.session_id).unwrap();
        let foreign_provider = format!("{}-foreign", session.provider);
        let foreign_model = format!("{}-foreign", session.model);
        for (provider, model) in [
            (foreign_provider.as_str(), session.model.as_str()),
            (session.provider.as_str(), foreign_model.as_str()),
        ] {
            store.db.execute(
                "UPDATE sessions SET provider=?2, model=?3 WHERE id=?1",
                rusqlite::params![&reviewer.session_id, provider, model],
            ).unwrap();
            assert!(!verified_council_pass(store, &root),
                "{assignment}: changed native reviewer provider/model must revoke approval");
            assert!(council_requests::read_native_terminal(
                store, sid, project, assignment, artifact, request_id,
            ).is_err(), "{assignment}: changed provider/model cannot replay a receipt");
            store.db.execute(
                "UPDATE sessions SET provider=?2, model=?3 WHERE id=?1",
                rusqlite::params![&reviewer.session_id, &session.provider, &session.model],
            ).unwrap();
            assert_eq!(council_requests::read_native_terminal(
                store, sid, project, assignment, artifact, request_id,
            ).unwrap(), expected.clone(),
                "{assignment}: restoring the admitted provider/model recovers the same receipt");
        }
    }
}

/// A cached task result must cease to be live approval when its real root
/// session is paused or interrupted, regardless of the still-passing team snapshot.
fn assert_native_task_root_liveness(
    store: &crate::storage::Store, sid: &str, project: &str,
    assignment: &str, artifact: &str, request_id: &str,
    expected: &council_requests::NativeTaskCouncilReceipt,
) {
    assert_native_root_reviewer_checkout(store, sid, project, assignment, artifact, request_id, expected);
    let original_status = store.session(sid).unwrap().status;
    for revoked in ["paused", "stopped", "interrupted", "error"] {
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![sid, revoked],
        ).unwrap();
        let projection = council_inspection_state(store, sid).unwrap().unwrap();
        assert!(!projection.verified_pass,
            "{assignment}: {revoked} root session must revoke live Council approval");
        assert!(council_requests::read_native_terminal(
            store, sid, project, assignment, artifact, request_id,
        ).is_err(), "{assignment}: {revoked} root cannot replay terminal proof");
    }
    store.db.execute(
        "UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![sid, original_status],
    ).unwrap();
    assert_eq!(council_requests::read_native_terminal(
        store, sid, project, assignment, artifact, request_id,
    ).unwrap(), expected.clone(),
        "{assignment}: restoring the original native scope must revalidate the same receipt");
}

/// Exercise direct-bot and automatic-root seats alongside a real child Council.
/// Native reviewer callbacks and task-owned child receipts must both settle
/// before the existing root gate can approve M6 or M7.
fn assert_nested_mixed_root_callbacks(
    include_automatic: bool, strategy: council::CouncilExecutionStrategy,
) {
    // The fixture exercises real native issuance, callback and terminal gates,
    // but deliberately does not start a provider CLI. Do not require one in CI.
    crate::providers::with_test_executable_override("codex", || {
        run_nested_mixed_root_callbacks(include_automatic, strategy);
    });
}

fn run_nested_mixed_root_callbacks(
    include_automatic: bool, strategy: council::CouncilExecutionStrategy,
) {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["quality-direct", "security-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.reviewer_bot_ids = vec!["quality-direct".into()];
        config.automatic_reviewers = usize::from(include_automatic);
        config.strategy = strategy;
        config.nested_bot_reviewers = vec![council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "security-child".into(),
            child_reviewers: 2, child_target: 9.5, child_max_rounds: 2,
        }];
        assert_eq!(config.mode(), if include_automatic { "m7" } else { "m6" });
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }

    let (started, _) = start_state(
        &state, &sid, "Review independently through all enabled Council sources",
        None, None,
    ).unwrap();
    // Pin a real native task request before the M6/M7 reviewer callbacks.
    // Inspecting a passing score without an authenticated terminal is insufficient.
    let (project, artifact, task) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "a".repeat(64);
        let assignment = if include_automatic { "m7-parallel-native" } else { "m6-parallel-native" };
        let task = council_requests::admit_native_task(
            &store, &sid, &project, assignment, &artifact,
        ).unwrap();
        (project, artifact, task)
    };
    let mut direct = reviewer_assignment("direct-root", "Quality");
    direct["councilReviewerSource"] = json!("direct_bot");
    let mut assignments = vec![direct];
    if include_automatic {
        let mut automatic = reviewer_assignment("automatic-root", "Compatibility");
        automatic["councilReviewerSource"] = json!("automatic");
        assignments.push(automatic);
    }
    call(&state, &sid, "pandacode_dispatch_workers",
        json!({"assignments": assignments})).unwrap();
    for _ in 0..if include_automatic { 2 } else { 1 } {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (run, _) = claim(&state, launch);
        assert!(run.config.reviewer_boundary);
        finish(&state, &run, "Native root reviewer findings.\nCouncil score: 9.7/10", true);
    }

    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Wait for authenticated child callbacks"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false,
        "root-only reports must not approve a composed Council");
    // An unselected reservation must block native launch and callbacks even
    // when every selected child still has its authentic reservation and grants.
    let extra_key = format!("native-council-child:{}:unselected", started.council_since);
    let genuine_key = format!("native-council-child:{}:security-child", started.council_since);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        for kind in ["council_child", "foreign_request_kind"] {
            assert_eq!(store.db.execute(
                "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                 SELECT parent_session_id,?2,?3,content,'foreign-child-session'
                 FROM architect_requests WHERE parent_session_id=?1 AND key=?4",
                rusqlite::params![&sid, &extra_key, kind, &genuine_key],
            ).unwrap(), 1);
            assert!(child_council::next_leaf_launch(&store, &std::collections::HashMap::new(), &root).is_err(),
                "an ambiguous child roster must not start a reviewer");
            assert!(child_council::verified_parent_seats(&store, &root).is_err());
            store.db.execute("DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                rusqlite::params![&sid, &extra_key]).unwrap();
        }
    }
    for index in 0..2 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Independent native child report.\nCouncil score: 9.5/10").unwrap();
            if index == 0 {
                store.db.execute(
                    "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
                     SELECT parent_session_id,?2,'foreign_request_kind',content,'foreign-child-session'
                     FROM architect_requests WHERE parent_session_id=?1 AND key=?3",
                    rusqlite::params![&sid, &extra_key, &genuine_key],
                ).unwrap();
            }
        }
        if index == 0 {
            let before = {
                let store = state.store.lock().unwrap();
                serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap()
            };
            completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
            let store = state.store.lock().unwrap();
            assert_eq!(serde_json::to_value(load(&store, &launch.admission.parent).unwrap().unwrap()).unwrap(), before,
                "a delayed callback cannot settle a child in an ambiguous roster");
            store.db.execute("DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                rusqlite::params![&sid, &extra_key]).unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    {
        let store = state.store.lock().unwrap();
        let pending = load(&store, &sid).unwrap().unwrap();
        assert!(!verified_council_pass(&store, &pending),
            "child leaf callbacks are not yet authenticated composite receipts");
        let assignment = if include_automatic { "m7-parallel-native" } else { "m6-parallel-native" };
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, assignment, &artifact, &task.request_id,
        ).is_err(), "M6/M7 cannot record a terminal receipt before its child composite settles");
    }
    let (finished, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"All enabled native Council sources settled"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(finished["completed"], true);
    let store = state.store.lock().unwrap();
    let saved = load(&store, &sid).unwrap().unwrap();
    assert_eq!(saved.council_status.as_ref().unwrap().state, "passed");
    assert_eq!(saved.council_status.as_ref().unwrap().lowest, Some(9.5));
    assert!(verified_council_pass(&store, &saved));
    let assignment = if include_automatic { "m7-parallel-native" } else { "m6-parallel-native" };
    let terminal = council_requests::record_native_terminal(
        &store, &sid, &project, assignment, &artifact, &task.request_id,
    ).unwrap();
    assert_eq!(terminal.outcome, "passed");
    assert_eq!(terminal.reviewed_round, Some(1));
    assert_eq!(council_requests::record_native_terminal(
        &store, &sid, &project, assignment, &artifact, &task.request_id,
    ).unwrap(), terminal, "a reentrant M6/M7 settlement must be idempotent");
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, assignment, &artifact, &task.request_id,
    ).unwrap(), terminal);
    assert_native_task_root_liveness(
        &store, &sid, &project, assignment, &artifact, &task.request_id, &terminal,
    );
    for reviewer in saved.workers.iter().filter(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.score.is_some())
    ) {
        for (insert, delete) in [
            ("INSERT INTO bot_tasks(session_id,bot_id) VALUES(?1,'quality-direct')",
             "DELETE FROM bot_tasks WHERE session_id=?1"),
            ("INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
              VALUES('quality-direct','direct','foreign-root-review',?1,0)",
             "DELETE FROM bot_threads WHERE session_id=?1"),
        ] {
            store.db.execute(insert, [&reviewer.session_id]).unwrap();
            assert!(!verified_council_pass(&store, &saved),
                "a root reviewer attached to ordinary bot work cannot approve");
            assert!(council_requests::read_native_terminal(
                &store, &sid, &project, assignment, &artifact, &task.request_id,
            ).is_err(), "foreign bot ownership cannot replay a terminal receipt");
            store.db.execute(delete, [&reviewer.session_id]).unwrap();
            assert_eq!(council_requests::read_native_terminal(
                &store, &sid, &project, assignment, &artifact, &task.request_id,
            ).unwrap(), terminal, "restoring isolated ownership revalidates the same receipt");
        }
    }
    let inspected = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert_eq!(inspected.usage.unique_attempts, if include_automatic { 2 } else { 1 });
    assert_eq!(inspected.composed_usage.unwrap().unique_attempts,
        if include_automatic { 4 } else { 3 },
        "one child composite is never double-counted as a root review");
    if strategy == council::CouncilExecutionStrategy::Escalated {
        assert!(saved.workers.iter().filter_map(|worker| worker.council.as_ref())
            .all(|seat| seat.round == 1),
            "a clean M6/M7 S2 review cannot invent a second root wave");
        let child = child_council::inspect(&store, &saved).unwrap();
        assert_eq!(child.len(), 1);
        assert_eq!(child[0].leaf_attempts.len(), 2,
            "a clean M6/M7 S2 review must not create extra child reviewers");
        assert!(child[0].leaf_attempts.iter().all(|leaf| leaf.round == 1),
            "a clean M6/M7 S2 child must retain its first-wave receipt");
        assert!(child[0].verified_escalation_receipt.is_none(),
            "no trigger means no native S2 second-wave evidence");
    }

    store.db.execute(
        "INSERT INTO architect_requests(parent_session_id,key,kind,content,worker_id)
         SELECT parent_session_id,?2,'foreign_request_kind',content,'foreign-child-session'
         FROM architect_requests WHERE parent_session_id=?1 AND key=?3",
        rusqlite::params![&sid, &extra_key, &genuine_key],
    ).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "an unexpected reservation must revoke a previously passing root gate");
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, assignment, &artifact, &task.request_id,
    ).is_err());
    store.db.execute("DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![&sid, &extra_key]).unwrap();
    assert!(verified_council_pass(&store, &saved));
    let children = child_council::verified_parent_seats(&store, &saved)
        .unwrap().unwrap();
    assert_eq!(children.len(), 1);
    let mut forged = saved.clone();
    let direct = forged.workers.iter_mut()
        .find(|worker| worker.reviewer_binding.as_ref()
            .and_then(|binding| binding.reviewer_bot_id.as_deref())
            == Some("quality-direct"))
        .expect("one direct bot reviewer");
    direct.reviewer_binding.as_mut().unwrap().roster_bot_ids.clear();
    assert!(council::status_for_authenticated_children(&forged, &children).is_none(),
        "a claimed direct bot without its frozen native roster cannot approve M6/M7");
    assert!(!verified_council_pass(&store, &forged));
    let original = saved.workers.iter()
        .find(|worker| worker.reviewer_binding.as_ref()
            .and_then(|binding| binding.reviewer_bot_id.as_deref())
            == Some("quality-direct"))
        .unwrap();
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, format!("native-reviewer-authority:{}", original.id)],
    ).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "a revoked real direct-bot grant invalidates the composed terminal verdict");
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, assignment, &artifact, &task.request_id,
    ).is_err(), "revoking the direct reviewer must revoke a previously issued M6/M7 task receipt");
}

#[test]
fn hierarchical_s2_root_worker_and_session_identities_are_unique_across_waves() {
    let mut config = on(9.0, 2, 0);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    config.force_escalation = true;
    config.automatic_reviewers = 1;
    config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: "security-child".into(), child_reviewers: 2,
        child_target: 9.0, child_max_rounds: 2,
    });
    config.validate().unwrap();
    let mut first = seat("root-first", 1, Some(9.6), SINCE + 1);
    first.session_id = "root-native-session-one".into();
    let mut second = seat("root-second", 2, Some(9.6), SINCE + 2);
    second.session_id = "root-native-session-two".into();
    let root = team_with(config, vec![first, second]);
    assert!(council::independent_s2_root_identities(&root),
        "two different native workers and sessions are eligible for S2");
    let mut duplicate_worker = root.clone();
    let first_id = duplicate_worker.workers[0].id.clone();
    duplicate_worker.workers[1].id = first_id;
    assert!(!council::independent_s2_root_identities(&duplicate_worker),
        "a new session with a reused worker ID cannot supply an independent S2 vote");
    let mut duplicate_session = root.clone();
    let first_session = duplicate_session.workers[0].session_id.clone();
    duplicate_session.workers[1].session_id = first_session;
    assert!(!council::independent_s2_root_identities(&duplicate_session),
        "renaming a worker cannot turn the original native session into a new S2 vote");
    let mut empty_identity = root.clone();
    empty_identity.workers[1].session_id.clear();
    assert!(!council::independent_s2_root_identities(&empty_identity));
    let mut old_cycle = root.clone();
    let mut historical = old_cycle.workers[0].clone();
    historical.created_at = SINCE - 1;
    historical.id = "retired-root-worker".into();
    historical.session_id = "retired-root-session".into();
    old_cycle.workers.push(historical);
    assert!(council::independent_s2_root_identities(&old_cycle),
        "distinct earlier Council reviewers must not count toward the current quorum");
    for index in 0..2 {
        let mut reused_worker = old_cycle.clone();
        reused_worker.workers[index].id = "retired-root-worker".into();
        assert!(!council::independent_s2_root_identities(&reused_worker),
            "neither current wave can reuse a retired Council worker");
        let mut reused_session = old_cycle.clone();
        reused_session.workers[index].session_id = "retired-root-session".into();
        assert!(!council::independent_s2_root_identities(&reused_session),
            "neither current wave can reuse a retired native reviewer session");
        let mut invalid_score = root.clone();
        invalid_score.workers[index].council.as_mut().unwrap().score = Some(10.1);
        assert!(!council::independent_s2_root_identities(&invalid_score));
        let mut invalid_round = root.clone();
        invalid_round.workers[index].council.as_mut().unwrap().round = 3;
        assert!(!council::independent_s2_root_identities(&invalid_round),
            "a current third wave must not be ignored by the bounded S2 authority gate");
    }
}

/// Forced hierarchical S2 can issue genuinely new root callbacks only after
/// the first-wave child has produced a verified composite seat. Phase-two
/// root scores alone must never substitute for a new child Council receipt.
#[test]
fn nested_m5_forced_s2_admits_fresh_root_review_only_after_child_receipts() {
    assert_nested_forced_s2_root_callbacks("m5");
}

#[test]
fn nested_m6_forced_s2_requires_fresh_direct_and_child_callbacks() {
    assert_nested_forced_s2_root_callbacks("m6");
}

#[test]
fn nested_m7_forced_s2_requires_all_three_fresh_native_sources() {
    assert_nested_forced_s2_root_callbacks("m7");
}

fn assert_nested_forced_s2_root_callbacks(mode: &str) {
    crate::providers::with_test_executable_override("codex", || {
        run_nested_forced_s2_root_callbacks(mode, false);
    });
}

#[test]
fn forced_nested_s2_does_not_dispatch_child_escalation_for_below_criterion_root_wave() {
    crate::providers::with_test_executable_override("codex", || {
        run_nested_forced_s2_root_callbacks("m5", true);
    });
}

fn run_nested_forced_s2_root_callbacks(mode: &str, criterion_deficit: bool) {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "quality-direct"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.force_escalation = true;
        config.automatic_reviewers = usize::from(matches!(mode, "m5" | "m7"));
        if matches!(mode, "m6" | "m7") {
            config.reviewer_bot_ids = vec!["quality-direct".into()];
        }
        config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "security-child".into(), child_reviewers: 2,
            child_target: 9.5, child_max_rounds: 2,
        });
        if criterion_deficit {
            config.criteria_source = council::CouncilCriteriaSource::User;
            config.criteria.push(council::CouncilCriterion {
                id: "correctness".into(), lens: "correctness".into(),
                required: true, target: 9.6,
                evidence_required: false, native_evidence: None,
            });
        }
        assert_eq!(config.mode(), mode);
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid, "Force a second independent Council wave", None, None).unwrap();
    let assignment = format!("{mode}-forced-s2-native");
    let (project, artifact, task) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "f".repeat(64);
        let task = council_requests::admit_native_task(
            &store, &sid, &project, &assignment, &artifact,
        ).unwrap();
        (project, artifact, task)
    };
    let assignments = |round: usize| {
        let mut selected = Vec::new();
        if matches!(mode, "m6" | "m7") {
            let mut direct = reviewer_assignment(
                &format!("s2-direct-{round}"), "Quality");
            direct["councilReviewerSource"] = json!("direct_bot");
            selected.push(direct);
        }
        if matches!(mode, "m5" | "m7") {
            let mut automatic = reviewer_assignment(
                &format!("s2-automatic-{round}"), "correctness");
            automatic["councilReviewerSource"] = json!("automatic");
            selected.push(automatic);
        }
        selected
    };
    let root_count = assignments(1).len();
    call(&state, &sid, "pandacode_dispatch_workers",
        json!({"assignments": assignments(1)})).unwrap();
    let mut root_sessions = std::collections::HashSet::new();
    for _ in 0..root_count {
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (run, _) = claim(&state, action);
        assert!(run.config.reviewer_boundary);
        assert!(root_sessions.insert(run.config.session_id.clone()));
        finish(&state, &run, "Independent root review.\nCouncil score: 9.7/10", true);
    }
    let second_request = json!({"assignments": assignments(2)});
    let early = call(&state, &sid, "pandacode_dispatch_workers", second_request.clone()).unwrap_err();
    assert!(early.contains("first-wave root and child receipts"), "{early}");
    assert_eq!(saved(&state, &sid).workers.iter()
        .filter(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2)).count(), 0,
        "rejected early S2 admission must not create a reviewer session");
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Await real child callbacks"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..2 {
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            let report = if criterion_deficit {
                "Independent child criterion evidence.\nCouncil score: 9.7/10"
            } else {
                "Independent child evidence.\nCouncil score: 9.5/10"
            };
            store.message(&action.sid, "assistant", report).unwrap();
        }
        completed_state(&state, &action.sid, Some(&action.admission), true, false, &mut |_| {});
    }
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"First wave settled"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false, "forced S2 cannot pass on its first wave");
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert!(child_council::verified_parent_seats(&store, &root).unwrap().is_some(),
            "a complete authenticated first child wave must remain available during S2 leaf escalation");
        assert!(child_council::verified_s2_receipts(&store, &root).unwrap().is_none(),
            "an admitted but unfinished S2 child wave is not an authenticated terminal receipt");
        assert!(council_evidence_is_current(&store, &root),
            "a completed first root wave must retain the current artifact revision");
        let mut first_wave = root.clone();
        first_wave.workers.retain(|worker|
            worker.council.as_ref().is_none_or(|seat| seat.round == 1));
        first_wave.config.council.as_mut().unwrap().force_escalation = false;
        let first_children = child_council::verified_parent_seats(&store, &root)
            .unwrap().expect("authenticated first-wave child seats");
        assert!(council::status_for_authenticated_children(&first_wave, &first_children).is_some(),
            "the native first-wave scoring and composite gate must pass before escalation");
        assert!(mixed_native_authority_current(&store, &first_wave),
            "the frozen first-wave root reviewer grant must still be valid");
        assert!(eligible_hierarchical_s2_root_escalation(&store, &root),
            "the unchanged frozen policy and authenticated first wave must permit a new root session");
        let mut replay = root.clone();
        let mut retired = root.workers.iter()
            .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 1))
            .unwrap().clone();
        retired.created_at = root.council_since - 1;
        retired.id = "retired-first-wave-worker".into();
        replay.workers.push(retired);
        assert!(!eligible_hierarchical_s2_root_escalation(&store, &replay),
            "a real first-wave callback cannot authorize escalation using a retired native session");
        let mut forged = root.clone();
        let first = forged.workers.iter_mut()
            .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 1))
            .unwrap();
        first.council.as_mut().unwrap().score = Some(10.0);
        assert!(!eligible_hierarchical_s2_root_escalation(&store, &forged),
            "a forged first-wave root score must never permit escalation");
    }
    let assigned = call(&state, &sid, "pandacode_dispatch_workers", second_request).unwrap();
    assert_eq!(assigned["queued"], true);
    for _ in 0..root_count {
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (run, _) = claim(&state, action);
        assert!(run.config.reviewer_boundary);
        assert!(root_sessions.insert(run.config.session_id.clone()),
            "the forced S2 root wave must use fresh native sessions");
        let report = if criterion_deficit {
            "Global target met, required criterion missed.\nCouncil score: 9.5/10"
        } else {
            "Independent follow-up root review.\nCouncil score: 9.8/10"
        };
        finish(&state, &run, report, true);
    }
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert_eq!(root.workers.iter().filter(|w| w.council.as_ref().is_some_and(|s| s.round == 2)).count(), root_count);
    let config = root.config.council.as_ref().unwrap();
    if criterion_deficit {
        assert!(root.workers.iter().any(|worker| worker.council.as_ref()
            .is_some_and(|seat| seat.round == 2 && seat.score == Some(9.5))));
        assert!(!child_council::fresh_s2_root_reviewers(&store, &root, config),
            "an authenticated global passing score cannot authorize child escalation when the required criterion is below target");
        assert!(!verified_council_pass(&store, &root));
        drop(store);
        let (waiting, _) = dispatch_state(&state, &sid, started.generation,
            "pandacode_finish_team", json!({"summary":"Do not spend child review budget on a deficient root wave"}),
            &std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert_eq!(waiting["completed"], false);
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let child = child_council::inspect(&store, &root).unwrap();
        assert_eq!(child[0].leaf_attempts.len(), 2,
            "no second child wave may be issued before the required root criterion passes");
        assert!(child[0].verified_escalation_receipt.is_none());
        assert!(!verified_council_pass(&store, &root));
        return;
    }
    assert!(child_council::fresh_s2_root_reviewers(&store, &root, config));
    // A previous cycle's second-wave report is historical, not an extra
    // current reviewer. The same row in the live cycle must block admission.
    let mut history = root.clone();
    let mut previous = root.workers.iter()
        .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
        .unwrap().clone();
    previous.created_at = root.council_since - 1;
    previous.id = "historical-root-worker".into();
    previous.session_id = "historical-root-session".into();
    history.workers.push(previous);
    assert!(child_council::fresh_s2_root_reviewers(&store, &history, config),
        "retained historical second-wave reviewers cannot block a fresh cycle");
    history.workers.last_mut().unwrap().created_at = root.council_since;
    assert!(!child_council::fresh_s2_root_reviewers(&store, &history, config),
        "an extra current-cycle reviewer must still block the native quorum");
    assert!(council_requests::record_native_terminal(
        &store, &sid, &project, &assignment, &artifact, &task.request_id,
    ).is_err(), "a fresh root wave without fresh child receipts is not terminal");
    assert!(!verified_council_pass(&store, &root),
        "fresh root callbacks cannot replace missing phase-two child evidence");
    drop(store);
    let (waiting, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Admit fresh child escalation reviewers"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(waiting["completed"], false, "S2 must not approve on admission alone");
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let child = child_council::inspect(&store, &root).unwrap();
        assert_eq!(child.len(), 1);
        assert_eq!(child[0].status, "child_escalation_reviewing");
        assert!(child[0].verified_escalation_receipt.is_none(),
            "admission and queued second-wave reviewers cannot create an evidence receipt");
        assert_eq!(child[0].leaf_attempts.len(), 4,
            "second S2 child wave must issue two additional actual native reviewers");
        assert_eq!(child[0].leaf_attempts.iter().filter(|leaf| leaf.round == 2).count(), 2);
        assert!(child[0].verified_child_receipt.is_some(),
            "first-wave receipt remains immutable and reverified");
        assert!(child_council::verified_parent_seats(&store, &root).unwrap().is_some(),
            "the frozen first-wave parent receipt stays available for admission");
        assert!(child_council::verified_s2_receipts(&store, &root).unwrap().is_none(),
            "pending second-wave leaves cannot create a terminal receipt");
        assert!(!verified_council_pass(&store, &root),
            "a first-wave receipt must never approve the second wave");
    }
    for _ in 0..2 {
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        assert!(!root_sessions.contains(&action.sid),
            "child escalation cannot reuse a root reviewer session");
        {
            let store = state.store.lock().unwrap();
            // The root's second-wave grant remains a prerequisite even after
            // the child leaf is queued and launched. A changed root score
            // must not authorize its callback merely because the child receipt
            // and artifact pin still match.
            let current = load(&store, &sid).unwrap().unwrap();
            assert!(child_council::authorize_leaf(&store, &action.sid, &action.admission).is_ok());
            let mut tampered = current.clone();
            let root_reviewer = tampered.workers.iter_mut()
                .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
                .unwrap();
            root_reviewer.council.as_mut().unwrap().score = Some(1.0);
            store.db.execute(
                "UPDATE architect_teams SET content=?2 WHERE session_id=?1",
                rusqlite::params![sid, serde_json::to_string(&tampered).unwrap()],
            ).unwrap();
            let denied = child_council::authorize_leaf(&store, &action.sid, &action.admission);
            store.db.execute(
                "UPDATE architect_teams SET content=?2 WHERE session_id=?1",
                rusqlite::params![sid, serde_json::to_string(&current).unwrap()],
            ).unwrap();
            assert!(denied.unwrap_err().contains("forced S2 root escalation authority was revoked"));
            assert!(child_council::authorize_leaf(&store, &action.sid, &action.admission).is_ok());
            store.message(&action.sid, "assistant",
                "Fresh independent child S2 review.\nCouncil score: 9.6/10").unwrap();
        }
        completed_state(&state, &action.sid, Some(&action.admission), true, false, &mut |_| {});
    }
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let child = child_council::inspect(&store, &root).unwrap();
    assert_eq!(child[0].leaf_attempts.iter().filter(|leaf|
        leaf.round == 2 && leaf.status == "completed" && leaf.score == Some(9.6)).count(), 2);
    assert!(!verified_council_pass(&store, &root),
        "second-wave callbacks are real, but final hierarchical S2 reconciliation remains fail-closed");
    drop(store);
    let (waiting, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Second native root and child waves settled"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(waiting["completed"], true,
        "only fresh root callbacks and independently reverified child receipts may pass S2");
    let store = state.store.lock().unwrap();
    let saved = load(&store, &sid).unwrap().unwrap();
    let inspected = child_council::inspect(&store, &saved).unwrap();
    let child = &inspected[0];
    assert_eq!(child.status, "child_escalation_evidence_ready_root_pending");
    let first = child.verified_child_receipt.as_ref().unwrap();
    let second = child.verified_escalation_receipt.as_ref()
        .expect("only two real settled native second-wave callbacks may yield a receipt");
    assert_eq!(second.lowest_score, 9.6);
    assert_eq!(second.leaf_worker_ids.len(), 2);
    assert!(first.leaf_worker_ids.iter().all(|id| !second.leaf_worker_ids.contains(id)),
        "second-wave reviewer identities must not reuse an earlier native grant");
    assert_eq!(first.root_cycle_id, second.root_cycle_id);
    assert_eq!(first.policy_sha256, second.policy_sha256);
    assert_eq!(saved.council_status.as_ref().unwrap().state, "passed");
    assert_eq!(saved.council_status.as_ref().unwrap().round, 2);
    assert_eq!(saved.council_status.as_ref().unwrap().lowest, Some(9.5));
    assert!(verified_council_pass(&store, &saved),
        "the separate root and child waves must both pass the native S2 terminal gate");
    let terminal = council_requests::record_native_terminal(
        &store, &sid, &project, &assignment, &artifact, &task.request_id,
    ).unwrap();
    assert_eq!(terminal.outcome, "passed");
    assert_eq!(terminal.reviewed_round, Some(2));
    assert_eq!(council_requests::record_native_terminal(
        &store, &sid, &project, &assignment, &artifact, &task.request_id,
    ).unwrap(), terminal, "forced S2 terminal settlement must be idempotent");
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, &assignment, &artifact, &task.request_id,
    ).unwrap(), terminal);
    let parent_seats = child_council::verified_parent_seats(&store, &saved).unwrap().unwrap();
    let child_receipts = child_council::verified_s2_receipts(&store, &saved).unwrap().unwrap();
    assert!(council::status_for_authenticated_children_s2(
        &saved, &parent_seats, &child_receipts).is_some());
    // Defense in depth: even if a caller supplies a shaped receipt, the
    // native S2 terminal gate must preserve the frozen leaf quorum and target.
    let mut short_wave = child_receipts.clone();
    short_wave[0].leaf_worker_ids.pop();
    assert!(council::status_for_authenticated_children_s2(
        &saved, &parent_seats, &short_wave).is_none(),
        "a two-seat child must not accept one second-wave leaf");
    let mut extra_wave = child_receipts.clone();
    extra_wave[0].leaf_worker_ids.push("phantom-leaf".into());
    assert!(council::status_for_authenticated_children_s2(
        &saved, &parent_seats, &extra_wave).is_none(),
        "a child cannot gain an extra unissued S2 reviewer");
    let mut below_child_target = child_receipts.clone();
    below_child_target[0].lowest_score = 9.2;
    assert!(council::status_for_authenticated_children_s2(
        &saved, &parent_seats, &below_child_target).is_none(),
        "a 9.2 child second wave cannot pass its stricter 9.5 target");
    let mut out_of_range_s2 = child_receipts.clone();
    out_of_range_s2[0].lowest_score = 10.1;
    assert!(council::status_for_authenticated_children_s2(
        &saved, &parent_seats, &out_of_range_s2).is_none(),
        "S2 cannot approve a forged child score above 10");
    let mut out_of_range_root = saved.clone();
    out_of_range_root.workers.iter_mut()
        .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
        .unwrap().council.as_mut().unwrap().score = Some(10.1);
    assert!(council::status_for_authenticated_children_s2(
        &out_of_range_root, &parent_seats, &child_receipts).is_none(),
        "S2 cannot approve an out-of-range native root score");
    // A corrupted phase-two root alias cannot be counted as a fresh vote on
    // top of the already authenticated child composite.
    let mut reused_child_session = saved.clone();
    reused_child_session.workers.iter_mut()
        .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
        .unwrap().session_id = parent_seats[0].child_session_id.clone();
    assert!(council::status_for_authenticated_children_s2(
        &reused_child_session, &parent_seats, &child_receipts).is_none(),
        "S2 root reviewers cannot reuse a child Council session identity");
    let mut reused_child_worker = saved.clone();
    reused_child_worker.workers.iter_mut()
        .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
        .unwrap().id = parent_seats[0].parent_worker_id.clone();
    assert!(council::status_for_authenticated_children_s2(
        &reused_child_worker, &parent_seats, &child_receipts).is_none(),
        "S2 root reviewers cannot reuse a child composite worker identity");
    // Even a fully verified second wave cannot conceal revocation of the
    // first root reviewer's authority after the terminal snapshot was saved.
    let first_root = saved.workers.iter()
        .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 1))
        .unwrap();
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, format!("native-reviewer-authority:{}", first_root.id)],
    ).unwrap();
    assert!(authenticated_hierarchical_status(&store, &saved).is_none(),
        "a later native wave must never conceal a revoked first-wave root grant");
    let mut projected = saved.clone();
    refresh_council(&store, &mut projected);
    assert_eq!(projected.council_status.as_ref().unwrap().state, "blocked",
        "the read-only Council status must never display an unverified Passed verdict");
    assert!(!verified_council_pass(&store, &saved));
    reviewer_security::record_native_authority(
        &store, &sid, first_root.reviewer_binding.as_ref().unwrap(),
    ).unwrap();
    assert!(authenticated_hierarchical_status(&store, &saved).is_some());
    assert!(verified_council_pass(&store, &saved),
        "restoring the exact grant may restore independently verified approval");

    let key = format!("native-council-child-s2-receipt:{}:security-child", saved.council_since);
    let original: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s2_receipt'",
        rusqlite::params![sid, key], |row| row.get(0),
    ).unwrap();
    let mut tampered: serde_json::Value = serde_json::from_str(&original).unwrap();
    tampered["lowestScore"] = json!(10.0);
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s2_receipt'",
        rusqlite::params![sid, key, tampered.to_string()],
    ).unwrap();
    assert!(child_council::inspect(&store, &saved).is_err(),
        "a forged persisted second-wave score must be rejected on native inspection");
    assert!(!verified_council_pass(&store, &saved),
        "tampering with a once-passed S2 receipt must revoke terminal approval");
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s2_receipt'",
        rusqlite::params![sid, key, original],
    ).unwrap();
    assert!(child_council::inspect(&store, &saved).unwrap()[0]
        .verified_escalation_receipt.is_some(),
        "a restored exact receipt remains independently revalidated");
    assert!(verified_council_pass(&store, &saved));
    let mut forged_root = saved.clone();
    forged_root.workers.iter_mut()
        .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
        .unwrap().council.as_mut().unwrap().score = Some(10.0);
    assert!(!verified_council_pass(&store, &forged_root),
        "a forged second-wave root score must never replace the native callback");
    let second_worker = saved.config.council.as_ref().unwrap()
        .nested_bot_reviewers.first().unwrap();
    assert_eq!(second_worker.bot_id, "security-child");
    let second_child_session = child.child_session_id.clone();
    let second_leaf = child.leaf_attempts.iter().find(|leaf| leaf.round == 2).unwrap();
    store.db.execute(
        "DELETE FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![second_child_session,
            format!("native-reviewer-authority:{}", second_leaf.worker_id)],
    ).unwrap();
    assert!(child_council::inspect(&store, &saved).is_err(),
        "a revoked native second-wave reviewer grant invalidates the recorded receipt");
    assert!(!verified_council_pass(&store, &saved));
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, &assignment, &artifact, &task.request_id,
    ).is_err(), "revoked child authority invalidates the native forced S2 terminal");
}



/// M4/S1 must settle two independent child Councils, not one composite vote
/// copied into the missing seat. A task receipt is issued only after the native
/// root callback has authenticated all four distinct child leaf executions.
#[test]
fn nested_m4_parallel_task_receipt_requires_both_child_council_callbacks() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Parallel;
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        assert_eq!(config.mode(), "m4");
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid,
        "Run both isolated native child Councils", None, None).unwrap();
    let (project, artifact, request) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "f".repeat(64);
        let request = council_requests::admit_native_task(
            &store, &sid, &project, "nested-m4-parallel-task", &artifact,
        ).unwrap();
        (project, artifact, request)
    };
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Await both child Councils"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    let mut child_parents = std::collections::HashSet::new();
    let mut leaf_sessions = std::collections::HashSet::new();
    for index in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        assert!(child_parents.insert(launch.admission.parent.clone()) || index > 0);
        assert!(leaf_sessions.insert(launch.sid.clone()),
            "all child callbacks require distinct native leaf sessions");
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Independent child Council evidence.\nCouncil score: 9.6/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
        if index == 2 {
            let store = state.store.lock().unwrap();
            let root = load(&store, &sid).unwrap().unwrap();
            assert!(!verified_council_pass(&store, &root),
                "three of four leaf callbacks cannot satisfy the root quorum");
            assert!(council_requests::record_native_terminal(
                &store, &sid, &project, "nested-m4-parallel-task",
                &artifact, &request.request_id,
            ).is_err(), "one unfinished child cannot mint a native terminal receipt");
        }
    }
    assert_eq!(child_parents.len(), 2, "each selected bot must own a child Architect");
    assert_eq!(leaf_sessions.len(), 4);
    let (settled, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Both independent child Councils passed"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(settled["completed"], true);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert!(verified_council_pass(&store, &root));
    let children = child_council::inspect(&store, &root).unwrap();
    assert_eq!(children.len(), 2);
    assert!(children.iter().all(|child|
        child.verified_child_receipt.is_some()
            && child.leaf_attempts.len() == 2
            && child.leaf_attempts.iter().all(|leaf| leaf.round == 1)));
    let terminal = council_requests::record_native_terminal(
        &store, &sid, &project, "nested-m4-parallel-task",
        &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(terminal.outcome, "passed");
    assert_eq!(terminal.reviewed_round, Some(1));
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-parallel-task",
        &artifact, &request.request_id,
    ).unwrap(), terminal, "one task must retain one idempotent terminal receipt");

    // A native session may be paused or stopped independently of a stale,
    // still-completed root snapshot. Historical child proof is not live authority.
    let previous_status = store.session(&sid).unwrap().status;
    for revoked in ["paused", "stopped", "interrupted", "error"] {
        store.db.execute(
            "UPDATE sessions SET status=?2 WHERE id=?1",
            rusqlite::params![sid, revoked],
        ).unwrap();
        assert!(!verified_council_pass(&store, &root),
            "M4: {revoked} native root session must revoke current child approval");
        assert!(council_requests::read_native_terminal(
            &store, &sid, &project, "nested-m4-parallel-task",
            &artifact, &request.request_id,
        ).is_err(), "M4: {revoked} native root cannot replay a terminal receipt");
    }
    store.db.execute(
        "UPDATE sessions SET status=?2 WHERE id=?1",
        rusqlite::params![sid, previous_status],
    ).unwrap();
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-parallel-task",
        &artifact, &request.request_id,
    ).unwrap(), terminal,
        "M4: restoring the original native session revalidates the same receipt");

    // Parallel nested reports must retain the full native report boundary.
    // A score tail or a later tool event must never replay a terminal receipt.
    for reservation in &children {
        let child = load(&store, &reservation.child_session_id).unwrap().unwrap();
        for leaf in &child.workers {
            assert_bounded_native_report(&store, &leaf.session_id, || {
                assert!(!verified_council_pass(&store, &root));
                assert!(council_requests::read_native_terminal(
                    &store, &sid, &project, "nested-m4-parallel-task",
                    &artifact, &request.request_id,
                ).is_err());
            });
        }
    }
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-parallel-task",
        &artifact, &request.request_id,
    ).unwrap(), terminal);

    // A corrupted second child's saved leaf must not count as another
    // independent reviewer after the native root already settled.
    let first_child = load(&store, &children[0].child_session_id).unwrap().unwrap();
    let mut sibling = load(&store, &children[1].child_session_id).unwrap().unwrap();
    sibling.workers[0].session_id = first_child.workers[0].session_id.clone();
    save(&store, &mut sibling).unwrap();
    let denied = child_council::verified_parent_seats(&store, &root).unwrap_err();
    assert!(denied.contains("duplicate native root/child leaf reviewer identity or session")
            || denied.contains("native leaf identity no longer matches issued ownership"),
        "S1 sibling leaf replay must be rejected before composite approval: {denied}");
    assert!(!verified_council_pass(&store, &root),
        "S1 cannot pass when two children share a reviewer session");
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-parallel-task",
        &artifact, &request.request_id,
    ).is_err(), "a corrupted sibling leaf must revoke native terminal proof");
}

// A genuine first-wave report may be replaced without changing its score.
// The second-wave native grant must refuse a callback until the exact receipt
// is restored; no new grant or synthetic score can satisfy the boundary.
fn assert_child_second_wave_rechecks_first_report(store: &Store, launch: &Launch) {
    let child = load(store, &launch.admission.parent).unwrap().unwrap();
    let first = child.workers.iter().find(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 1)).unwrap();
    let (message_id, report): (i64, String) = store.db.query_row(
        "SELECT id, content FROM messages WHERE session_id=?1 AND role='assistant'
         ORDER BY id DESC LIMIT 1", [&first.session_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap();
    let altered = report.replace("Council score:", "Substituted evidence.\nCouncil score:");
    assert_ne!(report, altered);
    let before = serde_json::to_value(&child).unwrap();
    child_council::authorize_leaf(store, &launch.sid, &launch.admission).unwrap();
    store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
        rusqlite::params![message_id, &altered]).unwrap();
    let denied = child_council::authorize_leaf(store, &launch.sid, &launch.admission)
        .unwrap_err();
    assert!(denied.contains("child receipt no longer matches"), "{denied}");
    assert_eq!(serde_json::to_value(
        load(store, &launch.admission.parent).unwrap().unwrap()).unwrap(), before,
        "revoked evidence cannot change the admitted child");
    store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
        rusqlite::params![message_id, &report]).unwrap();
    child_council::authorize_leaf(store, &launch.sid, &launch.admission).unwrap();
}

#[test]
fn nested_m4_s3_admits_fresh_child_challengers_without_approving_unverified_phase_two() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 2, 0);
        config.strategy = council::CouncilExecutionStrategy::TwoPhase;
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        assert_eq!(config.mode(), "m4");
        config.validate().unwrap();
        let mut invalid = config.clone();
        invalid.nested_bot_reviewers[0].child_max_rounds = 1;
        assert!(invalid.validate().unwrap_err().contains("two independent child Council phases"));
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid,
        "Run two independent task-owned phases for child Council review",
        None, None).unwrap();
    let (project, artifact, request) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "c".repeat(64);
        let request = council_requests::admit_native_task(
            &store, &sid, &project, "nested-m4-s3-native", &artifact,
        ).unwrap();
        (project, artifact, request)
    };
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Admit first S3 child phase"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Council findings JSON: [{\"severity\":\"medium\",\"category\":\"coverage\",\"title\":\"Missing edge case\",\"explanation\":\"Challenge the replay boundary\"}]\nCouncil score: 9.6/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    // The native score remains valid at the end of each oversized report,
    // but the adversarial wave must not be admitted from a truncated handoff.
    let (report_id, original_report) = {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let children = child_council::inspect(&store, &root).unwrap();
        let first = load(&store, &children[0].child_session_id).unwrap().unwrap();
        store.db.query_row(
            "SELECT id, content FROM messages WHERE session_id=?1 AND role='assistant'
             ORDER BY id DESC LIMIT 1",
            [&first.workers[0].session_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        ).unwrap()
    };
    for padding in ["x".repeat(8_500), "∑".repeat(3_000)] {
        {
            let store = state.store.lock().unwrap();
            let oversized = original_report.replace("\nCouncil score: 9.6/10",
                &format!("\n{padding}\nCouncil score: 9.6/10"));
            assert!(oversized.len() > 8192);
            store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                rusqlite::params![report_id, oversized]).unwrap();
        }
        let denied = dispatch_state(&state, &sid, started.generation,
            "pandacode_finish_team", json!({"summary":"Reject oversized S3 evidence"}),
            &std::sync::atomic::AtomicBool::new(false)).unwrap_err();
        assert!(denied.contains("exceeds the bounded native report budget"), "{denied}");
        {
            let store = state.store.lock().unwrap();
            let root = load(&store, &sid).unwrap().unwrap();
            assert!(child_council::inspect(&store, &root).unwrap().iter()
                .all(|child| child.leaf_attempts.len() == 2),
                "denied S3 handoff must roll back all challenger admission");
            assert!(!verified_council_pass(&store, &root));
            store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                rusqlite::params![report_id, &original_report]).unwrap();
        }
    }
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Admit independent S3 challengers"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    {
        let store = state.store.lock().unwrap();
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, "nested-m4-s3-native", &artifact,
            &request.request_id,
        ).is_err(), "S3 first-phase child results cannot authorize a task terminal receipt");
    }
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let children = child_council::inspect(&store, &root).unwrap();
        assert_eq!(children.len(), 2);
        assert!(children.iter().all(|child| child.verified_child_receipt.is_some()
            && child.leaf_attempts.len() == 4
            && child.leaf_attempts.iter().filter(|leaf| leaf.round == 2).count() == 2));
        assert!(!verified_council_pass(&store, &root),
            "challenger admission is not a second-phase Council approval");
        for child in &children {
            for leaf in child.leaf_attempts.iter().filter(|leaf| leaf.round == 2) {
                let prompt: String = store.db.query_row(
                    "SELECT task_description FROM sessions WHERE id=(
                        SELECT session_id FROM architect_workers
                        WHERE parent_session_id=?1 AND worker_id=?2)",
                    rusqlite::params![child.child_session_id, leaf.worker_id],
                    |row| row.get(0),
                ).unwrap();
                assert!(prompt.contains("S3 NATIVE CHILD CHALLENGE HANDOFF"));
                assert!(prompt.contains("Missing edge case"));
                assert!(!prompt.contains("Council score: 9.6/10"),
                    "phase-one numeric scores cannot bias independent challengers");
            }
        }
    }
    let (replayed, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Challengers are still running"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(replayed["completed"], false);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert!(child_council::inspect(&store, &root).unwrap().iter()
            .all(|child| child.leaf_attempts.len() == 4));
    }
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            assert_child_second_wave_rechecks_first_report(&store, &launch);
            let root = load(&store, &sid).unwrap().unwrap();
            let sibling = child_council::inspect(&store, &root).unwrap().into_iter()
                .find(|child| child.child_session_id != launch.admission.parent).unwrap();
            let sibling = load(&store, &sibling.child_session_id).unwrap().unwrap();
            let first = sibling.workers.iter().find(|leaf|
                leaf.council.as_ref().is_some_and(|seat| seat.round == 1)).unwrap();
            let (message_id, original): (i64, String) = store.db.query_row(
                "SELECT id, content FROM messages WHERE session_id=?1 AND role='assistant'
                 ORDER BY id DESC LIMIT 1", [&first.session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap();
            let changed = original.replace("Council score: 9.6/10", "Council score: 8.0/10");
            assert_ne!(original, changed);
            store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                rusqlite::params![message_id, &changed]).unwrap();
            assert!(child_council::authorize_leaf(&store, &launch.sid, &launch.admission).is_err(),
                "revoked sibling first-phase evidence must deny an existing S3 challenge");
            store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                rusqlite::params![message_id, &original]).unwrap();
            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
            store.message(&launch.sid, "assistant",
                "Independent challenge, still awaiting a native phase-two receipt.\nCouncil score: 9.7/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let (settled, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Verify both authenticated S3 child phases"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(settled["completed"], true,
        "M4/S3 requires two independently authenticated child phases before terminal approval");
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert!(verified_council_pass(&store, &root),
        "only fresh native challenge receipts can settle the root Council");
    let terminal = council_requests::record_native_terminal(
        &store, &sid, &project, "nested-m4-s3-native", &artifact,
        &request.request_id,
    ).unwrap();
    assert_eq!(terminal.outcome, "passed");
    assert_eq!(terminal.reviewed_round, Some(2));
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-s3-native", &artifact,
        &request.request_id,
    ).unwrap(), terminal, "M4/S3 task proof must be idempotent");
    let challenges = child_council::verified_s3_receipts(&store, &root).unwrap().unwrap();
    assert_eq!(challenges.len(), 2, "both native S3 child phases must have authenticated receipts");
    assert_pending_child_does_not_hide_conflicting_sibling(&store, &root, true);
    assert!(challenges.iter().all(|receipt|
        receipt.phase_one_receipt_sha256.len() == 64
            && receipt.phase_two.leaf_worker_ids.len() == 2
            && receipt.phase_two.lowest_score >= 9.5));
    assert_native_task_root_liveness(
        &store, &sid, &project, "nested-m4-s3-native",
        &artifact, &request.request_id, &terminal,
    );
    let leaves = child_council::inspect(&store, &root).unwrap().into_iter()
        .flat_map(|child| child.leaf_attempts.into_iter().map(|leaf| leaf.worker_id))
        .collect::<Vec<_>>();
    assert_eq!(leaves.len(), 8);
    assert_eq!(leaves.iter().collect::<std::collections::HashSet<_>>().len(), 8,
        "S3 native reviewer identities must remain distinct across two children and two phases");
    for reservation in child_council::inspect(&store, &root).unwrap() {
        let child = load(&store, &reservation.child_session_id).unwrap().unwrap();
        for leaf in child.workers.iter().filter(|leaf|
            leaf.council.as_ref().is_some_and(|seat| seat.round == 2))
        {
            assert_bounded_native_report(&store, &leaf.session_id, || {
                assert!(!verified_council_pass(&store, &root),
                    "an invalid native S3 challenge must revoke root approval");
                assert!(council_requests::read_native_terminal(
                    &store, &sid, &project, "nested-m4-s3-native", &artifact,
                    &request.request_id,
                ).is_err());
            });
            assert!(verified_council_pass(&store, &root));
            assert_eq!(council_requests::read_native_terminal(
                &store, &sid, &project, "nested-m4-s3-native", &artifact,
                &request.request_id,
            ).unwrap(), terminal);
        }
    }
    // Persisted challenge receipts must match the original native callbacks,
    // including after an untrusted record is modified and later restored.
    let key = format!("native-council-child-s3-receipt:{}:security-child", root.council_since);
    assert_child_receipt_metadata_is_bound(&store, &root, &key);
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-s3-native", &artifact,
        &request.request_id,
    ).unwrap(), terminal);
    let recorded: String = store.db.query_row(
        "SELECT content FROM architect_requests
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s3_receipt'",
        rusqlite::params![sid, key], |row| row.get(0),
    ).unwrap();
    let mut forged: serde_json::Value = serde_json::from_str(&recorded).unwrap();
    forged["phaseTwo"]["lowestScore"] = json!(10.0);
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s3_receipt'",
        rusqlite::params![sid, key, forged.to_string()],
    ).unwrap();
    assert!(child_council::verified_s3_receipts(&store, &root).is_err(),
        "a forged phase-two receipt must fail native challenge verification");
    assert!(!verified_council_pass(&store, &root),
        "a modified receipt must revoke an otherwise completed root approval");
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-s3-native", &artifact,
        &request.request_id,
    ).is_err(), "a stale child receipt must revoke the previously issued task result");
    store.db.execute(
        "UPDATE architect_requests SET content=?3
         WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s3_receipt'",
        rusqlite::params![sid, key, recorded],
    ).unwrap();
    assert_eq!(child_council::verified_s3_receipts(&store, &root).unwrap().unwrap().len(), 2,
        "restoring the exact native receipt must restore read-only verification");
    assert!(verified_council_pass(&store, &root),
        "only the restored exact native receipt may revalidate the stored pass");
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m4-s3-native", &artifact,
        &request.request_id,
    ).unwrap(), terminal, "restoring exact S3 evidence must revalidate the same task receipt");
}


/// Oversized, malformed or duplicate S2/S3 findings must not become a clean
/// callback merely because the final score is unchanged. Exercise report
/// bounds and structured findings validation with recovery of exact proof.
fn assert_bounded_native_report(
    store: &Store, session_id: &str, mut assert_revoked: impl FnMut(),
) {
    let (report_id, original): (i64, String) = store.db.query_row(
        "SELECT id,content FROM messages WHERE session_id=?1 AND role='assistant' ORDER BY id DESC LIMIT 1",
        [session_id], |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap();
    let hidden_finding = json!([{"severity":"high","category":"security",
        "title":"Omitted critical evidence","explanation":"This finding is outside the legacy score tail"}]);
    let oversized = [
        format!("Council findings JSON: {hidden_finding}\n{}\n{original}", "x".repeat(8192)),
        format!("{}\n{original}", "\u{00e9}".repeat(4200)),
    ];
    assert!(oversized.iter().all(|report| report.len() > 8192));
    let ambiguous = [
        format!("Council findings JSON: [\n{original}"),
        format!("Council findings JSON: {hidden_finding}\nCouncil findings JSON: []\n{original}"),
    ];
    assert!(ambiguous.iter().all(|report| report.len() <= 8192));
    for changed in oversized.into_iter().chain(ambiguous) {
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![report_id, changed]).unwrap();
        assert_revoked();
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![report_id, &original]).unwrap();
    }
    // A later native tool event makes the previously scored report stale.
    // Revalidation must enforce the same turn boundary as the callback.
    store.message(session_id, "tool", "Review tool activity after the scored report").unwrap();
    let tool_id: i64 = store.db.query_row(
        "SELECT MAX(id) FROM messages WHERE session_id=?1 AND role='tool'",
        [session_id], |row| row.get(0),
    ).unwrap();
    assert!(tool_id > report_id);
    assert_revoked();
    assert_eq!(store.db.execute("DELETE FROM messages WHERE id=?1", [tool_id]).unwrap(), 1);
}

#[test]
fn native_s2_s3_callbacks_reject_invalid_reports_before_recording_a_score() {
    for strategy in [council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase] {
        for report in [
            format!("{}\nCouncil score: 9.8/10", "x".repeat(8192)),
            format!("{}\nCouncil score: 9.8/10", "\u{00e9}".repeat(4096)),
            "Council findings JSON: invalid\nCouncil score: 9.8/10".into(),
            "Council findings JSON: []\nCouncil findings JSON: []\nCouncil score: 9.8/10".into(),
        ] {
            let mut config = on(9.0, 3, 2);
            config.strategy = strategy;
            let (state, sid) = council_state(config);
            call(&state, &sid, "pandacode_dispatch_workers", json!({
                "assignments": [reviewer_assignment("bounded-security", "security"),
                    reviewer_assignment("bounded-correctness", "correctness")]
            })).unwrap();
            let (run, _) = claim(&state, next_action_state(&state, &mut |_| {}).unwrap().unwrap());
            finish(&state, &run, &report, true);
            let team = saved(&state, &sid);
            let worker = team.workers.iter().find(|w| w.session_id == run.config.session_id).unwrap();
            assert_eq!(worker.status, "queued", "{strategy:?}: invalid report must request a bounded retry");
            assert_eq!(worker.council.as_ref().unwrap().score, None);
            assert!(worker.score_nudged);
            assert!(worker.resume_prompt.as_deref().unwrap().contains("8192 UTF-8 bytes"));
        }
    }
}

#[test]
fn native_composed_child_callbacks_inherit_the_root_report_boundary() {
    for strategy in [council::CouncilExecutionStrategy::Parallel,
        council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase] {
        let (state, sid) = state_fixture();
        {
            let store = state.store.lock().unwrap();
            let project = store.session(&sid).unwrap().project_id;
            for bot in ["bounded-child-a", "bounded-child-b"] {
                store.db.execute(
                    "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                     VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                    rusqlite::params![bot, project, storage::now()],
                ).unwrap();
            }
            let mut root = load(&store, &sid).unwrap().unwrap();
            let mut policy = on(9.0, 3, 0);
            policy.strategy = strategy;
            policy.nested_bot_reviewers = ["bounded-child-a", "bounded-child-b"]
                .iter().map(|bot| council::CouncilNestedReviewer {
                    escalation_policy: Default::default(), bot_id: (*bot).into(),
                    child_reviewers: 2, child_target: 9.0, child_max_rounds: 2,
                }).collect();
            root.config.council = Some(policy);
            root.status = "ready".into();
            root.round = 0;
            save(&store, &mut root).unwrap();
        }
        let (started, _) = start_state(&state, &sid, "Review the immutable artifact", None, None).unwrap();
        dispatch_state(&state, &sid, started.generation, "pandacode_finish_team",
            json!({"summary":"Admit real nested reviewers"}),
            &std::sync::atomic::AtomicBool::new(false)).unwrap();
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
            store.message(&launch.sid, "assistant",
                "Council findings JSON: invalid\nCouncil score: 9.8/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
        {
            let store = state.store.lock().unwrap();
            let child = load(&store, &launch.admission.parent).unwrap().unwrap();
            let worker = child.workers.iter().find(|w| w.session_id == launch.sid).unwrap();
            assert_eq!(worker.status, "queued");
            assert_eq!(worker.council.as_ref().unwrap().score, None);
            assert!(worker.resume_prompt.as_deref().unwrap().contains("8192 UTF-8 bytes"));
            let root = load(&store, &sid).unwrap().unwrap();
            assert!(child_council::inspect(&store, &root).is_ok(),
                "the exact bounded-report retry remains authorized");
            assert!(!verified_council_pass(&store, &root));
        }
    }
}

#[test]
fn native_s2_s3_reports_must_follow_the_latest_same_session_tool_event() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let root = store.session(&sid).unwrap();
    let reviewer = store.create_session(&root.project_id, "codex", "", "full").unwrap();
    let other = store.create_session(&root.project_id, "codex", "", "full").unwrap();
    let mut review = seat("native-reviewer", 1, Some(9.8), SINCE + 1).council.unwrap();
    let report = "Independent report.\nCouncil score: 9.8/10";
    store.message(&reviewer.id, "tool", "Tool activity before report").unwrap();
    store.message(&reviewer.id, "assistant", report).unwrap();
    store.message(&other.id, "tool", "Unrelated reviewer activity").unwrap();
    for strategy in [council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase] {
        assert!(council::scored_report_is_current_for_strategy(&store, &reviewer.id, &review, strategy));
    }
    assert!(council::bounded_s3_report(&store, &reviewer.id, &review).is_ok());
    store.message(&reviewer.id, "tool", "Tool activity after report").unwrap();
    for round in [1, 2] {
        review.round = round;
        for strategy in [council::CouncilExecutionStrategy::Escalated,
            council::CouncilExecutionStrategy::TwoPhase] {
            assert!(!council::scored_report_is_current_for_strategy(&store, &reviewer.id, &review, strategy));
        }
    }
    assert!(council::bounded_s3_report(&store, &reviewer.id, &review).is_err());
    assert!(council::scored_report_is_current(&store, &reviewer.id, &review),
        "the original S1 compatibility path keeps its legacy report boundary");
    store.message(&reviewer.id, "assistant", report).unwrap();
    for strategy in [council::CouncilExecutionStrategy::Escalated,
        council::CouncilExecutionStrategy::TwoPhase] {
        assert!(council::scored_report_is_current_for_strategy(&store, &reviewer.id, &review, strategy));
    }
    assert!(council::bounded_s3_report(&store, &reviewer.id, &review).is_ok());
}

fn assert_s2_child_reports_are_bounded(store: &Store, root: &TeamSnapshot) {
    let children = child_council::inspect(store, root).unwrap();
    for reservation in children {
        let child = load(store, &reservation.child_session_id).unwrap().unwrap();
        for worker in &child.workers {
            assert_bounded_native_report(store, &worker.session_id, || {
                assert!(!verified_council_pass(store, root),
                    "invalid native child report must revoke root approval");
            });
            assert!(verified_council_pass(store, root),
                "restoring the original child evidence must revalidate the existing proof");
        }
    }
}

#[test]
fn nested_m4_forced_s2_passes_only_after_two_authenticated_child_waves() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.force_escalation = true;
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        assert_eq!(config.mode(), "m4");
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid,
        "Review with two independent child Council waves", None, None).unwrap();
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Admit first child review wave"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Fresh first-wave child evidence.\nCouncil score: 9.6/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Admit second child review wave"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let children = child_council::inspect(&store, &root).unwrap();
        assert_eq!(children.len(), 2);
        assert!(children.iter().all(|child|
            child.leaf_attempts.len() == 4
                && child.verified_child_receipt.is_some()
                && child.verified_escalation_receipt.is_none()));
        assert!(!verified_council_pass(&store, &root));
    }
    // A repeated finish request while S2 leaves are pending is idempotent:
    // no new native sessions, grants or votes may be created.
    let (replayed, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Still awaiting S2 child callbacks"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(replayed["completed"], false);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let children = child_council::inspect(&store, &root).unwrap();
        assert!(children.iter().all(|child|
            child.leaf_attempts.len() == 4
                && child.leaf_attempts.iter().filter(|leaf| leaf.round == 2).count() == 2));
    }
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            assert_child_second_wave_rechecks_first_report(&store, &launch);
            // A valid local receipt must not authorize a second-wave callback
            // when a different child's authenticated first-wave report changed.
            let root = load(&store, &sid).unwrap().unwrap();
            let sibling_id = child_council::inspect(&store, &root).unwrap()
                .into_iter().find(|child| child.child_session_id != launch.admission.parent)
                .unwrap().child_session_id;
            let sibling = load(&store, &sibling_id).unwrap().unwrap();
            let leaf = sibling.workers.iter().find(|worker|
                worker.council.as_ref().is_some_and(|seat| seat.round == 1)).unwrap();
            let (message_id, report): (i64, String) = store.db.query_row(
                "SELECT id, content FROM messages WHERE session_id=?1 AND role='assistant'
                 ORDER BY id DESC LIMIT 1", [&leaf.session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap();
            let altered = report.replace("Council score:", "Changed sibling evidence.\nCouncil score:");
            assert_ne!(altered, report);
            store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                rusqlite::params![message_id, &altered]).unwrap();
            let denial = child_council::authorize_leaf(&store, &launch.sid, &launch.admission);
            store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                rusqlite::params![message_id, &report]).unwrap();
            assert!(denial.unwrap_err().contains("forced S2 root escalation authority was revoked"));
            assert!(child_council::authorize_leaf(&store, &launch.sid, &launch.admission).is_ok());
            store.message(&launch.sid, "assistant",
                "Fresh second-wave child evidence.\nCouncil score: 9.7/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let (complete, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Two native child waves passed"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(complete["completed"], true,
        "a child-only M4 Council must not require an invented root reviewer");
    let store = state.store.lock().unwrap();
    let saved = load(&store, &sid).unwrap().unwrap();
    assert_eq!(saved.council_status.as_ref().unwrap().state, "passed");
    assert_eq!(saved.council_status.as_ref().unwrap().round, 2);
    assert_eq!(saved.council_status.as_ref().unwrap().lowest, Some(9.6));
    assert!(verified_council_pass(&store, &saved));
    let inspection = council_inspection_state(&store, &sid).unwrap().unwrap();
    assert_eq!(inspection.usage.unique_attempts, 0,
        "composite children are not synthetic independent root workers");
    assert_eq!(inspection.composed_usage.unwrap().unique_attempts, 8);
    let sibling_leaf_ids = child_council::inspect(&store, &saved).unwrap()
        .into_iter()
        .flat_map(|child| child.leaf_attempts.into_iter().map(|leaf| leaf.worker_id))
        .collect::<Vec<_>>();
    assert_eq!(sibling_leaf_ids.len(), 8, "two children must have eight native S2 leaf attempts");
    assert_eq!(sibling_leaf_ids.iter().collect::<std::collections::HashSet<_>>().len(), 8,
        "leaf identities must be distinct across both child Councils and both S2 waves");
    assert!(child_council::verified_s2_receipts(&store, &saved).unwrap().is_some());
    assert_pending_child_does_not_hide_conflicting_sibling(&store, &saved, false);
    let key = format!("native-council-child-s2-receipt:{}:security-child", saved.council_since);
    assert_child_receipt_metadata_is_bound(&store, &saved, &key);
    assert!(verified_council_pass(&store, &saved));
    assert_s2_child_reports_are_bounded(&store, &saved);
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, key],
    ).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "removing one authenticated child receipt must revoke the final S2 verdict");
}

#[test]
fn nested_m4_triggered_s2_passes_only_after_fresh_native_child_callbacks() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        config.validate().unwrap();
        assert_eq!(config.mode(), "m4");
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Check native M4 S2 child-only terminal gates", None, None,
    ).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit independent child first-wave reviews"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let security_id = {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        child_council::inspect(&store, &root).unwrap().into_iter()
            .find(|child| child.bot_id == "security-child")
            .unwrap().child_session_id
    };
    for index in 0..4 {
        if index == 2 {
            // The next scheduling turn first admits Security's fresh S2
            // wave, then tries to launch Architecture's queued first leaf.
            // Fail that later persistence step after the grants were issued.
            let store = state.store.lock().unwrap();
            let root = load(&store, &sid).unwrap().unwrap();
            let before_child = load(&store, &security_id).unwrap().unwrap();
            assert_eq!(before_child.workers.len(), 2);
            assert!(before_child.workers.iter().all(|worker| worker.status == "completed"));
            let counts = || -> (i64, i64, i64) {
                store.db.query_row(
                    "SELECT (SELECT COUNT(*) FROM sessions),
                            (SELECT COUNT(*) FROM architect_workers),
                            (SELECT COUNT(*) FROM architect_requests)",
                    [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                ).unwrap()
            };
            let before_counts = counts();
            let architecture_id = child_council::inspect(&store, &root).unwrap()
                .into_iter().find(|child| child.bot_id == "architecture-child")
                .unwrap().child_session_id;
            let snapshot = |id: &str| -> String {
                store.db.query_row(
                    "SELECT content FROM architect_teams WHERE session_id=?1",
                    [id], |row| row.get(0),
                ).unwrap()
            };
            let before_security = snapshot(&security_id);
            let before_architecture = snapshot(&architecture_id);
            store.db.execute_batch(
                "CREATE TEMP TRIGGER council_test_reject_leaf_launch
                 BEFORE UPDATE ON architect_teams
                 WHEN json_extract(OLD.content, '$.workers[0].status') = 'queued'
                   AND json_extract(NEW.content, '$.workers[0].status') = 'running'
                 BEGIN
                   SELECT RAISE(ABORT, 'injected child launch persistence failure');
                 END;"
            ).unwrap();
            let denial = child_council::next_leaf_launch(
                &store, &std::collections::HashMap::new(), &root,
            ).err().expect("injected persistence failure must deny launch");
            assert!(denial.contains("injected child launch persistence failure"), "{denial}");
            assert_eq!(counts(), before_counts,
                "a failed scheduler turn must not retain issued sessions, workers or grants");
            assert_eq!(snapshot(&security_id), before_security);
            assert_eq!(snapshot(&architecture_id), before_architecture);
            store.db.execute_batch("DROP TRIGGER council_test_reject_leaf_launch;").unwrap();
            // The ordinary loop must still recover, launch the untouched
            // sibling first wave, and eventually accept the real fresh wave.
        }
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let score = if launch.admission.parent == security_id { 8.5 } else { 9.7 };
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                &format!("Independent first-wave findings.\nCouncil score: {score}/10")).unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert!(!verified_council_pass(&store, &root),
            "a below-target child first wave cannot count as a parent pass");
        let child = child_council::inspect(&store, &root).unwrap()
            .into_iter().find(|child| child.bot_id == "security-child").unwrap();
        assert!(child.authenticated_parent_seat.is_none(),
            "a triggered but unfinished child must not project a composite seat");
    }
    for _ in 0..2 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        assert_eq!(launch.admission.parent, security_id,
            "only the triggered child may schedule fresh review leaves");
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Independent fresh S2 callback.\nCouncil score: 9.8/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let (result, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Validate independent native child S2 receipts"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(result["completed"], true,
        "M4 unforced S2 may pass only after the authentic triggered child wave");
    let store = state.store.lock().unwrap();
    let saved = load(&store, &sid).unwrap().unwrap();
    assert_eq!(saved.council_status.as_ref().unwrap().state, "passed");
    assert!(verified_council_pass(&store, &saved),
        "terminal status must reauthenticate genuine receipts after completion");
    let child = child_council::inspect(&store, &saved).unwrap()
        .into_iter().find(|child| child.bot_id == "security-child").unwrap();
    let receipt = child.verified_escalation_receipt.as_ref().unwrap();
    assert!(child.verified_child_receipt.is_none());
    let composite = child.authenticated_parent_seat.as_ref()
        .expect("the authenticated second wave must be visible as one composite root seat");
    assert_eq!(composite.root_session_id, sid);
    assert_eq!(composite.root_cycle_id, child.root_cycle_id);
    assert_eq!(composite.child_session_id, child.child_session_id);
    assert_eq!(composite.bot_id, child.bot_id);
    assert_eq!(composite.lowest_score, receipt.lowest_score);
    assert_eq!(child_council::verified_triggered_s2_parent_seats(&store, &saved)
        .unwrap().unwrap().iter().find(|seat| seat.bot_id == child.bot_id), Some(composite));
    assert_s2_child_reports_are_bounded(&store, &saved);
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid,
            format!("native-council-child-s2-receipt:{}:security-child", saved.council_since)],
    ).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "revoking the authenticated second-wave receipt must revoke terminal approval");
}

fn assert_nested_child_triggered_s2_with_root_sources(mode: &str, root_triggered: bool) {
    crate::providers::with_test_executable_override("codex", || {
        run_nested_child_triggered_s2_with_root_sources(mode, root_triggered, false);
    });
}

fn run_nested_child_triggered_s2_with_root_sources(mode: &str, root_triggered: bool, child_conflict: bool) {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "quality-direct"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.automatic_reviewers = usize::from(matches!(mode, "m5" | "m7"));
        if matches!(mode, "m6" | "m7") {
            config.reviewer_bot_ids = vec!["quality-direct".into()];
        }
        config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "security-child".into(), child_reviewers: 2,
            child_target: 9.5, child_max_rounds: 2,
        });
        assert_eq!(config.mode(), mode);
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Authenticate an M5 child-triggered S2 review", None, None,
    ).unwrap();
    // The native task-bound boundary must refuse the low-score first wave,
    // settle only after fresh child callbacks, and revoke the terminal on lost evidence.
    let (project, artifact, task) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "e".repeat(64);
        let assignment = format!("{mode}-triggered-s2-native");
        let task = council_requests::admit_native_task(
            &store, &sid, &project, &assignment, &artifact,
        ).unwrap();
        (project, artifact, task)
    };
    let assignments = |round: usize| {
        let mut selected = Vec::new();
        if matches!(mode, "m6" | "m7") {
            let mut direct = reviewer_assignment(&format!("direct-root-{round}"), "Quality");
            direct["councilReviewerSource"] = json!("direct_bot");
            selected.push(direct);
        }
        if matches!(mode, "m5" | "m7") {
            let mut automatic = reviewer_assignment(&format!("root-automatic-{round}"), "correctness");
            automatic["councilReviewerSource"] = json!("automatic");
            selected.push(automatic);
        }
        selected
    };
    let root_count = assignments(1).len();
    call(&state, &sid, "pandacode_dispatch_workers",
        json!({"assignments": assignments(1)})).unwrap();
    let mut root_sessions = std::collections::HashSet::new();
    for _ in 0..root_count {
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let (root_run, _) = claim(&state, action);
        assert!(root_run.config.reviewer_boundary);
        assert!(root_sessions.insert(root_run.config.session_id.clone()));
        finish(&state, &root_run, if root_triggered {
            "Below-target independent root review.\nCouncil score: 8.5/10"
        } else {
            "Clean independent root review.\nCouncil score: 9.7/10"
        }, true);
    }
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Wait for native child reviewers"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..2 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            let report = if child_conflict {
                "Council findings JSON: [{\"severity\":\"medium\",\"category\":\"conflict\",\"title\":\"Conflicting verdict\",\"explanation\":\"The required criterion has contradictory evidence.\"}]\nCouncil score: 8.5/10"
            } else {
                "Below-target first-wave child report.\nCouncil score: 8.5/10"
            };
            store.message(&launch.sid, "assistant", report).unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let child = child_council::inspect(&store, &root).unwrap().pop().unwrap();
        assert_eq!(child.automatic_escalation_triggers, if child_conflict {
            vec!["below_target", "conflicting_verdict"]
        } else {
            vec!["below_target"]
        });
        assert!(child.verified_escalation_receipt.is_none());
        assert!(!verified_council_pass(&store, &root),
            "an admitted child wave is not approval");
        assert!(authenticated_hierarchical_status(&store, &root).is_none());
        let assignment = format!("{mode}-triggered-s2-native");
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, &assignment, &artifact, &task.request_id,
        ).is_err(), "a below-target M5/M6/M7 child wave cannot authorize a task result");
    }
    if root_triggered {
        assert!(call(&state, &sid, "pandacode_dispatch_workers",
            json!({"assignments": assignments(2)})).is_err(),
            "a pending child escalation cannot authorize a new root wave");
        assert_eq!(saved(&state, &sid).workers.iter().filter(|worker|
            worker.council.as_ref().is_some_and(|seat| seat.round == 2)).count(), 0);
    }
    let mut second_wave_sessions = std::collections::HashSet::new();
    for _ in 0..2 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let round = {
            let store = state.store.lock().unwrap();
            let child = load(&store, &launch.admission.parent).unwrap().unwrap();
            child.workers.iter().find(|worker| worker.session_id == launch.sid)
                .unwrap().council.as_ref().unwrap().round
        };
        assert_eq!(round, 2, "a triggered child must use fresh S2 leaves");
        assert!(second_wave_sessions.insert(launch.sid.clone()));
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Fresh independent child S2 callback.\nCouncil score: 9.8/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    if child_conflict {
        let result = dispatch_state(
            &state, &sid, started.generation, "pandacode_finish_team",
            json!({"summary":"Attempt to finish with an unresolved child conflict"}),
            &std::sync::atomic::AtomicBool::new(false),
        );
        if let Ok((response, _)) = result {
            assert_ne!(response["completed"], true);
        }
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let child = child_council::inspect(&store, &root).unwrap().pop().unwrap();
        assert!(child.verified_escalation_receipt.is_none(),
            "fresh clean leaves cannot erase an authenticated conflict on an unchanged artifact");
        assert!(!verified_council_pass(&store, &root));
        let assignment = format!("{mode}-triggered-s2-native");
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, &assignment, &artifact, &task.request_id,
        ).is_err(), "an unresolved child conflict must block the native terminal receipt");
        return;
    }
    if root_triggered {
        let (pending, _) = dispatch_state(
            &state, &sid, started.generation, "pandacode_finish_team",
            json!({"summary":"Wait for independently triggered root wave"}),
            &std::sync::atomic::AtomicBool::new(false),
        ).unwrap();
        assert_eq!(pending["completed"], false);
        {
            let store = state.store.lock().unwrap();
            let root = load(&store, &sid).unwrap().unwrap();
            assert!(child_council::verified_triggered_s2_parent_seats(&store, &root)
                .unwrap().is_some());
            assert!(child_council::verified_parent_seats(&store, &root).unwrap().is_none());
            assert!(!verified_council_pass(&store, &root));
            assert!(eligible_hierarchical_s2_root_escalation(&store, &root),
                "authenticated child escalation must not strand the independently triggered root wave");
        }
        let queued = call(&state, &sid, "pandacode_dispatch_workers",
            json!({"assignments": assignments(2)})).unwrap();
        assert_eq!(queued["queued"], true);
        for _ in 0..root_count {
            let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
            let (run, _) = claim(&state, action);
            assert!(run.config.reviewer_boundary);
            assert!(root_sessions.insert(run.config.session_id.clone()));
            assert!(!second_wave_sessions.contains(&run.config.session_id));
            finish(&state, &run,
                "Fresh independent root S2 callback.\nCouncil score: 9.8/10", true);
        }
    }
    let (result, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Validate native mixed-mode child escalation evidence"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(result["completed"], true,
        "fresh child callbacks and the required native root wave must pass mixed S2");
    let store = state.store.lock().unwrap();
    let saved = load(&store, &sid).unwrap().unwrap();
    assert_eq!(saved.council_status.as_ref().unwrap().state, "passed");
    assert_eq!(saved.council_status.as_ref().unwrap().lowest,
        Some(if root_triggered { 9.8 } else { 9.7 }));
    assert!(verified_council_pass(&store, &saved));
    let assignment = format!("{mode}-triggered-s2-native");
    let terminal = council_requests::record_native_terminal(
        &store, &sid, &project, &assignment, &artifact, &task.request_id,
    ).unwrap();
    assert_eq!(terminal.outcome, "passed");
    // The terminal records the root review round, not the independent child S2 wave.
    // Fresh child leaves have already been checked above as native round two.
    let expected_round = if root_triggered { 2 } else { 1 };
    assert_eq!(saved.council_status.as_ref().unwrap().round, expected_round);
    assert_eq!(terminal.reviewed_round, Some(expected_round));
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, &assignment, &artifact, &task.request_id,
    ).unwrap(), terminal);
    let root_seats = saved.workers.iter().filter(|worker| worker.council.is_some())
        .collect::<Vec<_>>();
    assert_eq!(root_seats.len(), root_count * expected_round,
        "no phantom root reviewers may appear in M5/M6/M7");
    assert_eq!(root_seats.iter().filter(|worker| worker.reviewer_binding.as_ref()
        .and_then(|binding| binding.reviewer_bot_id.as_deref())
        == Some("quality-direct")).count(),
        expected_round * usize::from(matches!(mode, "m6" | "m7")),
        "direct reviewer identity must remain bound to the configured bot");
    if matches!(mode, "m6" | "m7") {
        let mut forged = saved.clone();
        let direct = forged.workers.iter_mut().find(|worker| worker.reviewer_binding.as_ref()
            .and_then(|binding| binding.reviewer_bot_id.as_deref())
            == Some("quality-direct")).unwrap();
        direct.reviewer_binding.as_mut().unwrap().roster_bot_ids.clear();
        assert!(!verified_council_pass(&store, &forged),
            "a real child S2 receipt cannot approve an unauthorized direct root reviewer");
    }
    let inspected = child_council::inspect(&store, &saved).unwrap().pop().unwrap();
    assert!(inspected.verified_child_receipt.is_none(),
        "the failing original child wave remains non-passing");
    assert!(inspected.verified_escalation_receipt.is_some());
    assert_eq!(inspected.leaf_attempts.len(), 4);
    let child = load(&store, &inspected.child_session_id).unwrap().unwrap();
    let first_sessions = child.workers.iter()
        .filter(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 1))
        .map(|worker| worker.session_id.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert!(second_wave_sessions.iter().all(|sid| !first_sessions.contains(sid.as_str())),
        "escalation cannot reuse an original leaf session");
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, format!(
            "native-council-child-s2-receipt:{}:security-child", saved.council_since
        )],
    ).unwrap();
    assert!(!verified_council_pass(&store, &saved),
        "revoking the child S2 receipt must revoke the mixed root verdict");
    assert!(council_requests::read_native_terminal(
        &store, &sid, &project, &assignment, &artifact, &task.request_id,
    ).is_err(), "revoking a fresh child S2 receipt must revoke its native task terminal");
}

#[test]
fn nested_m5_child_triggered_s2_requires_fresh_native_child_receipts_and_root_quorum() {
    assert_nested_child_triggered_s2_with_root_sources("m5", false);
}

#[test]
fn nested_m6_child_triggered_s2_requires_authenticated_direct_and_child_receipts() {
    assert_nested_child_triggered_s2_with_root_sources("m6", false);
}

#[test]
fn nested_m7_child_triggered_s2_requires_all_three_authenticated_sources() {
    assert_nested_child_triggered_s2_with_root_sources("m7", false);
}

#[test]
fn nested_s2_fresh_child_scores_cannot_erase_unresolved_conflicting_verdict() {
    for mode in ["m5", "m6", "m7"] {
        crate::providers::with_test_executable_override("codex", || {
            run_nested_child_triggered_s2_with_root_sources(mode, false, true);
        });
    }
}

#[test]
fn nested_s2_independent_root_and_child_triggers_settle_in_mixed_modes() {
    for mode in ["m5", "m6", "m7"] {
        assert_nested_child_triggered_s2_with_root_sources(mode, true);
    }
}


/// Exercise M6/M7 S3 through the same native callback and gate path as M5.
/// Each enabled source must return a fresh phase-two reviewer report; a child
/// composite never replaces a direct bot or automatic root challenge.
fn assert_nested_mixed_s3_callbacks(include_automatic: bool) {
    crate::providers::with_test_executable_override("codex", || {
        let (state, sid) = state_fixture();
        {
            let store = state.store.lock().unwrap();
            let project = store.session(&sid).unwrap().project_id;
            for bot in ["quality-direct", "security-child"] {
                store.db.execute(
                    "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                     VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                    rusqlite::params![bot, project, storage::now()],
                ).unwrap();
            }
            let mut root = load(&store, &sid).unwrap().unwrap();
            let mut config = on(9.0, 3, 0);
            config.strategy = council::CouncilExecutionStrategy::TwoPhase;
            config.reviewer_bot_ids = vec!["quality-direct".into()];
            config.automatic_reviewers = usize::from(include_automatic);
            config.nested_bot_reviewers = vec![council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: "security-child".into(),
                child_reviewers: 2, child_target: 9.5, child_max_rounds: 2,
            }];
            assert_eq!(config.mode(), if include_automatic { "m7" } else { "m6" });
            config.validate().unwrap();
            root.config.council = Some(config);
            root.status = "ready".into();
            root.round = 0;
            save(&store, &mut root).unwrap();
        }
        let (started, _) = start_state(&state, &sid,
            "Verify two independent native phases for mixed Council", None, None).unwrap();
        let (project, artifact, request) = {
            let store = state.store.lock().unwrap();
            let project = store.session(&sid).unwrap().project_id;
            let artifact = "b".repeat(64);
            let assignment = if include_automatic { "m7-s3-native" } else { "m6-s3-native" };
            let request = council_requests::admit_native_task(
                &store, &sid, &project, assignment, &artifact,
            ).unwrap();
            (project, artifact, request)
        };

        let assignments = |round: usize| {
            let mut direct = reviewer_assignment(
                &format!("quality-root-phase-{round}"), "Quality");
            direct["councilReviewerSource"] = json!("direct_bot");
            let mut selected = vec![direct];
            if include_automatic {
                let mut automatic = reviewer_assignment(
                    &format!("automatic-root-phase-{round}"), "Compatibility");
                automatic["councilReviewerSource"] = json!("automatic");
                selected.push(automatic);
            }
            selected
        };
        call(&state, &sid, "pandacode_dispatch_workers",
            json!({"assignments": assignments(1)})).unwrap();
        for _ in 0..if include_automatic { 2 } else { 1 } {
            let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
            let (run, _) = claim(&state, action);
            assert!(run.config.reviewer_boundary);
            finish(&state, &run, "Verified native first-phase root review.\nCouncil score: 9.7/10", true);
        }
        let (pending, _) = dispatch_state(&state, &sid, started.generation,
            "pandacode_finish_team", json!({"summary":"First phase child callbacks pending"}),
            &std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert_eq!(pending["completed"], false);
        for _ in 0..2 {
            let leaf = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
            {
                let store = state.store.lock().unwrap();
                store.message(&leaf.sid, "assistant",
                    "Authentic child first phase.\nCouncil score: 9.6/10").unwrap();
            }
            completed_state(&state, &leaf.sid, Some(&leaf.admission), true, false, &mut |_| {});
        }
        let (pending, _) = dispatch_state(&state, &sid, started.generation,
            "pandacode_finish_team", json!({"summary":"Admit child S3 challenges"}),
            &std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert_eq!(pending["completed"], false);
        for _ in 0..2 {
            let leaf = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
            {
                let store = state.store.lock().unwrap();
                let root = load(&store, &sid).unwrap().unwrap();
                for first in root.workers.iter().filter(|worker|
                    worker.council.as_ref().is_some_and(|seat| seat.round == 1))
                {
                    let (message_id, original): (i64, String) = store.db.query_row(
                        "SELECT id, content FROM messages WHERE session_id=?1 AND role='assistant'
                         ORDER BY id DESC LIMIT 1", [&first.session_id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    ).unwrap();
                    let changed = original.replace("Council score: 9.7/10", "Council score: 8.0/10");
                    assert_ne!(original, changed);
                    store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                        rusqlite::params![message_id, &changed]).unwrap();
                    let denied = child_council::authorize_leaf(&store, &leaf.sid, &leaf.admission)
                        .expect_err("revoked root first-phase evidence cannot authorize a child challenge");
                    assert!(denied.contains("S3 root first-phase authority was revoked"), "{denied}");
                    store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                        rusqlite::params![message_id, &original]).unwrap();
                    child_council::authorize_leaf(&store, &leaf.sid, &leaf.admission).unwrap();
                }
                store.message(&leaf.sid, "assistant",
                    "Fresh independent child S3 challenge.\nCouncil score: 9.8/10").unwrap();
            }
            completed_state(&state, &leaf.sid, Some(&leaf.admission), true, false, &mut |_| {});
        }
        let (pending, _) = dispatch_state(&state, &sid, started.generation,
            "pandacode_finish_team", json!({"summary":"Root challenges still required"}),
            &std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert_eq!(pending["completed"], false,
            "completed child challenges never replace root source-specific S3 proof");
        call(&state, &sid, "pandacode_dispatch_workers",
            json!({"assignments": assignments(2)})).unwrap();
        for _ in 0..if include_automatic { 2 } else { 1 } {
            let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
            let (run, _) = claim(&state, action);
            assert!(run.config.reviewer_boundary);
            finish(&state, &run, "Independent root S3 challenge.\nCouncil score: 9.8/10", true);
        }
        let (finished, _) = dispatch_state(&state, &sid, started.generation,
            "pandacode_finish_team", json!({"summary":"All native S3 sources verified"}),
            &std::sync::atomic::AtomicBool::new(false)).unwrap();
        assert_eq!(finished["completed"], true);
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let seats = root.workers.iter().filter(|w| w.council.is_some()).collect::<Vec<_>>();
        assert_eq!(seats.len(), if include_automatic { 4 } else { 2 });
        assert_eq!(seats.iter().map(|w| w.session_id.as_str())
            .collect::<std::collections::HashSet<_>>().len(), seats.len());
        assert_eq!(root.council_status.as_ref().unwrap().round, 2);
        assert!(verified_council_pass(&store, &root));
        let parents = child_council::verified_parent_seats(&store, &root).unwrap().unwrap();
        let assignment = if include_automatic { "m7-s3-native" } else { "m6-s3-native" };
        let terminal = council_requests::record_native_terminal(
            &store, &sid, &project, assignment, &artifact, &request.request_id,
        ).unwrap();
        assert_eq!(terminal.outcome, "passed");
        assert_eq!(terminal.reviewed_round, Some(2),
            "a first-phase result must never qualify for an S3 terminal receipt");
        assert_eq!(council_requests::read_native_terminal(
            &store, &sid, &project, assignment, &artifact, &request.request_id,
        ).unwrap(), terminal);

        assert_native_task_root_liveness(
            &store, &sid, &project, assignment, &artifact, &request.request_id, &terminal,
        );
        let challenges = child_council::verified_s3_receipts(&store, &root).unwrap().unwrap();
        assert!(council::status_for_authenticated_children_s3(
            &root, &parents, &challenges).is_some());
        let mut out_of_range_s3 = challenges.clone();
        out_of_range_s3[0].phase_two.lowest_score = 10.1;
        assert!(council::status_for_authenticated_children_s3(
            &root, &parents, &out_of_range_s3).is_none(),
            "S3 cannot approve a forged phase-two child score above 10");
        let mut out_of_range_root = root.clone();
        out_of_range_root.workers.iter_mut()
            .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
            .unwrap().council.as_mut().unwrap().score = Some(10.1);
        assert!(council::status_for_authenticated_children_s3(
            &out_of_range_root, &parents, &challenges).is_none(),
            "S3 cannot approve an out-of-range phase-two native root score");
        let mut reused_child_session = root.clone();
        reused_child_session.workers.iter_mut()
            .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
            .unwrap().session_id = parents[0].child_session_id.clone();
        assert!(council::status_for_authenticated_children_s3(
            &reused_child_session, &parents, &challenges).is_none(),
            "S3 root challenge cannot reuse a child Council session identity");
        let mut reused_child_worker = root.clone();
        reused_child_worker.workers.iter_mut()
            .find(|worker| worker.council.as_ref().is_some_and(|seat| seat.round == 2))
            .unwrap().id = parents[0].parent_worker_id.clone();
        assert!(council::status_for_authenticated_children_s3(
            &reused_child_worker, &parents, &challenges).is_none(),
            "S3 root challenge cannot reuse a child composite worker identity");
        let key = format!("native-council-child-s3-receipt:{}:security-child", root.council_since);
        store.db.execute(
            "DELETE FROM architect_requests
             WHERE parent_session_id=?1 AND key=?2 AND kind='council_child_s3_receipt'",
            rusqlite::params![sid, key],
        ).unwrap();
        assert!(!verified_council_pass(&store, &root),
            "a revoked child S3 challenge must invalidate the root result");
        assert!(council_requests::read_native_terminal(
            &store, &sid, &project, assignment, &artifact, &request.request_id,
        ).is_err(), "revoking a child challenge must also revoke reusable terminal proof");

    });
}

#[test]
fn nested_m6_s3_rejects_missing_challenges_and_requires_native_direct_bot_callbacks() {
    assert_nested_mixed_s3_callbacks(false);
}

#[test]
fn nested_m7_s3_requires_fresh_direct_automatic_and_child_challenges() {
    assert_nested_mixed_s3_callbacks(true);
}

#[test]
fn nested_m6_direct_bot_and_child_require_independent_native_callbacks() {
    assert_nested_mixed_root_callbacks(false, council::CouncilExecutionStrategy::Parallel);
}

#[test]
fn nested_m7_direct_bot_automatic_and_child_require_independent_native_callbacks() {
    assert_nested_mixed_root_callbacks(true, council::CouncilExecutionStrategy::Parallel);
}

#[test]
fn nested_m6_escalated_clean_review_uses_only_direct_and_child_native_callbacks() {
    assert_nested_mixed_root_callbacks(false, council::CouncilExecutionStrategy::Escalated);
}

#[test]
fn nested_m7_escalated_clean_review_uses_all_three_native_sources_without_a_second_wave() {
    assert_nested_mixed_root_callbacks(true, council::CouncilExecutionStrategy::Escalated);
}

#[test]
fn unforced_nested_s2_admits_only_authenticated_fresh_second_wave_without_approving() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Evaluate authenticated unforced S2 child triggers", None, None,
    ).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit native first-wave child reviewers"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let score = {
            let store = state.store.lock().unwrap();
            let child = load(&store, &launch.admission.parent).unwrap().unwrap();
            let leaf = child.workers.iter()
                .find(|worker| worker.session_id == launch.sid).unwrap();
            assert_eq!(leaf.council.as_ref().unwrap().round, 1,
                "queued S2 escalation must not overtake another child's first-wave review");
            let root = load(&store, &sid).unwrap().unwrap();
            let security = child_council::inspect(&store, &root).unwrap()
                .into_iter().find(|child| child.bot_id == "security-child").unwrap();
            if launch.admission.parent == security.child_session_id { 8.5 } else { 9.7 }
        };
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                &format!("Independent task-owned native review.\nCouncil score: {score}/10")).unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let children = child_council::inspect(&store, &root).unwrap();
    let security = children.iter().find(|child| child.bot_id == "security-child").unwrap();
    let architecture = children.iter().find(|child| child.bot_id == "architecture-child").unwrap();
    assert_eq!(security.automatic_escalation_triggers, vec!["below_target"]);
    // The native completion path may admit the triggered child wave before
    // next_action_state launches it. Admission is not an executed callback.
    assert_eq!(security.status, "child_escalation_reviewing");
    assert!(security.verified_child_receipt.is_none());
    assert!(architecture.automatic_escalation_triggers.is_empty());
    assert_eq!(security.leaf_attempts.len(), 4,
        "the authenticated callback admits exactly one independent S2 wave");
    assert_eq!(architecture.leaf_attempts.len(), 2,
        "a passing sibling must not gain an extra reviewer source");
    assert!(security.leaf_attempts.iter().filter(|attempt| attempt.round == 2)
        .all(|attempt| attempt.status != "completed" && attempt.score.is_none()),
        "admission alone must not produce terminal second-wave evidence");
    assert!(!verified_council_pass(&store, &root),
        "first-wave scores or trigger signals cannot authorize root approval");
    drop(store);

    let first_launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let children = child_council::inspect(&store, &root).unwrap();
    let security = children.iter().find(|child| child.bot_id == "security-child").unwrap();
    let architecture = children.iter().find(|child| child.bot_id == "architecture-child").unwrap();
    assert_eq!(first_launch.admission.parent, security.child_session_id);
    assert_eq!(security.leaf_attempts.len(), 4);
    assert_eq!(architecture.leaf_attempts.len(), 2,
        "a clean child must not be escalated merely because a sibling failed");
    assert_eq!(security.leaf_attempts.iter().filter(|attempt| attempt.round == 2).count(), 2);
    assert_eq!(security.status, "child_escalation_reviewing");
    let first_ids = security.leaf_attempts.iter().filter(|attempt| attempt.round == 1)
        .map(|attempt| attempt.worker_id.as_str()).collect::<std::collections::HashSet<_>>();
    assert!(security.leaf_attempts.iter().filter(|attempt| attempt.round == 2)
        .all(|attempt| !first_ids.contains(attempt.worker_id.as_str())));
    assert!(!verified_council_pass(&store, &root),
        "a newly admitted child wave is not terminal native evidence");
    drop(store);

    let second_launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    assert_eq!(second_launch.admission.parent, first_launch.admission.parent);
    assert_ne!(second_launch.sid, first_launch.sid);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let security = child_council::inspect(&store, &root).unwrap()
        .into_iter().find(|child| child.bot_id == "security-child").unwrap();
    assert_eq!(security.leaf_attempts.len(), 4,
        "reentrant scheduling cannot create duplicate S2 reviewers");
    assert!(!verified_council_pass(&store, &root));

    // A persisted second-wave score cannot impersonate the real native
    // reviewer callback. The sibling is still running, so reject the stale
    // score before allowing a further scheduling operation.
    drop(store);
    {
        let store = state.store.lock().unwrap();
        store.message(&first_launch.sid, "assistant",
            "Fresh child S2 callback.\nCouncil score: 9.8/10").unwrap();
    }
    completed_state(&state, &first_launch.sid,
        Some(&first_launch.admission), true, false, &mut |_| {});
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let security = child_council::inspect(&store, &root).unwrap()
        .into_iter().find(|child| child.bot_id == "security-child").unwrap();
    let mut altered = load(&store, &security.child_session_id).unwrap().unwrap();
    let leaf = altered.workers.iter_mut()
        .find(|worker| worker.session_id == first_launch.sid).unwrap();
    assert_eq!(leaf.council.as_ref().unwrap().score, Some(9.8));
    leaf.council.as_mut().unwrap().score = Some(10.0);
    save(&store, &mut altered).unwrap();
    let denial = child_council::next_leaf_launch(
        &store, &std::collections::HashMap::new(), &root,
    ).err().expect("a forged native S2 score must deny further leaf scheduling");
    assert!(denial.contains("triggered S2 leaf authority"), "{denial}");
    altered.workers.iter_mut().find(|worker| worker.session_id == first_launch.sid)
        .unwrap().council.as_mut().unwrap().score = Some(9.8);
    save(&store, &mut altered).unwrap();

    // A second-wave grant revoked while another leaf is already running
    // must block the next native scheduler turn without replacing the grant
    // or creating a duplicate worker. The first-wave trigger stays authentic.
    let second_leaf = security.leaf_attempts.iter()
        .find(|attempt| attempt.round == 2 && attempt.status == "running")
        .expect("a real S2 leaf has entered the native scheduler");
    store.db.execute(
        "DELETE FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![security.child_session_id,
            format!("native-reviewer-authority:{}", second_leaf.worker_id)],
    ).unwrap();
    let before = load(&store, &security.child_session_id).unwrap().unwrap();
    let denial = child_council::next_leaf_launch(
        &store, &std::collections::HashMap::new(), &root,
    ).err().expect("revoked triggered S2 authority must deny reentrant dispatch");
    assert!(denial.contains("native leaf admission")
        || denial.contains("triggered S2 leaf authority"), "{denial}");
    let after = load(&store, &security.child_session_id).unwrap().unwrap();
    assert_eq!(after.workers.len(), before.workers.len(),
        "denied native scheduling must not create replacement reviewer seats");
    assert!(!verified_council_pass(&store, &root),
        "revoked reviewer authority cannot be promoted into a root verdict");
}

#[test]
fn nested_m5_unforced_s2_severe_root_report_triggers_native_review_without_false_approval() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('severity-child','severity-child',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.automatic_reviewers = 1;
        config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "severity-child".into(), child_reviewers: 2,
            child_target: 9.5, child_max_rounds: 2,
        });
        assert_eq!(config.mode(), "m5");
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Review a high-severity first-wave finding with native child evidence",
        None, None,
    ).unwrap();
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments":[reviewer_assignment("root-severity-first", "security")]
    })).unwrap();
    let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (first_run, _) = claim(&state, action);
    finish(&state, &first_run,
        "Council findings JSON: [{\"severity\":\"high\",\"category\":\"authorization\",\"title\":\"Missing access check\",\"explanation\":\"An endpoint has no proven authorization guard\"}]\nCouncil score: 9.8/10",
        true,
    );
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let config = root.config.council.as_ref().unwrap();
        let initial = root.workers.iter().find(|worker|
            worker.council.as_ref().is_some_and(|seat| seat.round == 1)).unwrap();
        assert_eq!(initial.council.as_ref().unwrap().score, Some(9.8));
        assert!(initial.council.as_ref().unwrap().reported_severe_finding);
        // The read-only inspector must agree with the native S2 report gate.
        let live = council::reported_findings(&store, &root);
        assert_eq!(live.len(), 1);
        let finding_id = live[0].id.clone();
        store.message(&initial.session_id, "tool", "Further review activity").unwrap();
        let tool_id: i64 = store.db.query_row(
            "SELECT MAX(id) FROM messages WHERE session_id=?1 AND role='tool'",
            [&initial.session_id], |row| row.get(0),
        ).unwrap();
        assert!(council::reported_findings(&store, &root).is_empty(),
            "a report preceding later tool activity cannot appear as current S2 evidence");
        let history = council::historical_reported_findings(&store, &root);
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id, finding_id);
        assert!(!history[0].evidence_verified);
        store.db.execute("DELETE FROM messages WHERE id=?1", [tool_id]).unwrap();
        assert_eq!(council::reported_findings(&store, &root)[0].id, finding_id);
        assert!(council::root_s2_unforced_trigger(&root, config, 1),
            "a native high-severity report must trigger S2 despite a passing numeric score");
        assert!(!verified_council_pass(&store, &root),
            "a high score and an unresolved severe finding cannot approve the root");
    }
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Await native child review"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..2 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                "Independent child verification.\nCouncil score: 9.7/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission),
            true, false, &mut |_| {});
    }
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert!(child_council::verified_parent_seats(&store, &root).unwrap().is_none(),
            "native leaf callbacks alone are not a settled composite parent receipt");
    }
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Verify child first-wave receipts"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false,
        "a severe unresolved root finding cannot finish the task");
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert!(child_council::verified_parent_seats(&store, &root).unwrap().is_some());
    assert!(eligible_hierarchical_s2_root_escalation(&store, &root),
        "a verified severe native root report and child receipts must admit a fresh root wave");
    assert!(!verified_council_pass(&store, &root),
        "an escalated root wave is not a completed or corrected severe finding");
    drop(store);
    let admitted = call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments":[reviewer_assignment("root-severity-second", "security")]
    })).unwrap();
    assert_eq!(admitted["queued"], true);
    let root = saved(&state, &sid);
    assert_eq!(root.workers.iter().filter(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 2)).count(), 1);
    assert_ne!(council::status(&root).unwrap().state, "passed",
        "admission cannot suppress the unresolved first-wave security finding");
    let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (second_run, _) = claim(&state, action);
    assert!(second_run.config.reviewer_boundary);
    finish(&state, &second_run,
        "Fresh review does not resolve the original severe finding.\nCouncil score: 9.9/10",
        true);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert!(authenticated_hierarchical_status(&store, &root).is_none(),
        "a second high score cannot erase a first-wave unresolved severe finding");
    assert!(!verified_council_pass(&store, &root),
        "high-severity findings remain unapproved without a changed artifact");
}

#[test]
fn nested_s2_root_conflict_claim_triggers_without_an_automatic_source_switch() {
    let mut config = on(9.0, 3, 0);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    config.automatic_reviewers = 1;
    config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
        escalation_policy: Default::default(),
        bot_id: "security-child".into(), child_reviewers: 2,
        child_target: 9.5, child_max_rounds: 2,
    });
    assert_eq!(config.mode(), "m5");
    let clean = team_with(config.clone(),
        vec![seat("root-source", 1, Some(9.8), SINCE + 1)]);
    assert!(!council::root_s2_unforced_trigger(&clean, &config, 1),
        "a clean native root score is not an on-demand escalation trigger");
    let mut conflicted = clean.clone();
    conflicted.workers[0].council.as_mut().unwrap().reported_conflict = true;
    assert!(council::root_s2_unforced_trigger(&conflicted, &config, 1),
        "an independently scored conflicting verdict requires a fresh S2 wave");
    conflicted.workers[0].council.as_mut().unwrap().score = None;
    assert!(!council::root_s2_unforced_trigger(&conflicted, &config, 1),
        "an unscored model claim must not authorize a native escalation");
}

#[test]
fn opt_in_root_review_requires_exclusive_native_authority_before_launch_and_callbacks() {
    use council::CouncilExecutionStrategy;
    for strategy in [CouncilExecutionStrategy::Escalated, CouncilExecutionStrategy::TwoPhase] {
        let mut config = on(9.0, 3, 2);
        config.strategy = strategy;
        let (state, sid) = council_state(config);
        call(&state, &sid, "pandacode_dispatch_workers", json!({
            "assignments": [reviewer_assignment("guarded-root", "security")]
        })).unwrap();
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let before;
        {
            let store = state.store.lock().unwrap();
            let scheduled = load(&store, &sid).unwrap().unwrap();
            before = serde_json::to_value(&scheduled).unwrap();
            let worker = scheduled.workers.iter().find(|w| w.session_id == action.sid).unwrap();
            let binding = worker.reviewer_binding.as_ref().unwrap();
            let original = store.session(&action.sid).unwrap();
            // A durable owner link and grant are insufficient if the snapshot
            // reuses a reviewer from a prior cycle or contains an alias.
            let mut historical = scheduled.clone();
            let mut previous = worker.clone();
            previous.created_at = scheduled.council_since - 1;
            previous.id = "historical-root-reviewer".into();
            previous.session_id = "historical-root-session".into();
            historical.workers.push(previous.clone());
            assert!(require_composed_root_reviewer_authority(&store, &historical, worker).is_ok());
            previous.session_id = worker.session_id.clone();
            *historical.workers.last_mut().unwrap() = previous.clone();
            assert!(require_composed_root_reviewer_authority(&store, &historical, worker).is_err());
            previous.session_id = "historical-root-session".into();
            previous.id = worker.id.clone();
            *historical.workers.last_mut().unwrap() = previous;
            assert!(require_composed_root_reviewer_authority(&store, &historical, worker).is_err());
            assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), before);
            let assert_denied = || {
                assert!(validate_admission(&store, &action.sid, Some(&action.admission)).is_err());
                assert!(reviewer_policy(&store, &action.sid, Some(&action.admission)).is_err());
                assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), before);
                assert_eq!(store.session(&action.sid).unwrap().mode, original.mode);
            };
            for tamper in [
                "UPDATE sessions SET provider='foreign-provider' WHERE id=?1",
                "UPDATE sessions SET model='foreign-model' WHERE id=?1",
            ] {
                store.db.execute(tamper, [&action.sid]).unwrap();
                assert_denied();
                store.db.execute(
                    "UPDATE sessions SET provider=?2,model=?3 WHERE id=?1",
                    rusqlite::params![&action.sid, &original.provider, &original.model],
                ).unwrap();
            }
            store.db.execute(
                "DELETE FROM architect_requests WHERE parent_session_id=?1 AND worker_id=?2 AND kind='reviewer_authority'",
                rusqlite::params![&sid, &worker.id],
            ).unwrap();
            assert_denied();
            reviewer_security::record_native_authority(&store, &sid, binding).unwrap();
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES('foreign-root-owner','Foreign root owner',?1,'codex','default','plan',?2,?2)",
                rusqlite::params![&original.project_id, storage::now()],
            ).unwrap();
            attach_executor_delivery_without_council(&store, &action.sid, "foreign-root-owner");
            for status in ["queued", "completed"] {
                store.db.execute(
                    "UPDATE bot_shared_channel_deliveries SET status=?1 WHERE id='executor-only-delivery'",
                    [status],
                ).unwrap();
                assert_denied();
            }
            store.db.execute("UPDATE sessions SET status='waiting' WHERE id=?1", [&action.sid]).unwrap();
            assert!(record_activity(&store, &action.sid, &action.admission).is_none(),
                "a foreign Channel session cannot update native reviewer progress");
            assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), before);
            store.db.execute("UPDATE sessions SET status=?2 WHERE id=?1",
                rusqlite::params![&action.sid, &original.status]).unwrap();
            store.message(&action.sid, "assistant", "Foreign delivery.\nCouncil score: 10/10").unwrap();
        }
        completed_state(&state, &action.sid, Some(&action.admission), true, false, &mut |_| {});
        {
            let store = state.store.lock().unwrap();
            assert_eq!(serde_json::to_value(load(&store, &sid).unwrap().unwrap()).unwrap(), before,
                "a foreign delivery cannot settle the native review");
            store.db.execute("DELETE FROM bot_shared_channel_deliveries WHERE id='executor-only-delivery'", []).unwrap();
            store.db.execute("DELETE FROM messages WHERE session_id=?1 AND role='assistant'", [&action.sid]).unwrap();
        }
        // The same genuinely issued native worker can still start and settle
        // after its exact authority is restored.
        let (run, _) = claim(&state, action);
        finish(&state, &run, "Independent native review.\nCouncil score: 9.5/10", true);
        let team = saved(&state, &sid);
        assert_eq!(team.workers[0].council.as_ref().unwrap().score, Some(9.5));
        assert_eq!(team.workers[0].status, "completed");
    }
}

#[test]
fn nested_m5_unforced_s2_low_root_score_admits_only_authenticated_fresh_root_review() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        store.db.execute(
            "UPDATE sessions SET worktree_branch='council-review-fixture' WHERE id=?1",
            [&sid],
        ).unwrap();
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('security-child','security-child',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.automatic_reviewers = 1;
        config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "security-child".into(), child_reviewers: 2,
            child_target: 9.5, child_max_rounds: 2,
        });
        assert_eq!(config.mode(), "m5");
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Review a below-target root finding with real child evidence",
        None, None,
    ).unwrap();
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments":[reviewer_assignment("root-initial", "correctness")]
    })).unwrap();
    let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    {
        let store = state.store.lock().unwrap();
        assert_eq!(store.session(&action.sid).unwrap().worktree_branch.as_deref(),
            Some("council-review-fixture"), "root reviewer must inherit the pinned branch");
        store.db.execute(
            "UPDATE sessions SET worktree_branch='foreign-reviewer-branch' WHERE id=?1",
            [&action.sid],
        ).unwrap();
        let denied = validate_admission(&store, &action.sid, Some(&action.admission)).unwrap_err();
        assert!(denied.contains("reviewer checkout branch"), "{denied}");
        store.db.execute(
            "UPDATE sessions SET worktree_branch='council-review-fixture' WHERE id=?1",
            [&action.sid],
        ).unwrap();
    }
    let (first_run, _) = claim(&state, action);
    finish(&state, &first_run, "Authenticated low root review.\nCouncil score: 8.5/10", true);
    let second = json!({
        "assignments":[reviewer_assignment("root-escalated", "correctness")]
    });
    let premature = call(&state, &sid, "pandacode_dispatch_workers", second.clone()).unwrap_err();
    assert!(premature.contains("first-wave root and child receipts"), "{premature}");
    assert_eq!(saved(&state, &sid).workers.iter().filter(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 2)).count(), 0);
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Await authenticated child callbacks"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    for _ in 0..2 {
        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&action.sid, "assistant",
                "Independent child review.\nCouncil score: 9.7/10").unwrap();
        }
        completed_state(&state, &action.sid,
            Some(&action.admission), true, false, &mut |_| {});
    }
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Child first-wave receipts settled"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false, "a low root score is not approval");
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        assert!(child_council::verified_parent_seats(&store, &root).unwrap().is_some());
        assert!(eligible_hierarchical_s2_root_escalation(&store, &root),
            "an authentic low root callback and child receipts must allow one fresh root wave");
        let mut forged = root.clone();
        forged.workers.iter_mut().find(|worker|
            worker.council.as_ref().is_some_and(|seat| seat.round == 1))
            .unwrap().council.as_mut().unwrap().score = Some(10.0);
        assert!(!eligible_hierarchical_s2_root_escalation(&store, &forged),
            "a forged score cannot authorize an on-demand second wave");
    }
    let admitted = call(&state, &sid, "pandacode_dispatch_workers", second).unwrap();
    assert_eq!(admitted["queued"], true);
    let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (second_run, _) = claim(&state, action);
    assert_ne!(first_run.config.session_id, second_run.config.session_id);
    assert!(second_run.config.reviewer_boundary);
    finish(&state, &second_run, "Independent root re-review.\nCouncil score: 9.8/10", true);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert_eq!(root.workers.iter().filter(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 2)).count(), 1);
    let final_status = authenticated_hierarchical_status(&store, &root).unwrap();
    assert_eq!(final_status.state, "passed",
        "fresh root callbacks and independently passing children must settle unforced S2");
    assert_eq!(final_status.round, 2);
    assert_eq!(final_status.lowest, Some(9.7));
    assert!(verified_council_pass(&store, &root),
        "only native current-policy receipts may authorize the completed S2 root gate");
    // Both waves are authenticated native evidence. Changing only the stored
    // branch while retaining the project, checkout path and grant must revoke
    // approval, including when the original low-scoring reviewer is changed.
    for worker in root.workers.iter().filter(|worker| worker.council.is_some()) {
        assert_eq!(store.session(&worker.session_id).unwrap().worktree_branch.as_deref(),
            Some("council-review-fixture"));
        store.db.execute(
            "UPDATE sessions SET worktree_branch='foreign-reviewer-branch' WHERE id=?1",
            [&worker.session_id],
        ).unwrap();
        assert!(authenticated_hierarchical_status(&store, &root).is_none());
        assert!(!verified_council_pass(&store, &root),
            "a same-path reviewer from a different branch cannot authorize S2");
        store.db.execute(
            "UPDATE sessions SET worktree_branch='council-review-fixture' WHERE id=?1",
            [&worker.session_id],
        ).unwrap();
        assert!(verified_council_pass(&store, &root),
            "restoring the exact native branch restores current evidence");
    }
    let fresh_root = root.workers.iter().find(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 2)
    ).unwrap();
    store.db.execute(
        "DELETE FROM architect_workers WHERE parent_session_id=?1
         AND worker_id=?2 AND session_id=?3",
        rusqlite::params![&sid, &fresh_root.id, &fresh_root.session_id],
    ).unwrap();
    assert!(authenticated_hierarchical_status(&store, &root).is_none(),
        "detached second-wave root reviewer must invalidate S2 independently of child receipts");
    assert!(!verified_council_pass(&store, &root),
        "revoked S2 native root ownership cannot authorize a terminal verdict");
    store.db.execute(
        "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
         VALUES(?1,?2,?3)",
        rusqlite::params![&sid, &fresh_root.id, &fresh_root.session_id],
    ).unwrap();
    assert!(verified_council_pass(&store, &root),
        "restoring the exact S2 reviewer owner recovers immutable native evidence");
    let mut swapped = root.clone();
    let first_session = swapped.workers.iter().find(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 1))
        .unwrap().session_id.clone();
    swapped.workers.iter_mut().find(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 2))
        .unwrap().session_id = first_session;
    assert!(authenticated_hierarchical_status(&store, &swapped).is_none(),
        "a reused reviewer session cannot satisfy independent S2 review");
    let mut changed = root.clone();
    changed.workers.iter_mut().find(|worker|
        worker.council.as_ref().is_some_and(|seat| seat.round == 1))
        .unwrap().council.as_mut().unwrap().score = Some(10.0);
    assert!(authenticated_hierarchical_status(&store, &changed).is_none(),
        "tampered first-wave trigger cannot authorize an S2 verdict");
}

#[test]
fn nested_m5_unforced_s2_respects_stricter_required_criterion_with_native_terminal() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        store.db.execute(
            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
             VALUES('criterion-child','criterion-child',?1,'codex','default','plan',?2,?2)",
            rusqlite::params![project, storage::now()],
        ).unwrap();
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.automatic_reviewers = 1;
        config.criteria_source = council::CouncilCriteriaSource::User;
        config.criteria.push(council::CouncilCriterion {
            id: "correctness".into(), lens: "Child review 2".into(),
            required: true, target: 9.7,
            evidence_required: false, native_evidence: None,
        });
        config.nested_bot_reviewers.push(council::CouncilNestedReviewer {
            escalation_policy: Default::default(),
            bot_id: "criterion-child".into(), child_reviewers: 2,
            child_target: 9.5, child_max_rounds: 2,
        });
        assert_eq!(config.mode(), "m5");
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(&state, &sid,
        "Keep a required user criterion stricter than the root score", None, None).unwrap();
    let (project, artifact, request) = {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        let artifact = "c".repeat(64);
        let request = council_requests::admit_native_task(
            &store, &sid, &project, "nested-m5-criterion-trigger", &artifact,
        ).unwrap();
        (project, artifact, request)
    };
    call(&state, &sid, "pandacode_dispatch_workers", json!({
        "assignments":[reviewer_assignment("root-original", "Child review 2")]
    })).unwrap();
    let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (first_run, _) = claim(&state, action);
    finish(&state, &first_run,
        "Global target met, required criterion missed.\nCouncil score: 9.3/10", true);
    let second = json!({
        "assignments":[reviewer_assignment("root-fresh", "Child review 2")]
    });
    assert!(call(&state, &sid, "pandacode_dispatch_workers", second.clone()).is_err(),
        "a missing child receipt cannot authorize a fresh root wave");
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Wait for pinned child findings"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let child = child_council::inspect(&store, &root).unwrap().remove(0);
        let child_team = load(&store, &child.child_session_id).unwrap().unwrap();
        let lenses = child_team.workers.iter()
            .map(|worker| worker.council.as_ref().unwrap().lens.as_str())
            .collect::<Vec<_>>();
        assert_eq!(lenses, vec!["Child review 2", "Child review 2"],
            "user-defined child review must repeat an authorized lens rather than invent one");
        assert_ne!(child_team.workers[0].session_id, child_team.workers[1].session_id);
    }
    for _ in 0..2 {
        let leaf = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        {
            let store = state.store.lock().unwrap();
            store.message(&leaf.sid, "assistant",
                "Independent child criterion evidence.\nCouncil score: 9.8/10").unwrap();
        }
        completed_state(&state, &leaf.sid, Some(&leaf.admission), true, false, &mut |_| {});
    }
    let (pending, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Verify child first-wave receipts"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(pending["completed"], false);
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let config = root.config.council.as_ref().unwrap();
        assert!(root.workers.iter().any(|worker| worker.council.as_ref()
            .is_some_and(|seat| seat.round == 1 && seat.score == Some(9.3))));
        assert!(council::root_s2_unforced_trigger(&root, config, 1),
            "the stricter required target is an escalation trigger");
        assert!(eligible_hierarchical_s2_root_escalation(&store, &root),
            "one real child Council and authenticated criterion deficit permit a fresh root review");
        assert!(!verified_council_pass(&store, &root));
        assert!(council_requests::record_native_terminal(
            &store, &sid, &project, "nested-m5-criterion-trigger",
            &artifact, &request.request_id,
        ).is_err(), "an admitted escalation is not a terminal approval");
    }
    call(&state, &sid, "pandacode_dispatch_workers", second).unwrap();
    let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
    let (second_run, _) = claim(&state, action);
    assert_ne!(first_run.config.session_id, second_run.config.session_id);
    finish(&state, &second_run,
        "Fresh independent required-criterion review.\nCouncil score: 9.8/10", true);
    let (completed, _) = dispatch_state(&state, &sid, started.generation,
        "pandacode_finish_team", json!({"summary":"Verify all required criterion evidence"}),
        &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(completed["completed"], true);
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    assert!(verified_council_pass(&store, &root));
    assert_eq!(authenticated_hierarchical_status(&store, &root).unwrap().round, 2);
    let receipt = council_requests::record_native_terminal(
        &store, &sid, &project, "nested-m5-criterion-trigger",
        &artifact, &request.request_id,
    ).unwrap();
    assert_eq!(receipt.outcome, "passed");
    assert_eq!(receipt.reviewed_round, Some(2));
    assert_eq!(council_requests::read_native_terminal(
        &store, &sid, &project, "nested-m5-criterion-trigger",
        &artifact, &request.request_id,
    ).unwrap(), receipt);
    let mut no_trigger = root.clone();
    no_trigger.workers.iter_mut().find(|worker| worker.council.as_ref()
        .is_some_and(|seat| seat.round == 1)).unwrap()
        .council.as_mut().unwrap().score = Some(9.8);
    assert!(!council::root_s2_unforced_trigger(
        &no_trigger, no_trigger.config.council.as_ref().unwrap(), 1),
        "a clean first wave cannot create an unsolicited escalation");
    assert!(authenticated_hierarchical_status(&store, &no_trigger).is_none(),
        "changing the first native callback revokes this terminal verdict");
}

#[test]
fn nested_m4_triggered_s2_requires_authenticated_evidence_before_terminal_pass() {
    let (state, sid) = state_fixture();
    {
        let store = state.store.lock().unwrap();
        let project = store.session(&sid).unwrap().project_id;
        for bot in ["security-child", "architecture-child"] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                rusqlite::params![bot, project, storage::now()],
            ).unwrap();
        }
        let mut root = load(&store, &sid).unwrap().unwrap();
        let mut config = on(9.0, 3, 0);
        config.strategy = council::CouncilExecutionStrategy::Escalated;
        config.nested_bot_reviewers = ["security-child", "architecture-child"].iter()
            .map(|bot| council::CouncilNestedReviewer {
                escalation_policy: Default::default(),
                bot_id: (*bot).into(), child_reviewers: 2,
                child_target: 9.5, child_max_rounds: 2,
            }).collect();
        config.validate().unwrap();
        root.config.council = Some(config);
        root.status = "ready".into();
        root.round = 0;
        save(&store, &mut root).unwrap();
    }
    let (started, _) = start_state(
        &state, &sid, "Run native trigger-bound independent child S2 evidence", None, None,
    ).unwrap();
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Admit first wave"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], false);
    let security_id = {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        child_council::inspect(&store, &root).unwrap().into_iter()
            .find(|child| child.bot_id == "security-child").unwrap().child_session_id
    };
    for _ in 0..4 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        let score = if launch.admission.parent == security_id { 8.5 } else { 9.7 };
        {
            let store = state.store.lock().unwrap();
            store.message(&launch.sid, "assistant",
                &format!("Native first-wave Council callback.\nCouncil score: {score}/10")).unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    {
        let store = state.store.lock().unwrap();
        let root = load(&store, &sid).unwrap().unwrap();
        let security = child_council::inspect(&store, &root).unwrap().into_iter()
            .find(|child| child.bot_id == "security-child").unwrap();
        assert_eq!(security.automatic_escalation_triggers, vec!["below_target"]);
        assert!(security.verified_child_receipt.is_none(),
            "a failing original Council may not masquerade as a passing first-wave receipt");
        assert!(security.verified_escalation_receipt.is_none(),
            "admitted but unexecuted reviewers are not terminal evidence");
        assert!(!verified_council_pass(&store, &root));
    }
    for _ in 0..2 {
        let launch = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
        assert_eq!(launch.admission.parent, security_id);
        {
            let store = state.store.lock().unwrap();
            let child = load(&store, &security_id).unwrap().unwrap();
            let first = child.workers.iter().find(|leaf|
                leaf.council.as_ref().is_some_and(|seat| seat.round == 1)
            ).unwrap();
            let (message_id, original): (i64, String) = store.db.query_row(
                "SELECT id,content FROM messages WHERE session_id=?1 AND role='assistant'
                 ORDER BY id DESC LIMIT 1",
                rusqlite::params![first.session_id], |row| Ok((row.get(0)?, row.get(1)?)),
            ).unwrap();
            store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                rusqlite::params![message_id, "Changed trigger report.\nCouncil score: 8.5/10"]).unwrap();
            assert!(child_council::authorize_leaf(&store, &launch.sid, &launch.admission)
                .unwrap_err().contains("trigger report pin"),
                "a matching numeric score cannot authorize a changed first-wave report");
            store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                rusqlite::params![message_id, original]).unwrap();

            // A report pin is not enough when the original native completion
            // was revoked. The provider/callback boundary must reject the
            // already-issued second wave before it can run.
            let first_id = first.id.clone();
            let mut revoked = child.clone();
            for status in ["failed", "stopped"] {
                revoked.workers.iter_mut().find(|leaf| leaf.id == first_id)
                    .unwrap().status = status.into();
                save(&store, &mut revoked).unwrap();
                let denial = child_council::authorize_leaf(&store, &launch.sid, &launch.admission)
                    .expect_err("a revoked first-wave completion cannot authorize an S2 leaf");
                assert!(denial.contains("S2 escalation trigger was revoked"), "{denial}");
            }
            revoked.workers.iter_mut().find(|leaf| leaf.id == first_id)
                .unwrap().status = "completed".into();
            save(&store, &mut revoked).unwrap();

            child_council::authorize_leaf(&store, &launch.sid, &launch.admission).unwrap();
            store.message(&launch.sid, "assistant",
                "Native fresh S2 callback.\nCouncil score: 9.8/10").unwrap();
        }
        completed_state(&state, &launch.sid, Some(&launch.admission), true, false, &mut |_| {});
    }
    let (pending, _) = dispatch_state(
        &state, &sid, started.generation, "pandacode_finish_team",
        json!({"summary":"Persist native triggered child evidence"}),
        &std::sync::atomic::AtomicBool::new(false),
    ).unwrap();
    assert_eq!(pending["completed"], true,
        "explicit root completion requires independently authenticated second-wave callbacks");
    let store = state.store.lock().unwrap();
    let root = load(&store, &sid).unwrap().unwrap();
    let children = child_council::inspect(&store, &root).unwrap();
    let security = children.iter().find(|child| child.bot_id == "security-child").unwrap();
    let architecture = children.iter().find(|child| child.bot_id == "architecture-child").unwrap();
    assert!(security.verified_child_receipt.is_none());
    assert!(security.verified_escalation_receipt.is_some(),
        "a genuine failing first wave plus distinct successful native callbacks must create a second-wave receipt");
    assert_eq!(security.status, "child_escalation_evidence_ready_root_pending");
    assert!(architecture.verified_escalation_receipt.is_none(),
        "a passing sibling cannot gain phantom second-wave proof");
    assert_eq!(security.leaf_attempts.len(), 4);
    let first_ids = security.leaf_attempts.iter().filter(|leaf| leaf.round == 1)
        .map(|leaf| leaf.worker_id.as_str()).collect::<std::collections::HashSet<_>>();
    let second_ids = security.leaf_attempts.iter().filter(|leaf| leaf.round == 2)
        .map(|leaf| leaf.worker_id.as_str()).collect::<std::collections::HashSet<_>>();
    assert_eq!(first_ids.len(), 2);
    assert_eq!(second_ids.len(), 2);
    assert!(first_ids.is_disjoint(&second_ids));
    assert!(verified_council_pass(&store, &root),
        "root completion is backed by current child receipts and native leaf callbacks");

    // Hold the first configured child's valid escalation receipt. Pending
    // evidence must not hide a later sibling's conflicting composite.
    let first_key = format!("native-council-child-s2-receipt:{}:security-child", root.council_since);
    let held_key = format!("test-held-{first_key}");
    let sibling_key = format!("native-council-parent-seat:{}:architecture-child", root.council_since);
    assert_eq!(store.db.execute(
        "UPDATE architect_requests SET key=?3 WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, first_key, held_key],
    ).unwrap(), 1);
    assert!(child_council::verified_triggered_s2_parent_seats(&store, &root).unwrap().is_none());
    assert_eq!(store.db.execute(
        "UPDATE architect_requests SET worker_id='foreign-native-owner'
         WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, sibling_key],
    ).unwrap(), 1);
    assert!(child_council::verified_triggered_s2_parent_seats(&store, &root).unwrap_err()
        .contains("receipt kind or native ownership changed"));
    assert!(!verified_council_pass(&store, &root));
    store.db.execute(
        "UPDATE architect_requests SET worker_id=?3 WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, sibling_key, architecture.child_session_id],
    ).unwrap();
    store.db.execute(
        "UPDATE architect_requests SET key=?3 WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![sid, held_key, first_key],
    ).unwrap();
    assert!(verified_council_pass(&store, &root));

    // Replacing an authenticated report without changing its score cannot
    // preserve its original trigger, second-wave or clean sibling receipt.
    for (child_id, round, score) in [
        (security_id.as_str(), 1, 8.5),
        (security_id.as_str(), 2, 9.8),
        (architecture.child_session_id.as_str(), 1, 9.7),
    ] {
        let child = load(&store, child_id).unwrap().unwrap();
        let leaf = child.workers.iter().find(|leaf|
            leaf.council.as_ref().is_some_and(|seat| seat.round == round)
        ).unwrap();
        let (message_id, original): (i64, String) = store.db.query_row(
            "SELECT id,content FROM messages WHERE session_id=?1 AND role='assistant'
             ORDER BY id DESC LIMIT 1",
            rusqlite::params![leaf.session_id], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![message_id, format!("Substituted report.\nCouncil score: {score}/10")]).unwrap();
        assert!(!verified_council_pass(&store, &root));
        assert!(child_council::inspect(&store, &root).is_err());
        store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
            rusqlite::params![message_id, original]).unwrap();
        assert!(verified_council_pass(&store, &root));
    }

    let mut altered = load(&store, &security_id).unwrap().unwrap();
    let leaf = altered.workers.iter_mut()
        .find(|leaf| leaf.council.as_ref().is_some_and(|seat| seat.round == 2))
        .unwrap();
    leaf.council.as_mut().unwrap().score = Some(10.0);
    save(&store, &mut altered).unwrap();
    assert!(child_council::inspect(&store, &root).is_err(),
        "a forged second-wave score must revoke the persisted native receipt");
    assert!(!verified_council_pass(&store, &root),
        "a completed root cannot keep approval after native receipt revocation");
    altered.workers.iter_mut()
        .find(|leaf| leaf.council.as_ref().is_some_and(|seat| seat.round == 2))
        .unwrap().council.as_mut().unwrap().score = Some(9.8);
    save(&store, &mut altered).unwrap();
    assert!(child_council::inspect(&store, &root).unwrap().into_iter()
        .find(|child| child.bot_id == "security-child").unwrap()
        .verified_escalation_receipt.is_some(),
        "only restoring the original callback-bound score revalidates the persisted receipt");
    assert!(verified_council_pass(&store, &root),
        "the original callback-bound receipt revalidates the terminal gate");
}

/// Positive native task-bound callback proof for every root-only mode and
/// strategy. Reservations, provisional scores and preliminary phases may not
/// create C-2 terminal receipts; independent native completions can.
#[test]
fn root_m1_m2_m3_native_task_receipts_require_independent_callbacks_for_each_strategy() {
    for (mode, direct_count, automatic_count) in [
        ("m1", 0_usize, 0_usize),
        ("m2", 2_usize, 0_usize),
        ("m3", 1_usize, 1_usize),
    ] {
        for strategy in [
            council::CouncilExecutionStrategy::Parallel,
            council::CouncilExecutionStrategy::Escalated,
            council::CouncilExecutionStrategy::TwoPhase,
        ] {
            crate::providers::with_test_executable_override("codex", || {
                let (state, sid) = state_fixture();
                {
                    let store = state.store.lock().unwrap();
                    let project = store.session(&sid).unwrap().project_id;
                    for index in 0..direct_count {
                        let bot_id = format!("direct-{index}");
                        store.db.execute(
                            "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                             VALUES(?1,?1,?2,'codex','default','plan',?3,?3)",
                            rusqlite::params![bot_id, project, storage::now()],
                        ).unwrap();
                    }
                    let mut config = on(9.0, 3, 0);
                    config.reviewer_bot_ids =
                        (0..direct_count).map(|index| format!("direct-{index}")).collect();
                    config.automatic_reviewers = automatic_count;
                    config.strategy = strategy;
                    config.force_escalation = strategy == council::CouncilExecutionStrategy::Escalated;
                    assert_eq!(config.mode(), mode);
                    config.validate().unwrap();
                    let mut root = load(&store, &sid).unwrap().unwrap();
                    root.config.council = Some(config);
                    root.status = "ready".into();
                    root.round = 0;
                    save(&store, &mut root).unwrap();
                }
                let (started, _) = start_state(
                    &state, &sid, "Verify root-only native Council task callbacks", None, None,
                ).unwrap();
                let (project, artifact, request) = {
                    let store = state.store.lock().unwrap();
                    let project = store.session(&sid).unwrap().project_id;
                    let artifact = "e".repeat(64);
                    let request = council_requests::admit_native_task(
                        &store, &sid, &project, "root-matrix-task", &artifact,
                    ).unwrap();
                    (project, artifact, request)
                };
                let waves = if strategy == council::CouncilExecutionStrategy::Parallel { 1 } else { 2 };
                for round in 1..=waves {
                    let mut assignments = Vec::new();
                    for index in 0..direct_count {
                        let mut reviewer = reviewer_assignment(
                            &format!("{mode}-round-{round}-direct-{index}"),
                            &format!("Direct criterion {index}"),
                        );
                        reviewer["councilReviewerSource"] = json!("direct_bot");
                        assignments.push(reviewer);
                    }
                    let automatic = if mode == "m1" { 2 } else { automatic_count };
                    for index in 0..automatic {
                        let mut reviewer = reviewer_assignment(
                            &format!("{mode}-round-{round}-automatic-{index}"),
                            &format!("Automatic criterion {index}"),
                        );
                        if mode != "m1" {
                            reviewer["councilReviewerSource"] = json!("automatic");
                        }
                        assignments.push(reviewer);
                    }
                    call(&state, &sid, "pandacode_dispatch_workers",
                        json!({"assignments": assignments})).unwrap();
                    for _ in 0..(direct_count + automatic) {
                        let action = next_action_state(&state, &mut |_| {}).unwrap().unwrap();
                        let (run, _) = claim(&state, action);
                        assert!(run.config.reviewer_boundary,
                            "{mode}/{strategy:?}: reviewer not read-only");
                        finish(&state, &run,
                            "Independent native root reviewer report.\nCouncil score: 9.7/10", true);
                    }
                    let settlement = dispatch_state(
                        &state, &sid, started.generation, "pandacode_finish_team",
                        json!({"summary":"Native independent reviewer callbacks finished"}),
                        &std::sync::atomic::AtomicBool::new(false),
                    );
                    let terminal = {
                        let store = state.store.lock().unwrap();
                        council_requests::record_native_terminal(
                            &store, &sid, &project, "root-matrix-task",
                            &artifact, &request.request_id,
                        )
                    };
                    if round < waves {
                        // Root-only S2/S3 intentionally refuse finish_team until a
                        // fresh native round settles, unlike nested Councils which
                        // return a child_council_reviewing pending response.
                        let refused = settlement.expect_err(
                            "a preliminary root-only Council round must refuse completion");
                        let reason = if strategy == council::CouncilExecutionStrategy::Escalated {
                            "S2 forced escalation requires a fresh second native Council round"
                        } else {
                            "S3 phase one passed"
                        };
                        assert!(refused.contains(reason),
                            "{mode}/{strategy:?}: unexpected preliminary refusal: {refused}");
                        let store = state.store.lock().unwrap();
                        let pending = load(&store, &sid).unwrap().unwrap();
                        assert_ne!(pending.status, "completed",
                            "{mode}/{strategy:?}: refused phase must not settle the native task");
                        assert!(!verified_council_pass(&store, &pending),
                            "{mode}/{strategy:?}: first-wave callbacks must not pass the native gate");
                        assert!(terminal.is_err(),
                            "{mode}/{strategy:?}: preliminary callbacks are not terminal proof");
                    } else {
                        let (settled, _) = settlement.expect(
                            "complete independently authenticated native rounds must settle");
                        assert_eq!(settled["completed"], true,
                            "{mode}/{strategy:?}: independently completed root reviewers must settle");
                        let receipt = terminal.expect("native terminal result must revalidate callbacks");
                        assert_eq!(receipt.outcome, "passed", "{mode}/{strategy:?}");
                        assert_eq!(receipt.reviewed_round, Some(round), "{mode}/{strategy:?}");
                        let store = state.store.lock().unwrap();
                        assert_eq!(council_requests::read_native_terminal(
                            &store, &sid, &project, "root-matrix-task",
                            &artifact, &request.request_id,
                        ).unwrap(), receipt, "{mode}/{strategy:?}: receipt must be idempotent");


                        // A selected bot's live identity is part of the native
                        // authority, not just its persistent ID or cached score.
                        let snapshot = load(&store, &sid).unwrap().unwrap();
                        for index in 0..direct_count {
                            let bot_id = format!("direct-{index}");
                            let created_at = crate::bots::get(&store, &bot_id).unwrap().created_at;
                            for (replacement_created_at, paused) in [(created_at + 1, 0), (created_at, 1)] {
                                store.db.execute(
                                    "UPDATE bots SET created_at=?2,paused=?3 WHERE id=?1",
                                    rusqlite::params![bot_id, replacement_created_at, paused],
                                ).unwrap();
                                assert!(!verified_council_pass(&store, &snapshot),
                                    "{mode}/{strategy:?}: replaced or paused direct bot must revoke approval");
                                assert!(council_requests::read_native_terminal(
                                    &store, &sid, &project, "root-matrix-task",
                                    &artifact, &request.request_id,
                                ).is_err(), "{mode}/{strategy:?}: revoked bot cannot authorize terminal receipt");
                                store.db.execute(
                                    "UPDATE bots SET created_at=?2,paused=0 WHERE id=?1",
                                    rusqlite::params![bot_id, created_at],
                                ).unwrap();
                                assert_eq!(council_requests::read_native_terminal(
                                    &store, &sid, &project, "root-matrix-task",
                                    &artifact, &request.request_id,
                                ).unwrap(), receipt, "restoring the original identity retains the same receipt");
                            }
                        }

                        // Only original M1/S1 retains its legacy completion
                        // gate. Every opt-in automatic wave, including phase
                        // one, must retain its independent native authority.
                        if mode != "m1" || strategy != council::CouncilExecutionStrategy::Parallel {
                            assert_native_root_reviewer_checkout(
                                &store, &sid, &project, "root-matrix-task", &artifact,
                                &request.request_id, &receipt,
                            );
                            let snapshot = load(&store, &sid).unwrap().unwrap();
                            for reviewer in snapshot.workers.iter().filter(|worker|
                                worker.council.as_ref().is_some_and(|seat| seat.score.is_some())
                            ) {
                                let deleted = store.db.execute(
                                    "DELETE FROM architect_workers WHERE parent_session_id=?1
                                     AND worker_id=?2 AND session_id=?3",
                                    rusqlite::params![&sid, &reviewer.id, &reviewer.session_id],
                                ).unwrap();
                                assert_eq!(deleted, 1, "{mode}/{strategy:?}: native link must exist");
                                assert!(!verified_council_pass(&store, &snapshot),
                                    "{mode}/{strategy:?}: a detached reviewer cannot authorize pass");
                                assert!(council_requests::read_native_terminal(
                                    &store, &sid, &project, "root-matrix-task",
                                    &artifact, &request.request_id,
                                ).is_err(), "{mode}/{strategy:?}: detached reviewer must revoke receipt");
                                store.db.execute(
                                    "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
                                     VALUES(?1,?2,?3)",
                                    rusqlite::params![&sid, &reviewer.id, &reviewer.session_id],
                                ).unwrap();
                                store.db.execute(
                                    "UPDATE sessions SET archived=1 WHERE id=?1",
                                    [&reviewer.session_id],
                                ).unwrap();
                                assert!(!verified_council_pass(&store, &snapshot),
                                    "{mode}/{strategy:?}: archived reviewer cannot authorize pass");
                                assert!(council_requests::read_native_terminal(
                                    &store, &sid, &project, "root-matrix-task",
                                    &artifact, &request.request_id,
                                ).is_err(), "{mode}/{strategy:?}: archived reviewer must revoke receipt");
                                store.db.execute(
                                    "UPDATE sessions SET archived=0 WHERE id=?1",
                                    [&reviewer.session_id],
                                ).unwrap();
                                assert!(verified_council_pass(&store, &snapshot),
                                    "{mode}/{strategy:?}: restoring native ownership revalidates proof");
                                assert_eq!(council_requests::read_native_terminal(
                                    &store, &sid, &project, "root-matrix-task",
                                    &artifact, &request.request_id,
                                ).unwrap(), receipt,
                                    "{mode}/{strategy:?}: original receipt remains idempotent");

                                let (report_id, original): (i64, String) = store.db.query_row(
                                    "SELECT id,content FROM messages WHERE session_id=?1 AND role='assistant' ORDER BY id DESC LIMIT 1",
                                    [&reviewer.session_id], |row| Ok((row.get(0)?, row.get(1)?)),
                                ).unwrap();
                                for (severity, category) in [("high", "security"), ("low", "conflict")] {
                                    let changed = format!(
                                        "Council findings JSON: {}\nCouncil score: 9.7/10",
                                        json!([{"severity":severity,"category":category,
                                            "title":"New unresolved finding","explanation":"Evidence changed after callback"}]),
                                    );
                                    store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                                        rusqlite::params![report_id, changed]).unwrap();
                                    assert!(!verified_council_pass(&store, &snapshot),
                                        "{mode}/{strategy:?}: same-score changed findings must revoke proof");
                                    assert!(council_requests::read_native_terminal(
                                        &store, &sid, &project, "root-matrix-task",
                                        &artifact, &request.request_id,
                                    ).is_err(), "{mode}/{strategy:?}: changed claims must revoke receipt");
                                    store.db.execute("UPDATE messages SET content=?2 WHERE id=?1",
                                        rusqlite::params![report_id, &original]).unwrap();
                                }
                                if mode == "m3" || strategy == council::CouncilExecutionStrategy::Escalated {
                                    assert_bounded_native_report(&store, &reviewer.session_id, || {
                                        assert!(!verified_council_pass(&store, &snapshot),
                                            "{mode}/{strategy:?}: invalid native report must revoke pass");
                                        assert!(council_requests::read_native_terminal(
                                            &store, &sid, &project, "root-matrix-task",
                                            &artifact, &request.request_id,
                                        ).is_err(), "{mode}/{strategy:?}: invalid report must revoke receipt");
                                    });
                                }
                                assert_eq!(council_requests::read_native_terminal(
                                    &store, &sid, &project, "root-matrix-task",
                                    &artifact, &request.request_id,
                                ).unwrap(), receipt);
                            }
                        }

                        // All nine root-only mode/strategy paths must revoke
                        // previously issued approval when the native root is
                        // interrupted, fails, or is archived. Historical scores
                        // and stored receipts cannot authorize a new callback.
                        let previous_status = store.session(&sid).unwrap().status;
                        for revoked_status in ["interrupted", "error", "paused", "stopped"] {
                            store.db.execute(
                                "UPDATE sessions SET status=?2 WHERE id=?1",
                                rusqlite::params![sid, revoked_status],
                            ).unwrap();
                            let inspected = council_inspection_state(&store, &sid).unwrap().unwrap();
                            assert!(!inspected.verified_pass,
                                "{mode}/{strategy:?}: revoked native root cannot verify a pass");
                            assert_ne!(inspected.status.state, "passed",
                                "{mode}/{strategy:?}: a revoked root cannot display live approval");
                            assert!(council_requests::read_native_terminal(
                                &store, &sid, &project, "root-matrix-task",
                                &artifact, &request.request_id,
                            ).is_err(), "{mode}/{strategy:?}: revoked root cannot replay a terminal receipt");
                        }
                        store.db.execute(
                            "UPDATE sessions SET status=?2 WHERE id=?1",
                            rusqlite::params![sid, previous_status],
                        ).unwrap();
                        store.db.execute("UPDATE sessions SET archived=1 WHERE id=?1", [&sid]).unwrap();
                        let archived = council_inspection_state(&store, &sid).unwrap().unwrap();
                        assert!(!archived.verified_pass, "{mode}/{strategy:?}: archived root cannot pass");
                        assert_ne!(archived.status.state, "passed",
                            "{mode}/{strategy:?}: archived root cannot display approval");
                        assert!(council_requests::read_native_terminal(
                            &store, &sid, &project, "root-matrix-task",
                            &artifact, &request.request_id,
                        ).is_err(), "{mode}/{strategy:?}: archived root cannot replay a terminal receipt");
                        store.db.execute("UPDATE sessions SET archived=0 WHERE id=?1", [&sid]).unwrap();
                        assert_eq!(council_requests::read_native_terminal(
                            &store, &sid, &project, "root-matrix-task",
                            &artifact, &request.request_id,
                        ).unwrap(), receipt,
                            "{mode}/{strategy:?}: original native proof remains idempotent after restoring scope");
                    }
                }
            });
        }
    }
}

#[test]
fn child_s2_criterion_trigger_uses_the_native_normalized_lens_and_target() {
    let mut config = on(9.0, 3, 0);
    config.strategy = council::CouncilExecutionStrategy::Escalated;
    config.criteria_source = council::CouncilCriteriaSource::User;
    config.criteria.push(council::CouncilCriterion {
        id: "correctness".into(), lens: "  correctness  ".into(),
        required: true, target: 9.7, evidence_required: false,
        native_evidence: None,
    });
    config.validate().unwrap();
    let mut reviewer = seat("native-child", 1, Some(9.8), SINCE + 1);
    reviewer.council.as_mut().unwrap().lens = "CoRrEcTnEsS".into();
    assert!(!child_council::missing_required_first_wave_criterion(
        &[&reviewer], &config,
    ), "a completed child criterion must not trigger a false S2 wave from formatting");

    let mut second = seat("second-child", 1, Some(9.6), SINCE + 1);
    second.council.as_mut().unwrap().lens = "correctness".into();
    assert!(child_council::missing_required_first_wave_criterion(
        &[&reviewer, &second], &config,
    ), "a passing report cannot conceal another below-target report for the same criterion");
    second.council.as_mut().unwrap().score = None;
    assert!(child_council::missing_required_first_wave_criterion(
        &[&reviewer, &second], &config,
    ), "an unknown score cannot be concealed by a passing report");
    second.council.as_mut().unwrap().score = Some(9.9);
    assert!(!child_council::missing_required_first_wave_criterion(
        &[&reviewer, &second], &config,
    ), "all matching reports independently satisfy the required threshold");

    reviewer.council.as_mut().unwrap().score = Some(9.6);
    assert!(child_council::missing_required_first_wave_criterion(
        &[&reviewer], &config,
    ), "a score below the stricter user-required target must still trigger escalation");

    reviewer.council.as_mut().unwrap().score = None;
    assert!(child_council::missing_required_first_wave_criterion(
        &[&reviewer], &config,
    ), "missing scores cannot satisfy required criteria");

    reviewer.council.as_mut().unwrap().score = Some(9.8);
    reviewer.council.as_mut().unwrap().lens = "architecture".into();
    assert!(child_council::missing_required_first_wave_criterion(
        &[&reviewer], &config,
    ), "a high score for an unrelated lens is never equivalent evidence");
}

#[test]
fn nested_escalation_policy_is_compatible_and_unavailable_preliminary_admission_fails_closed() {
    use council::{CouncilExecutionStrategy, CouncilNestedEscalationPolicy, CouncilNestedReviewer};
    let legacy = r#"{"botId":"child-a","childReviewers":2,"childTarget":9.0,"childMaxRounds":3}"#;
    let choice: CouncilNestedReviewer = serde_json::from_str(legacy).unwrap();
    assert_eq!(choice.escalation_policy, CouncilNestedEscalationPolicy::AlwaysNested);
    assert_eq!(serde_json::to_string(&choice).unwrap(), legacy);
    let mut explicit = serde_json::to_value(&choice).unwrap();
    explicit["escalationPolicy"] = json!("always_nested");
    let explicit: CouncilNestedReviewer = serde_json::from_value(explicit).unwrap();
    assert_eq!(explicit, choice);
    assert_eq!(serde_json::to_string(&explicit).unwrap(), legacy);
    let mut invalid = serde_json::to_value(&choice).unwrap();
    invalid["escalationPolicy"] = json!("untrusted");
    assert!(serde_json::from_value::<CouncilNestedReviewer>(invalid).is_err());

    let mut config = on(9.0, 3, 0);
    config.automatic_reviewers = 1;
    config.nested_bot_reviewers = vec![choice];
    config.strategy = CouncilExecutionStrategy::Escalated;
    config.validate().unwrap();
    let mut unsupported = config.clone();
    unsupported.nested_bot_reviewers[0].escalation_policy = CouncilNestedEscalationPolicy::OnTrigger;
    assert!(unsupported.validate().unwrap_err().contains("on-trigger preliminary review"));
    unsupported.force_escalation = true;
    assert!(unsupported.validate().is_err());
    unsupported.force_escalation = false;
    for strategy in [CouncilExecutionStrategy::Parallel, CouncilExecutionStrategy::TwoPhase] {
        unsupported.strategy = strategy;
        unsupported.validate().unwrap();
        let roundtrip: CouncilConfig = serde_json::from_str(&serde_json::to_string(&unsupported).unwrap()).unwrap();
        assert_eq!(roundtrip.nested_bot_reviewers[0].escalation_policy, CouncilNestedEscalationPolicy::OnTrigger);
    }
    unsupported.strategy = CouncilExecutionStrategy::Escalated;
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let mut root = load(&store, &sid).unwrap().unwrap();
    root.config.council = Some(unsupported);
    let count = || store.db.query_row(
        "SELECT COUNT(*) FROM architect_requests WHERE parent_session_id=?1",
        [&sid], |row| row.get::<_, i64>(0),
    ).unwrap();
    let before = count();
    assert!(child_council::reserve(&store, &root).unwrap_err().contains("on-trigger preliminary review"));
    assert!(child_council::admit_leaves(&store, &root).unwrap_err().contains("on-trigger preliminary review"));
    assert_eq!(count(), before, "unsupported preliminary review must not mint reservations or authority");
}

#[test]
fn native_council_local_log_scope_rejects_shared_and_old_harness_links() {
    let (state, sid) = council_state(on(9.0, 3, 2));
    let store = state.store.lock().unwrap();
    let root = store.session(&sid).unwrap();
    let session = store.create_session(&root.project_id, "codex", "", "full").unwrap();
    let foreign = store.create_session(&root.project_id, "codex", "", "full").unwrap();
    let mut team = load(&store, &sid).unwrap().unwrap();
    let created = team.council_since + 1;
    let mut reviewer = seat("local-log-reviewer", 1, Some(9.5), created);
    reviewer.session_id = session.id.clone();
    reviewer.provider = "codex".into();
    reviewer.model = session.model.clone();
    reviewer.attempt = 1;
    reviewer.updated_at = created + 3;
    reviewer.council.as_mut().unwrap().started_at = created + 1;
    store.db.execute("UPDATE sessions SET created_at=?1,resume_id=?2 WHERE id=?3",
        rusqlite::params![created, "8f0e7c5a-1111-4222-8333-444455556666", session.id]).unwrap();
    store.db.execute("INSERT INTO task_usage_links(session_id,harness_id,created_at) VALUES(?1,?2,?3)",
        rusqlite::params![session.id, "8f0e7c5a-1111-4222-8333-444455556666", created+2]).unwrap();
    link_native_root_reviewers(&store, &sid, &[reviewer.clone()]);
    team.workers.push(reviewer);
    save(&store, &mut team).unwrap();
    let inspection = council_inspection_state(&store, &sid).unwrap().unwrap();
    let scopes = council::local_log_scopes(&store, &inspection).unwrap();
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].worker_id, "local-log-reviewer");
    // A local log link is not sufficient if the reviewer checkout changed.
    store.db.execute("UPDATE sessions SET worktree_branch='foreign-branch' WHERE id=?1",
        [&session.id]).unwrap();
    assert!(council::local_log_scopes(&store, &inspection).unwrap().is_empty());
    store.db.execute("UPDATE sessions SET worktree_branch=?2 WHERE id=?1",
        rusqlite::params![&session.id, &root.worktree_branch]).unwrap();
    assert_eq!(council::local_log_scopes(&store, &inspection).unwrap().len(), 1);
    store.db.execute("UPDATE sessions SET worktree_path='foreign-checkout' WHERE id=?1",
        [&session.id]).unwrap();
    assert!(council::local_log_scopes(&store, &inspection).unwrap().is_empty());
    store.db.execute("UPDATE sessions SET worktree_path=?2 WHERE id=?1",
        rusqlite::params![&session.id, &root.worktree_path]).unwrap();
    assert_eq!(council::local_log_scopes(&store, &inspection).unwrap().len(), 1);
    store.db.execute("UPDATE sessions SET resume_id=?1 WHERE id=?2",
        rusqlite::params![scopes[0].link, foreign.id]).unwrap();
    assert!(council::local_log_scopes(&store, &inspection).unwrap().is_empty());
    store.db.execute("UPDATE sessions SET resume_id=NULL WHERE id=?1", [&foreign.id]).unwrap();
    store.db.execute("UPDATE task_usage_links SET created_at=?1 WHERE session_id=?2",
        rusqlite::params![created-1, session.id]).unwrap();
    assert!(council::local_log_scopes(&store, &inspection).unwrap().is_empty());
}
