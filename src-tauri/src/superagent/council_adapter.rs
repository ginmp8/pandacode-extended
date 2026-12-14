//! Read-only bridge from an original SuperAgent worker session to the
//! existing Architect/Council #126 state. The native Council owns reviewer
//! eligibility, snapshots, verdicts and tool restrictions; never reimplement
//! scores or treat its team result as authority for an unbound ticket artifact.
use super::Ticket;
use crate::{architect, storage::{self, Store}, Result};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CouncilObservation {
    /// The verified native worker session has an Architect team with Council
    /// enabled; this is **advisory**, not task approval.
    pub native_status: String,
    pub native_round: usize,
    pub native_stale: bool,
    pub native_pass_verified: bool,
    /// A frozen task artifact is only a review target, never proof that the
    /// native Council saw, approved or completed this ticket.
    pub ticket_artifact_bound: bool,
    /// Exact immutable assignment and ticket revision that were pinned.
    /// A pin does not certify that reviewers saw or accepted the artifact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frozen_assignment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frozen_ticket_revision: Option<i64>,
    /// All reviewers in the native latest round must have started after the
    /// artifact was frozen; still informational until native approval is wired.
    pub review_started_after_binding: bool,
}


/// A task's frozen native review target. Named fields keep cycle, policy and
/// artifact identity distinct instead of silently mixing tuple indices.
struct FrozenTarget {
    assignment_id: String,
    session_id: String,
    ticket_revision: i64,
    policy_revision: i64,
    artifact_sha256: String,
    workspace_sha256: Option<String>,
    council_since: i64,
    council_generation: i64,
    council_config_sha256: String,
    bound_at: i64,
}

/// A full unique round must be newer than the frozen artifact.
fn reviewers_started_after_binding<'a>(
    required: usize, seats: impl Iterator<Item = (&'a str, i64)>, bound_at: i64,
) -> bool {
    let mut seen = std::collections::HashSet::new();
    let mut total = 0_usize;
    for (id, started_at) in seats {
        // Equal millisecond timestamps cannot establish causal ordering.
        if id.is_empty() || started_at <= bound_at || !seen.insert(id) {
            return false;
        }
        total += 1;
    }
    required > 0 && total == required
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// A bounded, local checkout observation, not an immutable review snapshot.
/// No file contents or names are stored in the Ticket or sent to a provider.
/// Unsupported, inaccessible or changing trees cannot establish a binding.
pub(super) fn workspace_fingerprint(store: &Store, session_id: &str) -> Result<String> {
    use std::{fs, io::Read, path::Path, time::{Duration, Instant}};
    const MAX_ENTRIES: usize = 10_000;
    const MAX_BYTES: u64 = 64 * 1024 * 1024;
    const MAX_DEPTH: usize = 64;
    const MAX_TIME: Duration = Duration::from_secs(2);

    struct Budget {
        start: Instant,
        entries: usize,
        bytes: u64,
    }
    impl Budget {
        fn check(&self) -> Result<()> {
            if self.entries > MAX_ENTRIES || self.bytes > MAX_BYTES
                || self.start.elapsed() > MAX_TIME {
                return Err("Council checkout exceeds the bounded fingerprint budget.".into());
            }
            Ok(())
        }
    }
    fn field(hash: &mut Sha256, bytes: &[u8]) {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    fn ordinary(metadata: &fs::Metadata) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 { return false; }
        }
        !metadata.file_type().is_symlink()
            && (metadata.is_file() || metadata.is_dir())
    }
    fn same_metadata(a: &fs::Metadata, b: &fs::Metadata) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if a.dev() != b.dev() || a.ino() != b.ino() || a.mode() != b.mode()
                || a.ctime() != b.ctime() || a.ctime_nsec() != b.ctime_nsec() {
                return false;
            }
        }
        ordinary(a) && ordinary(b) && a.is_file() == b.is_file()
            && a.len() == b.len() && a.permissions().readonly() == b.permissions().readonly()
            && a.modified().is_ok_and(|time| b.modified().is_ok_and(|other| time == other))
    }
    fn walk(root: &Path, dir: &Path, hash: &mut Sha256, budget: &mut Budget, depth: usize) -> Result<()> {
        budget.check()?;
        if depth > MAX_DEPTH { return Err("Council checkout exceeds the directory depth limit.".into()); }
        let before = fs::symlink_metadata(dir).map_err(|_| "Council checkout is unavailable.")?;
        if !ordinary(&before) || !before.is_dir()
            || fs::canonicalize(dir).ok().as_deref() != Some(dir) {
            return Err("Council checkout contains an unsupported or moved directory.".into());
        }
        let mut entries = Vec::new();
        for entry in fs::read_dir(dir).map_err(|_| "Council checkout is unavailable.")? {
            let entry = entry.map_err(|_| "Council checkout changed during inspection.")?;
            budget.entries += 1;
            budget.check()?;
            // Git administration is not part of the reviewed checkout.
            if entry.file_name() != ".git" { entries.push(entry); }
        }
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            budget.check()?;
            let path = entry.path();
            let relative = path.strip_prefix(root).map_err(|_| "Council checkout path escaped its root.")?
                .to_str().ok_or("Council checkout contains a non-UTF-8 path.")?;
            let metadata = fs::symlink_metadata(&path).map_err(|_| "Council checkout changed during inspection.")?;
            if !ordinary(&metadata) || fs::canonicalize(&path).ok().as_deref() != Some(path.as_path()) {
                return Err("Council checkout contains an unsupported link or special file.".into());
            }
            hash.update(if metadata.is_dir() { b"D" } else { b"F" });
            field(hash, relative.as_bytes());
            hash.update([u8::from(metadata.permissions().readonly())]);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                hash.update(metadata.permissions().mode().to_be_bytes());
            }
            if metadata.is_dir() {
                walk(root, &path, hash, budget, depth + 1)?;
                continue;
            }
            if metadata.len() > MAX_BYTES.saturating_sub(budget.bytes) {
                return Err("Council checkout exceeds the bounded fingerprint budget.".into());
            }
            let mut options = fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
            }
            let mut file = options.open(&path).map_err(|_| "Council checkout is unavailable.")?;
            let opened = file.metadata().map_err(|_| "Council checkout changed during inspection.")?;
            if !same_metadata(&metadata, &opened) {
                return Err("Council checkout changed during inspection.".into());
            }
            hash.update(metadata.len().to_be_bytes());
            let mut remaining = metadata.len();
            let mut bytes = [0_u8; 32 * 1024];
            loop {
                let n = file.read(&mut bytes).map_err(|_| "Council checkout is unavailable.")?;
                if n == 0 { break; }
                if n as u64 > remaining { return Err("Council checkout changed during inspection.".into()); }
                remaining -= n as u64;
                budget.bytes += n as u64;
                budget.check()?;
                hash.update(&bytes[..n]);
            }
            let after = fs::symlink_metadata(&path).map_err(|_| "Council checkout changed during inspection.")?;
            if remaining != 0 || !same_metadata(&metadata, &after)
                || !same_metadata(&metadata, &file.metadata().map_err(|_| "Council checkout changed during inspection.")?)
                || fs::canonicalize(&path).ok().as_deref() != Some(path.as_path()) {
                return Err("Council checkout changed during inspection.".into());
            }
        }
        let after = fs::symlink_metadata(dir).map_err(|_| "Council checkout changed during inspection.")?;
        if !same_metadata(&before, &after) {
            return Err("Council checkout changed during inspection.".into());
        }
        budget.check()
    }

    let session = store.session(session_id)?;
    let root = store.workspace_root(&session.project_id, Some(session_id))?;
    let root_text = root.to_str().ok_or("Council checkout has a non-UTF-8 root.")?;
    let mut hash = Sha256::new();
    hash.update(b"PandaCode Council checkout observation v1\0");
    field(&mut hash, root_text.as_bytes());
    walk(&root, &root, &mut hash, &mut Budget {
        start: Instant::now(), entries: 0, bytes: 0,
    }, 0)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// A Team's explicitly selected reviewer identities are immutable Demand
