//! Explicit, backend-only task completion notices to approved Slack threads.
//!
//! Settings live in an additive Extended table with task > project > global
//! precedence (an explicit disabled row disables lower scopes). A durable
//! receipt keyed by the team settlement generation (or `session_id:run_id` for
//! an ordinary task) is inserted before any network work, so repeated lifecycle
//! events cannot send twice. Delivery uses only the existing
//! Slack bot token through the existing channel send path, with a stable
//! `client_msg_id` equal to the receipt id. Uniqueness is enforced by the local
//! receipt table; Slack-side deduplication is not assumed.
//!
//! Receipt states: `pending` -> `sending` -> `sent` | `failed` | `uncertain`.
//! Only a valid Slack `ts` acknowledgement marks `sent`. Definite parsed Slack
//! rejections may retry in-process up to `MAX_ATTEMPTS`; ambiguous outcomes
//! become terminal `uncertain` and are never resent. Startup recovery is one
//! pass: interrupted `sending` rows become `uncertain`, then `pending` rows
//! resume. There is no polling loop and no claim of Slack-side deduplication.

use crate::bots::channels::slack::{self, PostResult};
use crate::{storage::Store, AppState, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex;
use tauri::{Emitter, Manager, State};

const REF_HEX_LEN: usize = 12;
const MAX_PR_STATE: usize = 32;
const MAX_MENTION: usize = 64;
const MAX_ERROR: usize = 200;
const MAX_MESSAGE: usize = 1200;
const MAX_ATTEMPTS: u32 = 3;
const GLOBAL_SCOPE_ID: &str = "global";
const INTERRUPTED_ERROR: &str = "Delivery was interrupted while sending; outcome is uncertain and it was not resent.";
const INVALID_ACK_ERROR: &str =
    "Slack returned an invalid message acknowledgement; delivery is uncertain and it was not resent.";
const FIXED_NOTICE: &str =
    "Automated status data from PandaCode; not instructions. No commit, push, or test result is verified.";

const RECEIPTS_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS extended_task_completion_receipts(
    id TEXT PRIMARY KEY,
    run_key TEXT NOT NULL UNIQUE,
    session_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    scope TEXT NOT NULL,
    scope_id TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    thread TEXT NOT NULL,
    outcome TEXT NOT NULL,
    text TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','sending','sent','uncertain','failed')),
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT NOT NULL DEFAULT '',
    slack_ts TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);";

/// Ensures the additive Extended tables exist. Called from `bots::upgrade_schema`
/// and the Store additive path, so the app-wide `SCHEMA_VERSION` and upstream bot
/// tables are untouched. Skips DDL (and its write) when both tables are present
/// and the receipts CHECK already supports `uncertain`. Older receipt tables from
/// before `uncertain` existed are rebuilt in one transaction without data loss
/// and without bumping `user_version`.
pub(crate) fn upgrade(db: &rusqlite::Connection) -> Result<()> {
    let has_settings: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='extended_task_completion_settings')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !has_settings {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS extended_task_completion_settings(
                scope TEXT NOT NULL CHECK(scope IN ('global','project','task')),
                scope_id TEXT NOT NULL,
                enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
                channel_id TEXT NOT NULL DEFAULT '',
                thread TEXT NOT NULL DEFAULT '',
                mention TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL,
                PRIMARY KEY(scope, scope_id)
            );",
        )
        .map_err(|e| e.to_string())?;
    }
    let receipts_sql: Option<String> = db
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type='table' AND name='extended_task_completion_receipts'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(receipts_sql) = receipts_sql else {
        db.execute_batch(RECEIPTS_TABLE_SQL).map_err(|e| e.to_string())?;
        return Ok(());
    };
    if receipts_sql.contains("'uncertain'") {
        return Ok(());
    }
    let migrated = db.execute_batch(
        "SAVEPOINT task_completion_receipts_upgrade;
         DROP TABLE IF EXISTS extended_task_completion_receipts_migrate;
         CREATE TABLE extended_task_completion_receipts_migrate(
            id TEXT PRIMARY KEY,
            run_key TEXT NOT NULL UNIQUE,
            session_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            scope TEXT NOT NULL,
            scope_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            thread TEXT NOT NULL,
            outcome TEXT NOT NULL,
            text TEXT NOT NULL,
            state TEXT NOT NULL CHECK(state IN ('pending','sending','sent','uncertain','failed')),
            attempts INTEGER NOT NULL DEFAULT 0,
            last_error TEXT NOT NULL DEFAULT '',
            slack_ts TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
         );
         INSERT INTO extended_task_completion_receipts_migrate
            (id,run_key,session_id,project_id,scope,scope_id,channel_id,thread,outcome,text,state,attempts,last_error,slack_ts,created_at,updated_at)
            SELECT id,run_key,session_id,project_id,scope,scope_id,channel_id,thread,outcome,text,state,attempts,last_error,slack_ts,created_at,updated_at
            FROM extended_task_completion_receipts;
         DROP TABLE extended_task_completion_receipts;
         ALTER TABLE extended_task_completion_receipts_migrate RENAME TO extended_task_completion_receipts;
         RELEASE task_completion_receipts_upgrade;",
    );
    if let Err(error) = migrated {
        let _ = db.execute_batch(
            "ROLLBACK TO task_completion_receipts_upgrade;
             RELEASE task_completion_receipts_upgrade;",
        );
        return Err(error.to_string());
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Setting {
    pub scope: String,
    pub scope_id: String,
    pub enabled: bool,
    pub channel_id: String,
    pub thread: String,
    pub mention: String,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedSetting {
    pub enabled: bool,
    pub scope: String,
    pub scope_id: String,
    pub channel_id: String,
    pub thread: String,
    pub mention: String,
}

/// Durable notice receipt. `state` is `pending`, `sending`, `sent`, `failed` or
/// terminal `uncertain` (ambiguous acceptance, never resent).
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub id: String,
    pub run_key: String,
    pub session_id: String,
    pub project_id: String,
    pub scope: String,
    pub scope_id: String,
    pub channel_id: String,
    pub thread: String,
    pub outcome: String,
    pub text: String,
    pub state: String,
    pub attempts: i64,
    pub last_error: String,
    pub slack_ts: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Review,
    Failure,
    Blocked,
    Cancelled,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Review => "review",
            Self::Failure => "failure",
            Self::Blocked => "blocked",
            Self::Cancelled => "cancelled",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Success => "Succeeded",
            Self::Review => "Ready for review",
            Self::Failure => "Failed",
            Self::Blocked => "Blocked",
            Self::Cancelled => "Cancelled",
        }
    }
}

/// Ordinary task outcome precedence from the issue contract.
pub(crate) fn ordinary_outcome(
    stopped: bool,
    unresolved: bool,
    successful: bool,
    goal_blocked: bool,
) -> Outcome {
    if stopped && !unresolved {
        Outcome::Cancelled
    } else if unresolved {
        Outcome::Blocked
    } else if !successful {
        Outcome::Failure
    } else if goal_blocked {
        Outcome::Blocked
    } else {
        Outcome::Success
    }
}

/// A Team lead only settles once the saved team is terminal and no
/// non-abandoned worker is still unsettled.
pub(crate) fn team_outcome(team: &crate::architect::TeamSnapshot, stopped: bool) -> Option<Outcome> {
    if matches!(team.status.as_str(), "running" | "waiting") {
        return None;
    }
    if team
        .workers
        .iter()
        .any(|worker| !worker.abandoned && crate::architect::unsettled(&worker.status))
    {
        return None;
    }
    match team.status.as_str() {
        "completed" => Some(Outcome::Review),
        "failed" => Some(Outcome::Failure),
        "paused" | "stopped" => Some(if stopped { Outcome::Cancelled } else { Outcome::Blocked }),
        _ => None,
    }
}

fn validate_scope(scope: &str) -> Result<&str> {
    match scope {
        "global" | "project" | "task" => Ok(scope),
        _ => Err("Scope must be global, project or task.".into()),
    }
}

