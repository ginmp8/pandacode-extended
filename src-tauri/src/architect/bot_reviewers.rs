//! Resolve existing persistent bots as immutable Council reviewer identities.
//! Never modify bot profiles, ordinary conversations, memories or permissions.
use super::{council::CouncilConfig, TeamSnapshot, WorkerProfile, HARNESSES};
use crate::{bots, model_health, model_routing, providers, storage::Store, Result};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// A direct bot conversation, assigned task or durable Channel delivery
/// establishes executor identity. Sharing a project alone does not.
/// A delivery remains an executor binding even without a thread or Council opt-in.
pub(super) fn executors(store: &Store, session_id: &str) -> Result<HashSet<String>> {
    let mut stmt = store.db.prepare(
        "SELECT bot_id FROM bot_threads WHERE session_id=?1
         UNION SELECT bot_id FROM bot_tasks WHERE session_id=?1
         UNION SELECT bot_id FROM bot_shared_channel_deliveries WHERE session_id=?1",
    ).map_err(|e| e.to_string())?;
    let ids = stmt.query_map([session_id], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    ids.collect::<rusqlite::Result<HashSet<_>>>().map_err(|e| e.to_string())
}

pub(super) fn require_independent_reviewer(store: &Store, session_id: &str, bot_id: &str) -> Result<()> {
    if executors(store, session_id)?.contains(bot_id) {
        return Err("reviewer_unavailable: a bot cannot review its own task.".into());
    }
    Ok(())
}

fn valid_bot(bot: &bots::Bot, executors: &HashSet<String>, check_executable: bool) -> Result<()> {
    if executors.contains(&bot.id) {
        return Err("reviewer_unavailable: a bot cannot review its own task.".into());
    }
    if bot.paused {
        return Err(format!("reviewer_unavailable: selected bot {:?} is paused.", bot.name));
    }
    if !HARNESSES.contains(&bot.provider.as_str())
        || bot.model.is_empty()
        || !model_routing::allowed(&bot.provider, &bot.model)
        || !model_health::is_healthy(&bot.provider, &bot.model)
        || (check_executable && providers::executable(&bot.provider).is_none())
    {
        return Err(format!("reviewer_unavailable: selected bot {:?} has no compatible available harness/model.", bot.name));
    }
    providers::validate_reasoning_effort(&bot.provider, (!bot.reasoning_effort.is_empty()).then_some(bot.reasoning_effort.as_str()))
        .map_err(|reason| format!("reviewer_unavailable: {reason}"))?;
    Ok(())
}

fn require_frozen_bot_identity(
    bot: &bots::Bot, context: &super::reviewer_security::ReviewerBotContext,
) -> Result<()> {
    if context.bot_created_at.is_some_and(|created_at| created_at != bot.created_at) {
        return Err("reviewer_unavailable: selected reviewer bot identity was replaced.".into());
    }
    Ok(())
}

/// Revalidate a persisted reviewer after restart/resume without reading mutable
/// persona or skill assignments into the in-flight seat. Deleting or pausing the
/// selected bot revokes further work; editing the bot leaves frozen inputs intact.
pub(super) fn validate_frozen_seat(
    store: &Store, binding: &super::reviewer_security::ReviewerBinding, check_executable: bool,
) -> Result<()> {
    let Some(bot_id) = binding.reviewer_bot_id.as_deref() else { return Ok(()) };
    let (session_id, _) = binding.council_cycle_id.rsplit_once(':')
        .ok_or("reviewer_session_mismatch: invalid native Council cycle.")?;
    require_independent_reviewer(store, session_id, bot_id)?;
    let current = bots::get(store, bot_id)
        .map_err(|_| format!("reviewer_unavailable: selected bot {bot_id} was removed."))?;
    if current.paused {
        return Err("reviewer_unavailable: selected reviewer bot is paused.".into());
    }
    if let Some(context) = &binding.snapshot.bot_context {
        require_frozen_bot_identity(&current, context)?;
    }
    let provider = &binding.snapshot.provider;
    let model = &binding.snapshot.model;
    if !HARNESSES.contains(&provider.as_str())
        || model.is_empty()
        || (check_executable && (!model_routing::allowed(provider, model)
            || !model_health::is_healthy(provider, model)
            || providers::executable(provider).is_none()))
    {
        return Err("reviewer_unavailable: frozen reviewer harness/model is no longer available.".into());
    }
    Ok(())
}

/// Return the same server-side eligibility rules used for actual dispatch, including
/// executable installation and model health. A UI can never authorize a bot itself.
pub(super) fn options(store: &Store, session_id: &str) -> Result<Vec<serde_json::Value>> {
    let executors = executors(store, session_id)?;
    let mut result = Vec::new();
    for bot in bots::list(store)? {
        let reason = valid_bot(&bot, &executors, true).err()
            .map(|e| e.trim_start_matches("reviewer_unavailable: ").to_string());
        result.push(serde_json::json!({
            "id": bot.id, "name": bot.name, "role": bot.role,
            "provider": bot.provider, "model": bot.model, "paused": bot.paused,
            "skills": bot.skills,
            "available": reason.is_none(), "reason": reason
        }));
    }
    Ok(result)
}

/// S2 admits only host actions whose scope is provable at the native boundary.
/// A requested action cannot self-authorize a tool or inherit an external MCP server.
pub(super) fn review_policy(
    bot: &bots::Bot,
    permissions: &super::reviewer_security::ReviewerPermissionSelection,
) -> Result<super::reviewer_security::ReviewerToolPolicy> {
    use super::reviewer_security::{ReviewerCapabilityGrant, ReviewerPhase, ReviewerToolPolicy};
    // The bot's normal native host catalog is the configured capability source,
    // never the untrusted request. ZCode has no host-tool bridge.
    if bot.provider == "zcode"
        || !crate::agent_tools::catalog().iter().any(|tool| {
            tool["name"] == "pandacode_open_file"
                && tool["inputSchema"]["properties"]["path"]["type"] == "string"
        })
    {
        return Err("policy_unsupported: this bot has no enforceable host-tool bridge.".into());
    }
    let mut configured: Vec<ReviewerCapabilityGrant> = Vec::new();
    for grant in &permissions.grants {
        // Opening one exact project-relative file in the app inspector cannot mutate
        // the reviewed checkout, bot state or external account. Other native tool
        // actions need a verified bot capability map and must fail closed here.
        let valid_path = !grant.resource.starts_with('/')
            && !grant.resource.starts_with('\\')
            && !grant.resource.contains(':')
            && !grant.resource.split(&['/', '\\'][..]).any(|part| part == ".." || part.is_empty());
        if grant.tool != "pandacode_open_file" || grant.action != "call"
            || grant.action_argument.is_some() || grant.resource_argument != "path" || !valid_path
        {
            return Err("policy_unsupported: no configured, enforceable scoped reviewer host action matches that grant.".into());
        }
        configured.push(grant.clone());
    }
    // No ambient tool grants: the configured host manifest and exact S1 wrapper
    // intersect with the user's explicit task authorization on every invocation.
    ReviewerToolPolicy::from_user_grants(
        ReviewerPhase::Review, &permissions.authorization_id, &configured, &permissions.grants,
    )
}

/// Called on a user setting change and again before dispatch, not by model output.
pub(super) fn validate_roster(store: &Store, session_id: &str, council: &CouncilConfig) -> Result<()> {
    council.validate()?;
    if council.reviewer_bot_ids.is_empty() && council.nested_bot_reviewers.is_empty() { return Ok(()); }
    let executors = executors(store, session_id)?;
    let project_id = store.session(session_id)?.project_id;
    let mut used = HashSet::new();
    let mut available_skills = HashSet::new();
    for id in council.reviewer_bot_ids.iter().chain(council.nested_bot_reviewers.iter().map(|child| &child.bot_id)) {
        if !used.insert(id) {
            return Err("reviewer_unavailable: repeated reviewer bot ID.".into());
        }
        let bot = bots::get(store, id).map_err(|_| format!("reviewer_unavailable: selected bot {id} was removed."))?;
        // Child reviewers may only coordinate a task in their own project.
        // Reject before Council is configured, not after creating child sessions.
        if council.nested_bot_reviewers.iter().any(|child| &child.bot_id == id)
            && bot.project_id != project_id
        {
            return Err("child_council_denied: selected nested bot belongs to another project.".into());
        }
        valid_bot(&bot, &executors, true)?;
        if council.nested_bot_reviewers.iter().any(|child| &child.bot_id == id) {
            if bot.provider == "zcode" {
                return Err("child_council_unavailable: the selected bot harness cannot host a native child Architect.".into());
            }
        } else {
            available_skills.extend(bot.skills.iter().cloned());
            if let Some(permissions) = &council.review_permissions {
                review_policy(&bot, permissions)?;
            }
        }
    }
    if council.optional_skill_ids.iter().any(|id| !available_skills.contains(id)) {
        return Err("reviewer_skill_unavailable: optional skill must be assigned to at least one selected reviewer bot.".into());
    }
    if council.required_check_skill_ids.iter().any(|id| !available_skills.contains(id)) {
        return Err("reviewer_skill_unavailable: native check must name an assigned reviewer bot skill.".into());
    }
    Ok(())
}

/// A previously scored bot reserves its identity; an abandoned unscored or
/// historical-cycle seat does not. This must be identical for retries and new rounds.
pub(super) fn occupied_bot_ids<'a>(team: &'a TeamSnapshot, round: usize, replaces: Option<&str>) -> HashSet<&'a str> {
    team.workers.iter()
        .filter(|w| w.created_at >= team.council_since)
        .filter(|w| w.council.as_ref().is_some_and(|s| s.round == round))
        .filter(|w| !w.abandoned || w.council.as_ref().is_some_and(|s| s.score.is_some()))
        .filter(|w| Some(w.id.as_str()) != replaces)
        .filter_map(|w| w.reviewer_binding.as_ref()?.reviewer_bot_id.as_deref())
        .collect()
}