/// policy. Automatic seats or another selection cannot stand in for them.
/// Preserve the existing advisory bridge for legacy Tickets without a
/// configured reviewer roster; it still conveys no finalization authority.
fn configured_reviewers_match(
    store: &Store, ticket_id: &str, council: &architect::CouncilConfig,
) -> Result<bool> {
    let Some(profile) = super::roster::ticket_profile(store, ticket_id)? else {
        return Ok(true);
    };
    let expected: Vec<_> = profile.members.iter()
        .filter(|member| member.role == "reviewer")
        .map(|member| member.bot_id.as_str())
        .collect();
    if expected.is_empty() {
        return Ok(true);
    }
    if expected.len() != council.reviewer_bot_ids.len()
        || !expected.iter().all(|id| council.reviewer_bot_ids.iter()
            .any(|selected| selected.as_str() == *id))
    {
        return Ok(false);
    }
    // Matching IDs alone do not preserve the original reviewer model,
    // harness, mode, instructions, checkout, or assigned Skills. Reuse
    // the admitted Team profile fence before binding or reporting review
    // evidence. Missing, paused or changed reviewers never remove the
    // durable requirement for a task-bound review.
    for id in expected {
        let Ok(bot) = crate::bots::get(store, id) else { return Ok(false); };
        if bot.paused || super::roster::require_current_profile(store, ticket_id, "reviewer", id).is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Atomically freeze a finished worker's exact ticket artifact against the
/// existing #126 native team/cycle. This is called *inside* the worker-result
/// transaction, and has no effect when Council is off or not configured.
/// It never creates a team, reviewer, synthetic verdict or external action.
pub(super) fn bind_finished(
    store: &Store, ticket_id: &str, assignment_id: &str, session_id: &str,
) -> Result<()> {
    let Some(team) = architect::load(store, session_id)? else { return Ok(()) };
    let Some(council) = team.config.council.as_ref() else { return Ok(()) };
    if team.session_id != session_id || team.council_since <= 0 {
        return Ok(());
    }
    let ticket = super::get_ticket(store, ticket_id)?;
    if ticket.state != "waiting_review" || ticket.evidence.as_deref().is_none_or(str::is_empty) {
        return Ok(());
    }
    // A caller cannot bind a coordinator plan, another ticket's assignment,
    // an uncommitted/failed callback, or a substituted evidence string.
    let matched: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id
         JOIN sa_mandates m ON m.ticket_id=t.id AND m.project_id=t.project_id
         JOIN sessions original ON original.id=a.session_id AND original.project_id=m.project_id
           AND original.worktree_path IS NULL AND original.worktree_branch IS NULL
         WHERE a.id=?1 AND a.ticket_id=?2 AND a.session_id=?3
           AND a.bot_id=(SELECT authority.worker_bot_id FROM sa_assignment_worker_authority authority WHERE authority.assignment_id=a.id) AND a.state='finished'
           AND a.result=t.evidence
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments WHERE ticket_id=?2))",
        params![assignment_id, ticket_id, session_id], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if !matched || !super::assignment_thread_current(store, session_id, ticket_id)? {
        return Ok(());
    }
    if !configured_reviewers_match(store, ticket_id, council)? {
        store.db.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'council_roster_mismatch',?2,?3)",
            params![ticket_id,
                "Native Council reviewer selection or current profile does not match the admitted Demand; artifact remains awaiting review",
                storage::now()],
        ).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let generation = i64::try_from(team.generation)
        .map_err(|_| "Council generation exceeds supported range.")?;
    let config_bytes = serde_json::to_vec(council).map_err(|e| e.to_string())?;
    let policy_revision = super::mandate(store, ticket_id)?.policy_revision;
    let artifact_sha256 = sha256(ticket.evidence.as_deref().unwrap_or_default().as_bytes());
    let config_sha256 = sha256(&config_bytes);
    // Keep the review requirement even if the checkout cannot be observed.
    // A failed observation must not authorize a new binding or Council-Off.
    let workspace_sha256 = workspace_fingerprint(store, session_id).ok();
    let bound_at = storage::now();
    // A repeat binding of an already finished attempt cannot move its
    // immutable review target to a later native cycle or policy revision.
    // Only new Worker evidence from a newer assignment and Ticket revision
    // may replace the current target; retain each pin in the durable audit.
    let changed = store.db.execute(
        "INSERT INTO sa_council_targets(
           ticket_id,assignment_id,session_id,ticket_revision,policy_revision,
           artifact_sha256,council_since,council_generation,council_config_sha256,bound_at,workspace_sha256
         ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
         ON CONFLICT(ticket_id) DO UPDATE SET
           assignment_id=excluded.assignment_id,session_id=excluded.session_id,
           ticket_revision=excluded.ticket_revision,policy_revision=excluded.policy_revision,
           artifact_sha256=excluded.artifact_sha256,council_since=excluded.council_since,
           council_generation=excluded.council_generation,
           council_config_sha256=excluded.council_config_sha256,bound_at=excluded.bound_at,
           workspace_sha256=excluded.workspace_sha256
         WHERE excluded.ticket_revision > sa_council_targets.ticket_revision
           AND excluded.assignment_id <> sa_council_targets.assignment_id",
        params![ticket_id,assignment_id,session_id,ticket.revision,policy_revision,
            artifact_sha256,team.council_since,generation,config_sha256,bound_at,workspace_sha256],
    ).map_err(|e| e.to_string())?;
    if changed == 1 {
        store.db.execute(
            "INSERT INTO sa_audit(ticket_id,kind,detail,at)
             VALUES(?1,'council_target_bound',?2,?3)",
            params![ticket_id, format!(
                "Assignment {assignment_id}; session {session_id}; Ticket revision {}; policy revision {policy_revision}; artifact SHA-256 {artifact_sha256}; Council since {}; generation {generation}; config SHA-256 {config_sha256}; checkout observation {}; advisory target only",
                ticket.revision, team.council_since,
                workspace_sha256.as_deref().unwrap_or("unavailable"),
            ), bound_at],
        ).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Existing Council-enabled worker sessions are not eligible for legacy
/// Council-Off manual acceptance. The persisted review target remains binding
/// even if the underlying Architect team is later removed or its Council
/// toggle changed. This is a denial guard, not reviewer invocation, verification
/// or an exception-grant mechanism.
pub(super) fn requires_task_review(
    store: &Store, ticket_id: &str, worker_session_id: &str,
) -> Result<bool> {
    // Native settlement records waiting_review even when no Council cycle
    // can be bound. Preserve that durable obligation across removal of the
    // native team or later attempts; this receipt grants no review authority.
    let frozen: bool = store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sa_council_targets WHERE ticket_id=?1)
           OR EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1 AND kind='council_evidence_rejected')
           OR EXISTS(SELECT 1 FROM sa_audit WHERE ticket_id=?1
                     AND kind='turn_settled' AND detail='waiting_review')",
        [ticket_id], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if frozen { return Ok(true); }
    // A configured reviewer is part of the admitted Ticket policy, not the
    // current Team roster or the presence of an Architect session. Missing
    // reviewer infrastructure must never downgrade a review-required Ticket.
    // Reuse the native validated immutable profile; malformed snapshots deny
    // acceptance instead of silently defaulting to Council Off.
    if super::roster::ticket_profile(store, ticket_id)?.is_some_and(|profile|
        profile.members.iter().any(|member| member.role == "reviewer")
    ) {
        return Ok(true);
    }
    Ok(architect::load(store, worker_session_id)?
        .is_some_and(|team| team.config.council.is_some()))
}