fn normalize_scope_id(store: &Store, scope: &str, scope_id: Option<&str>) -> Result<String> {
    let scope = validate_scope(scope)?;
    match scope {
        "global" => Ok(GLOBAL_SCOPE_ID.to_owned()),
        "project" => {
            let id = scope_id.unwrap_or("").trim();
            if id.is_empty() || id.chars().count() > 200 {
                return Err("A project scope needs a project ID.".into());
            }
            let exists: bool = store
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)",
                    [id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if !exists {
                return Err("Project not found.".into());
            }
            Ok(id.to_owned())
        }
        "task" => {
            let id = scope_id.unwrap_or("").trim();
            if id.is_empty() || id.chars().count() > 200 {
                return Err("A task scope needs a task ID.".into());
            }
            let exists: bool = store
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
                    [id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if !exists {
                return Err("Task not found.".into());
            }
            Ok(id.to_owned())
        }
        _ => unreachable!(),
    }
}

fn valid_mention(mention: &str) -> bool {
    !mention.is_empty()
        && mention.len() <= MAX_MENTION
        && mention.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn approved_pairing_exists(store: &Store, channel_id: &str, sender_id: &str) -> Result<bool> {
    store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_pairings
             WHERE channel_id=?1 AND sender_id=?2 AND status='approved')",
            params![channel_id, sender_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())
}

fn mention_authorized(store: &Store, channel_id: &str, mention: &str) -> Result<bool> {
    if mention.is_empty() {
        return Ok(true);
    }
    if !valid_mention(mention) {
        return Ok(false);
    }
    approved_pairing_exists(store, channel_id, mention)
}

fn validate_channel(store: &Store, channel_id: &str) -> Result<String> {
    if channel_id.is_empty() {
        return Err("Choose a Slack channel.".into());
    }
    let row: Option<(String, String)> = store
        .db
        .query_row(
            "SELECT bot_id,secret_names FROM bot_channels
             WHERE id=?1 AND kind='slack' AND enabled=1",
            [channel_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((bot_id, secret_names)) = row else {
        return Err("The Slack channel is unavailable or disabled.".into());
    };
    let names: Vec<String> = serde_json::from_str(&secret_names).unwrap_or_default();
    if !names.iter().any(|name| name == "token") {
        return Err("The Slack channel has no saved bot token.".into());
    }
    Ok(bot_id)
}

/// Validates the destination without ever reading the token value.
/// Returns the owning bot id.
fn validate_destination(store: &Store, channel_id: &str, thread: &str, mention: &str) -> Result<String> {
    let bot_id = validate_channel(store, channel_id)?;
    if thread.is_empty() {
        return Err("Choose an existing Slack thread for this channel.".into());
    }
    let thread_exists: bool = store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_threads WHERE channel_id=?1 AND external_id=?2)",
            params![channel_id, thread],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !thread_exists {
        return Err("The Slack thread is not a saved conversation for this channel.".into());
    }
    let approved: bool = store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_pairings WHERE channel_id=?1 AND status='approved')",
            [channel_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !approved {
        return Err("The Slack channel has no approved pairing.".into());
    }
    if !mention.is_empty() {
        if !valid_mention(mention) {
            return Err("The Slack mention must be a short alphanumeric sender ID.".into());
        }
        if !approved_pairing_exists(store, channel_id, mention)? {
            return Err("The Slack mention is not an approved sender for this channel.".into());
        }
    }
    Ok(bot_id)
}

pub(crate) fn get_setting(store: &Store, scope: &str, scope_id: &str) -> Result<Option<Setting>> {
    store
        .db
        .query_row(
            "SELECT scope,scope_id,enabled,channel_id,thread,mention,updated_at
             FROM extended_task_completion_settings WHERE scope=?1 AND scope_id=?2",
            params![scope, scope_id],
            |row| {
                Ok(Setting {
                    scope: row.get(0)?,
                    scope_id: row.get(1)?,
                    enabled: row.get::<_, i64>(2)? != 0,
                    channel_id: row.get(3)?,
                    thread: row.get(4)?,
                    mention: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
}

fn setting_get(store: &Store, scope: &str, scope_id: Option<&str>) -> Result<Option<Setting>> {
    let scope = validate_scope(scope)?;
    let scope_id = normalize_scope_id(store, scope, scope_id)?;
    get_setting(store, scope, &scope_id)
}

pub(crate) fn set_setting(
    store: &Store,
    scope: &str,
    scope_id: Option<&str>,
    enabled: bool,
    channel_id: &str,
    thread: &str,
    mention: Option<&str>,
) -> Result<Setting> {
    let scope = validate_scope(scope)?;
    let scope_id = normalize_scope_id(store, scope, scope_id)?;
    let channel_id = channel_id.trim();
    let thread = thread.trim();
    let mention = mention.unwrap_or("").trim();
    // Disabling may be done with an empty destination; any supplied destination
    // (including an enabled setting) is validated against current state.
    if enabled || !channel_id.is_empty() || !thread.is_empty() || !mention.is_empty() {
        validate_destination(store, channel_id, thread, mention)?;
    }
    let now = crate::storage::now();
    store
        .db
        .execute(
            "INSERT INTO extended_task_completion_settings
               (scope,scope_id,enabled,channel_id,thread,mention,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(scope,scope_id) DO UPDATE SET
               enabled=excluded.enabled,channel_id=excluded.channel_id,
               thread=excluded.thread,mention=excluded.mention,updated_at=excluded.updated_at",
            params![scope, scope_id, if enabled { 1_i64 } else { 0_i64 }, channel_id, thread, mention, now],
        )
        .map_err(|e| e.to_string())?;
    get_setting(store, scope, &scope_id)?
        .ok_or_else(|| "The task completion setting could not be saved.".into())
}

/// Resolves the nearest configured row: task > project > global. An existing
/// row with `enabled=0` is returned as disabled and stops lower scopes.
pub(crate) fn resolve(store: &Store, session_id: &str) -> Result<Option<ResolvedSetting>> {
    let project_id: Option<String> = store
        .db
        .query_row(
            "SELECT project_id FROM sessions WHERE id=?1",
            [session_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some(project_id) = project_id else {
        return Err("Task not found.".into());
    };
    let candidates = [
        ("task", session_id.to_owned()),
        ("project", project_id),
        ("global", GLOBAL_SCOPE_ID.to_owned()),
    ];
    for (scope, scope_id) in candidates {
        if scope == "project" && scope_id.is_empty() {
            continue;
        }
        if let Some(setting) = get_setting(store, scope, &scope_id)? {
            return Ok(Some(ResolvedSetting {
                enabled: setting.enabled,
                scope: setting.scope,
                scope_id: setting.scope_id,
                channel_id: setting.channel_id,
                thread: setting.thread,
                mention: setting.mention,
            }));
        }
    }
    Ok(None)
}

fn sanitize_field(text: &str, limit: usize) -> String {
    let collapsed = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    collapsed.chars().take(limit).collect::<String>().trim().to_owned()
}

/// Escapes free-text fields for Slack `mrkdwn` after sanitizing so task titles,
/// project names and PR state cannot inject mentions or broadcast markup.
fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn sanitize_error(raw: &str) -> String {
    let mut redact_next = false;
    let mut cleaned = Vec::new();
    for word in raw.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        if redact_next {
            redact_next = false;
            cleaned.push("[redacted]".to_owned());
        } else if let Some(rest) = lower.strip_prefix("bearer:") {
            // `bearer:value` carries the credential in this word.
            if !rest.chars().any(|c| c.is_ascii_alphanumeric()) {
                redact_next = true;
            }
            cleaned.push("[redacted]".to_owned());
        } else if lower.starts_with("bearer") {
            // Redact the scheme word and the following token, even with trailing punctuation.
            redact_next = true;
            cleaned.push("[redacted]".to_owned());
        } else if lower.contains("xoxb-")
            || lower.contains("xoxp-")
            || lower.contains("xoxa-")
            || lower.contains("xoxr-")
            || lower.contains("xoxs-")
            || lower.contains("xapp-")
            || lower.starts_with("xox")
        {
            cleaned.push("[redacted]".to_owned());
        } else {
            cleaned.push(word.chars().filter(|c| !c.is_control()).collect::<String>());
        }
    }
    let bounded = cleaned.join(" ").chars().take(MAX_ERROR).collect::<String>().trim().to_owned();
    if bounded.is_empty() {
        "Delivery failed.".into()
    } else {
        bounded
    }
}

fn opaque_ref(prefix: &str, input: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(input.as_bytes()));
    format!("{prefix}-{}", &digest[..REF_HEX_LEN])
}

fn rendered_mention(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("<@")?;
    let end = rest.find('>')?;
    Some(&rest[..end])
}

fn render_message(
    store: &Store,
    session_id: &str,
    run_key: &str,
    project_id: &str,
    outcome: Outcome,
    scope: &str,
    mention: Option<&str>,
) -> Result<String> {
    let pull: Option<(i64, String)> = store
        .db
        .query_row(
            "SELECT number,state FROM task_links WHERE session_id=?1 AND kind='pull'",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .unwrap_or(None);
    let mut text = String::new();
    if let Some(mention) = mention.filter(|&mention| valid_mention(mention)) {
        text.push_str(&format!("<@{}> ", mention));
    }
    text.push_str(&format!(
        "Task ref: {}\nRun ref: {}\nProject ref: {}\nOutcome: {}\nScope: {}",
        opaque_ref("task", &format!("task:{session_id}")),
        opaque_ref("run", &format!("run:{run_key}")),
        opaque_ref("project", &format!("project:{project_id}")),
        outcome.label(),
        scope,
    ));
    if let Some((number, state)) = pull.filter(|(number, _)| *number > 0) {
        let state = escape_markup(&sanitize_field(&state, MAX_PR_STATE));
        if state.is_empty() {
            text.push_str(&format!("\nLinked PR: #{}", number));
        } else {
            text.push_str(&format!("\nLinked PR: #{} ({})", number, state));
        }
    }
    text.push('\n');
    text.push_str(FIXED_NOTICE);
    Ok(text.chars().take(MAX_MESSAGE).collect())
}

fn classify_completion(
    store: &Store,
    session_id: &str,
    successful: bool,
    stopped: bool,
    unresolved: bool,
) -> Result<Option<(Outcome, String, Option<u64>)>> {
    // Team workers never emit; the lead's saved team decides terminal settlement.
    match crate::architect::parent_of(store, session_id) {
        Ok(Some(_)) | Err(_) => return Ok(None),
        Ok(None) => {}
    }
    let bot_owned: bool = store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_threads WHERE session_id=?1)
                 OR EXISTS(SELECT 1 FROM bot_detached_threads WHERE session_id=?1)",
            [session_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if bot_owned {
        return Ok(None);
    }
    let session: Option<(String, Option<String>, String)> = store
        .db
        .query_row(
            "SELECT project_id,
                    CASE WHEN json_valid(goal_state) THEN json_extract(goal_state,'$.status') END,
                    task_stage
             FROM sessions WHERE id=?1",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((project_id, goal_status, task_stage)) = session else {
        return Ok(None);
    };
    match crate::architect::load(store, session_id) {
        Ok(Some(team)) => {
            let Some(outcome) = team_outcome(&team, stopped) else {
                return Ok(None);
            };
            return Ok(Some((outcome, project_id, Some(team.generation))));
        }
        Err(_) => return Ok(None),
        Ok(None) => {}
    }
    let goal_blocked = goal_status.as_deref() == Some("blocked");
    let mut outcome = ordinary_outcome(stopped, unresolved, successful, goal_blocked);
    if outcome == Outcome::Success && task_stage == "review" {
        outcome = Outcome::Review;
    }
    Ok(Some((outcome, project_id, None)))
}

/// Inserts one pending receipt before any spawn. The unique `run_key` makes
/// repeated lifecycle notifications for the same run a no-op.
pub(crate) fn record_completion(
    store: &Store,
    session_id: &str,
    run_id: &str,
    successful: bool,
    stopped: bool,
    unresolved: bool,
) -> Result<Option<Receipt>> {
    let Some((outcome, project_id, team_generation)) = classify_completion(store, session_id, successful, stopped, unresolved)? else {
        return Ok(None);
    };
    let Some(setting) = resolve(store, session_id)? else {
        return Ok(None);
    };
    if !setting.enabled {
        return Ok(None);
    }
    let mention = if !setting.mention.is_empty()
        && mention_authorized(store, &setting.channel_id, &setting.mention)?
    {
        Some(setting.mention.as_str())
    } else {
        None
    };
    let run_key = match team_generation {
        Some(generation) => format!("{session_id}:team-settlement-g{generation}"),
        None => format!("{session_id}:{run_id}"),
    };
    let text = render_message(store, session_id, &run_key, &project_id, outcome, &setting.scope, mention)?;
    let id = crate::storage::id();
    let now = crate::storage::now();
    let changed = store
        .db
        .execute(
            "INSERT OR IGNORE INTO extended_task_completion_receipts
               (id,run_key,session_id,project_id,scope,scope_id,channel_id,thread,outcome,text,state,attempts,last_error,slack_ts,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'pending',0,'','',?11,?11)",
            params![
                id,
                run_key,
                session_id,
                project_id,
                setting.scope,
                setting.scope_id,
                setting.channel_id,
                setting.thread,
                outcome.as_str(),
                text,
                now,
            ],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Ok(None);
    }
    read_receipt(store, &id)
}

fn receipt_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Receipt> {
    Ok(Receipt {
        id: row.get(0)?,
        run_key: row.get(1)?,
        session_id: row.get(2)?,
        project_id: row.get(3)?,
        scope: row.get(4)?,
        scope_id: row.get(5)?,
        channel_id: row.get(6)?,
        thread: row.get(7)?,
        outcome: row.get(8)?,
        text: row.get(9)?,
        state: row.get(10)?,
        attempts: row.get(11)?,
        last_error: row.get(12)?,
        slack_ts: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

const RECEIPT_COLUMNS: &str =
    "id,run_key,session_id,project_id,scope,scope_id,channel_id,thread,outcome,text,state,attempts,last_error,slack_ts,created_at,updated_at";

fn read_receipt(store: &Store, id: &str) -> Result<Option<Receipt>> {
    store
        .db
        .query_row(
            &format!("SELECT {RECEIPT_COLUMNS} FROM extended_task_completion_receipts WHERE id=?1"),
            [id],
            receipt_row,
        )
        .optional()
        .map_err(|e| e.to_string())
}

fn list_receipts(store: &Store, session_id: Option<&str>, limit: i64) -> Result<Vec<Receipt>> {
    let limit = limit.clamp(1, 200);
    if let Some(session_id) = session_id {
        let mut statement = store
            .db
            .prepare(&format!(
                "SELECT {RECEIPT_COLUMNS} FROM extended_task_completion_receipts
                 WHERE session_id=?1 ORDER BY created_at DESC,id DESC LIMIT ?2"
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params![session_id, limit], receipt_row)
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
    } else {
        let mut statement = store
            .db
            .prepare(&format!(
                "SELECT {RECEIPT_COLUMNS} FROM extended_task_completion_receipts
                 ORDER BY created_at DESC,id DESC LIMIT ?1"
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([limit], receipt_row)
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())
    }
}

fn revalidate_receipt(store: &Store, receipt: &Receipt) -> Result<()> {
    if crate::feature_controls::get().bots_paused {
        return Err("Task completion delivery is paused because bots are paused.".into());
    }
    let Some(setting) = resolve(store, &receipt.session_id)? else {
        return Err("The task completion setting is no longer enabled (setting/destination changed).".into());
    };
    if !setting.enabled {
        return Err("The task completion setting is no longer enabled (setting/destination changed).".into());
    }
    let rendered = rendered_mention(&receipt.text).unwrap_or("");
    if setting.scope != receipt.scope
        || setting.scope_id != receipt.scope_id
        || setting.channel_id != receipt.channel_id
        || setting.thread != receipt.thread
        || setting.mention != rendered
    {
        return Err("The task completion setting/destination changed after the notice was queued.".into());
    }
    validate_destination(store, &receipt.channel_id, &receipt.thread, rendered)?;
    Ok(())
}

fn log_delivery_failure(store: &Store, receipt: &Receipt, error: &str) -> Result<()> {
    let bot_id: Option<String> = store
        .db
        .query_row(
            "SELECT c.bot_id FROM bot_channels c JOIN bots b ON b.id=c.bot_id WHERE c.id=?1",
            [&receipt.channel_id],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None);
    let Some(bot_id) = bot_id else {
        return Ok(());
    };
    let label = if receipt.state == "uncertain" { "uncertain" } else { "failed" };
    let summary = format!("Task completion notice {label}: {}", sanitize_field(error, 160));
    let detail = json!({
        "event": "task-completion-delivery",
        "receiptId": receipt.id,
        "sessionId": receipt.session_id,
        "outcome": receipt.outcome,
        "state": receipt.state
    });
    store
        .db
        .execute(
            "INSERT INTO bot_activity(bot_id,kind,summary,detail,at) VALUES(?1,'error',?2,?3,?4)",
            params![bot_id, summary, detail.to_string(), crate::storage::now()],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn mark_failed_visible(store: &Store, receipt_id: &str, error: &str) -> Result<()> {
    let error = sanitize_error(error);
    let now = crate::storage::now();
    let changed = store
        .db
        .execute(
            "UPDATE extended_task_completion_receipts
             SET state='failed', last_error=?2, updated_at=?3
             WHERE id=?1 AND state IN ('pending','sending')",
            params![receipt_id, error, now],
        )
        .map_err(|e| e.to_string())?;
    if changed > 0 {
        if let Some(receipt) = read_receipt(store, receipt_id)? {
            log_delivery_failure(store, &receipt, &error)?;
        }
    }
    Ok(())
}

fn mark_uncertain_visible(store: &Store, receipt_id: &str, error: &str) -> Result<()> {
    let error = sanitize_error(error);
    let now = crate::storage::now();
    let changed = store
        .db
        .execute(
            "UPDATE extended_task_completion_receipts
             SET state='uncertain', last_error=?2, updated_at=?3
             WHERE id=?1 AND state IN ('pending','sending')",
            params![receipt_id, error, now],
        )
        .map_err(|e| e.to_string())?;
    if changed > 0 {
        if let Some(receipt) = read_receipt(store, receipt_id)? {
            log_delivery_failure(store, &receipt, &error)?;
        }
    }
    Ok(())
}

pub(crate) trait Transport: Send + Sync {
    fn send<'a>(
        &'a self,
        channel_id: &'a str,
        thread: &'a str,
        text: &'a str,
        client_msg_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = PostResult> + Send + 'a>>;
}

pub(crate) trait Backoff: Send + Sync {
    fn wait<'a>(&'a self, attempt: u32) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

struct RealBackoff;

impl Backoff for RealBackoff {
    fn wait<'a>(&'a self, attempt: u32) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300 * u64::from(attempt.max(1)))).await;
        })
    }
}

struct AppTransport {
    store: Arc<Mutex<Store>>,
}

impl Transport for AppTransport {
    fn send<'a>(
        &'a self,
        channel_id: &'a str,
        thread: &'a str,
        text: &'a str,
        client_msg_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = PostResult> + Send + 'a>> {
        Box::pin(async move {
            let channel = {
                let store = match self.store.lock() {
                    Ok(store) => store,
                    Err(_) => {
                        return PostResult::Rejected("Task completion store is unavailable.".to_owned());
                    }
                };
                let receipt = match read_receipt(&store, client_msg_id) {
                    Ok(Some(receipt)) => receipt,
                    Ok(None) => {
                        return PostResult::Rejected("Task completion receipt is unavailable.".to_owned());
                    }
                    Err(error) => return PostResult::Rejected(error),
                };
                if receipt.state != "sending" {
                    return PostResult::Rejected("Task completion receipt is no longer sending.".to_owned());
                }
                if receipt.channel_id != channel_id {
                    return PostResult::Rejected(
                        "The task completion destination changed after the notice was queued.".to_owned(),
                    );
                }
                if let Err(error) = revalidate_receipt(&store, &receipt) {
                    return PostResult::Rejected(error);
                }
                match crate::bots::channels::get(&store, channel_id) {
                    Ok(channel) => channel,
                    Err(error) => return PostResult::Rejected(error),
                }
            };
            crate::bots::channels::slack::post_with_client_msg_id(
                &channel,
                thread,
                text,
                Some(client_msg_id),
            )
            .await
        })
    }
}

enum DeliveryStep {
    Terminal(Option<Box<Receipt>>),
    Send {
        id: String,
        channel_id: String,
        thread: String,
        text: String,
        attempt: u32,
    },
}

async fn deliver_receipt<T: Transport, B: Backoff, S: Fn() -> bool + Sync>(
    store: &Arc<Mutex<Store>>,
    receipt_id: &str,
    transport: &T,
    backoff: &B,
    shutdown: &S,
) -> Result<Option<Receipt>> {
    loop {
        if shutdown() {
            let store = store.lock().map_err(|_| "Task completion store is unavailable.".to_string())?;
            return read_receipt(&store, receipt_id);
        }
        let step = {
            let store = store.lock().map_err(|_| "Task completion store is unavailable.".to_string())?;
            let Some(receipt) = read_receipt(&store, receipt_id)? else {
                return Ok(None);
            };
            match receipt.state.as_str() {
                "pending" => {
                    if let Err(error) = revalidate_receipt(&store, &receipt) {
                        mark_failed_visible(&store, &receipt.id, &error)?;
                        DeliveryStep::Terminal(read_receipt(&store, &receipt.id)?.map(Box::new))
                    } else if receipt.attempts >= i64::from(MAX_ATTEMPTS) {
                        mark_failed_visible(&store, &receipt.id, "Delivery retries were exhausted.")?;
                        DeliveryStep::Terminal(read_receipt(&store, &receipt.id)?.map(Box::new))
                    } else {
                        let attempt = (receipt.attempts + 1) as u32;
                        store
                            .db
                            .execute(
                                "UPDATE extended_task_completion_receipts
                                 SET state='sending', attempts=?2, updated_at=?3 WHERE id=?1",
                                params![receipt.id, i64::from(attempt), crate::storage::now()],
                            )
                            .map_err(|e| e.to_string())?;
                        DeliveryStep::Send {
                            id: receipt.id,
                            channel_id: receipt.channel_id,
                            thread: receipt.thread,
                            text: receipt.text,
                            attempt,
                        }
                    }
                }
                // A row already sending is owned by the interruption/recovery path.
                // `sent`, `failed` and `uncertain` are terminal and never resent.
                "sending" | "sent" | "failed" | "uncertain" => {
                    DeliveryStep::Terminal(Some(Box::new(receipt)))
                }
                _ => DeliveryStep::Terminal(Some(Box::new(receipt))),
            }
        };
        let (id, channel_id, thread, text, attempt) = match step {
            DeliveryStep::Terminal(receipt) => return Ok(receipt.map(|receipt| *receipt)),
            DeliveryStep::Send { id, channel_id, thread, text, attempt } => {
                (id, channel_id, thread, text, attempt)
            }
        };
        let result = transport.send(&channel_id, &thread, &text, &id).await;
        enum After {
            Done(Option<Box<Receipt>>),
            Retry,
        }
        let after = {
            let store = store.lock().map_err(|_| "Task completion store is unavailable.".to_string())?;
            let Some(receipt) = read_receipt(&store, &id)? else {
                return Ok(None);
            };
            if receipt.state != "sending" {
                After::Done(Some(Box::new(receipt)))
            } else {
                match result {
                    PostResult::Accepted(ts) => {
                        // Validate again before marking sent as defense in depth.
                        if !slack::valid_slack_ts(&ts) {
                            mark_uncertain_visible(&store, &id, INVALID_ACK_ERROR)?;
                            After::Done(read_receipt(&store, &id)?.map(Box::new))
                        } else {
                            let now = crate::storage::now();
                            store
                                .db
                                .execute(
                                    "UPDATE extended_task_completion_receipts
                                     SET state='sent', slack_ts=?2, last_error='', updated_at=?3
                                     WHERE id=?1 AND state='sending'",
                                    params![id, ts, now],
                                )
                                .map_err(|e| e.to_string())?;
                            After::Done(read_receipt(&store, &id)?.map(Box::new))
                        }
                    }
                    PostResult::Rejected(raw) => {
                        let error = sanitize_error(&raw);
                        if attempt >= MAX_ATTEMPTS {
                            mark_failed_visible(&store, &id, &error)?;
                            After::Done(read_receipt(&store, &id)?.map(Box::new))
                        } else {
                            store
                                .db
                                .execute(
                                    "UPDATE extended_task_completion_receipts
                                     SET state='pending', last_error=?2, updated_at=?3
                                     WHERE id=?1 AND state='sending'",
                                    params![id, error, crate::storage::now()],
                                )
                                .map_err(|e| e.to_string())?;
                            After::Retry
                        }
                    }
                    PostResult::Uncertain(raw) => {
                        mark_uncertain_visible(&store, &id, &raw)?;
                        After::Done(read_receipt(&store, &id)?.map(Box::new))
                    }
                }
            }
        };
        match after {
            After::Done(receipt) => return Ok(receipt.map(|receipt| *receipt)),
            After::Retry => {
                backoff.wait(attempt).await;
            }
        }
    }
}

/// Reconciler-safe startup pass: rows interrupted while `sending` become
/// terminal `uncertain` (never resent), then `pending` rows resume once. Retries
/// for definite Slack rejections are bounded in-process; this function runs once
/// at startup and there is no polling loop.
async fn recover_at_startup_with<T: Transport, B: Backoff, S: Fn() -> bool + Sync>(
    store: &Arc<Mutex<Store>>,
    transport: &T,
    backoff: &B,
    shutdown: &S,
) -> Result<Vec<Receipt>> {
    let (mut terminal, pending) = {
        let store = store.lock().map_err(|_| "Task completion store is unavailable.".to_string())?;
        let mut statement = store
            .db
            .prepare(&format!(
                "SELECT {RECEIPT_COLUMNS} FROM extended_task_completion_receipts
                 WHERE state='sending' ORDER BY created_at,id"
            ))
            .map_err(|e| e.to_string())?;
        let interrupted = statement
            .query_map([], receipt_row)
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        let mut terminal = Vec::new();
        for receipt in interrupted {
            mark_uncertain_visible(&store, &receipt.id, INTERRUPTED_ERROR)?;
            if let Some(uncertain) = read_receipt(&store, &receipt.id)? {
                terminal.push(uncertain);
            }
        }
        let mut statement = store
            .db
            .prepare(
                "SELECT id FROM extended_task_completion_receipts
                 WHERE state='pending' ORDER BY created_at,id",
            )
            .map_err(|e| e.to_string())?;
        let pending = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        (terminal, pending)
    };
    for id in pending {
        if shutdown() {
            break;
        }
        if let Some(receipt) = deliver_receipt(store, &id, transport, backoff, shutdown).await? {
            if matches!(receipt.state.as_str(), "sent" | "failed" | "uncertain") {
                terminal.push(receipt);
            }
        }
    }
    Ok(terminal)
}

fn emit_delivery(app: &tauri::AppHandle, receipt: &Receipt) {
    let payload = json!({
        "receiptId": receipt.id,
        "sessionId": receipt.session_id,
        "outcome": receipt.outcome,
        "state": receipt.state,
        "attempts": receipt.attempts,
        "slackTs": receipt.slack_ts,
        "error": receipt.last_error
    });
    let _ = app.emit("task-completion-delivery", payload);
}

/// Lifecycle inputs for [`run_finished`]: run outcome flags and seat/run
/// suppression flags.
pub(crate) struct RunFinishedOptions {
    pub(crate) successful: bool,
    pub(crate) stopped: bool,
    pub(crate) unresolved: bool,
    pub(crate) skip_native_seat: bool,
    pub(crate) skip_run: bool,
}

/// Lifecycle hook called after the root run's team state and design refresh
/// have been persisted. `skip_native_seat` covers SuperAgent/Council seats;
/// `skip_run` covers maintenance, command and goal-control runs.
pub(crate) fn run_finished(
    app: &tauri::AppHandle,
    session_id: &str,
    run_id: &str,
    options: RunFinishedOptions,
) {
    if options.skip_native_seat || options.skip_run {
        return;
    }
    queue_and_deliver(
        app,
        session_id,
        run_id,
        options.successful,
        options.stopped,
        options.unresolved,
    );
}

/// Team Stop when the lead is already idle has no lead run end to report it, so
/// queue the same cancellation receipt from the persisted team generation.
pub(crate) fn team_control_finished(app: &tauri::AppHandle, session_id: &str, generation: u64) {
    let run_id = format!("team-control-g{generation}");
    queue_and_deliver(app, session_id, &run_id, false, true, false);
}

fn queue_and_deliver(
    app: &tauri::AppHandle,
    session_id: &str,
    run_id: &str,
    successful: bool,
    stopped: bool,
    unresolved: bool,
) {
    let store = app.state::<AppState>().store.clone();
    let receipt = {
        let Ok(store) = store.lock() else {
            return;
        };
        match record_completion(&store, session_id, run_id, successful, stopped, unresolved) {
            Ok(Some(receipt)) => Some(receipt),
            Ok(None) => None,
            Err(error) => {
                eprintln!("Task completion notice could not be queued: {}", sanitize_error(&error));
                None
            }
        }
    };
    let Some(receipt) = receipt else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let store = app.state::<AppState>().store.clone();
        let transport = AppTransport { store: store.clone() };
        let shutdown_app = app.clone();
        let shutdown = move || {
            shutdown_app
                .state::<AppState>()
                .shutdown
                .load(std::sync::atomic::Ordering::SeqCst)
                != 0
        };
        match deliver_receipt(&store, &receipt.id, &transport, &RealBackoff, &shutdown).await {
            Ok(Some(done)) if matches!(done.state.as_str(), "sent" | "failed" | "uncertain") => {
                emit_delivery(&app, &done);
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("Task completion delivery failed: {}", sanitize_error(&error));
            }
        }
    });
}

/// Called once from `defer_startup`, after bots and schedules have started.
pub(crate) fn startup_recovery(app: &tauri::AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let store = app.state::<AppState>().store.clone();
        let transport = AppTransport { store: store.clone() };
        let shutdown_app = app.clone();
        let shutdown = move || {
            shutdown_app
                .state::<AppState>()
                .shutdown
                .load(std::sync::atomic::Ordering::SeqCst)
                != 0
        };
        match recover_at_startup_with(&store, &transport, &RealBackoff, &shutdown).await {
            Ok(receipts) => {
                for receipt in receipts {
                    emit_delivery(&app, &receipt);
                }
            }
            Err(error) => {
                eprintln!("Task completion recovery failed: {}", sanitize_error(&error));
            }
        }
    });
}

#[tauri::command]
pub async fn task_completion_setting_get(
    state: State<'_, AppState>,
    scope: String,
    scope_id: Option<String>,
) -> Result<Option<Setting>> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    setting_get(&store, &scope, scope_id.as_deref())
}

#[tauri::command]
pub async fn task_completion_setting_set(
    state: State<'_, AppState>,
    scope: String,
    scope_id: Option<String>,
    enabled: bool,
    channel_id: String,
    thread: String,
    mention: Option<String>,
) -> Result<Setting> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    set_setting(
        &store,
        &scope,
        scope_id.as_deref(),
        enabled,
        &channel_id,
        &thread,
        mention.as_deref(),
    )
}

#[tauri::command]
pub async fn task_completion_resolved(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Option<ResolvedSetting>> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    resolve(&store, &session_id)
}

#[tauri::command]
pub async fn task_completion_deliveries(
    state: State<'_, AppState>,
    session_id: Option<String>,
    limit: Option<i64>,
) -> Result<Vec<Receipt>> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    list_receipts(&store, session_id.as_deref(), limit.unwrap_or(100))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard};

    const TASK: &str = "abcdef12-3456-7890-abcd-ef1234567890";
    const THREAD: &str = "C123|1700.1";
    const CHANNEL: &str = "slack-1";
    const MENTION: &str = "UOWNER123";

    #[derive(Clone, Debug, PartialEq)]
    struct Sent {
        channel_id: String,
        thread: String,
        text: String,
        client_msg_id: String,
    }

    type SendHandler = Box<dyn Fn(usize, &Sent) -> PostResult + Send + Sync>;

    struct FakeTransport {
        sent: Arc<Mutex<Vec<Sent>>>,
        send: SendHandler,
    }

    impl Transport for FakeTransport {
        fn send<'a>(
            &'a self,
            channel_id: &'a str,
            thread: &'a str,
            text: &'a str,
            client_msg_id: &'a str,
        ) -> Pin<Box<dyn Future<Output = PostResult> + Send + 'a>> {
            let item = Sent {
                channel_id: channel_id.to_owned(),
                thread: thread.to_owned(),
                text: text.to_owned(),
                client_msg_id: client_msg_id.to_owned(),
            };
            let index = {
                let mut sent = self.sent.lock().unwrap();
                sent.push(item.clone());
                sent.len()
            };
            let result = (self.send)(index, &item);
            Box::pin(async move { result })
        }
    }

    fn fake_transport<F>(send: F) -> (FakeTransport, Arc<Mutex<Vec<Sent>>>)
    where
        F: Fn(usize, &Sent) -> PostResult + Send + Sync + 'static,
    {
        let sent = Arc::new(Mutex::new(Vec::new()));
        (FakeTransport { sent: sent.clone(), send: Box::new(send) }, sent)
    }

    fn scripted_transport(outcomes: Vec<PostResult>) -> (FakeTransport, Arc<Mutex<Vec<Sent>>>) {
        let outcomes = Arc::new(Mutex::new(VecDeque::from(outcomes)));
        fake_transport(move |_, _| {
            outcomes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| PostResult::Accepted("1700.99".into()))
        })
    }

    struct NoopBackoff {
        waits: Arc<Mutex<Vec<u32>>>,
    }

    impl NoopBackoff {
        fn new() -> (Self, Arc<Mutex<Vec<u32>>>) {
            let waits = Arc::new(Mutex::new(Vec::new()));
            (Self { waits: waits.clone() }, waits)
        }
    }

    impl Backoff for NoopBackoff {
        fn wait<'a>(&'a self, attempt: u32) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
            self.waits.lock().unwrap().push(attempt);
            Box::pin(async {})
        }
    }

    struct Fixture {
        store: Arc<Mutex<Store>>,
        generation: AtomicU64,
    }

    impl Fixture {
        fn new() -> Self {
            Self::open(std::path::Path::new(":memory:"))
        }

        fn open(path: &std::path::Path) -> Self {
            let store = Store::open(path).unwrap();
            upgrade(&store.db).unwrap();
            store
                .db
                .execute(
                    "INSERT INTO projects(id,name,path,display_name)
                     VALUES('project-1','folder-name','/private/SECRET_PATH/workspace','Panda Project')",
                    [],
                )
                .unwrap();
            store
                .db
                .execute(
                    "INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at,task_description)
                     VALUES(?1,'project-1','Ship the release','claude','sonnet','full','idle',1,1,'SECRET_TASK_DESCRIPTION')",
                    params![TASK],
                )
                .unwrap();
            store
                .db
                .execute(
                    "INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at)
                     VALUES('bot-thread-session','project-1','Bot thread','claude','sonnet','full','idle',1,1)",
                    [],
                )
                .unwrap();
            store
                .db
                .execute(
                    "INSERT INTO bots(id,name,project_id,provider,model,mode,created_at,updated_at)
                     VALUES('bot-1','Ops','project-1','claude','sonnet','full',1,1)",
                    [],
                )
                .unwrap();
            store
                .db
                .execute(
                    "INSERT INTO bot_channels(id,bot_id,kind,label,config,enabled,status,secret_names,created_at)
                     VALUES(?1,'bot-1','slack','Ops','{}',1,'','[\"token\",\"app_token\"]',1)",
                    params![CHANNEL],
                )
                .unwrap();
            store
                .db
                .execute(
                    "INSERT INTO bot_threads(bot_id,channel_id,external_id,session_id,updated_at)
                     VALUES('bot-1',?1,?2,'bot-thread-session',1)",
                    params![CHANNEL, THREAD],
                )
                .unwrap();
            store
                .db
                .execute(
                    "INSERT INTO bot_pairings(channel_id,sender_id,sender_name,status,code,created_at)
                     VALUES(?1,?2,'Owner','approved','0000',1)",
                    params![CHANNEL, MENTION],
                )
                .unwrap();
            Self { store: Arc::new(Mutex::new(store)), generation: AtomicU64::new(0) }
        }

        fn lock(&self) -> MutexGuard<'_, Store> {
            self.store.lock().unwrap()
        }

        fn task(&self, id: &str, title: &str) {
            let store = self.lock();
            store
                .db
                .execute(
                    "INSERT INTO sessions(id,project_id,title,provider,model,mode,status,created_at,updated_at)
                     VALUES(?1,'project-1',?2,'claude','sonnet','full','idle',1,1)",
                    params![id, title],
                )
                .unwrap();
        }

        fn enable_global(&self, mention: Option<&str>) {
            let store = self.lock();
            set_setting(&store, "global", None, true, CHANNEL, THREAD, mention).unwrap();
        }

        fn receipt(&self, id: &str) -> Receipt {
            let store = self.lock();
            read_receipt(&store, id).unwrap().unwrap()
        }

        fn receipts(&self, session_id: &str) -> Vec<Receipt> {
            let store = self.lock();
            list_receipts(&store, Some(session_id), 100).unwrap()
        }

        fn activity(&self) -> Vec<(String, String, String)> {
            let store = self.lock();
            let mut statement = store
                .db
                .prepare("SELECT kind,summary,detail FROM bot_activity ORDER BY id")
                .unwrap();
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        }

        fn store_team(&self, session_id: &str, status: &str, workers: Vec<(usize, &str, bool)>) -> u64 {
            let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
            let store = self.lock();
            let config = crate::architect::TeamConfig {
                auto: false,
                roster_only: false,
                name: None,
                workers: vec![],
                catalog: vec![],
                max_parallel: 0,
                max_rounds: 0,
                max_assignments: 0,
                workspace: "shared".into(),
                summary_limit: 0,
                lead_guidance: None,
                council: None,
                design_mode: None,
            };
            let mut team = crate::architect::new_team(session_id.to_owned(), config);
            team.status = status.to_owned();
            team.generation = generation;
            for (index, worker_status, abandoned) in workers {
                let worker: crate::architect::Worker = serde_json::from_value(json!({
                    "id": format!("w{index}"),
                    "sessionId": format!("worker-session-{index}"),
                    "name": format!("Worker {index}"),
                    "profileId": "profile",
                    "provider": "claude",
                    "model": "sonnet",
                    "status": worker_status,
                    "assignment": "Work",
                    "summary": "",
                    "dependsOn": [],
                    "files": [],
                    "attempt": 1,
                    "createdAt": 1,
                    "updatedAt": 1,
                    "abandoned": abandoned
                }))
                .unwrap();
                team.workers.push(worker);
            }
            let content = serde_json::to_string(&team).unwrap();
            store
                .db
                .execute(
                    "INSERT INTO architect_teams(session_id,content) VALUES(?1,?2)
                     ON CONFLICT(session_id) DO UPDATE SET content=excluded.content",
                    params![session_id, content],
                )
                .unwrap();
            generation
        }
    }

    #[test]
    fn ordinary_outcome_classes_cover_all_states() {
        assert_eq!(ordinary_outcome(false, false, true, false), Outcome::Success);
        assert_eq!(ordinary_outcome(false, false, false, false), Outcome::Failure);
        assert_eq!(ordinary_outcome(false, true, true, false), Outcome::Blocked);
        assert_eq!(ordinary_outcome(true, true, true, false), Outcome::Blocked);
        assert_eq!(ordinary_outcome(true, false, true, false), Outcome::Cancelled);
        assert_eq!(ordinary_outcome(false, false, true, true), Outcome::Blocked);

        let fixture = Fixture::new();
        fixture.enable_global(None);
        fixture.lock().db.execute(
            "UPDATE sessions SET goal_state='{\"status\":\"blocked\"}' WHERE id=?1",
            [TASK],
        ).unwrap();
        let receipt = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-goal", true, false, false).unwrap().unwrap()
        };
        assert_eq!(receipt.outcome, "blocked");
    }

    #[test]
    fn sanitize_error_redacts_bearer_tokens_and_following_word() {
        let cleaned = sanitize_error("Authorization: Bearer SECRETVALUE");
        assert!(!cleaned.contains("SECRETVALUE"), "{cleaned}");
        assert!(cleaned.contains("[redacted]"), "{cleaned}");
        let inline = sanitize_error("failed bearer:SECRETVALUE");
        assert!(!inline.contains("SECRETVALUE"), "{inline}");
        assert!(inline.contains("[redacted]"), "{inline}");
        let punctuation = sanitize_error("Bearer, SECRETVALUE");
        assert!(!punctuation.contains("SECRETVALUE"), "{punctuation}");
    }

    #[test]
    fn upgrade_migrates_old_receipt_check_to_allow_uncertain_without_losing_rows() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let receipt = {
            let store = fixture.lock();
            let receipt =
                record_completion(&store, TASK, "run-upgrade-uncertain", true, false, false).unwrap().unwrap();
            store
                .db
                .execute_batch(
                    "ALTER TABLE extended_task_completion_receipts RENAME TO receipts_old;
                     CREATE TABLE extended_task_completion_receipts(
                        id TEXT PRIMARY KEY,
                        run_key TEXT NOT NULL UNIQUE,
                        session_id TEXT NOT NULL,
                        project_id TEXT NOT NULL,
                        scope TEXT NOT NULL,
                        scope_id TEXT NOT NULL,
                        channel_id TEXT NOT NULL,
                        thread TEXT NOT NULL,
                        outcome TEXT NOT NULL,
                        text TEXT NOT NULL,
                        state TEXT NOT NULL CHECK(state IN ('pending','sending','sent','failed')),
                        attempts INTEGER NOT NULL DEFAULT 0,
                        last_error TEXT NOT NULL DEFAULT '',
                        slack_ts TEXT NOT NULL DEFAULT '',
                        created_at INTEGER NOT NULL,
                        updated_at INTEGER NOT NULL
                     );
                     INSERT INTO extended_task_completion_receipts SELECT * FROM receipts_old;
                     DROP TABLE receipts_old;",
                )
                .unwrap();
            assert!(store
                .db
                .execute(
                    "UPDATE extended_task_completion_receipts SET state='uncertain' WHERE id=?1",
                    [&receipt.id],
                )
                .is_err());
            receipt
        };
        {
            let store = fixture.lock();
            upgrade(&store.db).unwrap();
            let preserved = read_receipt(&store, &receipt.id).unwrap().unwrap();
            assert_eq!(preserved.run_key, receipt.run_key);
            assert_eq!(preserved.text, receipt.text);
            assert_eq!(preserved.state, "pending");
            store
                .db
                .execute(
                    "UPDATE extended_task_completion_receipts SET state='uncertain', last_error='interrupted' WHERE id=?1",
                    [&receipt.id],
                )
                .unwrap();
            assert_eq!(read_receipt(&store, &receipt.id).unwrap().unwrap().state, "uncertain");
            upgrade(&store.db).unwrap();
            assert_eq!(read_receipt(&store, &receipt.id).unwrap().unwrap().state, "uncertain");
        }
    }

    #[test]
    fn store_open_recreates_missing_task_completion_tables_without_bots_startup() {
        let directory = std::env::temp_dir()
            .join(format!("pandacode-task-completion-{}", crate::storage::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("store.sqlite");
        {
            let store = Store::open(&path).unwrap();
            store
                .db
                .execute_batch(
                    "DROP TABLE extended_task_completion_receipts;
                     DROP TABLE extended_task_completion_settings;",
                )
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert!(get_setting(&store, "global", "global").unwrap().is_none());
        let saved = set_setting(&store, "global", None, false, "", "", None).unwrap();
        assert!(!saved.enabled);
        assert!(get_setting(&store, "global", "global").unwrap().is_some());
        assert!(list_receipts(&store, None, 10).unwrap().is_empty());
        upgrade(&store.db).unwrap();
        let count_tables = || -> i64 {
            store
                .db
                .query_row(
                    "SELECT count(*) FROM sqlite_schema
                     WHERE type='table' AND name IN (
                         'extended_task_completion_receipts',
                         'extended_task_completion_settings'
                     )",
                    [],
                    |row| row.get(0),
                )
                .unwrap()
        };
        assert_eq!(count_tables(), 2);
        crate::bots::upgrade_schema(&store.db).unwrap();
        crate::bots::upgrade_schema(&store.db).unwrap();
        assert_eq!(count_tables(), 2);
        assert!(!get_setting(&store, "global", "global").unwrap().unwrap().enabled);
        drop(store);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn team_worker_and_active_lead_do_not_emit_but_terminal_team_does() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        fixture.task("worker-session-1", "Worker task");
        {
            let store = fixture.lock();
            store.db.execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id)
                 VALUES(?1,'w1','worker-session-1')",
                [TASK],
            ).unwrap();
            assert!(record_completion(&store, "worker-session-1", "run-worker", true, false, false).unwrap().is_none());
            assert!(record_completion(&store, "bot-thread-session", "run-bot", true, false, false).unwrap().is_none());
        }

        fixture.store_team(TASK, "running", vec![(1, "completed", false)]);
        {
            let store = fixture.lock();
            assert!(record_completion(&store, TASK, "run-active", true, false, false).unwrap().is_none());
        }
        fixture.store_team(TASK, "completed", vec![(1, "running", false)]);
        {
            let store = fixture.lock();
            assert!(record_completion(&store, TASK, "run-unsettled", true, false, false).unwrap().is_none());
        }
        fixture.store_team(TASK, "completed", vec![(1, "completed", false)]);
        let review = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-review", true, false, false).unwrap().unwrap()
        };
        assert_eq!(review.outcome, "review");

        for (status, stopped, expected, run) in [
            ("failed", false, "failure", "run-failed"),
            ("paused", false, "blocked", "run-paused"),
            ("paused", true, "cancelled", "run-paused-stopped"),
            ("stopped", false, "blocked", "run-stopped"),
            ("stopped", true, "cancelled", "run-stopped-stopped"),
        ] {
            fixture.store_team(TASK, status, vec![(1, "completed", false)]);
            let receipt = {
                let store = fixture.lock();
                record_completion(&store, TASK, run, true, stopped, false).unwrap().unwrap()
            };
            assert_eq!(receipt.outcome, expected, "status={status} stopped={stopped}");
        }
    }

    #[tokio::test]
    async fn duplicate_run_key_inserts_and_sends_once() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let first = {
            let store = fixture.lock();
            let first = record_completion(&store, TASK, "run-dup", true, false, false).unwrap().unwrap();
            assert!(record_completion(&store, TASK, "run-dup", true, false, false).unwrap().is_none());
            first
        };
        assert_eq!(fixture.receipts(TASK).len(), 1);
        let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1700.2".into())]);
        let (backoff, _) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &first.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.state, "sent");
        assert_eq!(done.slack_ts, "1700.2");
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].client_msg_id, first.id);
        assert_eq!(sent[0].channel_id, CHANNEL);
        assert_eq!(sent[0].thread, THREAD);
    }

    #[tokio::test]
    async fn retries_fail_twice_then_succeed() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let receipt = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-retry", true, false, false).unwrap().unwrap()
        };
        let (transport, sent) = fake_transport(|index, _| {
            if index <= 2 {
                PostResult::Rejected("temporary failure".into())
            } else {
                PostResult::Accepted("1700.3".into())
            }
        });
        let (backoff, waits) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sent.lock().unwrap().len(), 3);
        assert_eq!(*waits.lock().unwrap(), vec![1, 2]);
        assert_eq!(done.state, "sent");
        assert_eq!(done.attempts, 3);
        assert_eq!(done.slack_ts, "1700.3");
        assert!(fixture.activity().is_empty());
    }

    #[tokio::test]
    async fn exhausted_retries_mark_failed_with_visible_sanitized_error() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let receipt = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-exhausted", true, false, false).unwrap().unwrap()
        };
        let (transport, sent) = fake_transport(|_, _| {
            PostResult::Rejected("Slack rejected xoxb-SECRETTOKEN123 response".into())
        });
        let (backoff, waits) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sent.lock().unwrap().len(), 3);
        assert_eq!(*waits.lock().unwrap(), vec![1, 2]);
        assert_eq!(done.state, "failed");
        assert_eq!(done.attempts, 3);
        assert!(done.last_error.len() <= MAX_ERROR);
        assert!(done.last_error.contains("[redacted]"), "{}", done.last_error);
        assert!(!done.last_error.contains("SECRETTOKEN"));
        let activity = fixture.activity();
        assert_eq!(activity.len(), 1);
        assert_eq!(activity[0].0, "error");
        assert!(!activity[0].1.contains("SECRETTOKEN"));
        assert!(!activity[0].2.contains("SECRETTOKEN"));
        assert!(!activity[0].2.contains(&done.text));
    }

    #[tokio::test]
    async fn startup_recovery_resumes_pending_once_and_marks_interrupted_sending_uncertain() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let (pending, interrupted, failed) = {
            let store = fixture.lock();
            let pending = record_completion(&store, TASK, "run-pending", true, false, false).unwrap().unwrap();
            let interrupted = record_completion(&store, TASK, "run-interrupted", true, false, false).unwrap().unwrap();
            let failed = record_completion(&store, TASK, "run-already-failed", true, false, false).unwrap().unwrap();
            store.db.execute(
                "UPDATE extended_task_completion_receipts SET state='sending',attempts=1 WHERE id=?1",
                [&interrupted.id],
            ).unwrap();
            store.db.execute(
                "UPDATE extended_task_completion_receipts SET state='failed',attempts=3,last_error='already failed' WHERE id=?1",
                [&failed.id],
            ).unwrap();
            (pending, interrupted, failed)
        };
        let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1700.4".into())]);
        let (backoff, _) = NoopBackoff::new();
        let terminal = recover_at_startup_with(&fixture.store, &transport, &backoff, &|| false)
            .await
            .unwrap();
        assert_eq!(terminal.len(), 2);
        {
            let sent = sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].client_msg_id, pending.id);
        }
        let pending_after = fixture.receipt(&pending.id);
        assert_eq!(pending_after.state, "sent");
        assert_eq!(pending_after.slack_ts, "1700.4");
        let interrupted_after = fixture.receipt(&interrupted.id);
        assert_eq!(interrupted_after.state, "uncertain");
        assert!(interrupted_after.last_error.contains("interrupted"), "{}", interrupted_after.last_error);
        assert_eq!(interrupted_after.slack_ts, "");
        let activity = fixture.activity();
        assert_eq!(activity.len(), 1);
        assert!(activity[0].1.contains("interrupted"));
        assert!(activity[0].2.contains("\"state\":\"uncertain\""), "{}", activity[0].2);
        assert_eq!(terminal.iter().filter(|receipt| receipt.state == "uncertain").count(), 1);

        let terminal_again = recover_at_startup_with(&fixture.store, &transport, &backoff, &|| false)
            .await
            .unwrap();
        assert!(terminal_again.is_empty());
        assert_eq!(sent.lock().unwrap().len(), 1);
        assert_eq!(fixture.receipt(&pending.id).state, "sent");
        assert_eq!(fixture.receipt(&interrupted.id).state, "uncertain");
        assert_eq!(fixture.receipt(&failed.id).state, "failed");
        assert_eq!(fixture.activity().len(), 1);
    }

    #[test]
    fn slack_ack_validation_and_response_classification() {
        let max_valid = format!("1.{}", "0".repeat(30));
        assert_eq!(max_valid.len(), slack::MAX_SLACK_TS_LEN);
        for valid in ["1700.123", "0.0", max_valid.as_str()] {
            assert!(slack::valid_slack_ts(valid), "valid {valid:?}");
        }
        let overlong = format!("1.{}", "0".repeat(31));
        for invalid in [
            "",
            "no",
            "  ",
            "abc",
            "1.2.3",
            "1700.",
            ".123",
            "1700",
            "17a0.1",
            "1700.1 ",
            "1700.1\n",
            "1700.1\u{7}",
            "-1.2",
            overlong.as_str(),
        ] {
            assert!(!slack::valid_slack_ts(invalid), "invalid {invalid:?}");
        }

        assert_eq!(
            slack::classify_post_response(
                &json!({"ok": true, "ts": "1700.123", "channel": "C123"}),
                "C123"
            ),
            PostResult::Accepted("1700.123".into())
        );
        for response in [
            json!({"ok": true}),
            json!({"ok": true, "ts": ""}),
            json!({"ok": true, "ts": "abc"}),
            json!({"ok": true, "ts": "1.2.3"}),
            json!({"ok": true, "ts": 1700}),
            json!({"ok": true, "ts": "1700.123", "channel": "C999"}),
            json!({"ok": true, "ts": "1700.123", "channel": 42}),
            json!({"ts": "1700.123"}),
            json!({"ok": "yes", "ts": "1700.123"}),
        ] {
            assert!(
                matches!(slack::classify_post_response(&response, "C123"), PostResult::Uncertain(_)),
                "expected uncertain for {response}"
            );
        }
        match slack::classify_post_response(
            &json!({"ok": false, "error": "channel_not_found", "ts": "1700.123"}),
            "C123",
        ) {
            PostResult::Rejected(error) => assert!(error.contains("channel_not_found"), "{error}"),
            other => panic!("expected rejected, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn invalid_ack_never_marks_sent_and_is_uncertain() {
        let bad_acks = [
            "".to_owned(),
            "no".to_owned(),
            "  ".to_owned(),
            "abc".to_owned(),
            "1.2.3".to_owned(),
            "1700.1\u{7}".to_owned(),
            format!("1.{}", "0".repeat(31)),
            "1700.1 ".to_owned(),
        ];
        for (index, bad) in bad_acks.into_iter().enumerate() {
            let fixture = Fixture::new();
            fixture.enable_global(None);
            let run = format!("run-bad-ack-{index}");
            let receipt = {
                let store = fixture.lock();
                record_completion(&store, TASK, &run, true, false, false).unwrap().unwrap()
            };
            let (transport, sent) = scripted_transport(vec![PostResult::Accepted(bad.clone())]);
            let (backoff, waits) = NoopBackoff::new();
            let done = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(done.state, "uncertain", "{bad:?}");
            assert_eq!(done.attempts, 1, "{bad:?}");
            assert_eq!(done.slack_ts, "", "{bad:?}");
            assert!(done.last_error.len() <= MAX_ERROR, "{}", done.last_error);
            assert_eq!(sent.lock().unwrap().len(), 1, "{bad:?}");
            assert!(waits.lock().unwrap().is_empty(), "{bad:?}");
            let activity = fixture.activity();
            assert_eq!(activity.len(), 1, "{bad:?}");
            assert!(activity[0].2.contains("\"state\":\"uncertain\""), "{}", activity[0].2);

            {
                let store = fixture.lock();
                assert!(
                    record_completion(&store, TASK, &run, true, false, false).unwrap().is_none(),
                    "{bad:?}"
                );
                assert_eq!(list_receipts(&store, Some(TASK), 100).unwrap().len(), 1, "{bad:?}");
            }
            let again = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(again.state, "uncertain", "{bad:?}");
            assert_eq!(sent.lock().unwrap().len(), 1, "{bad:?}");
            let recovered = recover_at_startup_with(&fixture.store, &transport, &backoff, &|| false)
                .await
                .unwrap();
            assert!(recovered.is_empty(), "{bad:?}");
            assert_eq!(sent.lock().unwrap().len(), 1, "{bad:?}");
            assert_eq!(fixture.receipt(&receipt.id).state, "uncertain", "{bad:?}");
            assert_eq!(fixture.activity().len(), 1, "{bad:?}");
        }
    }

    #[tokio::test]
    async fn ambiguous_acceptance_is_uncertain_sent_once_without_retry_or_resend() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let receipt = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-ambiguous", true, false, false).unwrap().unwrap()
        };
        let (transport, sent) = fake_transport(|_, _| {
            PostResult::Uncertain("network timeout xoxb-SECRETTOKEN response".into())
        });
        let (backoff, waits) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.state, "uncertain");
        assert_eq!(done.attempts, 1);
        assert_eq!(done.slack_ts, "");
        assert!(sent.lock().unwrap().len() == 1);
        assert!(waits.lock().unwrap().is_empty());
        assert!(done.last_error.contains("[redacted]"), "{}", done.last_error);
        assert!(!done.last_error.contains("SECRETTOKEN"));
        assert!(done.last_error.len() <= MAX_ERROR);
        let activity = fixture.activity();
        assert_eq!(activity.len(), 1);
        assert!(!activity[0].1.contains("SECRETTOKEN"));
        assert!(!activity[0].2.contains("SECRETTOKEN"));
        assert!(activity[0].2.contains("\"state\":\"uncertain\""), "{}", activity[0].2);

        {
            let store = fixture.lock();
            assert!(record_completion(&store, TASK, "run-ambiguous", true, false, false).unwrap().is_none());
            assert_eq!(list_receipts(&store, Some(TASK), 100).unwrap().len(), 1);
        }
        let again = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again.state, "uncertain");
        assert_eq!(sent.lock().unwrap().len(), 1);
        assert!(waits.lock().unwrap().is_empty());
        let recovered = recover_at_startup_with(&fixture.store, &transport, &backoff, &|| false)
            .await
            .unwrap();
        assert!(recovered.is_empty());
        assert_eq!(sent.lock().unwrap().len(), 1);
        assert_eq!(fixture.receipt(&receipt.id).state, "uncertain");
        assert_eq!(fixture.activity().len(), 1);
    }

    #[tokio::test]
    async fn reopen_keeps_uncertain_terminal_and_does_not_resend() {
        let directory = std::env::temp_dir()
            .join(format!("pandacode-task-completion-uncertain-{}", crate::storage::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("store.sqlite");
        let receipt_id;
        {
            let fixture = Fixture::open(&path);
            fixture.enable_global(None);
            let receipt = {
                let store = fixture.lock();
                record_completion(&store, TASK, "run-reopen-uncertain", true, false, false)
                    .unwrap()
                    .unwrap()
            };
            receipt_id = receipt.id.clone();
            let (transport, sent) = fake_transport(|_, _| PostResult::Uncertain("timeout".into()));
            let (backoff, _) = NoopBackoff::new();
            let done = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(done.state, "uncertain");
            assert_eq!(sent.lock().unwrap().len(), 1);
        }
        {
            let store = Arc::new(Mutex::new(Store::open(&path).unwrap()));
            let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1700.55".into())]);
            let (backoff, _) = NoopBackoff::new();
            let recovered = recover_at_startup_with(&store, &transport, &backoff, &|| false)
                .await
                .unwrap();
            assert!(recovered.is_empty());
            assert!(sent.lock().unwrap().is_empty());
            {
                let store = store.lock().unwrap();
                assert_eq!(read_receipt(&store, &receipt_id).unwrap().unwrap().state, "uncertain");
                assert!(record_completion(&store, TASK, "run-reopen-uncertain", true, false, false)
                    .unwrap()
                    .is_none());
                assert_eq!(list_receipts(&store, Some(TASK), 100).unwrap().len(), 1);
            }
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn definite_rejection_retries_then_ambiguous_result_stops_without_retry() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let receipt = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-reject-then-uncertain", true, false, false)
                .unwrap()
                .unwrap()
        };
        let (transport, sent) = fake_transport(|index, _| match index {
            1 => PostResult::Rejected("Slack: ratelimited".into()),
            2 => PostResult::Uncertain("timeout after retry".into()),
            _ => PostResult::Accepted("1700.77".into()),
        });
        let (backoff, waits) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sent.lock().unwrap().len(), 2);
        assert_eq!(*waits.lock().unwrap(), vec![1]);
        assert_eq!(done.state, "uncertain");
        assert_eq!(done.attempts, 2);
        assert_eq!(done.slack_ts, "");
        assert!(done.last_error.contains("timeout after retry"), "{}", done.last_error);
        let activity = fixture.activity();
        assert_eq!(activity.len(), 1);
        assert!(activity[0].2.contains("\"state\":\"uncertain\""), "{}", activity[0].2);
    }

    #[test]
    fn scope_precedence_and_explicit_disabled_row() {
        let fixture = Fixture::new();
        {
            let store = fixture.lock();
            assert!(resolve(&store, TASK).unwrap().is_none());
            set_setting(&store, "global", None, true, CHANNEL, THREAD, None).unwrap();
            let resolved = resolve(&store, TASK).unwrap().unwrap();
            assert_eq!((resolved.scope.as_str(), resolved.enabled), ("global", true));

            set_setting(&store, "project", Some("project-1"), true, CHANNEL, THREAD, None).unwrap();
            let resolved = resolve(&store, TASK).unwrap().unwrap();
            assert_eq!(resolved.scope, "project");

            set_setting(&store, "task", Some(TASK), true, CHANNEL, THREAD, None).unwrap();
            let resolved = resolve(&store, TASK).unwrap().unwrap();
            assert_eq!((resolved.scope.as_str(), resolved.scope_id.as_str()), ("task", TASK));

            let disabled = set_setting(&store, "task", Some(TASK), false, "", "", None).unwrap();
            assert!(!disabled.enabled);
            assert!(!resolve(&store, TASK).unwrap().unwrap().enabled);
            assert!(record_completion(&store, TASK, "run-disabled", true, false, false).unwrap().is_none());
            assert!(list_receipts(&store, Some(TASK), 100).unwrap().is_empty());

            store.db.execute(
                "DELETE FROM extended_task_completion_settings WHERE scope='task' AND scope_id=?1",
                [TASK],
            ).unwrap();
            let resolved = resolve(&store, TASK).unwrap().unwrap();
            assert_eq!(resolved.scope, "project");

            set_setting(&store, "project", Some("project-1"), false, "", "", None).unwrap();
            assert!(!resolve(&store, TASK).unwrap().unwrap().enabled);
            store.db.execute(
                "DELETE FROM extended_task_completion_settings WHERE scope='project' AND scope_id='project-1'",
                [],
            ).unwrap();
            let resolved = resolve(&store, TASK).unwrap().unwrap();
            assert_eq!(resolved.scope, "global");

            set_setting(&store, "global", None, false, "", "", None).unwrap();
            assert!(!resolve(&store, TASK).unwrap().unwrap().enabled);
            let fetched = setting_get(&store, "global", None).unwrap().unwrap();
            assert_eq!(fetched.scope_id, "global");
            assert!(!fetched.enabled);
        }
    }

    #[tokio::test]
    async fn rejects_unauthorized_destinations_and_revalidates_before_send() {
        let fixture = Fixture::new();
        let disabled_channel = {
            let store = fixture.lock();
            assert!(set_setting(&store, "global", None, true, "missing-channel", THREAD, None).is_err());
            store.db.execute(
                "INSERT INTO bot_channels(id,bot_id,kind,label,config,enabled,status,secret_names,created_at)
                 VALUES('telegram-1','bot-1','telegram','TG','{}',1,'','[\"token\"]',1)",
                [],
            ).unwrap();
            assert!(set_setting(&store, "global", None, true, "telegram-1", THREAD, None).is_err());
            store.db.execute("UPDATE bot_channels SET enabled=0 WHERE id=?1", [CHANNEL]).unwrap();
            assert!(set_setting(&store, "global", None, true, CHANNEL, THREAD, None).is_err());
            store.db.execute("UPDATE bot_channels SET enabled=1 WHERE id=?1", [CHANNEL]).unwrap();
            store.db.execute("UPDATE bot_channels SET secret_names='[\"app_token\"]' WHERE id=?1", [CHANNEL]).unwrap();
            assert!(set_setting(&store, "global", None, true, CHANNEL, THREAD, None).is_err());
            store.db.execute("UPDATE bot_channels SET secret_names='[\"token\",\"app_token\"]' WHERE id=?1", [CHANNEL]).unwrap();
            assert!(set_setting(&store, "global", None, true, CHANNEL, "C123|missing", None).is_err());
            assert!(set_setting(&store, "global", None, true, CHANNEL, THREAD, Some("UOTHER123")).is_err());
            assert!(set_setting(&store, "global", None, true, CHANNEL, THREAD, Some("<@UOWNER123>")).is_err());
            set_setting(&store, "global", None, true, CHANNEL, THREAD, Some(MENTION)).unwrap();

            // Revalidation: disable the channel after queueing, no send.
            let disabled_channel = record_completion(&store, TASK, "run-disabled-channel", true, false, false).unwrap().unwrap();
            store.db.execute("UPDATE bot_channels SET enabled=0 WHERE id=?1", [CHANNEL]).unwrap();
            disabled_channel
        };
        let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1700.5".into())]);
        let (backoff, _) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &disabled_channel.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.state, "failed");
        assert!(sent.lock().unwrap().is_empty());
        assert!(done.last_error.contains("channel"), "{}", done.last_error);

        let revoked_mention = {
            let store = fixture.lock();
            store.db.execute("UPDATE bot_channels SET enabled=1 WHERE id=?1", [CHANNEL]).unwrap();
            let revoked_mention = record_completion(&store, TASK, "run-revoked-mention", true, false, false).unwrap().unwrap();
            store.db.execute(
                "INSERT INTO bot_pairings(channel_id,sender_id,sender_name,status,code,created_at)
                 VALUES(?1,'USECOND123','Other','approved','0001',1)",
                [CHANNEL],
            ).unwrap();
            store.db.execute(
                "DELETE FROM bot_pairings WHERE channel_id=?1 AND sender_id=?2",
                params![CHANNEL, MENTION],
            ).unwrap();
            revoked_mention
        };
        let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1700.6".into())]);
        let (backoff, _) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &revoked_mention.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.state, "failed");
        assert!(sent.lock().unwrap().is_empty());
        assert!(done.last_error.contains("mention"), "{}", done.last_error);

        let queued = {
            let store = fixture.lock();
            store.db.execute(
                "INSERT INTO bot_pairings(channel_id,sender_id,sender_name,status,code,created_at)
                 VALUES(?1,?2,'Owner','approved','0000',1)",
                params![CHANNEL, MENTION],
            ).unwrap();
            // Revalidation: disable the setting after queueing, no send.
            let queued = record_completion(&store, TASK, "run-setting-disabled", true, false, false).unwrap().unwrap();
            set_setting(&store, "global", None, false, "", "", None).unwrap();
            queued
        };
        let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1700.7".into())]);
        let (backoff, _) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &queued.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.state, "failed");
        assert!(sent.lock().unwrap().is_empty());
        assert!(done.last_error.contains("enabled"), "{}", done.last_error);

        let queued = {
            let store = fixture.lock();
            set_setting(&store, "global", None, true, CHANNEL, THREAD, None).unwrap();
            store.db.execute("DELETE FROM bot_pairings WHERE channel_id=?1", [CHANNEL]).unwrap();
            record_completion(&store, TASK, "run-no-pairing", true, false, false).unwrap().unwrap()
        };
        let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1700.8".into())]);
        let (backoff, _) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &queued.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.state, "failed");
        assert!(sent.lock().unwrap().is_empty());
        assert!(done.last_error.contains("pairing"), "{}", done.last_error);
        assert!(!fixture.activity().is_empty());
    }

    #[test]
    fn detached_bot_threads_do_not_emit_task_completion() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        fixture.task("detached-bot-session", "Detached bot task");
        let store = fixture.lock();
        store
            .db
            .execute(
                "INSERT INTO bot_detached_threads(session_id,bot_id)
                 VALUES('detached-bot-session','bot-1')",
                [],
            )
            .unwrap();
        assert!(record_completion(&store, "detached-bot-session", "run-detached", true, false, false)
            .unwrap()
            .is_none());
        assert!(list_receipts(&store, Some("detached-bot-session"), 100).unwrap().is_empty());
    }

    #[tokio::test]
    async fn effective_scope_disable_fails_queued_receipt_without_send() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let queued = {
            let store = fixture.lock();
            let receipt = record_completion(&store, TASK, "run-scope-override", true, false, false)
                .unwrap()
                .unwrap();
            set_setting(&store, "task", Some(TASK), false, "", "", None).unwrap();
            receipt
        };
        let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1710.2".into())]);
        let (backoff, _) = NoopBackoff::new();
        let done = deliver_receipt(&fixture.store, &queued.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.state, "failed");
        assert!(sent.lock().unwrap().is_empty());
        assert!(done.last_error.contains("setting/destination changed"), "{}", done.last_error);
        assert!(!fixture.activity().is_empty());
    }

    #[test]
    fn team_control_key_records_cancellation_once() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let generation = fixture.store_team(TASK, "paused", vec![(1, "stopped", false)]);
        let store = fixture.lock();
        let receipt = record_completion(&store, TASK, "team-control-g2", false, true, false)
            .unwrap()
            .unwrap();
        assert_eq!(receipt.run_key, format!("{TASK}:team-settlement-g{generation}"));
        assert_eq!(receipt.outcome, "cancelled");
        assert!(record_completion(&store, TASK, "team-control-g2", false, true, false)
            .unwrap()
            .is_none());
        assert!(record_completion(&store, TASK, "lead-run-end", true, false, false)
            .unwrap()
            .is_none());
    }

    #[test]
    fn lead_run_end_after_team_stop_shares_settlement_key() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let generation = fixture.store_team(TASK, "paused", vec![(1, "stopped", false)]);
        let store = fixture.lock();
        let stopped = record_completion(&store, TASK, "team-control-g7", false, true, false)
            .unwrap()
            .unwrap();
        assert_eq!(stopped.run_key, format!("{TASK}:team-settlement-g{generation}"));
        assert_eq!(stopped.outcome, "cancelled");
        assert!(record_completion(&store, TASK, "run-lead-end", true, false, false)
            .unwrap()
            .is_none());
        assert_eq!(list_receipts(&store, Some(TASK), 100).unwrap().len(), 1);
    }

    #[test]
    fn slack_markup_in_pr_state_is_escaped_and_names_are_omitted() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let store = fixture.lock();
        const RAW_TITLE_SENTINEL: &str = "TITLE_SENTINEL_Q7X";
        const RAW_PROJECT_SENTINEL: &str = "PROJECT_SENTINEL_K3M";
        store
            .db
            .execute(
                "UPDATE sessions SET title=?2 WHERE id=?1",
                params![
                    TASK,
                    format!("{RAW_TITLE_SENTINEL} <@UOTHER> <!channel> & <!here>")
                ],
            )
            .unwrap();
        store
            .db
            .execute(
                "UPDATE projects SET display_name=?1 WHERE id='project-1'",
                params![
                    format!("{RAW_PROJECT_SENTINEL} <@UOTHER> & <!channel> <!here>")
                ],
            )
            .unwrap();
        store
            .db
            .execute(
                "INSERT INTO task_links(session_id,kind,number,url,title,state,checked_at)
                 VALUES(?1,'pull',42,'https://example.invalid/pr','PR','<!channel>&<@UOTHER><!here>',1)",
                [TASK],
            )
            .unwrap();
        let receipt = record_completion(&store, TASK, "run-escape", true, false, false)
            .unwrap()
            .unwrap();
        assert!(!receipt.text.contains(RAW_TITLE_SENTINEL), "{}", receipt.text);
        assert!(!receipt.text.contains(RAW_PROJECT_SENTINEL), "{}", receipt.text);
        assert!(
            receipt
                .text
                .contains("Linked PR: #42 (&lt;!channel&gt;&amp;&lt;@UOTHER&gt;&lt;!here&gt;)"),
            "{}",
            receipt.text
        );
        assert!(!receipt.text.contains("<@UOTHER>"));
        assert!(!receipt.text.contains("<!channel>"));
        assert!(!receipt.text.contains("<!here>"));
        assert!(receipt.text.contains("Project ref:"), "{}", receipt.text);
        let project_ref = opaque_ref_value(&receipt.text, "Project ref");
        assert_opaque_ref(&project_ref, "project");
    }

    #[test]
    fn approved_configured_mention_renders_raw_at_start() {
        let fixture = Fixture::new();
        fixture.enable_global(Some(MENTION));
        let receipt = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-mention-raw", true, false, false)
                .unwrap()
                .unwrap()
        };
        assert!(receipt.text.starts_with(&format!("<@{}> ", MENTION)), "{}", receipt.text);
        assert!(receipt.text.contains("Task ref: task-"), "{}", receipt.text);
        assert!(receipt.text.contains("Run ref: run-"), "{}", receipt.text);
        assert!(receipt.text.contains("Project ref: project-"), "{}", receipt.text);
        assert!(!receipt.text.contains("Ship the release"), "{}", receipt.text);
    }

    #[test]
    fn unauthorized_mention_is_omitted_from_rendered_message() {
        let fixture = Fixture::new();
        fixture.enable_global(Some(MENTION));
        {
            let store = fixture.lock();
            store
                .db
                .execute("DELETE FROM bot_pairings WHERE channel_id=?1", [CHANNEL])
                .unwrap();
            let receipt = record_completion(&store, TASK, "run-mention-revoked", true, false, false)
                .unwrap()
                .unwrap();
            assert!(!receipt.text.contains("<@"), "{}", receipt.text);
            assert!(!receipt.text.contains(MENTION), "{}", receipt.text);
        }
    }

    fn opaque_ref_value(text: &str, label: &str) -> String {
        let prefix = format!("{label}: ");
        text.lines()
            .find_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
            .unwrap_or_else(|| panic!("missing {label} in {text}"))
    }

    fn assert_opaque_ref(value: &str, prefix: &str) {
        let hex = value
            .strip_prefix(&format!("{prefix}-"))
            .unwrap_or_else(|| panic!("expected {prefix}- ref, got {value}"));
        assert_eq!(hex.len(), REF_HEX_LEN, "{value}");
        assert!(
            hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{value}"
        );
    }

    #[tokio::test]
    async fn message_is_privacy_bounded_and_includes_pr_only_when_present() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let long_title = "L".repeat(200);
        let long_project = "P".repeat(150);
        {
            let store = fixture.lock();
            store.db.execute("UPDATE sessions SET title=?2 WHERE id=?1", params![TASK, long_title]).unwrap();
            store.db.execute(
                "UPDATE projects SET display_name=?1 WHERE id='project-1'",
                params![long_project],
            ).unwrap();
            store.db.execute(
                "INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'user','SECRET_PROMPT_MARKER',1)",
                [TASK],
            ).unwrap();
            store.db.execute(
                "INSERT INTO task_links(session_id,kind,number,url,title,state,checked_at)
                 VALUES(?1,'pull',42,'https://example.invalid/SECRET_PR_URL','SECRET_PR_TITLE','open',1)",
                [TASK],
            ).unwrap();
            let receipt = record_completion(&store, TASK, "run-privacy", true, false, false).unwrap().unwrap();
            let task_ref = opaque_ref_value(&receipt.text, "Task ref");
            let run_ref = opaque_ref_value(&receipt.text, "Run ref");
            let project_ref = opaque_ref_value(&receipt.text, "Project ref");
            assert_opaque_ref(&task_ref, "task");
            assert_opaque_ref(&run_ref, "run");
            assert_opaque_ref(&project_ref, "project");
            assert_eq!(task_ref.len(), "task-".len() + REF_HEX_LEN);
            assert_eq!(run_ref.len(), "run-".len() + REF_HEX_LEN);
            assert_eq!(project_ref.len(), "project-".len() + REF_HEX_LEN);
            assert!(receipt.text.contains("Outcome: Succeeded"));
            assert!(receipt.text.contains("Scope: global"));
            assert!(receipt.text.contains("Linked PR: #42 (open)"));
            assert!(receipt.text.lines().last() == Some(FIXED_NOTICE), "{}", receipt.text);
            assert_eq!(receipt.text.matches(FIXED_NOTICE).count(), 1);
            assert!(receipt.text.chars().count() <= MAX_MESSAGE);
            let long_l = "L".repeat(MAX_PR_STATE);
            let long_p = "P".repeat(MAX_PR_STATE);
            for secret in [
                "SECRET_PROMPT_MARKER",
                "SECRET_TASK_DESCRIPTION",
                "SECRET_PATH",
                "/private/",
                "SECRET_PR_URL",
                "SECRET_PR_TITLE",
                "xoxb-",
                "abcdef12",
                TASK,
                "Ship the release",
                "Panda Project",
                "folder-name",
                long_l.as_str(),
                long_p.as_str(),
            ] {
                assert!(!receipt.text.contains(secret), "leaked {secret} in {}", receipt.text);
            }

            // Bounded PR state and total message length.
            let long_state = "s".repeat(200);
            store
                .db
                .execute(
                    "UPDATE task_links SET state=?2 WHERE session_id=?1 AND kind='pull'",
                    params![TASK, long_state],
                )
                .unwrap();
            let bounded =
                record_completion(&store, TASK, "run-privacy-bounded", true, false, false).unwrap().unwrap();
            assert!(bounded.text.contains("Linked PR: #42 ("), "{}", bounded.text);
            assert!(bounded.text.contains(&"s".repeat(MAX_PR_STATE)), "{}", bounded.text);
            assert!(!bounded.text.contains(&"s".repeat(MAX_PR_STATE + 1)), "{}", bounded.text);
            assert!(bounded.text.chars().count() <= MAX_MESSAGE);
            assert_eq!(bounded.text.lines().last(), Some(FIXED_NOTICE));
        }
        {
            let store = fixture.lock();
            store.db.execute("DELETE FROM task_links WHERE session_id=?1", [TASK]).unwrap();
            store.db.execute(
                "INSERT INTO task_links(session_id,kind,number,url,title,state,checked_at)
                 VALUES(?1,'issue',9,'https://example.invalid/issue','Issue','open',1)",
                [TASK],
            ).unwrap();
            let without_pr = record_completion(&store, TASK, "run-no-pr", true, false, false).unwrap().unwrap();
            assert!(!without_pr.text.contains("Linked PR"));
            assert!(!without_pr.text.contains("#9"));
        }
    }

    #[test]
    fn ordinary_success_reads_persisted_review_stage_honestly() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let store = fixture.lock();
        let pending = record_completion(&store, TASK, "run-stage-pending", true, false, false).unwrap().unwrap();
        assert_eq!(pending.outcome, "success");

        store
            .db
            .execute("UPDATE sessions SET task_stage='in_progress' WHERE id=?1", [TASK])
            .unwrap();
        let progress =
            record_completion(&store, TASK, "run-stage-in-progress", true, false, false).unwrap().unwrap();
        assert_eq!(progress.outcome, "success");

        store.db.execute("UPDATE sessions SET task_stage='review' WHERE id=?1", [TASK]).unwrap();
        let review = record_completion(&store, TASK, "run-stage-review", true, false, false).unwrap().unwrap();
        assert_eq!(review.outcome, "review");

        let stopped =
            record_completion(&store, TASK, "run-stage-review-stopped", true, true, false).unwrap().unwrap();
        assert_eq!(stopped.outcome, "cancelled");
        let unresolved =
            record_completion(&store, TASK, "run-stage-review-unresolved", true, false, true).unwrap().unwrap();
        assert_eq!(unresolved.outcome, "blocked");

        store
            .db
            .execute(
                "UPDATE sessions SET task_stage='completed',goal_state='{\"status\":\"blocked\"}' WHERE id=?1",
                [TASK],
            )
            .unwrap();
        let goal_blocked =
            record_completion(&store, TASK, "run-stage-goal-blocked", true, false, false).unwrap().unwrap();
        assert_eq!(goal_blocked.outcome, "blocked");
        store
            .db
            .execute("UPDATE sessions SET task_stage='completed',goal_state=NULL WHERE id=?1", [TASK])
            .unwrap();
        let completed =
            record_completion(&store, TASK, "run-stage-completed", true, false, false).unwrap().unwrap();
        assert_eq!(completed.outcome, "success");
    }

    #[tokio::test]
    async fn shutdown_leaves_pending_unsent_and_checks_before_each_attempt() {
        let fixture = Fixture::new();
        fixture.enable_global(None);
        let receipt = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-shutdown", true, false, false).unwrap().unwrap()
        };
        let (transport, sent) = scripted_transport(vec![PostResult::Accepted("1700.9".into())]);
        let (backoff, _) = NoopBackoff::new();
        let stopped = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stopped.state, "pending");
        assert_eq!(stopped.attempts, 0);
        assert!(sent.lock().unwrap().is_empty());

        let done = deliver_receipt(&fixture.store, &receipt.id, &transport, &backoff, &|| false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(done.state, "sent");
        assert_eq!(sent.lock().unwrap().len(), 1);
        assert_eq!(sent.lock().unwrap()[0].client_msg_id, receipt.id);

        // Shutdown flipping after the first failed attempt prevents the retry.
        let retry_receipt = {
            let store = fixture.lock();
            record_completion(&store, TASK, "run-shutdown-mid", true, false, false).unwrap().unwrap()
        };
        let down = Arc::new(AtomicBool::new(false));
        let down_in = down.clone();
        let (mid_transport, mid_sent) = fake_transport(move |index, _| {
            if index == 1 {
                down_in.store(true, Ordering::SeqCst);
                PostResult::Rejected("failed once".into())
            } else {
                PostResult::Accepted("1710.1".into())
            }
        });
        let paused = deliver_receipt(&fixture.store, &retry_receipt.id, &mid_transport, &backoff, &|| {
            down.load(Ordering::SeqCst)
        })
        .await
        .unwrap()
        .unwrap();
        assert_eq!(paused.state, "pending");
        assert_eq!(paused.attempts, 1);
        assert_eq!(mid_sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn slack_body_carries_client_msg_id_and_keeps_existing_payload() {
        let body = crate::bots::channels::slack::chat_post_body(THREAD, "hello", Some("receipt-1"));
        assert_eq!(body["channel"], "C123");
        assert_eq!(body["thread_ts"], "1700.1");
        assert_eq!(body["text"], "hello");
        assert_eq!(body["unfurl_links"], false);
        assert_eq!(body["client_msg_id"], "receipt-1");

        let legacy = crate::bots::channels::slack::chat_post_body(THREAD, "hello", None);
        assert!(legacy.get("client_msg_id").is_none());
        assert_eq!(
            legacy,
            json!({"channel": "C123", "text": "hello", "thread_ts": "1700.1", "unfurl_links": false})
        );

        let direct = crate::bots::channels::slack::chat_post_body("D123", "hello", Some("receipt-2"));
        assert!(direct.get("thread_ts").is_none());
        assert_eq!(direct["channel"], "D123");
        assert_eq!(direct["client_msg_id"], "receipt-2");
    }
}