/// All selected profiles are captured together, before the first seat is issued. Store this in a
/// native-only request record, separate from mutable worker snapshots and bot profiles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct SelectedReviewer {
    pub id: String,
    pub roster_bot_ids: Vec<String>,
    pub profile: WorkerProfile,
    pub context: super::reviewer_security::ReviewerBotContext,
    pub tool_policy: super::reviewer_security::ReviewerToolPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<crate::skills::reviewer::ReviewerSkills>,
}

fn round_reviewers(store: &Store, team: &TeamSnapshot, round: usize, check_executable: bool, library: Option<&crate::skills::Library>) -> Result<Vec<SelectedReviewer>> {
    let config = team.config.council.as_ref().ok_or("Council is off.")?;
    config.validate()?;
    let key = format!("native-reviewer-round:{}:{round}", team.council_since);
    // An occupied round slot is not a missing snapshot, even if another
    // request kind or worker owns it. Reject before freezing any new inputs.
    let saved: Option<Option<String>> = store.db.query_row(
        "SELECT CASE WHEN kind='reviewer_round' AND worker_id='' THEN content ELSE NULL END FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
        rusqlite::params![team.session_id, key], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let saved = match saved {
        Some(None) => return Err("reviewer_session_mismatch: frozen reviewer round has invalid native ownership.".into()),
        Some(Some(content)) => Some(content),
        None => None,
    };
    if let Some(raw) = saved {
        let frozen: Vec<SelectedReviewer> = serde_json::from_str(&raw)
            .map_err(|_| "reviewer_session_mismatch: invalid frozen reviewer round.".to_string())?;
        // A persisted round is evidence of the originally selected direct seats, not
        // authority to admit a bot outside the current task's selected roster.
        if !frozen.iter().map(|r| r.id.as_str()).eq(config.reviewer_bot_ids.iter().map(String::as_str))
            || frozen.iter().any(|r| r.roster_bot_ids != config.reviewer_bot_ids)
        {
            return Err("reviewer_session_mismatch: frozen reviewer roster differs from the selected round.".into());
        }
        // New composed/strategic rounds always freeze the persistent bot's
        // creation identity. A missing pin is not a legacy compatibility
        // grant: otherwise a recreated bot could inherit a prior persona.
        if config.requires_bounded_report()
            && frozen.iter().any(|r| r.context.bot_created_at.is_none())
        {
            return Err("reviewer_session_mismatch: missing frozen reviewer creation identity; start a new round.".into());
        }
        if check_executable && frozen.iter().any(|r| !r.context.skill_ids.is_empty() && r.skills.is_none()) {
            return Err("reviewer_skill_unavailable: legacy round has assigned skills without immutable pins; start a new round.".into());
        }
        for reviewer in &frozen {
            if let Some(skills) = &reviewer.skills {
                if config.requires_bounded_report() {
                    let scope = format!("{}:{}:{round}:{}", team.session_id, team.council_since, reviewer.id);
                    skills.verify_round_scope(&scope, library)?;
                } else {
                    skills.verify()?;
                }
            }
        }
        return Ok(frozen);
    }
    // Older S2 rounds only pinned profiles as seats were issued. Re-reading the remaining bots
    // would invent a snapshot; require explicit recovery instead.
    if team.workers.iter().any(|w| w.created_at >= team.council_since && w.council.as_ref().is_some_and(|s| s.round == round)) {
        return Err("reviewer_session_mismatch: this legacy round has no frozen roster. Stop its reviewers and change the selected roster to start a new round.".into());
    }
    let executors = executors(store, &team.session_id)?;
    let mut reviewers = Vec::new();
    for id in &config.reviewer_bot_ids {
        let bot = bots::get(store, id).map_err(|_| format!("reviewer_unavailable: selected bot {id} was removed."))?;
        valid_bot(&bot, &executors, check_executable)?;
        let tool_policy = config.review_permissions.as_ref().map(|permissions| review_policy(&bot, permissions)).transpose()?.unwrap_or(super::reviewer_security::ReviewerToolPolicy::NativeReadOnly);
        let skills = if bot.skills.is_empty() { None } else if let Some(library) = library {
            let optional = config.optional_skill_ids.iter()
                .filter(|id| bot.skills.contains(id))
                .cloned().collect::<Vec<_>>();
            let checks = config.required_check_skill_ids.iter()
                .filter(|id| bot.skills.contains(id))
                .cloned().collect::<Vec<_>>();
            let scope = format!("{}:{}:{round}:{}", team.session_id, team.council_since, bot.id);
            Some(crate::skills::reviewer::freeze_for_round(
                library, &bot.skills, &bot.provider, &optional, &checks, &scope,
            )?)
        } else if check_executable {
            return Err("reviewer_skill_unavailable: central Skills Library could not be opened.".into());
        } else { None };
        reviewers.push(SelectedReviewer {
            id: id.clone(), roster_bot_ids: config.reviewer_bot_ids.clone(), profile: profile(&bot),
            context: super::reviewer_security::ReviewerBotContext::from_bot(&bot), tool_policy, skills,
        });
    }
    super::record_request(store, &team.session_id, &key, "reviewer_round", &serde_json::to_string(&reviewers).map_err(|e| e.to_string())?, "")?;
    Ok(reviewers)
}

/// Freeze all selected bot inputs before the first mixed-source reviewer starts.
pub(super) fn freeze_mixed_roster(
    store: &Store, team: &TeamSnapshot, round: usize, library: Option<&crate::skills::Library>,
) -> Result<()> {
    if team.config.council.as_ref().is_some_and(|config|
        config.automatic_reviewers > 0 && !config.reviewer_bot_ids.is_empty())
    {
        round_reviewers(store, team, round, true, library)?;
    }
    Ok(())
}

/// Resolve a frozen selected reviewer. Live deletion, pause, executor identity and frozen-model
/// availability are still checked, without substituting a newly edited profile or another bot.
pub(super) fn seat_bot(store: &Store, team: &TeamSnapshot, round: usize, replaces: Option<&str>, library: Option<&crate::skills::Library>) -> Result<Option<SelectedReviewer>> {
    seat_bot_with_skills(store, team, round, replaces, true, library)
}
#[cfg(test)]
pub(super) fn seat_bot_inner(store: &Store, team: &TeamSnapshot, round: usize, replaces: Option<&str>, check_executable: bool) -> Result<Option<SelectedReviewer>> {
    seat_bot_with_skills(store, team, round, replaces, check_executable, None)
}
#[cfg(test)]
pub(super) fn seat_bot_inner_with_skills(store: &Store, team: &TeamSnapshot, round: usize, replaces: Option<&str>, library: &crate::skills::Library) -> Result<Option<SelectedReviewer>> {
    seat_bot_with_skills(store, team, round, replaces, false, Some(library))
}
fn seat_bot_with_skills(store: &Store, team: &TeamSnapshot, round: usize, replaces: Option<&str>, check_executable: bool, library: Option<&crate::skills::Library>) -> Result<Option<SelectedReviewer>> {
    let Some(config) = team.config.council.as_ref() else { return Ok(None) };
    if config.reviewer_bot_ids.is_empty() { return Ok(None); }
    crate::bots::shared_channels::validate_delivery_council(store, &team.session_id, config)?;
    let reviewers = round_reviewers(store, team, round, check_executable, library)?;
    let old = replaces.and_then(|id| team.workers.iter().find(|w| w.id == id));
    let inherited = old.and_then(|w| w.reviewer_binding.as_ref()).and_then(|b| b.reviewer_bot_id.as_deref());
    if old.is_some() && inherited.is_none() {
        return Err("reviewer_session_mismatch: a selected seat cannot replace a native reviewer.".into());
    }
    let occupied = occupied_bot_ids(team, round, replaces);
    // A new native worker session may challenge reports by *other* selected
    // bots. The per-bot S3 handoff removes its own authenticated phase-one
    // report; the root verdict requires independent cross-challenge coverage.
    let selected = match inherited {
        Some(id) => id,
        None => reviewers.iter().find(|bot| !occupied.contains(bot.id.as_str()))
            .map(|bot| bot.id.as_str())
            .ok_or("All selected reviewer bots already have a seat in this round.")?,
    };
    if occupied.contains(selected) {
        return Err("reviewer_session_mismatch: reviewer identity is duplicated or no longer selected.".into());
    }
    let frozen = reviewers.iter().find(|bot| bot.id == selected)
        .ok_or("reviewer_session_mismatch: replacement bot is absent from the frozen round.")?;
    let mut available = bots::get(store, selected).map_err(|_| format!("reviewer_unavailable: selected bot {selected} was removed."))?;
    require_frozen_bot_identity(&available, &frozen.context)?;
    available.provider = frozen.profile.provider.clone();
    available.model = frozen.profile.model.clone();
    available.reasoning_effort = frozen.context.reasoning_effort.clone();
    valid_bot(&available, &executors(store, &team.session_id)?, check_executable)?;
    if let Some(binding) = old.and_then(|w| w.reviewer_binding.as_ref()) {
        super::reviewer_security::validate_issued_authority(store, &team.session_id, binding)?;
        if binding.round == round && (binding.snapshot.provider != frozen.profile.provider || binding.snapshot.model != frozen.profile.model
            || binding.snapshot.bot_context.as_ref() != Some(&frozen.context)
            || binding.snapshot.tool_policy != frozen.tool_policy || binding.roster_bot_ids != frozen.roster_bot_ids
            || binding.snapshot.skills != frozen.skills)
        {
            return Err("reviewer_session_mismatch: replacement differs from its frozen round.".into());
        }
    }
    Ok(Some(frozen.clone()))
}

fn profile(bot: &bots::Bot) -> WorkerProfile {
    WorkerProfile {
        id: format!("bot-{}", bot.id), name: bot.name.clone(),
        provider: bot.provider.clone(), model: bot.model.clone(),
        reasoning_effort: (!bot.reasoning_effort.is_empty()).then_some(bot.reasoning_effort.clone()),
    }
}

fn selection_changed(team: &TeamSnapshot, next: &Option<CouncilConfig>) -> bool {
    let old = team.config.council.as_ref();
    let next = next.as_ref();
    old.map(|c| &c.reviewer_bot_ids) != next.map(|c| &c.reviewer_bot_ids)
        || old.map(|c| &c.nested_bot_reviewers) != next.map(|c| &c.nested_bot_reviewers)
        || old.map(|c| c.strategy) != next.map(|c| c.strategy)
        || old.map(|c| c.force_escalation) != next.map(|c| c.force_escalation)
        || old.map(|c| c.automatic_reviewers) != next.map(|c| c.automatic_reviewers)
        || ((old.is_some_and(|c| c.automatic_reviewers > 0)
            || next.is_some_and(|c| c.automatic_reviewers > 0))
            && old.map(|c| c.reviewers) != next.map(|c| c.reviewers))
        || old.map(|c| &c.criteria_source) != next.map(|c| &c.criteria_source)
        || old.map(|c| &c.criteria) != next.map(|c| &c.criteria)
        || old.and_then(|c| c.review_permissions.as_ref()) != next.and_then(|c| c.review_permissions.as_ref())
        || old.map(|c| &c.optional_skill_ids) != next.map(|c| &c.optional_skill_ids)
        || old.map(|c| &c.required_check_skill_ids) != next.map(|c| &c.required_check_skill_ids)
}

/// Live rounds must settle first. A user change can explicitly recover a stopped/incomplete
/// round, while fixed native lenses must remain satisfiable by distinct selected bots.
pub(super) fn allow_roster_change(team: &TeamSnapshot, next: &Option<CouncilConfig>) -> Result<()> {
    if !selection_changed(team, next) || next.is_none() { return Ok(()); }
    // A running Architect team may enable Council before its first review cycle.
    // Freeze task-owned nested seats only after the native Council cycle starts.
    if team.council_since > 0 && super::active(&team.status)
        && team.config.council.as_ref().map(|c| &c.nested_bot_reviewers)
            != next.as_ref().map(|c| &c.nested_bot_reviewers)
    {
        return Err("Stop the active Council cycle before changing its task-owned child reviewer roster.".into());
    }
    let criteria_changed = team.config.council.as_ref().is_some_and(|old| {
        next.as_ref().is_some_and(|config| old.criteria_source != config.criteria_source
            || old.criteria != config.criteria)
    });
    if criteria_changed && team.workers.iter().any(|worker| {
        worker.created_at >= team.council_since && worker.council.is_some()
    }) {
        return Err("Council criteria are frozen after a reviewer seat is issued; start a new Council cycle to revise them.".into());
    }
    if let Some(config) = next.as_ref().filter(|c| !c.reviewer_bot_ids.is_empty() || !c.nested_bot_reviewers.is_empty()) {
        let lenses = super::council::fixed_lens_count(team);
        if config.needed() < lenses {
            return Err(format!("This Council cycle fixed {lenses} lenses. Reserve at least {lenses} top-level reviewer seats, or finish this cycle before reducing the roster."));
        }
    }
    if team.workers.iter().any(|w| w.created_at >= team.council_since && w.council.is_some() && super::unsettled(&w.status)) {
        return Err("Finish or stop the current Council round before changing selected reviewer bots.".into());
    }
    Ok(())
}

/// Call only after both selection-change and eligibility validation succeeded.
pub(super) fn recover_roster_change(team: &mut TeamSnapshot, next: &Option<CouncilConfig>) {
    if next.is_some() && selection_changed(team, next) {
        super::council::recover_round(team);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frozen_reviewer_round_rejects_foreign_ownership_without_replacing_it() {
        use super::super::reviewer_security::{ReviewerBotContext, ReviewerToolPolicy};
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let project = store.add_project(&std::env::temp_dir()).unwrap();
        let session = store.create_session(&project.id, "codex", "default", "ask").unwrap();
        let ids = vec!["review-one".to_string(), "review-two".to_string()];
        let mut team = super::super::new_team(session.id.clone(), super::super::TeamConfig {
            auto: false, roster_only: false, name: None, workers: Vec::new(), catalog: Vec::new(),
            max_parallel: 3, max_rounds: 5, max_assignments: 10, workspace: "shared".into(),
            summary_limit: 2000, lead_guidance: None,
            council: Some(CouncilConfig { reviewer_bot_ids: ids.clone(), ..Default::default() }),
        });
        team.council_since = 100;
        let reviewers: Vec<SelectedReviewer> = ids.iter().map(|id| SelectedReviewer {
            id: id.clone(), roster_bot_ids: ids.clone(),
            profile: WorkerProfile {
                id: format!("bot-{id}"), name: id.clone(), provider: "codex".into(),
                model: "gpt-5".into(), reasoning_effort: None,
            },
            context: ReviewerBotContext {
                bot_created_at: Some(1), name: id.clone(), role: "Reviewer".into(),
                instructions: "Inspect".into(), goals: String::new(), soul: String::new(),
                reasoning_effort: String::new(), skill_ids: Vec::new(),
            },
            tool_policy: ReviewerToolPolicy::NativeReadOnly, skills: None,
        }).collect();
        let key = "native-reviewer-round:100:1";
        let raw = serde_json::to_string(&reviewers).unwrap();
        super::super::record_request(&store, &session.id, key, "reviewer_round", &raw, "").unwrap();
        assert_eq!(round_reviewers(&store, &team, 1, false, None).unwrap(), reviewers);

        for (kind, owner) in [("reviewer_round", "foreign-seat"), ("dispatch", ""), ("dispatch", "foreign-seat")] {
            store.db.execute(
                "UPDATE architect_requests SET kind=?3,worker_id=?4 WHERE parent_session_id=?1 AND key=?2",
                rusqlite::params![session.id, key, kind, owner],
            ).unwrap();
            let error = round_reviewers(&store, &team, 1, false, None).unwrap_err();
            assert!(error.contains("invalid native ownership"), "{error}");
            let saved: (String, String, String) = store.db.query_row(
                "SELECT kind,content,worker_id FROM architect_requests WHERE parent_session_id=?1 AND key=?2",
                rusqlite::params![session.id, key], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            ).unwrap();
            assert_eq!(saved, (kind.to_string(), raw.clone(), owner.to_string()));
        }
        store.db.execute(
            "UPDATE architect_requests SET kind='reviewer_round',worker_id='' WHERE parent_session_id=?1 AND key=?2",
            rusqlite::params![session.id, key],
        ).unwrap();
        assert_eq!(round_reviewers(&store, &team, 1, false, None).unwrap(), reviewers);
    }

    #[test]
    fn executor_and_paused_bots_are_never_reviewers() {
        let bot = bots::Bot {
            id: "reviewer-one".into(), name: "Review One".into(), role: "QA".into(),
            instructions: "Inspect".into(), goals: String::new(), soul: String::new(),
            avatar: String::new(), project_id: "project".into(), provider: "codex".into(),
            model: "gpt-5".into(), mode: "full".into(), heartbeat_minutes: 0, next_heartbeat_at: None,
            paused: false, memory_version: 0, notify_channel_id: None, notify_thread: None,
            created_at: 0, updated_at: 0, color: String::new(), reasoning_effort: String::new(),
            backup_models: vec![], fallback_mode: "ask".into(), notify: true, while_working: "queue".into(),
            show_plan: false, skills: vec![], mcp: vec![],
        };
        assert!(valid_bot(&bot, &HashSet::from(["reviewer-one".into()]), false).unwrap_err().contains("own task"));
        assert!(valid_bot(&bots::Bot { paused: true, ..bot.clone() }, &HashSet::new(), false).unwrap_err().contains("paused"));

        let grant = super::super::reviewer_security::ReviewerCapabilityGrant {
            tool: "pandacode_open_file".into(), action: "call".into(),
            action_argument: None, resource_argument: "path".into(), resource: "src/main.ts".into(),
        };
        let user = super::super::reviewer_security::ReviewerPermissionSelection {
            authorization_id: "user-selected-audit-review".into(), grants: vec![grant.clone()],
        };
        assert!(matches!(review_policy(&bot, &user), Ok(super::super::reviewer_security::ReviewerToolPolicy::Scoped(_))));
        let escaped = super::super::reviewer_security::ReviewerPermissionSelection {
            grants: vec![super::super::reviewer_security::ReviewerCapabilityGrant { resource: "../secrets".into(), ..grant.clone() }],
            ..user.clone()
        };
        assert!(review_policy(&bot, &escaped).unwrap_err().contains("policy_unsupported"));
        let unsupported = super::super::reviewer_security::ReviewerPermissionSelection {
            grants: vec![super::super::reviewer_security::ReviewerCapabilityGrant { tool: "pandacode_create_task".into(), ..grant }],
            ..user
        };
        assert!(review_policy(&bot, &unsupported).unwrap_err().contains("policy_unsupported"));
    }
}