/// Only the latest, finished, exactly correlated worker evidence is eligible
/// for a Council lookup. A different session, coordinator plan, stale attempt
/// or remapped bot thread cannot borrow Council status from another task.
pub(super) fn inspect(store: &Store, ticket: &Ticket) -> Result<Option<CouncilObservation>> {
    if !matches!(ticket.state.as_str(), "waiting_approval" | "waiting_review")
        || ticket.evidence.as_deref().is_none_or(str::is_empty)
        || super::mandate(store, &ticket.id)?.revoked
    {
        return Ok(None);
    }
    let grant = super::mandate(store, &ticket.id)?;
    let assignment: Option<(String, String)> = store.db.query_row(
        "SELECT a.id,a.session_id FROM sa_assignments a
         JOIN sa_tickets t ON t.id=a.ticket_id
         JOIN sa_mandates m ON m.ticket_id=t.id AND m.project_id=t.project_id
         JOIN sessions original ON original.id=a.session_id AND original.project_id=m.project_id
           AND original.worktree_path IS NULL AND original.worktree_branch IS NULL
         WHERE t.id=?1 AND a.bot_id=(SELECT authority.worker_bot_id FROM sa_assignment_worker_authority authority WHERE authority.assignment_id=a.id)
           AND a.state='finished' AND a.result=t.evidence
           AND a.attempt=(SELECT MAX(attempt) FROM sa_assignments
                          WHERE ticket_id=?1)",
        [&ticket.id], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional().map_err(|e| e.to_string())?;
    let Some((assignment_id, session)) = assignment else { return Ok(None) };
    if !super::assignment_thread_current(store, &session, &ticket.id)? {
        return Ok(None);
    }
    let Some(team) = architect::load(store, &session)? else { return Ok(None) };
    let Some(council) = team.config.council.as_ref() else { return Ok(None) };
    if team.session_id != session || !configured_reviewers_match(store, &ticket.id, council)? {
        return Ok(None);
    }
    let Some(status) = team.council_status.as_ref() else { return Ok(None) };
    // Recompute through the *existing* native Council gate. Its cached
    // "passed" or "accepted" labels never authorize a SuperAgent Ticket.
    let verified = architect::verified_council_pass(store, &team);
    let native_status = if matches!(status.state.as_str(),"passed" | "accepted") && !verified {
        "unverified".into()
    } else {
        status.state.clone()
    };

    let target: Option<FrozenTarget> = store.db.query_row(
        "SELECT assignment_id,session_id,ticket_revision,policy_revision,
                artifact_sha256,council_since,council_generation,council_config_sha256,bound_at,workspace_sha256
         FROM sa_council_targets WHERE ticket_id=?1",
        [&ticket.id], |r| Ok(FrozenTarget {
            assignment_id: r.get(0)?, session_id: r.get(1)?,
            ticket_revision: r.get(2)?, policy_revision: r.get(3)?,
            artifact_sha256: r.get(4)?, council_since: r.get(5)?,
            council_generation: r.get(6)?, council_config_sha256: r.get(7)?,
            bound_at: r.get(8)?, workspace_sha256: r.get(9)?,
        }),
    ).optional().map_err(|e| e.to_string())?;
    let bound_at = target.as_ref().and_then(|target| {
        let council = team.config.council.as_ref()?;
        let config = serde_json::to_vec(council).ok()?;
        (target.assignment_id == assignment_id
            && target.session_id == session
            && target.ticket_revision == ticket.revision
            && target.policy_revision == grant.policy_revision
            && target.artifact_sha256 == sha256(ticket.evidence.as_deref()?.as_bytes())
            && target.council_since == team.council_since
            && i64::try_from(team.generation).ok() == Some(target.council_generation)
            && target.council_config_sha256 == sha256(&config)
            && target.workspace_sha256.as_deref().is_some_and(|expected|
                workspace_fingerprint(store, &session).is_ok_and(|current| current == expected)))
            .then_some(target.bound_at)
    });
    let review_started_after_binding = bound_at.is_some_and(|frozen_at| {
        let Some(config) = team.config.council.as_ref() else { return false };
        let required = if config.reviewer_bot_ids.is_empty() {
            config.reviewers.max(2)
        } else {
            config.reviewer_bot_ids.len()
        };
        status.round > 0 && reviewers_started_after_binding(
            required,
            team.workers.iter()
                .filter(|worker| worker.created_at >= team.council_since)
                .filter_map(|worker| worker.council.as_ref()
                    .filter(|seat| seat.round == status.round)
                    .map(|seat| (worker.session_id.as_str(), seat.started_at))),
            frozen_at,
        )
    });
    Ok(Some(CouncilObservation {
        native_status,
        native_round: status.round,
        native_stale: status.stale,
        native_pass_verified: verified,
        ticket_artifact_bound: bound_at.is_some(),
        frozen_assignment_id: bound_at.map(|_| assignment_id),
        frozen_ticket_revision: bound_at.map(|_| ticket.revision),
        review_started_after_binding,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bots, storage::{self, Store}, superagent::{self, NewOrchestration}};
    use rusqlite::params;
    use serde_json::json;

    #[test]
    fn partial_duplicate_and_stale_rounds_cannot_claim_fresh_review() {
        assert!(!reviewers_started_after_binding(2, [("a",10)].into_iter(), 10));
        assert!(!reviewers_started_after_binding(2, [("a",10),("a",11)].into_iter(), 10));
        assert!(!reviewers_started_after_binding(2, [("a",9),("b",11)].into_iter(), 10));
        assert!(!reviewers_started_after_binding(2, [("a",10),("b",11),("c",12)].into_iter(), 10));
        assert!(!reviewers_started_after_binding(2, [("a",10),("b",11)].into_iter(), 10));
        assert!(reviewers_started_after_binding(2, [("a",11),("b",12)].into_iter(), 10));
    }

    fn fixture() -> Store {
        let path = std::env::temp_dir().join(format!("sa-council-{}.sqlite3",storage::id()));
        let checkout = path.with_extension("checkout");
        std::fs::create_dir(&checkout).unwrap();
        std::fs::write(checkout.join("artifact.txt"), "initial artifact").unwrap();
        let store = Store::open(&path).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path)
             VALUES('project','Disposable',?1)",[checkout.to_str().unwrap()],
        ).unwrap();
        for (id,name) in [("router","Router"),("worker","Builder")] {
            store.db.execute(
                "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                 VALUES(?1,?2,'project','codex','default','plan',?3,?3)",
                params![id,name,storage::now()],
            ).unwrap();
        }
        assert!(bots::get(&store,"worker").is_ok());
        store
    }
    fn settled(store: &mut Store, key: &str) -> (superagent::Ticket,String) {
        let cfg = superagent::create_configuration(store,NewOrchestration {
            name: format!("Council {key}"),
            coordinator_bot_id:"router".into(),worker_bot_id:"worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1
             WHERE id=?1", [&cfg.id],
        ).unwrap();
        let (ticket, launched)=superagent::admit(store,&cfg.id,"Inspect safely",key,false).unwrap();
        assert!(launched);
        let session=superagent::assignment_session(store,&ticket.id).unwrap().unwrap();
        assert!(superagent::on_run_finished(store,&session,true,"Worker evidence").unwrap());
        (superagent::get_ticket(store,&ticket.id).unwrap(),session)
    }

    fn attach_native_council(store: &Store, session: &str) {
        let team=json!({
            "sessionId":session,
            "config":{
                "workers":[],"maxParallel":1,"maxRounds":2,"maxAssignments":2,
                "workspace":"/tmp/disposable-council-bridge","summaryLimit":3000,
                "council":{"target":9.0,"maxRounds":2,"reviewers":2}
            },
            "status":"ready","round":1,"revision":1,"workers":[],
            "error":null,"summary":null,"updatedAt":storage::now(),
            "councilSince":storage::now(),"generation":1,
            "councilStatus":{"state":"waiting","round":0,"lowest":null,
                             "target":9.0,"stale":false}
        });
        store.db.execute(
            "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
            params![session,team.to_string()],
        ).unwrap();
    }

    #[test]
    fn finished_worker_pins_native_council_cycle_and_exact_artifact_without_approval() {
        let mut store=fixture();
        let cfg=superagent::create_configuration(&store,NewOrchestration {
            name:"Pinned native review".into(),coordinator_bot_id:"router".into(),
            worker_bot_id:"worker".into(),
        }).unwrap();
        store.db.execute("UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id]).unwrap();
        let (ticket, launched)=superagent::admit(&mut store,&cfg.id,"Review exact evidence","pin",false).unwrap();
        assert!(launched);
        let session=superagent::assignment_session(&store,&ticket.id).unwrap().unwrap();
        attach_native_council(&store,&session);
        assert!(superagent::on_run_finished(&store,&session,true,"Artifact revision A").unwrap());
        let saved=superagent::get_ticket(&store,&ticket.id).unwrap();
        let observed=inspect(&store,&saved).unwrap().unwrap();
        assert!(observed.ticket_artifact_bound);
        assert_eq!(observed.frozen_ticket_revision,Some(saved.revision));
        assert!(observed.frozen_assignment_id.is_some());
        assert!(!observed.native_pass_verified);
        assert!(!observed.review_started_after_binding);
        assert_eq!(saved.state,"waiting_review");
        let snapshot = superagent::ticket_snapshot(&store, &saved.id, 10).unwrap();
        assert_eq!(snapshot.finalization_gate, "council_required");
        assert!(superagent::accept(&store, &saved.id, saved.revision).is_err());
        assert!(!superagent::on_run_finished(&store, &session, true, "Replay").unwrap());
        assert_eq!(superagent::get_ticket(&store, &saved.id).unwrap().revision, saved.revision);
        let inbox = superagent::list_review_inbox(&store, 200).unwrap();
        assert!(inbox.iter().any(|row| row.id == saved.id && row.state == "waiting_review"));
        let read_only = superagent::list_headless_review_inbox(&store.path).unwrap();
        assert!(read_only.contains("await_fresh_task_bound_native_council"));

        // Even if a stale Council team reports a passing label, it cannot
        // complete a Ticket or bypass its native evidence/authority checks.
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilStatus.state','passed','$.councilStatus.round',1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        assert!(!inspect(&store,&saved).unwrap().unwrap().native_pass_verified);
        assert_eq!(superagent::get_ticket(&store,&saved.id).unwrap().state,"waiting_review");

        // Changing the native Council cycle, frozen policy or ticket revision
        // invalidates the bind without recycling the old passing observation.
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilSince',json_extract(content,'$.councilSince')+1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        assert!(!inspect(&store,&saved).unwrap().unwrap().ticket_artifact_bound);
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilSince',json_extract(content,'$.councilSince')-1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        store.db.execute("UPDATE sa_tickets SET revision=revision+1 WHERE id=?1",
            [&saved.id]).unwrap();
        let revised=superagent::get_ticket(&store,&saved.id).unwrap();
        assert!(!inspect(&store,&revised).unwrap().unwrap().ticket_artifact_bound);
    }

    #[test]
    fn council_observation_and_binding_require_the_original_mandated_project() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Council project scope".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit(
            &mut store, &cfg.id, "Review the original checkout", "project-scope", false,
        ).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        assert!(superagent::on_run_finished(&store, &session, true, "Exact evidence").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        let observed = inspect(&store, &waiting).unwrap().unwrap();
        assert!(observed.ticket_artifact_bound);
        let assignment = observed.frozen_assignment_id.unwrap();

        let foreign = store.path.with_extension("foreign-checkout");
        std::fs::create_dir(&foreign).unwrap();
        store.db.execute(
            "INSERT INTO projects(id,name,path) VALUES('foreign','Foreign',?1)",
            [foreign.to_str().unwrap()],
        ).unwrap();
        store.db.execute("UPDATE sessions SET project_id='foreign' WHERE id=?1", [&session]).unwrap();
        assert!(super::super::assignment_thread_current(&store, &session, &ticket.id).unwrap());
        assert!(inspect(&store, &waiting).unwrap().is_none());
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());

        // Restoring the original project recovers the original observation,
        // without manufacturing a new review or changing the Ticket revision.
        store.db.execute("UPDATE sessions SET project_id='project' WHERE id=?1", [&session]).unwrap();
        let restored = inspect(&store, &waiting).unwrap().unwrap();
        assert!(restored.ticket_artifact_bound);
        assert_eq!(restored.frozen_assignment_id.as_deref(), Some(assignment.as_str()));
        assert!(!restored.native_pass_verified);
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);

        // Inject a missing pin in this disposable database to exercise the
        // initial binding boundary independently of the existing-pin CAS.
        store.db.execute("DELETE FROM sa_council_targets WHERE ticket_id=?1", [&ticket.id]).unwrap();
        store.db.execute("UPDATE sessions SET project_id='foreign' WHERE id=?1", [&session]).unwrap();
        bind_finished(&store, &ticket.id, &assignment, &session).unwrap();
        let pins: i64 = store.db.query_row(
            "SELECT COUNT(*) FROM sa_council_targets WHERE ticket_id=?1",
            [&ticket.id], |row| row.get(0),
        ).unwrap();
        assert_eq!(pins, 0);
        assert!(inspect(&store, &waiting).unwrap().is_none());
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
    }

    #[test]
    fn council_review_rejects_unadmitted_session_worktree_identity() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Council original checkout".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let root = store.workspace_root("project", None).unwrap();
        let (ticket, launched) = superagent::admit(&mut store, &cfg.id,
            "Review the original project", "worktree-scope", false).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        assert!(superagent::on_run_finished(&store, &session, true, "Exact evidence").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        let observed = inspect(&store, &waiting).unwrap().unwrap();
        assert!(observed.ticket_artifact_bound);
        let assignment = observed.frozen_assignment_id.unwrap();
        // The generic workspace resolver accepts a task-owned worktree with
        // a .git file. The review must reject that identity even if it points
        // to the same bytes and canonical root as the original project.
        std::fs::write(root.join(".git"), "gitdir: disposable").unwrap();
        for (path, branch) in [
            (None, Some("unadmitted")),
            (Some(root.to_str().unwrap()), None),
            (Some(root.to_str().unwrap()), Some("unadmitted")),
        ] {
            store.db.execute("UPDATE sessions SET worktree_path=?2,worktree_branch=?3 WHERE id=?1",
                params![session,path,branch]).unwrap();
            assert_eq!(store.workspace_root("project", Some(&session)).unwrap(), root);
            assert!(inspect(&store, &waiting).unwrap().is_none());
            assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
            assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
            store.db.execute("UPDATE sessions SET worktree_path=NULL,worktree_branch=NULL WHERE id=?1",
                [&session]).unwrap();
            let restored = inspect(&store, &waiting).unwrap().unwrap();
            assert!(restored.ticket_artifact_bound);
            assert_eq!(restored.frozen_assignment_id.as_deref(), Some(assignment.as_str()));
            assert!(!restored.native_pass_verified);
            assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        }
        // Exercise initial binding independently of the existing-target CAS.
        store.db.execute("DELETE FROM sa_council_targets WHERE ticket_id=?1", [&ticket.id]).unwrap();
        store.db.execute("UPDATE sessions SET worktree_branch='unadmitted' WHERE id=?1", [&session]).unwrap();
        bind_finished(&store, &ticket.id, &assignment, &session).unwrap();
        let pins: i64 = store.db.query_row("SELECT COUNT(*) FROM sa_council_targets WHERE ticket_id=?1",
            [&ticket.id], |row| row.get(0)).unwrap();
        assert_eq!(pins, 0);
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
    }

    #[test]
    fn checkout_content_drift_invalidates_council_target_even_with_identical_worker_text() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Checkout binding".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute("UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id]).unwrap();
        let (ticket, launched) = superagent::admit(&mut store, &cfg.id,
            "Review checkout", "checkout-binding", false).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        assert!(superagent::on_run_finished(&store, &session, true, "Identical text").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        let observed = inspect(&store, &waiting).unwrap().unwrap();
        assert!(observed.ticket_artifact_bound);
        let assignment = observed.frozen_assignment_id.unwrap();
        let root = store.workspace_root("project", Some(&session)).unwrap();
        std::fs::write(root.join("artifact.txt"), "changed artifact").unwrap();
        assert!(!inspect(&store, &waiting).unwrap().unwrap().ticket_artifact_bound);
        bind_finished(&store, &ticket.id, &assignment, &session).unwrap();
        assert!(!inspect(&store, &waiting).unwrap().unwrap().ticket_artifact_bound);
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
        // Reopening the app must not rebind a finished assignment to the
        // changed checkout. Simulate an actual v73 text-only target as well.
        let path = store.path.clone();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert!(!inspect(&store, &waiting).unwrap().unwrap().ticket_artifact_bound);
        store.db.execute_batch(
            "ALTER TABLE sa_council_targets DROP COLUMN workspace_sha256; PRAGMA user_version=73;"
        ).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        let legacy: Option<String> = store.db.query_row(
            "SELECT workspace_sha256 FROM sa_council_targets WHERE ticket_id=?1",
            [&ticket.id], |row| row.get(0),
        ).unwrap();
        assert!(legacy.is_none());
        assert!(!inspect(&store, &waiting).unwrap().unwrap().ticket_artifact_bound);
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
    }

    #[test]
    fn unavailable_checkout_cannot_remove_the_durable_council_requirement() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Missing checkout".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute("UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id]).unwrap();
        let (ticket, launched) = superagent::admit(&mut store, &cfg.id,
            "Review checkout", "missing-checkout", false).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        let root = store.workspace_root("project", Some(&session)).unwrap();
        // Directly test the bounded observation. Do not delete the root
        // before native settlement, which may independently reject it.
        std::fs::remove_dir_all(&root).unwrap();
        assert!(workspace_fingerprint(&store, &session).is_err());
        std::fs::create_dir(&root).unwrap();
        assert!(superagent::on_run_finished(&store, &session, true, "Evidence").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert!(inspect(&store, &waiting).unwrap().unwrap().ticket_artifact_bound);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!inspect(&store, &waiting).unwrap().unwrap().ticket_artifact_bound);
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
    }

    #[test]
    fn finished_assignment_cannot_rebind_its_frozen_review_to_another_cycle() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Immutable native review target".into(),
            coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit(
            &mut store, &cfg.id, "Review original artifact", "immutable-review", false,
        ).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        assert!(superagent::on_run_finished(&store, &session, true, "Original artifact").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        let original = inspect(&store, &waiting).unwrap().unwrap();
        let assignment = original.frozen_assignment_id.unwrap();
        let pinned = || store.db.query_row(
            "SELECT council_since,council_generation,council_config_sha256,bound_at
             FROM sa_council_targets WHERE ticket_id=?1",
            [&waiting.id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?, r.get::<_, i64>(3)?)),
        ).unwrap();
        let initial = pinned();
        // Native cycle reconfiguration is not new Worker evidence.
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilSince',json_extract(content,'$.councilSince')+1,
              '$.generation',json_extract(content,'$.generation')+1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        bind_finished(&store, &waiting.id, &assignment, &session).unwrap();
        assert_eq!(pinned(), initial);
        assert!(!inspect(&store, &waiting).unwrap().unwrap().ticket_artifact_bound);
        // Even a new Ticket revision cannot reuse an old finished Assignment.
        store.db.execute("UPDATE sa_tickets SET revision=revision+1 WHERE id=?1",
            [&waiting.id]).unwrap();
        bind_finished(&store, &waiting.id, &assignment, &session).unwrap();
        assert_eq!(pinned(), initial);
        let revised = superagent::get_ticket(&store, &waiting.id).unwrap();
        assert_eq!(revised.state, "waiting_review");
        assert!(superagent::accept(&store, &revised.id, revised.revision).is_err());
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='council_target_bound'",
            [&waiting.id], |r| r.get::<_, i64>(0),
        ).unwrap(), 1);
    }

    #[test]
    fn council_target_never_leaks_across_distinct_tickets_or_remapped_threads() {
        let mut store=fixture();
        let (first,session)=settled(&mut store,"other");
        // No native Council during the first task: there is nothing to bind.
        assert!(inspect(&store,&first).unwrap().is_none());
        attach_native_council(&store,&session);
        // A post-settlement team cannot retroactively approve old evidence.
        assert!(inspect(&store,&first).unwrap().is_some());
        assert!(!inspect(&store,&first).unwrap().unwrap().ticket_artifact_bound);
        let (second,other_session)=settled(&mut store,"second");
        attach_native_council(&store,&other_session);
        assert!(!inspect(&store,&second).unwrap().unwrap().ticket_artifact_bound);
        store.db.execute(
            "UPDATE bot_threads SET external_id='foreign-ticket' WHERE session_id=?1",
            [&session],
        ).unwrap();
        assert!(inspect(&store,&first).unwrap().is_none());
    }

    #[test]
    fn council_required_manual_accept_denies_unbound_and_forged_pass_without_changing_ticket() {
        let mut store = fixture();
        let (ticket, session) = settled(&mut store, "required-no-gate");
        attach_native_council(&store, &session);
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        let denied = superagent::accept(&store, &ticket.id, ticket.revision).unwrap_err();
        assert!(denied.contains("Native Council review is required"));
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state, "waiting_approval");

        // A status that merely claims pass must never authorize terminal
        // acceptance, even when there is no frozen Ticket artifact.
        store.db.execute(
            "UPDATE architect_teams SET content=json_set(content,
              '$.councilStatus.state','passed','$.councilStatus.round',1)
             WHERE session_id=?1", [&session],
        ).unwrap();
        assert!(superagent::accept(&store, &ticket.id, ticket.revision).is_err());
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1
             AND kind='human_accepted'", [&ticket.id], |r| r.get::<_, i64>(0),
        ).unwrap(), 0);
    }

    #[test]
    fn council_pending_evidence_can_be_rejected_without_grant_or_finalization() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Council correction".into(), coordinator_bot_id: "router".into(),
            worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute("UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id]).unwrap();
        let (ticket, launched) = superagent::admit(
            &mut store, &cfg.id, "Review artifact", "council-correction", false,
        ).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        assert!(superagent::on_run_finished(&store, &session, true, "Artifact A").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(waiting.state, "waiting_review");
        assert!(superagent::reject(&store, &ticket.id, waiting.revision - 1, "Correct it").is_err());
        assert!(superagent::reject(&store, &ticket.id, waiting.revision, " ").is_err());
        assert!(superagent::reject_with_continuation(
            &store, &ticket.id, waiting.revision, "Correct it", true,
        ).is_err());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().revision, waiting.revision);
        let result = superagent::headless_reject_ticket(
            &store.path, &ticket.id, waiting.revision, "Correct it",
        ).unwrap();
        let receipt: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(receipt["state"], "blocked");
        let blocked = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(blocked.revision, waiting.revision + 1);
        assert_eq!(blocked.evidence, waiting.evidence);
        assert!(superagent::reject(&store, &ticket.id, waiting.revision, "Replay").is_err());
        assert!(!superagent::on_run_finished(&store, &session, true, "Late success").unwrap());
        assert!(superagent::accept(&store, &ticket.id, blocked.revision).is_err());
        let reopened = Store::open(&store.path).unwrap();
        let detail: String = reopened.db.query_row(
            "SELECT detail FROM sa_audit WHERE ticket_id=?1 AND kind='council_evidence_rejected'",
            [&ticket.id], |row| row.get(0),
        ).unwrap();
        let detail: serde_json::Value = serde_json::from_str(&detail).unwrap();
        assert_eq!(detail["actor"], "local-user");
        assert_eq!(detail["rejectedRevision"], waiting.revision);
        assert_eq!(detail["reason"], "Correct it");
        assert_eq!(detail["artifactSha256"], sha256(b"Artifact A"));
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='human_accepted'",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
        // The durable decision keeps review required even if an old advisory
        // target is lost; it cannot authorize a manual approval on a new session.
        reopened.db.execute("DELETE FROM sa_council_targets WHERE ticket_id=?1", [&ticket.id]).unwrap();
        assert!(requires_task_review(&reopened, &ticket.id, "future-session").unwrap());
    }

    #[test]
    fn frozen_council_target_never_becomes_council_off_when_team_disappears() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Frozen review must remain required".into(),
            coordinator_bot_id: "router".into(), worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1
             WHERE id=?1", [&cfg.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit(
            &mut store, &cfg.id, "Review actual artifact", "frozen-review", false,
        ).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        assert!(superagent::on_run_finished(
            &store, &session, true, "Worker artifact",
        ).unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        // Removing the native team must not downgrade the task to legacy
        // Council-Off approval while the original frozen target remains.
        store.db.execute(
            "DELETE FROM architect_teams WHERE session_id=?1", [&session],
        ).unwrap();
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state,
            "waiting_review");
        assert_eq!(superagent::ticket_snapshot(&store, &ticket.id, 10).unwrap().finalization_gate,
            "council_required");
        let (stopped, _) = superagent::stop(&store, &ticket.id).unwrap();
        assert_eq!(stopped.state, "stopped");
        assert!(!superagent::on_run_finished(&store, &session, true, "Late result").unwrap());
    }

    #[test]
    fn settled_review_requirement_survives_missing_cycle_and_removed_native_team() {
        let mut store = fixture();
        let cfg = superagent::create_configuration(&store, NewOrchestration {
            name: "Unbound review obligation".into(),
            coordinator_bot_id: "router".into(), worker_bot_id: "worker".into(),
        }).unwrap();
        store.db.execute(
            "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
            [&cfg.id],
        ).unwrap();
        let (ticket, launched) = superagent::admit(
            &mut store, &cfg.id, "Review exact artifact", "unbound-review-obligation", false,
        ).unwrap();
        assert!(launched);
        let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
        attach_native_council(&store, &session);
        // A saved Council configuration can exist before its first native
        // cycle starts. Settlement requires review, but cannot bind a cycle.
        store.db.execute(
            "UPDATE architect_teams SET content=json_remove(content,'$.councilSince') WHERE session_id=?1",
            [&session],
        ).unwrap();
        assert_eq!(architect::load(&store, &session).unwrap().unwrap().council_since, 0);
        assert!(superagent::on_run_finished(&store, &session, true, "Artifact").unwrap());
        let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
        assert_eq!(waiting.state, "waiting_review");
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_council_targets WHERE ticket_id=?1",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='turn_settled' AND detail='waiting_review'",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
        store.db.execute("DELETE FROM architect_teams WHERE session_id=?1", [&session]).unwrap();
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
        let reopened = Store::open(&store.path).unwrap();
        assert!(requires_task_review(&reopened, &ticket.id, &session).unwrap());
        assert!(superagent::reject(&reopened, &ticket.id, waiting.revision - 1, "Correct artifact").is_err());
        superagent::reject(&reopened, &ticket.id, waiting.revision, "Correct artifact").unwrap();
        let blocked = superagent::get_ticket(&reopened, &ticket.id).unwrap();
        assert_eq!(blocked.state, "blocked");
        assert_eq!(blocked.revision, waiting.revision + 1);
        assert_eq!(blocked.evidence, waiting.evidence);
        assert!(requires_task_review(&reopened, &ticket.id, "future-session").unwrap());
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='human_accepted'",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
        assert_eq!(reopened.db.query_row(
            "SELECT COUNT(*) FROM sa_assignments WHERE ticket_id=?1",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 1);
    }

    #[test]
    fn admitted_reviewer_policy_cannot_fall_back_to_council_off_without_native_team() {
        let mut store = fixture();
        let (ticket, session) = settled(&mut store, "pinned-reviewer-policy");
        // Exercise a persisted review-required policy independently of native
        // reviewer launch, which the manual runner does not yet support.
        // A removed reviewer must not erase the original review requirement.
        let raw: String = store.db.query_row(
            "SELECT profiles_json FROM sa_ticket_profiles WHERE ticket_id=?1",
            [&ticket.id], |row| row.get(0),
        ).unwrap();
        let mut members: Vec<superagent::roster::AdmittedMemberProfile> =
            serde_json::from_str(&raw).unwrap();
        let mut reviewer = members.iter().find(|member| member.role == "worker")
            .unwrap().clone();
        reviewer.role = "reviewer".into();
        reviewer.position = 0;
        reviewer.bot_id = "retired-reviewer".into();
        members.push(reviewer);
        store.db.execute(
            "UPDATE sa_ticket_profiles SET profiles_json=?2 WHERE ticket_id=?1",
            params![&ticket.id, serde_json::to_string(&members).unwrap()],
        ).unwrap();
        assert!(architect::load(&store, &session).unwrap().is_none());
        assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
        let snapshot = superagent::ticket_snapshot(&store, &ticket.id, 1).unwrap();
        assert_eq!(snapshot.finalization_gate, "council_required");
        assert!(snapshot.council.is_none());
        let denied = superagent::accept(&store, &ticket.id, ticket.revision).unwrap_err();
        assert!(denied.contains("Native Council review is required"));
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state,
            "waiting_approval");
        assert_eq!(store.db.query_row(
            "SELECT COUNT(*) FROM sa_audit WHERE ticket_id=?1 AND kind='human_accepted'",
            [&ticket.id], |row| row.get::<_, i64>(0),
        ).unwrap(), 0);
    }

    #[test]
    fn configured_reviewers_cannot_be_replaced_by_an_unrelated_native_roster() {
        for (key, native_reviewers, matching) in [
            ("automatic", vec![], false),
            ("substituted", vec!["reviewer-a", "other-reviewer"], false),
            ("duplicate", vec!["reviewer-a", "reviewer-a"], false),
            ("profile-drift", vec!["reviewer-b", "reviewer-a"], false),
            ("matching", vec!["reviewer-b", "reviewer-a"], true),
        ] {
            let mut store = fixture();
            let cfg = superagent::create_configuration(&store, NewOrchestration {
                name: format!("Reviewer identity {key}"),
                coordinator_bot_id: "router".into(),
                worker_bot_id: "worker".into(),
            }).unwrap();
            store.db.execute(
                "UPDATE sa_orchestrations SET enabled=1,policy_revision=policy_revision+1 WHERE id=?1",
                [&cfg.id],
            ).unwrap();
            let (ticket, launched) = superagent::admit(
                &mut store, &cfg.id, "Review exact evidence", key, false,
            ).unwrap();
            assert!(launched);
            let session = superagent::assignment_session(&store, &ticket.id).unwrap().unwrap();
            let raw: String = store.db.query_row(
                "SELECT profiles_json FROM sa_ticket_profiles WHERE ticket_id=?1",
                [&ticket.id], |row| row.get(0),
            ).unwrap();
            let mut members: Vec<superagent::roster::AdmittedMemberProfile> =
                serde_json::from_str(&raw).unwrap();
            let worker = members.iter().find(|member| member.role == "worker").unwrap().clone();
            for (position, id) in ["reviewer-a", "reviewer-b"].into_iter().enumerate() {
                store.db.execute(
                    "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                     VALUES(?1,?1,'project','codex','default','plan',?2,?2)",
                    params![id, storage::now()],
                ).unwrap();
                let bot = bots::get(&store, id).unwrap();
                let mut reviewer = worker.clone();
                reviewer.role = "reviewer".into();
                reviewer.position = position;
                reviewer.bot_id = id.into();
                reviewer.worker_skill_prompt = None;
                reviewer.prompt_identity_sha256 = Some(superagent::roster::prompt_identity(&bot));
                reviewer.brief_name_sha256 = Some(superagent::roster::brief_name_identity(&bot));
                members.push(reviewer);
            }
            store.db.execute(
                "UPDATE sa_ticket_profiles SET profiles_json=?2 WHERE ticket_id=?1",
                params![&ticket.id, serde_json::to_string(&members).unwrap()],
            ).unwrap();
            attach_native_council(&store, &session);
            store.db.execute(
                "UPDATE architect_teams SET content=json_set(content,
                  '$.config.council.reviewerBotIds',json(?2)) WHERE session_id=?1",
                params![&session, serde_json::to_string(&native_reviewers).unwrap()],
            ).unwrap();
            if key == "profile-drift" {
                store.db.execute("UPDATE bots SET model='changed' WHERE id='reviewer-a'", []).unwrap();
            }
            assert!(superagent::on_run_finished(&store, &session, true, "Exact artifact").unwrap());
            let waiting = superagent::get_ticket(&store, &ticket.id).unwrap();
            assert_eq!(waiting.state, "waiting_review");
            assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
            let observed = inspect(&store, &waiting).unwrap();
            assert_eq!(observed.as_ref().is_some_and(|value| value.ticket_artifact_bound), matching);
            assert_eq!(store.db.query_row(
                "SELECT COUNT(*) FROM sa_council_targets WHERE ticket_id=?1",
                [&ticket.id], |row| row.get::<_, i64>(0),
            ).unwrap(), if matching { 1 } else { 0 });
            assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
            if matching {
                // An identical reviewer ID is not proof of the admitted profile.
                // Changing its model or pausing it must invalidate the current
                // observation without erasing the frozen review requirement.
                store.db.execute("UPDATE bots SET model='changed' WHERE id='reviewer-a'", []).unwrap();
                assert!(inspect(&store, &waiting).unwrap().is_none());
                assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
                assert!(superagent::accept(&store, &ticket.id, waiting.revision).is_err());
                store.db.execute("UPDATE bots SET model='default',paused=1 WHERE id='reviewer-a'", []).unwrap();
                assert!(inspect(&store, &waiting).unwrap().is_none());
                store.db.execute("UPDATE bots SET paused=0 WHERE id='reviewer-a'", []).unwrap();
                assert!(inspect(&store, &waiting).unwrap().unwrap().ticket_artifact_bound);
                assert_eq!(store.db.query_row(
                    "SELECT COUNT(*) FROM sa_council_targets WHERE ticket_id=?1",
                    [&ticket.id], |row| row.get::<_, i64>(0),
                ).unwrap(), 1);
                // Changing the native roster after binding must invalidate
                // even the advisory observation without removing the review gate.
                store.db.execute(
                    "UPDATE architect_teams SET content=json_set(content,
                      '$.config.council.reviewerBotIds',json('[\"reviewer-a\",\"other-reviewer\"]'))
                      WHERE session_id=?1", [&session],
                ).unwrap();
                assert!(inspect(&store, &waiting).unwrap().is_none());
                assert!(requires_task_review(&store, &ticket.id, &session).unwrap());
            } else {
                assert!(observed.is_none());
            }
        }
    }

    #[test]
    fn invalid_admitted_review_policy_cannot_authorize_manual_completion() {
        let mut store = fixture();
        let (ticket, _) = settled(&mut store, "invalid-review-policy");
        store.db.execute(
            "UPDATE sa_ticket_profiles SET profiles_json='[]' WHERE ticket_id=?1",
            [&ticket.id],
        ).unwrap();
        assert!(superagent::accept(&store, &ticket.id, ticket.revision).is_err());
        assert_eq!(superagent::get_ticket(&store, &ticket.id).unwrap().state,
            "waiting_approval");
    }

    #[test]
    fn council_off_manual_ticket_has_no_implicit_reviewer_or_gate() {
        let mut store=fixture();
        let (ticket,_) = settled(&mut store,"off");
        assert_eq!(ticket.state,"waiting_approval");
        assert!(inspect(&store,&ticket).unwrap().is_none());
        let snapshot=superagent::ticket_snapshot(&store,&ticket.id,10).unwrap();
        assert!(snapshot.council.is_none());
        // Existing manual Council-Off acceptance is unaffected.
        let accepted=superagent::accept(&store,&ticket.id,ticket.revision).unwrap();
        assert_eq!(accepted.state,"completed");
    }

    #[test]
    fn forged_or_unbound_council_status_cannot_become_ticket_approval() {
        let mut store=fixture();
        let (ticket,session)=settled(&mut store,"advisory");
        // A persisted Architect team is native input, but a cached "passed"
        // label without seats, frozen evidence or a ticket-artifact binding
        // must not acquire SuperAgent completion authority.
        let snapshot=json!({
            "sessionId":session,
            "config":{
                "workers":[],"maxParallel":1,"maxRounds":2,"maxAssignments":2,
                "workspace":"/tmp/disposable-council-bridge","summaryLimit":3000,
                "council":{"target":9.0,"maxRounds":2,"reviewers":1}
            },
            "status":"ready","round":1,"revision":1,"workers":[],
            "error":null,"summary":null,"updatedAt":storage::now(),
            "councilStatus":{
                "state":"passed","round":1,"lowest":9.5,
                "target":9.0,"stale":false
            }
        });
        store.db.execute(
            "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)",
            params![&session,snapshot.to_string()],
        ).unwrap();
        let observation=inspect(&store,&ticket).unwrap().unwrap();
        assert_eq!(observation.native_status,"unverified");
        assert!(!observation.native_pass_verified);
        assert!(!observation.ticket_artifact_bound);
        assert_eq!(superagent::get_ticket(&store,&ticket.id).unwrap().state,"waiting_approval");
        // Detaching the original worker thread removes even advisory status.
        store.db.execute(
            "UPDATE bot_threads SET external_id='another-ticket' WHERE session_id=?1",
            [&session],
        ).unwrap();
        assert!(inspect(&store,&ticket).unwrap().is_none());
    }
}
