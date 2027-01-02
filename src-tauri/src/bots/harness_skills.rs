//! Bot Skills discovery (issue #266): lists harness skills already installed for the bot's
//! provider from the same scan as Settings → Tools → Skills, classifies them against the bot
//! library without copying packages, and explicitly links one into the library for the bot.

use super::{get, guard_main, set_capabilities, valid_skill_id, Bot};
use crate::skill_manager::{inventory_for, SkillInventory};
use crate::skills::{self, Kind, Library, Source};
use crate::AppState;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, State};

/// One installed harness skill the bot could link, already classified for display and linking.
/// Paths are display-only (`location`); no client-supplied path is ever accepted by the commands.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiscoveredSkill {
    pub name: String,
    pub description: String,
    pub harness: String,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub location: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library_id: Option<String>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LibrarySkill {
    pub id: String,
    pub name: String,
    pub source_kind: String,
    pub source_location: String,
    pub location_key: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CandidateFacts {
    pub name: String,
    pub harness: String,
    pub quarantined: bool,
    pub has_clean_agent: bool,
    pub missing: bool,
    pub switchable: bool,
    pub unswitchable_reason: Option<String>,
    pub off_in_panda_code: bool,
    pub off_in_project: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Classification {
    pub status: &'static str,
    pub reason: Option<String>,
    pub library_id: Option<String>,
}

fn canonical_key(path: &str) -> String {
    std::fs::canonicalize(path)
        .map(|found| found.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_owned())
}

fn folder_key(path: &Path) -> String {
    canonical_key(&path.to_string_lossy())
}

/// The library facts discovery needs, built from the public library listing.
pub(crate) fn library_skills(items: &[skills::Item]) -> Vec<LibrarySkill> {
    items
        .iter()
        .filter(|item| item.meta.kind == Kind::Skill)
        .map(|item| LibrarySkill {
            id: item.meta.id.clone(),
            name: item.meta.name.clone(),
            source_kind: item.meta.source.kind.clone(),
            source_location: item.meta.source.location.clone(),
            location_key: canonical_key(&item.meta.source.location),
            sha256: item.meta.sha256.clone(),
        })
        .collect()
}

/// Pure classification of one installed skill against the library and the bot's assignments.
/// Precedence: quarantined, unresolved, disabled in Settings, same-folder link (changed/assigned/
/// linked), library slug or folder collision, then available.
pub(crate) fn classify(
    candidate: &CandidateFacts,
    library: &[LibrarySkill],
    folder_key: &str,
    current_hash: Option<&str>,
    assigned: &[String],
) -> Classification {
    if candidate.quarantined || !candidate.has_clean_agent {
        let reason = if candidate.quarantined {
            "This skill is quarantined. Review it in Settings → Tools → Skills.".to_owned()
        } else {
            format!(
                "This skill has no clean {} install to link. Review it in Settings → Tools → Skills.",
                candidate.harness
            )
        };
        return Classification { status: "quarantined", reason: Some(reason), library_id: None };
    }
    if candidate.missing || !candidate.switchable || candidate.unswitchable_reason.is_some() {
        let reason = if candidate.missing {
            "This skill is no longer installed. Remove its saved switch in Settings → Tools → Skills."
                .to_owned()
        } else if let Some(reason) = &candidate.unswitchable_reason {
            reason.clone()
        } else {
            "This skill's identity could not be resolved. Review it in Settings → Tools → Skills."
                .to_owned()
        };
        return Classification { status: "unresolved", reason: Some(reason), library_id: None };
    }
    if candidate.off_in_panda_code || candidate.off_in_project {
        return Classification {
            status: "disabled",
            reason: Some("Turn this skill on in Settings → Tools → Skills first.".to_owned()),
            library_id: None,
        };
    }

    let linked = library
        .iter()
        .filter(|item| item.source_kind == "link" && item.location_key == folder_key)
        .min_by(|a, b| a.id.cmp(&b.id));
    if let Some(item) = linked {
        if current_hash != Some(item.sha256.as_str()) {
            return Classification {
                status: "changed",
                reason: Some(
                    "This skill changed after it was linked. Review or re-link it in Settings → Tools → Skills."
                        .to_owned(),
                ),
                library_id: Some(item.id.clone()),
            };
        }
        let status = if assigned.iter().any(|id| id == &item.id) { "assigned" } else { "linked" };
        return Classification { status, reason: None, library_id: Some(item.id.clone()) };
    }

    let slug = skills::slug(&candidate.name);
    let same_folder_folder = library
        .iter()
        .filter(|item| item.source_kind == "folder" && item.location_key == folder_key)
        .min_by(|a, b| a.id.cmp(&b.id));
    let by_slug = library.iter().filter(|item| item.id == slug).min_by(|a, b| a.id.cmp(&b.id));
    if let Some(item) = same_folder_folder.or(by_slug) {
        return Classification {
            status: "collision",
            reason: Some(format!(
                "The library already has a skill named {} from {} {}. Review it in Settings → Tools → Skills.",
                item.id, item.source_kind, item.source_location
            )),
            library_id: Some(item.id.clone()),
        };
    }

    Classification { status: "available", reason: None, library_id: None }
}

/// The link target for an exact skill name and optional scope (default: project if present,
/// otherwise user). Returns the candidate index or an actionable error.
pub(crate) fn choose_link_target(
    candidates: &[DiscoveredSkill],
    name: &str,
    scope: Option<&str>,
) -> Result<usize, String> {
    let find = |wanted: &str| {
        candidates
            .iter()
            .position(|candidate| candidate.name == name && candidate.scope == wanted)
    };
    if let Some(scope) = scope {
        let scope = scope.trim();
        if !matches!(scope, "user" | "project") {
            return Err("Choose user or project scope for this skill.".to_owned());
        }
        return find(scope).ok_or_else(|| {
            format!(
                "{name} is not installed as a {scope} skill for this bot's harness. Refresh Settings → Tools → Skills and try again."
            )
        });
    }
    find("project").or_else(|| find("user")).ok_or_else(|| {
        format!(
            "{name} is not installed for this bot's harness. Refresh Settings → Tools → Skills and try again."
        )
    })
}

fn fallback_reason(status: &str) -> String {
    match status {
        "disabled" => "Turn this skill on in Settings → Tools → Skills first.".to_owned(),
        "quarantined" => "This skill is quarantined. Review it in Settings → Tools → Skills.".to_owned(),
        "unresolved" => {
            "This skill could not be resolved. Review it in Settings → Tools → Skills.".to_owned()
        }
        "changed" => {
            "This skill changed after it was linked. Review or re-link it in Settings → Tools → Skills."
                .to_owned()
        }
        "collision" => {
            "The library already has a skill with this name from another source. Review it in Settings → Tools → Skills."
                .to_owned()
        }
        _ => "Review this skill in Settings → Tools → Skills before linking it.".to_owned(),
    }
}

/// Why a candidate cannot be linked, or `None` when it is eligible (`available`, `linked`, or
/// `assigned`, which assigns idempotently).
pub(crate) fn link_rejection(candidate: &DiscoveredSkill) -> Option<String> {
    match candidate.status.as_str() {
        "available" | "linked" | "assigned" => None,
        _ => Some(
            candidate
                .reason
                .clone()
                .filter(|reason| !reason.trim().is_empty())
                .unwrap_or_else(|| fallback_reason(&candidate.status)),
        ),
    }
}

struct CandidateWithFolder {
    skill: DiscoveredSkill,
    folder: PathBuf,
}

fn discover(
    harness: &str,
    assigned: &[String],
    inventory: &SkillInventory,
    library: &[LibrarySkill],
) -> Vec<CandidateWithFolder> {
    let mut by_name: BTreeMap<String, ((u8, u8), CandidateWithFolder)> = BTreeMap::new();
    for skill in &inventory.skills {
        let matching: Vec<_> = skill.agents.iter().filter(|agent| agent.harness == harness).collect();
        if matching.is_empty() {
            continue;
        }
        let clean: Vec<_> = matching.iter().copied().filter(|agent| !agent.quarantined).collect();
        let pool: Vec<_> = if clean.is_empty() { matching.clone() } else { clean.clone() };
        // Prefer a project-scope install over user scope, then a deterministic path.
        let chosen = pool
            .iter()
            .copied()
            .min_by(|a, b| {
                let rank = |agent: &&crate::skill_manager::SkillAgent| {
                    if agent.scope == "project" { 0u8 } else { 1u8 }
                };
                rank(a).cmp(&rank(b)).then_with(|| a.path.cmp(&b.path))
            })
            .expect("matching agents is not empty");
        let has_clean_agent = !clean.is_empty();
        let folder = chosen
            .real
            .clone()
            .unwrap_or_else(|| PathBuf::from(&chosen.path));
        let key = folder_key(&folder);
        let current_hash = if library
            .iter()
            .any(|item| item.source_kind == "link" && item.location_key == key)
        {
            skills::read_local(&folder, false)
                .ok()
                .map(|files| skills::content_hash(&files))
        } else {
            None
        };
        let project_id = if chosen.scope == "project" {
            chosen.project_id.clone().or_else(|| inventory.project_id.clone())
        } else {
            None
        };
        let facts = CandidateFacts {
            name: skill.name.clone(),
            harness: harness.to_owned(),
            quarantined: skill.quarantined || !has_clean_agent,
            has_clean_agent,
            missing: skill.missing,
            switchable: skill.switchable,
            unswitchable_reason: skill.unswitchable_reason.map(str::to_owned),
            off_in_panda_code: skill.off_in_panda_code,
            off_in_project: skill.off_in_project,
        };
        let classified = classify(&facts, library, &key, current_hash.as_deref(), assigned);
        let candidate = CandidateWithFolder {
            skill: DiscoveredSkill {
                name: skill.name.clone(),
                description: skill.description.clone(),
                harness: harness.to_owned(),
                scope: chosen.scope.clone(),
                project_id,
                location: chosen.path.clone(),
                library_id: classified.library_id,
                status: classified.status.to_owned(),
                reason: classified.reason,
            },
            folder,
        };
        let rank = (
            if has_clean_agent { 0u8 } else { 1u8 },
            if chosen.scope == "project" { 0u8 } else { 1u8 },
        );
        match by_name.get(&candidate.skill.name) {
            Some((existing, _)) if *existing <= rank => {}
            _ => {
                by_name.insert(candidate.skill.name.clone(), (rank, candidate));
            }
        }
    }
    by_name.into_values().map(|(_, candidate)| candidate).collect()
}

async fn discovery_inputs(
    app: &AppHandle,
    state: &AppState,
    bot: &Bot,
    project_id: Option<&str>,
) -> Result<(SkillInventory, Library, Vec<LibrarySkill>), String> {
    let project = project_id
        .map(str::to_owned)
        .or_else(|| Some(bot.project_id.clone()));
    let inventory = inventory_for(app, state, project.as_deref()).await?;
    let library = skills::library(app)?;
    let items = library.list()?;
    Ok((inventory, library, library_skills(&items)))
}

/// Lists harness skills already installed for the bot's provider, classified against the bot's
/// library and assignments. Read-only; display paths only.
#[tauri::command]
pub async fn bot_discovered_skills(
    app: AppHandle,
    state: State<'_, AppState>,
    bot_id: String,
    project_id: Option<String>,
) -> crate::Result<Vec<DiscoveredSkill>> {
    let bot = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        get(&store, &bot_id)?
    };
    let (inventory, _library, library_facts) =
        discovery_inputs(&app, &state, &bot, project_id.as_deref()).await?;
    Ok(discover(&bot.provider, &bot.skills, &inventory, &library_facts)
        .into_iter()
        .map(|candidate| candidate.skill)
        .collect())
}

/// Links one discovered harness skill to the bot library (no copy: a live folder link) and
/// assigns it to the bot. Re-runs discovery server-side; never accepts a path from the client.
#[tauri::command]
pub async fn bot_link_discovered_skill(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    bot_id: String,
    name: String,
    scope: Option<String>,
    project_id: Option<String>,
) -> crate::Result<Bot> {
    guard_main(&window)?;
    let bot = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        get(&store, &bot_id)?
    };
    let (inventory, library, library_facts) =
        discovery_inputs(&app, &state, &bot, project_id.as_deref()).await?;
    let candidates = discover(&bot.provider, &bot.skills, &inventory, &library_facts);
    let public: Vec<DiscoveredSkill> =
        candidates.iter().map(|candidate| candidate.skill.clone()).collect();
    let index = choose_link_target(&public, &name, scope.as_deref())?;
    let target = &candidates[index];

    if target.skill.status == "assigned" {
        if let Some(id) = &target.skill.library_id {
            if bot.skills.iter().any(|skill| skill == id) {
                let _ = app.emit("bots-changed", ());
                return Ok(bot);
            }
        }
    }
    if let Some(reason) = link_rejection(&target.skill) {
        return Err(reason);
    }

    let folder = &target.folder;
    let id = match target.skill.status.as_str() {
        "available" => {
            let meta = std::fs::symlink_metadata(folder).map_err(|_| {
                "The installed skill folder is no longer available. Refresh Settings → Tools → Skills and try again."
                    .to_owned()
            })?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err("Choose an installed skill folder on this computer.".to_owned());
            }
            let expected = skills::slug(&name);
            if !valid_skill_id(&expected) {
                return Err(format!(
                    "The linked skill id \"{expected}\" is not valid for a bot. Rename the skill or review it in Settings → Tools → Skills."
                ));
            }
            let files = skills::read_local(folder, false)
                .map_err(|e| format!("Could not read the installed skill folder: {e}"))?;
            let source = Source {
                kind: "link".into(),
                location: canonical_key(&folder.to_string_lossy()),
                git_ref: None,
                commit: None,
            };
            let item = library
                .import_as(Kind::Skill, files, &name, source, true)
                .map_err(|e| format!("Could not link {name} to the bot library: {e}"))?;
            item.meta.id
        }
        "linked" | "assigned" => target.skill.library_id.clone().ok_or_else(|| {
            "This skill link could not be found in the library. Review it in Settings → Tools → Skills."
                .to_owned()
        })?,
        _ => {
            return Err(link_rejection(&target.skill).unwrap_or_else(|| {
                "This skill cannot be linked. Review it in Settings → Tools → Skills.".to_owned()
            }))
        }
    };
    if !valid_skill_id(&id) {
        return Err(format!(
            "The linked skill id \"{id}\" is not valid for a bot. Rename the skill or review it in Settings → Tools → Skills."
        ));
    }
    if bot.skills.iter().any(|skill| skill == &id) {
        let _ = app.emit("bots-changed", ());
        return Ok(bot);
    }
    let mut assigned = bot.skills.clone();
    assigned.push(id);
    let updated = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        set_capabilities(&store, &bot_id, &assigned, &bot.mcp)?
    };
    let _ = app.emit("bots-changed", ());
    Ok(updated)
}
