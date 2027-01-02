//! Issue #238 first vertical slice: one named persistent specialist bot invoked from an
//! ordinary local desktop task. The handoff is a frozen minimal artifact snapshot, the
//! recipient gets a dedicated fresh conversation, and the normal native launch path applies
//! `ReviewerToolPolicy::NativeReadOnly`. No prompt text grants permissions.
//!
//! This module owns the durable sidecar `task_specialist_invocations` (created from
//! `bots::upgrade_schema`, no app-wide schema version bump), typed commands/event, and the
//! agent tool backend shared with [`pandacode_invoke_task_specialist`].

use crate::architect::reviewer_security::ReviewerToolPolicy;
use crate::bots::{Bot, DESKTOP};
use crate::storage::Store;
use crate::{AppState, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Component, Path};
use std::time::Duration;
use tauri::{Emitter, Manager, State};

pub(crate) const EVENT: &str = "task-specialists-changed";
pub(crate) const TOOL_NAME: &str = "pandacode_invoke_task_specialist";
const THREAD_PREFIX: &str = "specialist:";
const MAX_ASSIGNMENT: usize = 8000;
const MAX_ACCEPTANCE: usize = 4000;
const MAX_IDEMPOTENCY: usize = 128;
pub(crate) const MAX_RESULT_BYTES: usize = 32 * 1024;
const MAX_ERROR_BYTES: usize = 2048;
const MAX_PATCH_BYTES: usize = 64 * 1024;
const PERMISSION_POLICY: &str = "native_read_only";
const DISABLED_PREFIX: &str = "task_specialists_disabled:";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS task_specialist_invocations(
  id TEXT PRIMARY KEY,
  source_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  source_project_id TEXT NOT NULL,
  source_worktree_path TEXT NOT NULL,
  source_commit TEXT NOT NULL,
  source_change_id TEXT NOT NULL,
  assignment TEXT NOT NULL,
  acceptance_criteria TEXT NOT NULL DEFAULT '',
  target_bot_id TEXT NOT NULL REFERENCES bots(id) ON DELETE CASCADE,
  target_session_id TEXT NOT NULL UNIQUE REFERENCES sessions(id) ON DELETE CASCADE,
  idempotency_key TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('dispatching','running','completed','failed','cancelled')),
  context_json TEXT NOT NULL CHECK(json_valid(context_json)),
  artifact_sha256 TEXT NOT NULL CHECK(length(artifact_sha256)=64),
  bot_snapshot_json TEXT NOT NULL CHECK(json_valid(bot_snapshot_json)),
  permission_policy TEXT NOT NULL,
  correlation_id TEXT NOT NULL UNIQUE,
  result TEXT,
  result_sha256 TEXT,
  result_truncated INTEGER NOT NULL DEFAULT 0 CHECK(result_truncated IN (0,1)),
  error TEXT,
  created_at INTEGER NOT NULL,
  started_at INTEGER,
  finished_at INTEGER,
  updated_at INTEGER NOT NULL,
  UNIQUE(source_session_id, idempotency_key));
CREATE INDEX IF NOT EXISTS task_specialist_invocations_source
  ON task_specialist_invocations(source_session_id, created_at, id);
CREATE INDEX IF NOT EXISTS task_specialist_invocations_target
  ON task_specialist_invocations(target_session_id);
";

pub(crate) fn upgrade(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(SCHEMA).map_err(|e| e.to_string())
}

/// Startup settlement: a dispatch or run interrupted by quit can never look active or
/// complete. No resume/retry in this slice.
pub(crate) fn reconcile_interrupted(store: &Store) -> Result<()> {
    let table: bool = store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='task_specialist_invocations')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !table {
        return Ok(());
    }
    let now = crate::storage::now();
    store
        .db
        .execute(
            "UPDATE task_specialist_invocations
             SET status='failed',error='Interrupted when PandaCode closed.',finished_at=COALESCE(finished_at,?1),updated_at=?1
             WHERE status IN ('dispatching','running')",
            [now],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SpecialistSnapshot {
    pub id: String,
    pub name: String,
    pub role: String,
    pub provider: String,
    pub model: String,
    pub reasoning_effort: String,
    pub mode: String,
    pub skills: Vec<String>,
    pub mcp: Vec<String>,
    pub memory_version: i64,
}

impl From<&Bot> for SpecialistSnapshot {
    fn from(bot: &Bot) -> Self {
        Self {
            id: bot.id.clone(),
            name: bot.name.clone(),
            role: bot.role.clone(),
            provider: bot.provider.clone(),
            model: bot.model.clone(),
            reasoning_effort: bot.reasoning_effort.clone(),
            mode: bot.mode.clone(),
            skills: bot.skills.clone(),
            mcp: bot.mcp.clone(),
            memory_version: bot.memory_version,
        }
    }
}

/// The public invocation record. Private bot instructions, goals, soul and memories, the
/// source transcript/messages, the raw composed prompt and the recipient transcript are
/// deliberately absent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Invocation {
    pub id: String,
    pub source_session_id: String,
    pub source_project_id: String,
    pub source_worktree_path: String,
    pub source_commit: String,
    pub source_change_id: String,
    pub assignment: String,
    pub acceptance_criteria: String,
    pub target_bot_id: String,
    pub target_session_id: String,
    pub idempotency_key: String,
    pub status: String,
    pub context_json: String,
    pub context: Value,
    pub artifact_sha256: String,
    pub bot_snapshot_json: String,
    pub bot_snapshot: SpecialistSnapshot,
    pub permission_policy: String,
    pub correlation_id: String,
    pub result: Option<String>,
    pub result_sha256: Option<String>,
    pub result_truncated: bool,
    pub error: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub updated_at: i64,
    #[serde(default)]
    pub replayed: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub session_id: String,
    pub project_id: String,
    pub worktree_path: String,
    pub commit: String,
    pub latest_change_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpecialistOption {
    pub id: String,
    pub name: String,
    pub role: String,
    pub provider: String,
    pub model: String,
    pub mode: String,
    pub skills: Vec<String>,
    pub available: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    pub enabled: bool,
    pub available: bool,
    pub reason: Option<String>,
    pub source: Option<SourceInfo>,
    pub specialists: Vec<SpecialistOption>,
    pub invocations: Vec<Invocation>,
}

#[derive(Debug, Clone, Default)]
pub struct InvokeInput {
    pub bot_id: String,
    pub assignment: String,
    pub change_id: String,
    pub acceptance_criteria: Option<String>,
    pub idempotency_key: Option<String>,
}

impl InvokeInput {
    /// Strict tool arguments: only the frozen five fields, no images, attachments, mode,
    /// model, skills, permissions, transcript, context or arbitrary extra keys.
    pub(crate) fn from_tool_args(args: &Value) -> Result<Self> {
        let object = args.as_object().ok_or("Tool arguments must be an object.")?;
        for key in object.keys() {
            if !matches!(
                key.as_str(),
                "botId" | "assignment" | "changeId" | "acceptanceCriteria" | "idempotencyKey"
            ) {
                return Err(format!("Invalid argument: unsupported field {key}."));
            }
        }
        let required = |key: &str| -> Result<String> {
            object
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("Missing argument: {key}"))
        };
        let optional = |key: &str| -> Result<Option<String>> {
            match object.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(value)) => Ok(Some(value.clone())),
                Some(_) => Err(format!("Invalid argument: {key}")),
            }
        };
        Ok(Self {
            bot_id: required("botId")?,
            assignment: required("assignment")?,
            change_id: required("changeId")?,
            acceptance_criteria: optional("acceptanceCriteria")?,
            idempotency_key: optional("idempotencyKey")?,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub status: String,
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
    pub binary: bool,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub patch: String,
    pub patch_truncated: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextPolicy {
    pub minimal_context: bool,
    pub explicit_artifacts: bool,
    pub fresh_context: bool,
    pub read_only: bool,
    pub source_transcript_included: bool,
    pub source_messages_included: bool,
    pub secrets_screened: bool,
    pub secrets_guaranteed_absent: bool,
    pub screening_limitation: String,
    pub unrelated_files_included: bool,
    pub memory_policy: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextSource {
    pub session_id: String,
    pub project_id: String,
    pub worktree_path: String,
    pub commit: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactContext {
    pub schema_version: u32,
    pub source: ContextSource,
    pub change_id: String,
    pub change: crate::turn_changes::TurnChanges,
    pub files: Vec<FrozenFile>,
    pub context_policy: ContextPolicy,
}

pub(crate) struct Prepared {
    pub invocation: Invocation,
    pub prompt: String,
    pub replayed: bool,
}

fn disabled_message() -> String {
    format!(
        "{DISABLED_PREFIX} Turn on Settings > Feature controls > Invoke persistent bots from ordinary tasks first."
    )
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn truncate_bytes(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

fn clean_field(raw: &str, limit: usize, label: &str, required: bool) -> Result<String> {
    if raw.contains('\0') || raw.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        return Err(format!("specialist_invalid: {label} contains an invalid control character."));
    }
    if raw.chars().count() > limit {
        return Err(format!(
            "specialist_over_budget: {label} is over its limit of {limit} characters."
        ));
    }
    let trimmed = raw.trim();
    if required && trimmed.is_empty() {
        return Err(format!("specialist_invalid: {label} is required."));
    }
    Ok(trimmed.to_owned())
}

fn normalize_idempotency(raw: Option<&str>) -> Result<Option<String>> {
    let Some(raw) = raw else { return Ok(None) };
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() > MAX_IDEMPOTENCY
        || raw.bytes().any(|b| !(0x20..=0x7e).contains(&b))
    {
        return Err(format!(
            "specialist_over_budget: idempotencyKey must be at most {MAX_IDEMPOTENCY} printable characters."
        ));
    }
    Ok(Some(raw.to_owned()))
}

fn resolve_source_commit(root: &Path) -> Result<String> {
    let output = crate::workspace::git_inspect(
        root,
        &["rev-parse", "--verify", "HEAD^{commit}"],
        128,
        Duration::from_secs(10),
        crate::workspace::Trust::Desktop,
    )
    .map_err(|error| format!("specialist_source_invalid: source commit is unavailable: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "specialist_source_invalid: source commit is unavailable: {}",
            String::from_utf8_lossy(&output.stderr.bytes).trim()
        ));
    }
    let commit = String::from_utf8_lossy(&output.stdout.bytes).trim().to_ascii_lowercase();
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("specialist_source_invalid: source commit is not a full Git commit ID.".into());
    }
    Ok(commit)
}

fn latest_change_id(store: &Store, source_session_id: &str) -> Result<Option<String>> {
    store
        .db
        .query_row(
            "SELECT id FROM turn_changes WHERE session_id=?1 ORDER BY created_at DESC, id DESC LIMIT 1",
            [source_session_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
}

/// Only an ordinary local desktop task can originate a specialist invocation. Bot
/// conversations, #114 bot-assigned tasks, Team/Council, SuperAgent, plan mode, archived,
/// draft, remote, cloud and projectless chat tasks stay unchanged and are refused here.
fn source_blocker(store: &Store, session: &crate::storage::Session) -> Result<Option<String>> {
    if session.draft {
        return Ok(Some(
            "specialist_source_invalid: draft tasks cannot invoke a specialist.".into(),
        ));
    }
    if session.archived {
        return Ok(Some(
            "specialist_source_invalid: archived tasks cannot invoke a specialist.".into(),
        ));
    }
    if session.remote_device.is_some() {
        return Ok(Some(
            "specialist_source_invalid: remote tasks cannot invoke a local specialist.".into(),
        ));
    }
    if session.cloud.is_some() {
        return Ok(Some(
            "specialist_source_invalid: cloud tasks cannot invoke a local specialist.".into(),
        ));
    }
    if session.mode == "plan" {
        return Ok(Some(
            "specialist_source_invalid: plan-mode tasks cannot invoke a specialist.".into(),
        ));
    }
    if super::owner_of(store, &session.id)?.is_some() {
        return Ok(Some(
            "specialist_source_invalid: bot conversations cannot invoke a task specialist.".into(),
        ));
    }
    if super::task_bot(store, &session.id)?.is_some() {
        return Ok(Some(
            "specialist_source_invalid: bot-assigned tasks cannot invoke a task specialist.".into(),
        ));
    }
    if super::project_ids(store)?.iter().any(|id| id == &session.project_id) {
        return Ok(Some(
            "specialist_source_invalid: bot project tasks cannot invoke a task specialist.".into(),
        ));
    }
    let team: bool = store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM architect_teams WHERE session_id=?1)",
            [&session.id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if team || crate::architect::parent_of(store, &session.id)?.is_some() {
        return Ok(Some(
            "specialist_source_invalid: Team and Council tasks cannot invoke a task specialist."
                .into(),
        ));
    }
    if crate::superagent::has_task_assignment_history(store, &session.id)?
        || crate::superagent::read_only_policy(store, &session.id)?.is_some()
    {
        return Ok(Some(
            "specialist_source_invalid: SuperAgent tasks cannot invoke a task specialist.".into(),
        ));
    }
    let root = store
        .workspace_root(&session.project_id, Some(&session.id))
        .map_err(|e| format!("specialist_source_invalid: {e}"))?;
    if crate::chats::is_chat_folder(&root) {
        return Ok(Some(
            "specialist_source_invalid: chats cannot invoke a task specialist.".into(),
        ));
    }
    Ok(None)
}

struct SourceSnapshot {
    session: crate::storage::Session,
    worktree_path: String,
    commit: String,
}

fn inspect_source(store: &Store, source_session_id: &str) -> Result<std::result::Result<SourceSnapshot, String>> {
    let session = store.session(source_session_id)?;
    if let Some(reason) = source_blocker(store, &session)? {
        return Ok(Err(reason));
    }
    let root = match store.workspace_root(&session.project_id, Some(&session.id)) {
        Ok(root) => root,
        Err(error) => return Ok(Err(format!("specialist_source_invalid: {error}"))),
    };
    let worktree_path = root.to_string_lossy().to_string();
    let commit = match resolve_source_commit(&root) {
        Ok(commit) => commit,
        Err(reason) => return Ok(Err(reason)),
    };
    Ok(Ok(SourceSnapshot {
        session,
        worktree_path,
        commit,
    }))
}

fn best_effort_source_info(store: &Store, session_id: &str) -> Result<SourceInfo> {
    let session = store.session(session_id)?;
    let project = store.project(&session.project_id)?;
    let fallback = session
        .worktree_path
        .clone()
        .unwrap_or_else(|| project.path.clone());
    let root = store
        .workspace_root(&session.project_id, Some(session_id))
        .unwrap_or_else(|_| std::path::PathBuf::from(fallback));
    let commit = resolve_source_commit(&root).unwrap_or_default();
    Ok(SourceInfo {
        session_id: session.id.clone(),
        project_id: session.project_id.clone(),
        worktree_path: root.to_string_lossy().to_string(),
        commit,
        latest_change_id: latest_change_id(store, session_id).unwrap_or(None),
    })
}

fn resolve_bot(store: &Store, requested: &str) -> Result<Bot> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("specialist_missing: choose an existing persistent bot by its exact name or ID.".into());
    }
    let all = super::list(store)?;
    if let Some(bot) = all.iter().find(|bot| bot.id == requested) {
        return Ok(bot.clone());
    }
    let matches: Vec<&Bot> = all
        .iter()
        .filter(|bot| bot.name.eq_ignore_ascii_case(requested))
        .collect();
    match matches.as_slice() {
        [bot] => Ok((*bot).clone()),
        [] => Err("specialist_missing: choose an existing persistent bot by its exact name or ID.".into()),
        _ => Err("specialist_ambiguous: more than one bot has that name; use its ID.".into()),
    }
}

fn source_executor(store: &Store, source_session_id: &str) -> Result<Option<String>> {
    store
        .db
        .query_row(
            "SELECT bot_id FROM bot_threads WHERE session_id=?1
             UNION ALL SELECT bot_id FROM bot_tasks WHERE session_id=?1 LIMIT 1",
            [source_session_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
}

fn bot_owner_only(store: &Store, bot_id: &str) -> Result<bool> {
    let visibility: Option<String> = store
        .db
        .query_row(
            "SELECT visibility FROM bot_capability_preferences WHERE bot_id=?1",
            [bot_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(visibility.as_deref() == Some("owner_only"))
}

fn validate_specialist_bot(
    bot: &Bot,
    executor: Option<&str>,
    check_executable: bool,
) -> Result<()> {
    if executor == Some(bot.id.as_str()) {
        return Err("specialist_self: a bot cannot invoke itself as a task specialist.".into());
    }
    if bot.paused {
        return Err("specialist_unavailable: selected bot is paused.".into());
    }
    if !crate::architect::HARNESSES.contains(&bot.provider.as_str())
        || bot.model.is_empty()
        || !crate::model_routing::allowed(&bot.provider, &bot.model)
        || !crate::model_health::is_healthy(&bot.provider, &bot.model)
        || (check_executable && crate::providers::executable(&bot.provider).is_none())
    {
        return Err(format!(
            "reviewer_unavailable: selected bot {:?} has no compatible available harness/model.",
            bot.name
        ));
    }
    crate::providers::validate_reasoning_effort(
        &bot.provider,
        (!bot.reasoning_effort.is_empty()).then_some(bot.reasoning_effort.as_str()),
    )
    .map_err(|reason| format!("reviewer_unavailable: {reason}"))?;
    if !matches!(
        bot.provider.as_str(),
        "claude" | "codex" | "kimi" | "opencode" | "glm" | "antigravity" | "grok"
            | "mimo" | "pi" | "deepseek" | "commandcode" | "cline" | "kilo" | "omp"
            | "github-copilot" | "muse" | "devin" | "zcode" | "hermes"
    ) {
        return Err(format!(
            "reviewer_unavailable: selected bot {:?} has no read-only-compatible harness.",
            bot.name
        ));
    }
    Ok(())
}

fn specialist_reason(
    store: &Store,
    source_session_id: &str,
    bot: &Bot,
    check_executable: bool,
) -> Result<Option<String>> {
    let executor = source_executor(store, source_session_id)?;
    if executor.as_deref() == Some(bot.id.as_str()) {
        return Ok(Some(
            "specialist_self: a bot cannot invoke itself as a task specialist.".into(),
        ));
    }
    if crate::feature_controls::get().bots_paused {
        return Ok(Some(
            "specialist_unavailable: all bots are paused in Settings > Feature controls.".into(),
        ));
    }
    if bot_owner_only(store, &bot.id)? {
        return Ok(Some(
            "specialist_unavailable: selected bot is set to owner-only capability discovery."
                .into(),
        ));
    }
    if let Err(error) = validate_specialist_bot(bot, executor.as_deref(), check_executable) {
        return Ok(Some(error));
    }
    Ok(None)
}

fn safe_artifact_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.contains('\0')
        && !path.contains('\\')
        && Path::new(path).components().all(|part| {
            matches!(part, Component::Normal(name) if !name.to_string_lossy().eq_ignore_ascii_case(".git"))
        })
}

fn sensitive_artifact_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    let base = parts.last().copied().unwrap_or_default();
    if parts.iter().any(|part| matches!(*part, ".ssh" | ".aws" | ".gnupg" | ".kube" | ".docker")) {
        return true;
    }
    if base == ".env"
        || base.starts_with(".env.")
        || matches!(
            base,
            ".netrc"
                | ".npmrc"
                | ".pypirc"
                | ".git-credentials"
                | ".yarnrc"
                | "id_rsa"
                | "id_dsa"
                | "id_ecdsa"
                | "id_ed25519"
                | "known_hosts"
                | "authorized_keys"
                | ".htpasswd"
                | "credentials"
                | "credentials.json"
                | "secrets.json"
                | "service-account.json"
        )
    {
        return true;
    }
    if [
        "secret", "credential", "password", "passwd", "private_key", "private-key",
        "api_key", "api-key", "apikey", "token",
    ]
    .iter()
    .any(|word| base.contains(word))
    {
        return true;
    }
    let extension = Path::new(base).extension().and_then(|ext| ext.to_str()).unwrap_or_default();
    matches!(
        extension,
        "pem" | "key" | "p12" | "pfx" | "jks" | "keystore" | "p8" | "asc" | "gpg" | "kdbx" | "ovpn"
    )
}

fn sensitive_credential_value(run: &str) -> bool {
    if run.len() < 8 {
        return false;
    }
    let upper = run.to_ascii_uppercase();
    let has_letters = run.bytes().any(|byte| byte.is_ascii_alphabetic());
    let has_digits = run.bytes().any(|byte| byte.is_ascii_digit());
    ["SECRET", "CREDENTIAL", "PASSWORD", "PASSWD", "TOKEN", "API_KEY", "APIKEY", "PRIVATE_KEY"]
        .iter()
        .any(|word| upper.contains(word))
        || (run.len() >= 16 && has_letters && has_digits)
}

fn contains_sensitive_credential(patch: &str) -> bool {
    let lower = patch.to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "-----begin rsa private key-----",
        "-----begin ec private key-----",
        "-----begin openssh private key-----",
        "-----begin dsa private key-----",
        "-----begin private key-----",
        "-----begin pgp private key block-----",
        "aws_secret_access_key",
        "aws_access_key_id",
        "github_pat_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "sk_live_",
        "rk_live_",
        "sk_test_",
        "sk-proj-",
        "aiza",
    ];
    if MARKERS.iter().any(|marker| lower.contains(marker)) {
        return true;
    }
    for line in patch.lines() {
        if line.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| {
            part.len() == 20
                && part.starts_with("AKIA")
                && part[4..].bytes().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        }) {
            return true;
        }
        for part in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')) {
            let upper = part.to_ascii_uppercase();
            if part.len() >= 12
                && ["SECRET", "CREDENTIAL", "PASSWORD", "API_KEY", "APIKEY"]
                    .iter()
                    .any(|word| upper.contains(word))
            {
                return true;
            }
        }
        let lower_line = line.to_ascii_lowercase();
        for key in [
            "password", "passwd", "secret", "token", "api_key", "api-key", "apikey",
            "credential", "private_key", "private-key", "access_key", "auth_key",
        ] {
            let Some(position) = lower_line.find(key) else { continue };
            let tail = &lower_line[position + key.len()..];
            let Some(start) = tail.find(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.'))
            else {
                continue;
            };
            let run: String = tail[start..]
                .chars()
                .take_while(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.' | '+' | '=')
                })
                .collect();
            let separator = &tail[..start];
            let quoted = separator.contains('"') || separator.contains('\'') || separator.contains('`');
            if (quoted && run.len() >= 8)
                || (run.len() >= 16 && sensitive_credential_value(&run))
            {
                return true;
            }
        }
    }
    false
}

fn build_artifact(
    store: &Store,
    source: &crate::storage::Session,
    source_worktree_path: &str,
    source_commit: &str,
    change_id: &str,
) -> Result<ArtifactContext> {
    let change = crate::turn_changes::summary(store, &source.id, change_id)
        .map_err(|error| format!("specialist_change_invalid: {error}"))?;
    if change.id != change_id {
        return Err("specialist_change_invalid: selected change summary identity does not match the requested change.".into());
    }
    if !change.attributed {
        return Err("specialist_change_invalid: selected change snapshot is legacy or unattributed.".into());
    }
    if change.concurrent {
        return Err("specialist_change_invalid: selected change snapshot was captured concurrently with another task.".into());
    }
    if change.truncated || change.error.is_some() {
        return Err("specialist_artifact_unsafe: selected change snapshot is truncated or incomplete.".into());
    }
    let captured_worktree = change
        .captured_worktree_path
        .as_deref()
        .ok_or("specialist_change_invalid: selected change snapshot has no captured worktree identity.")?;
    let captured_commit = change
        .captured_commit
        .as_deref()
        .ok_or("specialist_change_invalid: selected change snapshot has no captured commit identity.")?;
    let captured_worktree = std::fs::canonicalize(captured_worktree)
        .map_err(|_| "specialist_change_invalid: captured worktree is unavailable.")?;
    let current_worktree = std::fs::canonicalize(source_worktree_path)
        .map_err(|_| "specialist_change_invalid: source worktree is unavailable.")?;
    if captured_worktree != current_worktree {
        return Err("specialist_change_invalid: selected change snapshot belongs to a different worktree.".into());
    }
    let captured_commit = captured_commit.to_ascii_lowercase();
    let expected_commit = source_commit.to_ascii_lowercase();
    if captured_commit.len() != 40
        || !captured_commit.bytes().all(|byte| byte.is_ascii_hexdigit())
        || captured_commit != expected_commit
    {
        return Err("specialist_change_invalid: selected change snapshot is stale for the current source HEAD.".into());
    }
    let mut files = Vec::with_capacity(change.files.len());
    let mut patch_bytes = 0usize;
    for file in &change.files {
        if !safe_artifact_path(&file.path)
            || file.old_path.as_deref().is_some_and(|path| !safe_artifact_path(path))
        {
            return Err("specialist_artifact_unsafe: selected change contains an unsupported or unsafe file path.".into());
        }
        if sensitive_artifact_path(&file.path)
            || file.old_path.as_deref().is_some_and(sensitive_artifact_path)
        {
            return Err("specialist_artifact_unsafe: selected change contains a sensitive path and cannot be frozen for a specialist.".into());
        }
        if file.binary || file.truncated {
            return Err("specialist_artifact_unsafe: selected change contains a binary or truncated file and cannot be frozen completely.".into());
        }
        if file.additions.is_none() || file.deletions.is_none() {
            return Err("specialist_artifact_unsafe: selected change has unknown file change counts.".into());
        }
        if !matches!(file.status.as_str(), "added" | "modified" | "renamed" | "deleted") {
            return Err("specialist_artifact_unsafe: selected change contains an unknown file status.".into());
        }
        let detail = crate::turn_changes::detail(store, &source.id, change_id, &file.path)
            .map_err(|error| format!("specialist_artifact_unsafe: frozen patch is unavailable for {}: {error}", file.path))?;
        if detail.error.is_some()
            || detail.truncated
            || detail.binary
            || detail.path != file.path
            || detail.old_path != file.old_path
        {
            return Err("specialist_artifact_unsafe: frozen patch is incomplete, truncated, binary or unknown.".into());
        }
        if detail.patch.is_empty() {
            return Err("specialist_artifact_unsafe: frozen patch is empty or unknown.".into());
        }
        patch_bytes = patch_bytes.saturating_add(detail.patch.len());
        if patch_bytes > MAX_PATCH_BYTES {
            return Err(format!(
                "specialist_over_budget: frozen patches exceed the {MAX_PATCH_BYTES}-byte specialist artifact budget."
            ));
        }
        if contains_sensitive_credential(&detail.patch) {
            return Err("specialist_artifact_unsafe: frozen patch contains a credential-like value; specialist handoff refused before provider execution.".into());
        }
        files.push(FrozenFile {
            path: file.path.clone(),
            old_path: file.old_path.clone(),
            status: file.status.clone(),
            additions: file.additions,
            deletions: file.deletions,
            binary: false,
            truncated: false,
            error: None,
            patch: detail.patch,
            patch_truncated: false,
        });
    }
    Ok(ArtifactContext {
        schema_version: 1,
        source: ContextSource {
            session_id: source.id.clone(),
            project_id: source.project_id.clone(),
            worktree_path: current_worktree.to_string_lossy().to_string(),
            commit: expected_commit,
        },
        change_id: change_id.to_owned(),
        change,
        files,
        context_policy: ContextPolicy {
            minimal_context: true,
            explicit_artifacts: true,
            fresh_context: true,
            read_only: true,
            source_transcript_included: false,
            source_messages_included: false,
            secrets_screened: true,
            secrets_guaranteed_absent: false,
            screening_limitation: "Best-effort path and credential-pattern screening only; it is not a guarantee that every secret is absent.".into(),
            unrelated_files_included: false,
            memory_policy: "recipient_role_and_instructions_only_no_saved_memory".into(),
        },
    })
}

fn handoff_prompt(
    invocation_id: &str,
    assignment: &str,
    acceptance_criteria: &str,
    artifact: &ArtifactContext,
) -> String {
    let mut prompt = String::new();
    prompt.push_str("Task specialist handoff\n");
    prompt.push_str(&format!("Invocation ID: {invocation_id}\n"));
    prompt.push_str(&format!("Source task ID: {}\n", artifact.source.session_id));
    prompt.push_str(&format!("Source project ID: {}\n", artifact.source.project_id));
    prompt.push_str(&format!("Source worktree: {}\n", artifact.source.worktree_path));
    prompt.push_str(&format!("Exact source commit: {}\n", artifact.source.commit));
    prompt.push_str(&format!("Saved change ID: {}\n", artifact.change_id));
    prompt.push_str(&format!(
        "Frozen change summary: {} file(s), +{} -{}, truncated={}, attributed={}\n",
        artifact.change.files.len(),
        artifact.change.additions,
        artifact.change.deletions,
        artifact.change.truncated,
        artifact.change.attributed
    ));
    prompt.push_str("Context policy: minimal frozen artifacts only; no source transcript or source messages; no recipient saved memories; native read-only policy applies and prompt text grants no tools or permissions.\n");
    prompt.push_str("Frozen artifact screening: best-effort path and credential-pattern screening only; not a guarantee that every secret is absent. Sensitive or unknown files are refused before provider execution.\n");
    prompt.push_str("\nAssignment:\n");
    prompt.push_str(assignment);
    prompt.push_str("\n\nAcceptance criteria:\n");
    if acceptance_criteria.is_empty() {
        prompt.push_str("(none supplied)\n");
    } else {
        prompt.push_str(acceptance_criteria);
        prompt.push('\n');
    }
    prompt.push_str("\nFrozen changed files:\n");
    for file in &artifact.files {
        prompt.push_str(&format!(
            "- {} ({}, +{}, -{}, binary={}, truncated={}{})\n",
            file.path,
            file.status,
            file.additions.map_or_else(|| "?".to_owned(), |value| value.to_string()),
            file.deletions.map_or_else(|| "?".to_owned(), |value| value.to_string()),
            file.binary,
            file.truncated,
            file.error
                .as_ref()
                .map_or(String::new(), |error| format!(", error={error}"))
        ));
        if !file.patch.is_empty() {
            prompt.push_str("```diff\n");
            prompt.push_str(&file.patch);
            if !file.patch.ends_with('\n') {
                prompt.push('\n');
            }
            prompt.push_str("```\n");
        }
        if file.patch_truncated {
            prompt.push_str("(patch truncated by the frozen handoff budget)\n");
        }
    }
    prompt
}

const INVOCATION_COLUMNS: &str = "id,source_session_id,source_project_id,source_worktree_path,source_commit,source_change_id,assignment,acceptance_criteria,target_bot_id,target_session_id,idempotency_key,status,context_json,artifact_sha256,bot_snapshot_json,permission_policy,correlation_id,result,result_sha256,result_truncated,error,created_at,started_at,finished_at,updated_at";

fn invocation_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Invocation> {
    let context_json: String = row.get(12)?;
    let bot_snapshot_json: String = row.get(14)?;
    Ok(Invocation {
        id: row.get(0)?,
        source_session_id: row.get(1)?,
        source_project_id: row.get(2)?,
        source_worktree_path: row.get(3)?,
        source_commit: row.get(4)?,
        source_change_id: row.get(5)?,
        assignment: row.get(6)?,
        acceptance_criteria: row.get(7)?,
        target_bot_id: row.get(8)?,
        target_session_id: row.get(9)?,
        idempotency_key: row.get(10)?,
        status: row.get(11)?,
        context: serde_json::from_str(&context_json).unwrap_or(Value::Null),
        context_json,
        artifact_sha256: row.get(13)?,
        bot_snapshot: serde_json::from_str(&bot_snapshot_json).unwrap_or_default(),
        bot_snapshot_json,
        permission_policy: row.get(15)?,
        correlation_id: row.get(16)?,
        result: row.get(17)?,
        result_sha256: row.get(18)?,
        result_truncated: row.get::<_, i64>(19)? != 0,
        error: row.get(20)?,
        created_at: row.get(21)?,
        started_at: row.get(22)?,
        finished_at: row.get(23)?,
        updated_at: row.get(24)?,
        replayed: false,
    })
}

fn invocation_by_id(store: &Store, id: &str) -> Result<Invocation> {
    store
        .db
        .prepare_cached(&format!(
            "SELECT {INVOCATION_COLUMNS} FROM task_specialist_invocations WHERE id=?1"
        ))
        .and_then(|mut statement| statement.query_row([id], invocation_row).optional())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "This specialist invocation no longer exists.".into())
}

fn find_idempotent(store: &Store, source_session_id: &str, key: &str) -> Result<Option<Invocation>> {
    store
        .db
        .prepare_cached(&format!(
            "SELECT {INVOCATION_COLUMNS} FROM task_specialist_invocations
             WHERE source_session_id=?1 AND idempotency_key=?2"
        ))
        .and_then(|mut statement| {
            statement
                .query_row(params![source_session_id, key], invocation_row)
                .optional()
        })
        .map_err(|e| e.to_string())
}

fn list_invocations(store: &Store, source_session_id: &str) -> Result<Vec<Invocation>> {
    let mut statement = store
        .db
        .prepare_cached(&format!(
            "SELECT {INVOCATION_COLUMNS} FROM task_specialist_invocations
             WHERE source_session_id=?1 ORDER BY created_at, id"
        ))
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([source_session_id], invocation_row)
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

fn replay_or_conflict(
    existing: Invocation,
    bot_id: &str,
    assignment: &str,
    acceptance_criteria: &str,
    change_id: &str,
) -> Result<Prepared> {
    if existing.target_bot_id != bot_id
        || existing.assignment != assignment
        || existing.acceptance_criteria != acceptance_criteria
        || existing.source_change_id != change_id
    {
        return Err(
            "specialist_idempotency_conflict: this idempotency key was already used for a different request."
                .into(),
        );
    }
    let mut invocation = existing;
    invocation.replayed = true;
    Ok(Prepared {
        invocation,
        prompt: String::new(),
        replayed: true,
    })
}

/// Validate, freeze and durably record one invocation (and its dedicated recipient
/// conversation) before any delivery. `enabled` and `check_executable` are explicit so
/// deterministic tests never depend on persisted feature flags or installed CLIs.
pub(crate) fn prepare_invocation(
    store: &Store,
    source_session_id: &str,
    input: InvokeInput,
    enabled: bool,
    check_executable: bool,
) -> Result<Prepared> {
    if !enabled {
        return Err(disabled_message());
    }
    let assignment = clean_field(&input.assignment, MAX_ASSIGNMENT, "assignment", true)?;
    let acceptance_criteria = match input.acceptance_criteria.as_deref() {
        Some(raw) => clean_field(raw, MAX_ACCEPTANCE, "acceptanceCriteria", false)?,
        None => String::new(),
    };
    let change_id = clean_field(&input.change_id, 64, "changeId", true)?;
    let idempotency = normalize_idempotency(input.idempotency_key.as_deref())?;

    let source = inspect_source(store, source_session_id)??;
    let bot = resolve_bot(store, &input.bot_id)?;
    if let Some(key) = idempotency.as_deref() {
        if let Some(existing) = find_idempotent(store, source_session_id, key)? {
            return replay_or_conflict(
                existing,
                &bot.id,
                &assignment,
                &acceptance_criteria,
                &change_id,
            );
        }
    }
    if let Some(reason) = specialist_reason(store, source_session_id, &bot, check_executable)? {
        return Err(reason);
    }
    let artifact = build_artifact(
        store,
        &source.session,
        &source.worktree_path,
        &source.commit,
        &change_id,
    )?;
    let context_json = serde_json::to_string(&artifact).map_err(|e| e.to_string())?;
    let artifact_sha256 = sha256_hex(context_json.as_bytes());
    let snapshot = SpecialistSnapshot::from(&bot);
    let snapshot_json = serde_json::to_string(&snapshot).map_err(|e| e.to_string())?;
    let idempotency_key = idempotency.unwrap_or_else(crate::storage::id);
    let id = crate::storage::id();
    let correlation_id = crate::storage::id();
    let prompt = super::gateway::validate_exact_inbound(&handoff_prompt(
        &id,
        &assignment,
        &acceptance_criteria,
        &artifact,
    ))?;
    let now = crate::storage::now();
    let title = format!("{} · Specialist", bot.name);
    let thread_external = format!("{THREAD_PREFIX}{id}");
    let source_project_id = source.session.project_id.clone();
    let source_worktree_path = source.worktree_path.clone();
    let source_commit = source.commit.clone();

    let invocation = store.in_transaction_immediate(|| {
        // Recheck under the immediate write transaction so two racing calls with the same
        // key can never create a second recipient session.
        if let Some(existing) = find_idempotent(store, source_session_id, &idempotency_key)? {
            let duplicate = replay_or_conflict(
                existing,
                &bot.id,
                &assignment,
                &acceptance_criteria,
                &change_id,
            )?;
            return Ok(duplicate.invocation);
        }
        let (target_session_id, _) =
            super::thread_session(store, &bot, DESKTOP, &thread_external, &title)?;
        store
            .db
            .execute(
                "INSERT INTO task_specialist_invocations(
                   id,source_session_id,source_project_id,source_worktree_path,source_commit,
                   source_change_id,assignment,acceptance_criteria,target_bot_id,target_session_id,
                   idempotency_key,status,context_json,artifact_sha256,bot_snapshot_json,
                   permission_policy,correlation_id,result,result_sha256,result_truncated,error,
                   created_at,started_at,finished_at,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,'dispatching',?12,?13,?14,?15,?16,
                        NULL,NULL,0,NULL,?17,NULL,NULL,?17)",
                params![
                    id,
                    source_session_id,
                    source_project_id,
                    source_worktree_path,
                    source_commit,
                    change_id,
                    assignment,
                    acceptance_criteria,
                    bot.id,
                    target_session_id,
                    idempotency_key,
                    context_json,
                    artifact_sha256,
                    snapshot_json,
                    PERMISSION_POLICY,
                    correlation_id,
                    now,
                ],
            )
            .map_err(|e| e.to_string())?;
        invocation_by_id(store, &id)
    })?;
    Ok(Prepared {
        invocation,
        prompt,
        replayed: false,
    })
}

/// The next lifecycle step after the gateway accepted the turn. A cancel that already won
/// keeps its terminal state.
pub(crate) fn mark_running(store: &Store, invocation_id: &str) -> Result<Invocation> {
    let now = crate::storage::now();
    store
        .db
        .execute(
            "UPDATE task_specialist_invocations
             SET status='running',started_at=COALESCE(started_at,?2),updated_at=?2
             WHERE id=?1 AND status='dispatching'",
            params![invocation_id, now],
        )
        .map_err(|e| e.to_string())?;
    invocation_by_id(store, invocation_id)
}

fn mark_dispatch_failed(store: &Store, invocation_id: &str, error: &str) -> Result<Invocation> {
    let now = crate::storage::now();
    let (bounded, _) = truncate_bytes(error.trim(), MAX_ERROR_BYTES);
    store
        .db
        .execute(
            "UPDATE task_specialist_invocations
             SET status='failed',error=?2,finished_at=COALESCE(finished_at,?3),updated_at=?3
             WHERE id=?1 AND status='dispatching'",
            params![invocation_id, bounded, now],
        )
        .map_err(|e| e.to_string())?;
    invocation_by_id(store, invocation_id)
}

/// Native run-end settlement. Only the exact target session of an active invocation can
/// complete or fail it; duplicate, stale/cancelled or wrong-target callbacks mutate nothing.
pub(crate) fn settle(
    store: &Store,
    target_session_id: &str,
    successful: bool,
    reply: &str,
) -> Result<Option<Invocation>> {
    store.in_transaction_immediate(|| {
        let active: Option<String> = store
            .db
            .query_row(
                "SELECT id FROM task_specialist_invocations
                 WHERE target_session_id=?1 AND status IN ('dispatching','running')",
                [target_session_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(id) = active else { return Ok(None) };
        let now = crate::storage::now();
        if successful {
            let trimmed = reply.trim();
            let (result, truncated) = truncate_bytes(trimmed, MAX_RESULT_BYTES);
            let result_sha256 = sha256_hex(result.as_bytes());
            store
                .db
                .execute(
                    "UPDATE task_specialist_invocations
                     SET status='completed',result=?2,result_sha256=?3,result_truncated=?4,
                         error=NULL,started_at=COALESCE(started_at,?5),finished_at=?5,updated_at=?5
                     WHERE id=?1 AND target_session_id=?6 AND status IN ('dispatching','running')",
                    params![
                        id,
                        result,
                        result_sha256,
                        truncated as i64,
                        now,
                        target_session_id,
                    ],
                )
                .map_err(|e| e.to_string())?;
        } else {
            let trimmed = reply.trim();
            let error = if trimmed.is_empty() {
                "The specialist run failed.".to_owned()
            } else {
                truncate_bytes(trimmed, MAX_ERROR_BYTES).0
            };
            store
                .db
                .execute(
                    "UPDATE task_specialist_invocations
                     SET status='failed',result=NULL,result_sha256=NULL,result_truncated=0,
                         error=?2,started_at=COALESCE(started_at,?3),finished_at=?3,updated_at=?3
                     WHERE id=?1 AND target_session_id=?4 AND status IN ('dispatching','running')",
                    params![id, error, now, target_session_id],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(Some(invocation_by_id(store, &id)?))
    })
}

/// Cancel only this source task's active invocation and return it. Callers stop exactly
/// `target_session_id`; the recipient bot's desktop conversation and unrelated work are
/// never touched here.
pub(crate) fn cancel_invocation(
    store: &Store,
    source_session_id: &str,
    invocation_id: &str,
) -> Result<Invocation> {
    store.in_transaction_immediate(|| {
        let invocation = store
            .db
            .query_row(
                &format!(
                    "SELECT {INVOCATION_COLUMNS} FROM task_specialist_invocations WHERE id=?1"
                ),
                [invocation_id],
                invocation_row,
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "specialist_not_found: this specialist invocation no longer exists.".to_string())?;
        if invocation.source_session_id != source_session_id {
            return Err("specialist_not_found: this specialist invocation belongs to another task.".into());
        }
        if !matches!(invocation.status.as_str(), "dispatching" | "running") {
            return Err("specialist_terminal: this specialist invocation already finished.".into());
        }
        let now = crate::storage::now();
        let changed = store
            .db
            .execute(
                "UPDATE task_specialist_invocations
                 SET status='cancelled',finished_at=?2,updated_at=?2
                 WHERE id=?1 AND source_session_id=?3 AND status IN ('dispatching','running')",
                params![invocation_id, now, source_session_id],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("specialist_terminal: this specialist invocation already finished.".into());
        }
        invocation_by_id(store, invocation_id)
    })
}

pub(crate) fn is_specialist_thread(external_id: &str) -> bool {
    external_id.starts_with(THREAD_PREFIX)
}

/// Whether this session is a recipient of a task-specialist invocation. Used by the normal
/// native launch reviewer-policy path and approval gate; no prompt text can opt out.
pub(crate) fn read_only_policy(
    store: &Store,
    session_id: &str,
) -> Result<Option<ReviewerToolPolicy>> {
    let table: bool = store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='task_specialist_invocations')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !table {
        return Ok(None);
    }
    let linked: bool = store
        .db
        .query_row(
            "SELECT EXISTS(
               SELECT 1 FROM task_specialist_invocations i
               JOIN bot_threads t ON t.session_id=i.target_session_id
                 AND t.channel_id='desktop' AND t.external_id='specialist:' || i.id
               WHERE i.target_session_id=?1)",
            [session_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(linked.then_some(ReviewerToolPolicy::NativeReadOnly))
}

pub(crate) fn is_specialist_session(store: &Store, session_id: &str) -> Result<bool> {
    store
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM bot_threads
             WHERE session_id=?1 AND substr(external_id,1,11)='specialist:')",
            [session_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())
}

pub(crate) fn options_with(
    store: &Store,
    source_session_id: &str,
    enabled: bool,
    check_executable: bool,
) -> Result<Options> {
    let session = store.session(source_session_id)?;
    let source_result = inspect_source(store, source_session_id)?;
    let (source, source_reason) = match source_result {
        Ok(snapshot) => (
            Some(SourceInfo {
                session_id: snapshot.session.id.clone(),
                project_id: snapshot.session.project_id.clone(),
                worktree_path: snapshot.worktree_path.clone(),
                commit: snapshot.commit.clone(),
                latest_change_id: latest_change_id(store, source_session_id)?,
            }),
            None,
        ),
        Err(reason) => {
            let info = best_effort_source_info(store, &session.id).unwrap_or(SourceInfo {
                session_id: session.id.clone(),
                project_id: session.project_id.clone(),
                worktree_path: session.worktree_path.clone().unwrap_or_default(),
                commit: String::new(),
                latest_change_id: latest_change_id(store, source_session_id).unwrap_or(None),
            });
            (Some(info), Some(reason))
        }
    };
    let gate_reason = if !enabled {
        Some(disabled_message())
    } else {
        source_reason
    };
    let mut specialists = Vec::new();
    for bot in super::list(store)? {
        let reason = specialist_reason(store, source_session_id, &bot, check_executable)?;
        let final_reason = gate_reason.clone().or(reason);
        specialists.push(SpecialistOption {
            id: bot.id.clone(),
            name: bot.name.clone(),
            role: bot.role.clone(),
            provider: bot.provider.clone(),
            model: bot.model.clone(),
            mode: bot.mode.clone(),
            skills: bot.skills.clone(),
            available: final_reason.is_none(),
            reason: final_reason,
        });
    }
    let invocations = list_invocations(store, source_session_id)?;
    let available = gate_reason.is_none() && specialists.iter().any(|specialist| specialist.available);
    Ok(Options {
        enabled,
        available,
        reason: gate_reason,
        source,
        specialists,
        invocations,
    })
}

fn emit_changed(app: &tauri::AppHandle, invocation: &Invocation) {
    let _ = app.emit(
        EVENT,
        json!({
            "sessionId": invocation.source_session_id,
            "invocationId": invocation.id,
        }),
    );
}

/// Shared backend for the desktop command and `pandacode_invoke_task_specialist`.
pub(crate) async fn invoke(
    app: &tauri::AppHandle,
    source_session_id: &str,
    input: InvokeInput,
) -> Result<Invocation> {
    let state = app.state::<AppState>();
    let enabled = crate::feature_controls::get().task_specialists;
    let prepared = {
        let store = crate::task_mode_gate::write_then_lock(&state.store)?;
        prepare_invocation(&store, source_session_id, input, enabled, true)?
    };
    if prepared.replayed {
        return Ok(prepared.invocation);
    }
    let inbound = super::gateway::Inbound {
        bot_id: prepared.invocation.target_bot_id.clone(),
        channel_id: DESKTOP.into(),
        thread: format!("{THREAD_PREFIX}{}", prepared.invocation.id),
        sender_id: "task-specialist".into(),
        sender_name: "Task specialist handoff".into(),
        text: prepared.prompt.clone(),
        trusted: true,
        image_ids: None,
        moodboard_ids: None,
    };
    match super::gateway::deliver(app, inbound).await {
        Ok(_) => {
            let invocation = {
                let store = state.store.lock().map_err(|e| e.to_string())?;
                mark_running(&store, &prepared.invocation.id)?
            };
            if invocation.status == "cancelled" {
                let _ = crate::stop_session(
                    app.clone(),
                    app.state::<AppState>(),
                    invocation.target_session_id.clone(),
                )
                .await;
            }
            emit_changed(app, &invocation);
            Ok(invocation)
        }
        Err(error) => {
            let invocation = {
                let store = state.store.lock().map_err(|e| e.to_string())?;
                mark_dispatch_failed(&store, &prepared.invocation.id, &error)?
            };
            emit_changed(app, &invocation);
            Err(error)
        }
    }
}

#[tauri::command]
pub async fn task_specialist_options(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Options> {
    super::guard_main(&window)?;
    let enabled = crate::feature_controls::get().task_specialists;
    let store = state.store.clone();
    crate::blocking(move || {
        let store = store.lock().map_err(|e| e.to_string())?;
        options_with(&store, &session_id, enabled, true)
    })
    .await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn task_specialist_invoke(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    session_id: String,
    bot_id: String,
    assignment: String,
    change_id: String,
    acceptance_criteria: Option<String>,
    idempotency_key: Option<String>,
) -> Result<Invocation> {
    super::guard_main(&window)?;
    invoke(
        &app,
        &session_id,
        InvokeInput {
            bot_id,
            assignment,
            change_id,
            acceptance_criteria,
            idempotency_key,
        },
    )
    .await
}

#[tauri::command]
pub async fn task_specialist_cancel(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    session_id: String,
    invocation_id: String,
) -> Result<Invocation> {
    super::guard_main(&window)?;
    let invocation = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        cancel_invocation(&store, &session_id, &invocation_id)?
    };
    let _ = crate::stop_session(
        app.clone(),
        app.state::<AppState>(),
        invocation.target_session_id.clone(),
    )
    .await;
    emit_changed(&app, &invocation);
    Ok(invocation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::architect::reviewer_security::ReviewerPhase;
    use crate::bots::BotInput;
    use crate::providers::ToolHost;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;

    struct Fixture {
        store: Store,
        root: PathBuf,
        repo: PathBuf,
        commit: String,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    struct ChatRootGuard;

    impl Drop for ChatRootGuard {
        fn drop(&mut self) {
            crate::chats::TEST_ROOT.with(|root| *root.borrow_mut() = None);
        }
    }

    fn git(root: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn fixture() -> Fixture {
        let root = std::env::temp_dir().join(format!("pandacode-specialist-{}", crate::storage::id()));
        std::fs::create_dir_all(&root).unwrap();
        let repo = root.join("source-repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["config", "user.email", "specialist@example.invalid"]);
        git(&repo, &["config", "user.name", "Specialist Test"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        git(&repo, &["config", "core.autocrlf", "false"]);
        std::fs::write(repo.join("review.txt"), "base\n").unwrap();
        git(&repo, &["add", "review.txt"]);
        git(&repo, &["commit", "-q", "-m", "Initial"]);
        let commit = git(&repo, &["rev-parse", "HEAD"]);
        let store = Store::open(Path::new(":memory:")).unwrap();
        // Fresh databases already run bots::upgrade_schema through the migration; be explicit
        // so the sidecar exists even if a future fixture opens an already-current schema.
        upgrade(&store.db).unwrap();
        Fixture {
            store,
            root,
            repo,
            commit,
        }
    }

    impl Fixture {
        fn source_task(&self, mode: &str) -> String {
            let project = self.store.add_project(&self.repo).unwrap();
            let source = self
                .store
                .create_session(&project.id, "claude", "default", mode)
                .unwrap();
            self.store
                .db
                .execute(
                    "INSERT INTO messages(session_id,role,content,created_at) VALUES(?1,'user','SOURCE_PRIVATE_TRANSCRIPT',1)",
                    [&source.id],
                )
                .unwrap();
            source.id
        }

        fn add_change(&self, source_session_id: &str) -> String {
            self.add_change_details(
                source_session_id,
                "src/review.rs",
                "@@ -1 +1 @@\n-old line\n+new line\n",
                json!({}),
            )
        }

        fn add_change_details(
            &self,
            source_session_id: &str,
            path: &str,
            patch: &str,
            summary_overrides: Value,
        ) -> String {
            let at: i64 = self
                .store
                .db
                .query_row(
                    "SELECT COALESCE(MAX(created_at),0)+1 FROM turn_changes",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let message_id: i64 = self
                .store
                .db
                .query_row(
                    "INSERT INTO messages(session_id,role,content,created_at)
                     VALUES(?1,'changes','',?2) RETURNING id",
                    params![source_session_id, at],
                    |row| row.get(0),
                )
                .unwrap();
            let id = crate::storage::id();
            let worktree = std::fs::canonicalize(&self.repo)
                .unwrap()
                .to_string_lossy()
                .to_string();
            let mut summary = json!({
                "id": id,
                "files": [{
                    "path": path,
                    "status": "modified",
                    "additions": 1,
                    "deletions": 1,
                    "binary": false,
                    "truncated": false
                }],
                "additions": 1,
                "deletions": 1,
                "truncated": false,
                "concurrent": false,
                "attributed": true,
                "capturedWorktreePath": worktree,
                "capturedCommit": self.commit
            });
            if let (Some(target), Some(overrides)) =
                (summary.as_object_mut(), summary_overrides.as_object())
            {
                for (key, value) in overrides {
                    target.insert(key.clone(), value.clone());
                }
            }
            self.store
                .db
                .execute(
                    "INSERT INTO turn_changes(id,session_id,message_id,summary,created_at,diff_bytes)
                     VALUES(?1,?2,?3,?4,?5,?6)",
                    params![id, source_session_id, message_id, summary.to_string(), at, patch.len() as i64],
                )
                .unwrap();
            let detail = json!({
                "path": path,
                "patch": patch,
                "binary": false,
                "truncated": false
            });
            self.store
                .db
                .execute(
                    "INSERT INTO turn_change_files(change_id,path,detail) VALUES(?1,?2,?3)",
                    params![id, path, detail.to_string()],
                )
                .unwrap();
            id
        }

        fn edit_change_summary(&self, change_id: &str, edit: impl FnOnce(&mut Value)) {
            let raw: String = self
                .store
                .db
                .query_row(
                    "SELECT summary FROM turn_changes WHERE id=?1",
                    [change_id],
                    |row| row.get(0),
                )
                .unwrap();
            let mut value: Value = serde_json::from_str(&raw).unwrap();
            edit(&mut value);
            self.store
                .db
                .execute(
                    "UPDATE turn_changes SET summary=?2 WHERE id=?1",
                    params![change_id, value.to_string()],
                )
                .unwrap();
        }

        fn bot(&self, name: &str, provider: &str, model: &str, mode: &str) -> Bot {
            let input = BotInput {
                name: name.into(),
                role: "Independent reviewer".into(),
                instructions: "BOT_PRIVATE_INSTRUCTIONS".into(),
                goals: "BOT_PRIVATE_GOALS".into(),
                soul: "BOT_PRIVATE_SOUL".into(),
                provider: provider.into(),
                model: model.into(),
                mode: mode.into(),
                ..Default::default()
            };
            crate::bots::create(&self.store, &input, &self.root).unwrap()
        }

        fn bot_with_private_state(&self) -> Bot {
            let bot = self.bot("Reviewer", "claude", "default", "full");
            let bot = crate::bots::set_capabilities(
                &self.store,
                &bot.id,
                &["review".into()],
                &["mcp-local".into()],
            )
            .unwrap();
            crate::bots::remember(&self.store, &bot.id, "BOT_PRIVATE_MEMORY", "user").unwrap();
            crate::bots::get(&self.store, &bot.id).unwrap()
        }
    }

    fn input(bot: &Bot, change_id: &str, assignment: &str) -> InvokeInput {
        InvokeInput {
            bot_id: bot.name.clone(),
            assignment: assignment.into(),
            change_id: change_id.into(),
            acceptance_criteria: Some("Acceptance: findings cite the frozen diff only.".into()),
            idempotency_key: None,
        }
    }

    fn error<T>(result: crate::Result<T>) -> String {
        match result {
            Ok(_) => panic!("expected an error, got Ok"),
            Err(error) => error,
        }
    }

    #[test]
    fn success_dispatches_one_distinct_read_only_recipient_and_settles_natively() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let (desktop, _) =
            crate::bots::thread_session(&f.store, &bot, DESKTOP, DESKTOP, "Reviewer · You")
                .unwrap();
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Review the frozen diff for correctness."),
            true,
            false,
        )
        .unwrap();
        let invocation = &prepared.invocation;
        assert_eq!(invocation.status, "dispatching");
        assert_eq!(invocation.source_commit, f.commit);
        assert_eq!(invocation.source_change_id, change_id);
        assert_eq!(invocation.target_bot_id, bot.id);
        assert_eq!(invocation.permission_policy, PERMISSION_POLICY);
        assert_eq!(invocation.artifact_sha256.len(), 64);
        assert_eq!(invocation.bot_snapshot.provider, "claude");
        assert_eq!(invocation.bot_snapshot.skills, vec!["review".to_string()]);
        assert_eq!(invocation.bot_snapshot.mcp, vec!["mcp-local".to_string()]);
        assert_ne!(invocation.target_session_id, source);
        assert_ne!(invocation.target_session_id, desktop);
        let (owner, thread) =
            crate::bots::owner_of(&f.store, &invocation.target_session_id)
                .unwrap()
                .unwrap();
        assert_eq!(owner.id, bot.id);
        assert_eq!(thread.channel_id, DESKTOP);
        assert_eq!(thread.external_id, format!("specialist:{}", invocation.id));
        let target = f.store.session(&invocation.target_session_id).unwrap();
        assert_eq!(target.provider, bot.provider);
        assert_eq!(target.model, bot.model);
        if bot.reasoning_effort.is_empty() {
            assert!(target.reasoning_effort.is_none());
        } else {
            assert_eq!(target.reasoning_effort.as_deref(), Some(bot.reasoning_effort.as_str()));
        }
        assert!(crate::bots::threads(&f.store, &bot.id)
            .unwrap()
            .iter()
            .all(|thread| thread.session_id != invocation.target_session_id));
        assert!(crate::bots::owned_sessions(&f.store, &bot.id)
            .unwrap()
            .contains(&invocation.target_session_id));
        let count: i64 = f
            .store
            .db
            .query_row(
                "SELECT COUNT(*) FROM bot_threads WHERE bot_id=?1 AND substr(external_id,1,11)='specialist:'",
                [&bot.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "exactly one dedicated recipient conversation");
        assert!(prepared.prompt.contains("Review the frozen diff for correctness."));
        assert!(prepared.prompt.contains("Acceptance: findings cite the frozen diff only."));
        assert!(prepared.prompt.contains(&f.commit));
        assert!(prepared.prompt.contains(&change_id));
        assert!(prepared.prompt.contains("src/review.rs"));
        assert!(prepared.prompt.contains("+new line"));
        assert!(!prepared.prompt.contains("SOURCE_PRIVATE_TRANSCRIPT"));
        assert_eq!(
            read_only_policy(&f.store, &invocation.target_session_id).unwrap(),
            Some(ReviewerToolPolicy::NativeReadOnly)
        );
        assert_eq!(read_only_policy(&f.store, &source).unwrap(), None);
        assert!(is_specialist_session(&f.store, &invocation.target_session_id).unwrap());
        assert!(!is_specialist_session(&f.store, &source).unwrap());
        assert_eq!(
            crate::bots::gateway::native_approval_gate(&f.store, &invocation.target_session_id)
                .unwrap(),
            crate::bots::gateway::NativeApprovalGate::Deny
        );

        let running = mark_running(&f.store, &invocation.id).unwrap();
        assert_eq!(running.status, "running");
        assert!(running.started_at.is_some());
        let settled = settle(
            &f.store,
            &invocation.target_session_id,
            true,
            "Review complete: no blocking findings.\n",
        )
        .unwrap()
        .unwrap();
        assert_eq!(settled.status, "completed");
        assert_eq!(
            settled.result.as_deref(),
            Some("Review complete: no blocking findings.")
        );
        let expected_sha = sha256_hex(b"Review complete: no blocking findings.");
        assert_eq!(settled.result_sha256.as_deref(), Some(expected_sha.as_str()));
        assert!(!settled.result_truncated);
        assert!(settled.finished_at.is_some());
        assert_eq!(settled.permission_policy, PERMISSION_POLICY);
    }

    #[test]
    fn feature_control_off_rejects_invoke_and_options_report_disabled() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let rejected = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Review this."),
            false,
            false,
        ));
        assert!(rejected.starts_with(DISABLED_PREFIX), "{rejected}");
        let options = options_with(&f.store, &source, false, false).unwrap();
        assert!(!options.enabled);
        assert!(!options.available);
        assert!(options.reason.as_deref().is_some_and(|reason| reason.starts_with(DISABLED_PREFIX)));
        assert!(options.specialists.iter().all(|specialist| !specialist.available));
        assert!(options.invocations.is_empty());
        assert!(options
            .specialists
            .iter()
            .all(|specialist| specialist.reason.as_deref().is_some_and(|reason| reason.starts_with(DISABLED_PREFIX))));
    }

    #[test]
    fn non_ordinary_sources_are_rejected_without_touching_them() {
        let f = fixture();

        let draft = f.source_task("ask");
        f.store
            .db
            .execute("UPDATE sessions SET draft=1 WHERE id=?1", [&draft])
            .unwrap();

        let archived = f.source_task("ask");
        f.store
            .db
            .execute("UPDATE sessions SET archived=1 WHERE id=?1", [&archived])
            .unwrap();

        let remote = f.source_task("ask");
        f.store
            .db
            .execute("UPDATE sessions SET remote_device='other-mac' WHERE id=?1", [&remote])
            .unwrap();

        let cloud = f.source_task("ask");
        f.store
            .db
            .execute(
                "UPDATE sessions SET cloud='{\"provider\":\"sandbox\"}' WHERE id=?1",
                [&cloud],
            )
            .unwrap();

        let plan = f.source_task("plan");

        let chat_root = f.root.join("chats");
        let chat_dir = chat_root.join("chat-specialist-source");
        std::fs::create_dir_all(&chat_dir).unwrap();
        crate::chats::TEST_ROOT.with(|root| *root.borrow_mut() = Some(chat_root));
        let _chat_guard = ChatRootGuard;
        let chat_project = f.store.add_project(&chat_dir).unwrap();
        let chat = f
            .store
            .create_session(&chat_project.id, "claude", "default", "ask")
            .unwrap()
            .id;

        let team = f.source_task("ask");
        f.store
            .db
            .execute(
                "INSERT INTO architect_teams(session_id,content) VALUES(?1,'{}')",
                [&team],
            )
            .unwrap();

        let council = f.source_task("ask");
        f.store
            .db
            .execute(
                "INSERT INTO architect_teams(session_id,content) VALUES(?1,'{\"status\":\"running\",\"config\":{\"council\":{\"target\":9.0,\"maxRounds\":10,\"reviewers\":0},\"workers\":[],\"maxParallel\":0,\"maxRounds\":0,\"maxAssignments\":0,\"workspace\":\"shared\",\"summaryLimit\":0}}')",
                [&council],
            )
            .unwrap();

        let worker = f.source_task("ask");
        let parent = f.source_task("ask");
        f.store
            .db
            .execute(
                "INSERT INTO architect_workers(parent_session_id,worker_id,session_id) VALUES(?1,'w1',?2)",
                params![parent, worker],
            )
            .unwrap();

        let superagent = f.source_task("ask");
        f.store
            .db
            .execute_batch("PRAGMA foreign_keys=OFF;")
            .unwrap();
        f.store
            .db
            .execute(
                "INSERT INTO sa_assignments(id,ticket_id,bot_id,session_id,state,attempt,created_at,updated_at)
                 VALUES('assignment','ticket','coordinator',?1,'running',1,1,1)",
                [&superagent],
            )
            .unwrap();
        f.store
            .db
            .execute_batch("PRAGMA foreign_keys=ON;")
            .unwrap();

        let bot = f.bot_with_private_state();
        let bot_owned = crate::bots::thread_session(
            &f.store,
            &bot,
            "web",
            "thread-owned",
            "Reviewer · Web",
        )
        .unwrap()
        .0;
        let bot_assigned = f.source_task("ask");
        let change_id = f.add_change(&bot_assigned);
        crate::bots::assign_task(&f.store, &bot_assigned, Some(&bot.id)).unwrap();

        for (label, source) in [
            ("draft", draft.as_str()),
            ("archived", archived.as_str()),
            ("remote", remote.as_str()),
            ("cloud", cloud.as_str()),
            ("plan", plan.as_str()),
            ("chat", chat.as_str()),
            ("team", team.as_str()),
            ("council", council.as_str()),
            ("worker", worker.as_str()),
            ("superagent", superagent.as_str()),
            ("bot-owned", bot_owned.as_str()),
        ] {
            let rejected = error(prepare_invocation(
                &f.store,
                source,
                InvokeInput {
                    bot_id: bot.id.clone(),
                    assignment: "Review.".into(),
                    change_id: change_id.clone(),
                    acceptance_criteria: None,
                    idempotency_key: None,
                },
                true,
                false,
            ));
            assert!(
                rejected.contains("specialist_source_invalid"),
                "{label}: {rejected}"
            );
        }
        let rejected = error(prepare_invocation(
            &f.store,
            &bot_assigned,
            input(&bot, &change_id, "Review."),
            true,
            false,
        ));
        assert!(rejected.contains("bot-assigned"), "{rejected}");
        let rows: i64 = f
            .store
            .db
            .query_row("SELECT COUNT(*) FROM task_specialist_invocations", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0, "refused sources create no specialist rows");
    }

    #[test]
    fn specialist_resolution_and_eligibility_rejections_are_specific() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();

        let missing = error(prepare_invocation(
            &f.store,
            &source,
            InvokeInput {
                bot_id: "No Such Bot".into(),
                assignment: "Review.".into(),
                change_id: change_id.clone(),
                ..Default::default()
            },
            true,
            false,
        ));
        assert!(missing.contains("specialist_missing"), "{missing}");

        let duplicate_a = f.bot("Twin Reviewer", "claude", "default", "ask");
        let _duplicate_b = f.bot("Twin Reviewer", "claude", "default", "ask");
        let ambiguous = error(prepare_invocation(
            &f.store,
            &source,
            InvokeInput {
                bot_id: "Twin Reviewer".into(),
                assignment: "Review.".into(),
                change_id: change_id.clone(),
                ..Default::default()
            },
            true,
            false,
        ));
        assert!(ambiguous.contains("specialist_ambiguous"), "{ambiguous}");
        let by_id = prepare_invocation(
            &f.store,
            &source,
            InvokeInput {
                bot_id: duplicate_a.id.clone(),
                assignment: "Review.".into(),
                change_id: change_id.clone(),
                ..Default::default()
            },
            true,
            false,
        )
        .unwrap();
        assert_eq!(by_id.invocation.target_bot_id, duplicate_a.id);

        let paused = f.bot("Paused Reviewer", "claude", "default", "ask");
        f.store
            .db
            .execute("UPDATE bots SET paused=1 WHERE id=?1", [&paused.id])
            .unwrap();
        let paused_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&paused, &change_id, "Review."),
            true,
            false,
        ));
        assert!(paused_error.contains("paused"), "{paused_error}");

        let owner_only = f.bot("Owner Only Reviewer", "claude", "default", "ask");
        crate::bots::discovery::set_preferences(&f.store, &owner_only.id, "owner_only", "").unwrap();
        let owner_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&owner_only, &change_id, "Review."),
            true,
            false,
        ));
        assert!(owner_error.contains("owner-only"), "{owner_error}");

        let incompatible = f.bot("Local Reviewer", "local", "default", "ask");
        let incompatible_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&incompatible, &change_id, "Review."),
            true,
            false,
        ));
        assert!(
            incompatible_error.contains("read-only-compatible") || incompatible_error.contains("compatible"),
            "{incompatible_error}"
        );

        // Self-rejection is explicit on the bot's own conversation, before source refusal.
        let (self_session, _) =
            crate::bots::thread_session(&f.store, &bot, "web", "thread-self", "Reviewer · Self")
                .unwrap();
        let self_reason =
            specialist_reason(&f.store, &self_session, &bot, false).unwrap().unwrap();
        assert!(self_reason.contains("specialist_self"), "{self_reason}");
        let self_refused = error(prepare_invocation(
            &f.store,
            &self_session,
            input(&bot, &change_id, "Review."),
            true,
            false,
        ));
        assert!(self_refused.contains("specialist_source_invalid"), "{self_refused}");

        let options = options_with(&f.store, &source, true, false).unwrap();
        let paused_option = options
            .specialists
            .iter()
            .find(|specialist| specialist.id == paused.id)
            .unwrap();
        assert!(!paused_option.available);
        assert!(paused_option.reason.as_deref().is_some_and(|reason| reason.contains("paused")));
        let owner_option = options
            .specialists
            .iter()
            .find(|specialist| specialist.id == owner_only.id)
            .unwrap();
        assert!(!owner_option.available);
        assert!(owner_option.reason.as_deref().is_some_and(|reason| reason.contains("owner-only")));
        assert!(options
            .specialists
            .iter()
            .find(|specialist| specialist.id == bot.id)
            .unwrap()
            .available);
    }

    #[test]
    fn change_scope_budgets_and_extra_fields_are_rejected() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let other_source = f.source_task("ask");
        let other_change = f.add_change(&other_source);

        for (label, change) in [
            ("missing", String::new()),
            ("malformed", "not-a-uuid".into()),
            ("wrong-owner", other_change),
        ] {
            let rejected = error(prepare_invocation(
                &f.store,
                &source,
                InvokeInput {
                    bot_id: bot.id.clone(),
                    assignment: "Review.".into(),
                    change_id: change,
                    ..Default::default()
                },
                true,
                false,
            ));
            assert!(
                rejected.contains("specialist_change_invalid") || rejected.contains("specialist_invalid"),
                "{label}: {rejected}"
            );
        }
        for (label, input) in [
            (
                "assignment too long",
                InvokeInput {
                    bot_id: bot.id.clone(),
                    assignment: "a".repeat(MAX_ASSIGNMENT + 1),
                    change_id: change_id.clone(),
                    ..Default::default()
                },
            ),
            (
                "criteria too long",
                InvokeInput {
                    bot_id: bot.id.clone(),
                    assignment: "Review.".into(),
                    change_id: change_id.clone(),
                    acceptance_criteria: Some("a".repeat(MAX_ACCEPTANCE + 1)),
                    idempotency_key: None,
                },
            ),
            (
                "idempotency too long",
                InvokeInput {
                    bot_id: bot.id.clone(),
                    assignment: "Review.".into(),
                    change_id: change_id.clone(),
                    acceptance_criteria: None,
                    idempotency_key: Some("k".repeat(MAX_IDEMPOTENCY + 1)),
                },
            ),
            (
                "idempotency not printable",
                InvokeInput {
                    bot_id: bot.id.clone(),
                    assignment: "Review.".into(),
                    change_id: change_id.clone(),
                    acceptance_criteria: None,
                    idempotency_key: Some("bad\nkey".into()),
                },
            ),
            (
                "empty assignment",
                InvokeInput {
                    bot_id: bot.id.clone(),
                    assignment: "   ".into(),
                    change_id: change_id.clone(),
                    ..Default::default()
                },
            ),
        ] {
            let rejected = error(prepare_invocation(&f.store, &source, input, true, false));
            assert!(
                rejected.contains("specialist_over_budget") || rejected.contains("specialist_invalid"),
                "{label}: {rejected}"
            );
        }

        let catalog = crate::agent_tools::catalog();
        let tool = catalog
            .iter()
            .find(|tool| tool["name"] == TOOL_NAME)
            .expect("task specialist tool must be in the catalog");
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        let valid = json!({
            "botId": bot.id,
            "assignment": "Review the frozen diff.",
            "changeId": change_id,
            "acceptanceCriteria": "Return evidence.",
            "idempotencyKey": "key-1"
        });
        crate::agent_tools::validate_spec(&catalog, TOOL_NAME, &valid).unwrap();
        let parsed = InvokeInput::from_tool_args(&valid).unwrap();
        assert_eq!(parsed.bot_id, bot.id);
        assert_eq!(parsed.idempotency_key.as_deref(), Some("key-1"));
        for (label, bad) in [
            ("missing change", json!({"botId": bot.id, "assignment": "Review."})),
            ("missing bot", json!({"assignment": "Review.", "changeId": change_id})),
            ("missing assignment", json!({"botId": bot.id, "changeId": change_id})),
            (
                "images",
                json!({"botId": bot.id, "assignment": "Review.", "changeId": change_id, "images": []}),
            ),
            (
                "attachments",
                json!({"botId": bot.id, "assignment": "Review.", "changeId": change_id, "attachments": []}),
            ),
            (
                "mode",
                json!({"botId": bot.id, "assignment": "Review.", "changeId": change_id, "mode": "full"}),
            ),
            (
                "model",
                json!({"botId": bot.id, "assignment": "Review.", "changeId": change_id, "model": "x"}),
            ),
            (
                "skills",
                json!({"botId": bot.id, "assignment": "Review.", "changeId": change_id, "skills": []}),
            ),
            (
                "permissions",
                json!({"botId": bot.id, "assignment": "Review.", "changeId": change_id, "permissions": {}}),
            ),
            (
                "transcript",
                json!({"botId": bot.id, "assignment": "Review.", "changeId": change_id, "transcript": "secret"}),
            ),
            (
                "extra field",
                json!({"botId": bot.id, "assignment": "Review.", "changeId": change_id, "foo": "bar"}),
            ),
        ] {
            assert!(
                crate::agent_tools::validate_spec(&catalog, TOOL_NAME, &bad).is_err(),
                "schema accepted {label}"
            );
            assert!(InvokeInput::from_tool_args(&bad).is_err(), "from_tool_args accepted {label}");
        }
        let too_long = json!({
            "botId": bot.id,
            "assignment": "a".repeat(MAX_ASSIGNMENT + 1),
            "changeId": change_id
        });
        assert!(crate::agent_tools::validate_spec(&catalog, TOOL_NAME, &too_long).is_err());
    }

    #[test]
    fn idempotency_replays_identically_and_rejects_conflicts_without_a_second_recipient() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let second_change = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let mut request = input(&bot, &change_id, "Review this exact diff.");
        request.idempotency_key = Some("stable-key".into());
        let first = prepare_invocation(&f.store, &source, request.clone(), true, false).unwrap();
        assert!(!first.replayed);
        let replay = prepare_invocation(&f.store, &source, request, true, false).unwrap();
        assert!(replay.replayed);
        assert_eq!(replay.invocation.id, first.invocation.id);
        assert_eq!(
            replay.invocation.target_session_id,
            first.invocation.target_session_id
        );
        assert!(replay.prompt.is_empty());
        let rows: i64 = f
            .store
            .db
            .query_row(
                "SELECT COUNT(*) FROM task_specialist_invocations WHERE source_session_id=?1",
                [&source],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 1, "replay creates no second invocation");
        let targets: i64 = f
            .store
            .db
            .query_row(
                "SELECT COUNT(*) FROM bot_threads WHERE bot_id=?1 AND substr(external_id,1,11)='specialist:'",
                [&bot.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(targets, 1, "replay creates no second recipient conversation");

        for (label, conflicting) in [
            (
                "assignment",
                InvokeInput {
                    assignment: "Different assignment.".into(),
                    ..input(&bot, &change_id, "Review this exact diff.")
                },
            ),
            (
                "criteria",
                InvokeInput {
                    acceptance_criteria: Some("Different criteria.".into()),
                    ..input(&bot, &change_id, "Review this exact diff.")
                },
            ),
            (
                "change",
                InvokeInput {
                    change_id: second_change,
                    ..input(&bot, &change_id, "Review this exact diff.")
                },
            ),
        ] {
            let mut conflicting = conflicting;
            conflicting.idempotency_key = Some("stable-key".into());
            let rejected = error(prepare_invocation(
                &f.store,
                &source,
                conflicting,
                true,
                false,
            ));
            assert!(
                rejected.contains("specialist_idempotency_conflict"),
                "{label}: {rejected}"
            );
        }
        let other_bot = f.bot("Other Reviewer", "claude", "default", "ask");
        let mut other_request = input(&other_bot, &change_id, "Review this exact diff.");
        other_request.idempotency_key = Some("stable-key".into());
        let rejected = error(prepare_invocation(
            &f.store,
            &source,
            other_request,
            true,
            false,
        ));
        assert!(rejected.contains("specialist_idempotency_conflict"), "{rejected}");
    }

    #[test]
    fn settlement_rejects_duplicates_stale_cancelled_and_wrong_target_callbacks() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Review."),
            true,
            false,
        )
        .unwrap();
        let invocation = prepared.invocation;
        mark_running(&f.store, &invocation.id).unwrap();

        assert_eq!(
            settle(&f.store, &source, true, "wrong target cannot settle").unwrap(),
            None
        );
        let unchanged = invocation_by_id(&f.store, &invocation.id).unwrap();
        assert_eq!(unchanged.status, "running");
        assert_eq!(unchanged.result, None);

        let completed = settle(
            &f.store,
            &invocation.target_session_id,
            true,
            "Verified result.",
        )
        .unwrap()
        .unwrap();
        assert_eq!(completed.status, "completed");
        assert_eq!(completed.result.as_deref(), Some("Verified result."));
        let duplicate =
            settle(&f.store, &invocation.target_session_id, true, "Different duplicate.").unwrap();
        assert_eq!(duplicate, None);
        let after_duplicate = invocation_by_id(&f.store, &invocation.id).unwrap();
        assert_eq!(after_duplicate, completed, "duplicate callback mutates nothing");

        let cancelled_prepare = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Review another snapshot."),
            true,
            false,
        )
        .unwrap();
        let cancelled_inv = cancelled_prepare.invocation;
        mark_running(&f.store, &cancelled_inv.id).unwrap();
        let cancelled =
            cancel_invocation(&f.store, &source, &cancelled_inv.id).unwrap();
        assert_eq!(cancelled.status, "cancelled");
        assert_eq!(
            settle(
                &f.store,
                &cancelled_inv.target_session_id,
                true,
                "Late stale callback."
            )
            .unwrap(),
            None
        );
        let after_stale = invocation_by_id(&f.store, &cancelled_inv.id).unwrap();
        assert_eq!(after_stale, cancelled, "stale callback mutates cancelled row");
        let cancel_again = error(cancel_invocation(&f.store, &source, &cancelled_inv.id));
        assert!(cancel_again.contains("specialist_terminal"), "{cancel_again}");
        let cancel_completed = error(cancel_invocation(&f.store, &source, &invocation.id));
        assert!(cancel_completed.contains("specialist_terminal"), "{cancel_completed}");
        let wrong_source = error(cancel_invocation(&f.store, "other-source", &invocation.id));
        assert!(wrong_source.contains("specialist_not_found"), "{wrong_source}");
    }

    #[test]
    fn cancellation_is_isolated_to_one_target_session_and_bot_desktop_stays_untouched() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let second_change = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let desktop = crate::bots::thread_session(
            &f.store,
            &bot,
            DESKTOP,
            DESKTOP,
            "Reviewer · You",
        )
        .unwrap()
        .0;
        let unrelated = f.source_task("ask");
        let first = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "First review."),
            true,
            false,
        )
        .unwrap()
        .invocation;
        mark_running(&f.store, &first.id).unwrap();
        let second = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &second_change, "Second review."),
            true,
            false,
        )
        .unwrap()
        .invocation;
        mark_running(&f.store, &second.id).unwrap();
        for session in [&desktop, &unrelated, &first.target_session_id, &second.target_session_id] {
            f.store
                .db
                .execute("UPDATE sessions SET status='running',updated_at=10 WHERE id=?1", [session])
                .unwrap();
        }
        let session_json = |sid: &str| serde_json::to_value(f.store.session(sid).unwrap()).unwrap();
        let desktop_before = session_json(&desktop);
        let unrelated_before = session_json(&unrelated);
        let source_before = session_json(&source);
        let bot_before = crate::bots::get(&f.store, &bot.id).unwrap();
        let memories_before = crate::bots::memories(&f.store, &bot.id).unwrap();

        let cancelled = cancel_invocation(&f.store, &source, &first.id).unwrap();
        assert_eq!(cancelled.status, "cancelled");
        assert_eq!(cancelled.target_session_id, first.target_session_id);
        assert_ne!(cancelled.target_session_id, desktop);
        assert_ne!(cancelled.target_session_id, source);
        assert_eq!(session_json(&desktop), desktop_before);
        assert_eq!(session_json(&unrelated), unrelated_before);
        assert_eq!(session_json(&source), source_before);
        let second_after = invocation_by_id(&f.store, &second.id).unwrap();
        assert_eq!(second_after.status, "running");
        assert_eq!(second_after.target_session_id, second.target_session_id);
        assert_eq!(crate::bots::get(&f.store, &bot.id).unwrap(), bot_before);
        assert_eq!(crate::bots::memories(&f.store, &bot.id).unwrap(), memories_before);
        assert_eq!(f.store.session(&desktop).unwrap().status, "running");
        assert_eq!(f.store.session(&unrelated).unwrap().status, "running");
    }

    #[test]
    fn source_and_bot_rows_skills_mode_model_memory_and_checkout_are_invariant() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let source_before = serde_json::to_value(f.store.session(&source).unwrap()).unwrap();
        let source_messages_before: Vec<(i64, String, String)> = {
            let mut statement = f
                .store
                .db
                .prepare("SELECT id,role,content FROM messages WHERE session_id=?1 ORDER BY id")
                .unwrap();
            statement
                .query_map([&source], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let bot_before = crate::bots::get(&f.store, &bot.id).unwrap();
        let memories_before = crate::bots::memories(&f.store, &bot.id).unwrap();
        let checkout_before = std::fs::read(f.repo.join("review.txt")).unwrap();
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Read-only review."),
            true,
            false,
        )
        .unwrap();
        mark_running(&f.store, &prepared.invocation.id).unwrap();
        settle(
            &f.store,
            &prepared.invocation.target_session_id,
            true,
            "Looks good.",
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(f.store.session(&source).unwrap()).unwrap(),
            source_before
        );
        let source_messages_after: Vec<(i64, String, String)> = {
            let mut statement = f
                .store
                .db
                .prepare("SELECT id,role,content FROM messages WHERE session_id=?1 ORDER BY id")
                .unwrap();
            statement
                .query_map([&source], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(source_messages_after, source_messages_before);
        assert_eq!(std::fs::read(f.repo.join("review.txt")).unwrap(), checkout_before);
        assert_eq!(git(&f.repo, &["rev-parse", "HEAD"]), f.commit);
        let bot_after = crate::bots::get(&f.store, &bot.id).unwrap();
        assert_eq!(bot_after, bot_before);
        assert_eq!(bot_after.mode, "full");
        assert_eq!(bot_after.skills, vec!["review".to_string()]);
        assert_eq!(bot_after.model, "default");
        assert_eq!(crate::bots::memories(&f.store, &bot.id).unwrap(), memories_before);
        assert_eq!(
            read_only_policy(&f.store, &prepared.invocation.target_session_id).unwrap(),
            Some(ReviewerToolPolicy::NativeReadOnly)
        );
    }

    #[test]
    fn stored_and_returned_fields_never_include_private_bot_data_source_transcript_or_raw_prompt() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Review the frozen artifact."),
            true,
            false,
        )
        .unwrap();
        let prompt = prepared.prompt.clone();
        let invocation = prepared.invocation;
        let stored = serde_json::to_string(&invocation_by_id(&f.store, &invocation.id).unwrap()).unwrap();
        let returned = serde_json::to_string(&invocation).unwrap();
        let options = serde_json::to_string(&options_with(&f.store, &source, true, false).unwrap()).unwrap();
        for text in [&stored, &returned, &options] {
            for forbidden in [
                "BOT_PRIVATE_INSTRUCTIONS",
                "BOT_PRIVATE_GOALS",
                "BOT_PRIVATE_SOUL",
                "BOT_PRIVATE_MEMORY",
                "SOURCE_PRIVATE_TRANSCRIPT",
                "Task specialist handoff",
                prompt.as_str(),
            ] {
                assert!(!text.contains(forbidden), "leaked {forbidden}: {text}");
            }
        }
        assert!(!prompt.contains("BOT_PRIVATE_INSTRUCTIONS"));
        assert!(!prompt.contains("BOT_PRIVATE_MEMORY"));
        let context = invocation.context.to_string();
        assert!(context.contains("src/review.rs"));
        assert!(!context.contains("SOURCE_PRIVATE_TRANSCRIPT"));
        let options = options_with(&f.store, &source, true, false).unwrap();
        assert_eq!(options.source.as_ref().unwrap().commit, f.commit);
        assert_eq!(options.source.as_ref().unwrap().latest_change_id.as_deref(), Some(change_id.as_str()));
        let specialist = options
            .specialists
            .iter()
            .find(|specialist| specialist.id == bot.id)
            .unwrap();
        assert_eq!(specialist.provider, "claude");
        assert_eq!(specialist.model, "default");
        assert_eq!(specialist.mode, "full");
        assert_eq!(specialist.skills, vec!["review".to_string()]);
        assert_eq!(options.invocations.len(), 1);
        assert_eq!(options.invocations[0].id, invocation.id);
    }

    #[test]
    fn result_is_bounded_to_32_kib_with_sha256_and_truncation_flag() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Review."),
            true,
            false,
        )
        .unwrap();
        mark_running(&f.store, &prepared.invocation.id).unwrap();
        let reply = format!("{}\nTAIL_MARKER_BEYOND_BUDGET", "é".repeat(MAX_RESULT_BYTES));
        let settled = settle(
            &f.store,
            &prepared.invocation.target_session_id,
            true,
            &reply,
        )
        .unwrap()
        .unwrap();
        assert_eq!(settled.status, "completed");
        assert!(settled.result_truncated);
        let result = settled.result.as_deref().unwrap();
        assert!(result.len() <= MAX_RESULT_BYTES);
        assert!(!result.contains("TAIL_MARKER_BEYOND_BUDGET"));
        let expected_sha = sha256_hex(result.as_bytes());
        assert_eq!(settled.result_sha256.as_deref(), Some(expected_sha.as_str()));
        assert!(std::str::from_utf8(result.as_bytes()).is_ok());

        let failed_prepare = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Review fail path."),
            true,
            false,
        )
        .unwrap();
        mark_running(&f.store, &failed_prepare.invocation.id).unwrap();
        let failed = settle(
            &f.store,
            &failed_prepare.invocation.target_session_id,
            false,
            &"error ".repeat(2000),
        )
        .unwrap()
        .unwrap();
        assert_eq!(failed.status, "failed");
        assert_eq!(failed.result, None);
        assert!(failed.result_sha256.is_none());
        assert!(failed.error.as_deref().unwrap().len() <= MAX_ERROR_BYTES);
        assert!(failed.finished_at.is_some());
    }

    #[test]
    fn read_only_policy_denies_permission_expansion_and_restricts_hosts() {
        let policy = ReviewerToolPolicy::NativeReadOnly;
        assert_eq!(
            serde_json::to_string(&policy).unwrap(),
            format!("\"{PERMISSION_POLICY}\"")
        );
        let generic_host = ToolHost {
            tools: vec![json!({
                "type": "function",
                "name": "pandacode_read_file",
                "description": "Read a file.",
                "inputSchema": {"type": "object", "properties": {}, "required": []}
            })],
            approval_tools: Default::default(),
            handler: Arc::new(|_, _| Box::pin(async { Ok(json!({"ok": true})) })),
        };
        assert!(policy.restrict_host(Some(generic_host)).unwrap().is_none());
        assert!(policy.restrict_host(None).unwrap().is_none());
        assert!(policy.validate().is_ok());
        assert!(ReviewerToolPolicy::from_user_grants(
            ReviewerPhase::Review,
            "not-a-user-authorization",
            &[],
            &[],
        )
        .is_err());

        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Review."),
            true,
            false,
        )
        .unwrap();
        assert_eq!(
            read_only_policy(&f.store, &prepared.invocation.target_session_id).unwrap(),
            Some(ReviewerToolPolicy::NativeReadOnly)
        );
        assert_eq!(
            crate::bots::gateway::native_approval_gate(
                &f.store,
                &prepared.invocation.target_session_id
            )
            .unwrap(),
            crate::bots::gateway::NativeApprovalGate::Deny
        );
        assert_eq!(
            prepared.invocation.bot_snapshot.mode,
            "full",
            "the stored bot profile is never rewritten by the read-only launch"
        );
        assert_eq!(prepared.invocation.permission_policy, PERMISSION_POLICY);
    }

    #[test]
    fn startup_reconciles_interrupted_active_rows_without_touching_terminal_rows() {
        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let active = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Interrupted review."),
            true,
            false,
        )
        .unwrap()
        .invocation;
        mark_running(&f.store, &active.id).unwrap();
        let finished = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &change_id, "Already completed review."),
            true,
            false,
        )
        .unwrap()
        .invocation;
        mark_running(&f.store, &finished.id).unwrap();
        let completed = settle(
            &f.store,
            &finished.target_session_id,
            true,
            "Done.",
        )
        .unwrap()
        .unwrap();
        crate::bots::startup_prepare(&f.store).unwrap();
        let reconciled = invocation_by_id(&f.store, &active.id).unwrap();
        assert_eq!(reconciled.status, "failed");
        assert!(reconciled.error.as_deref().is_some_and(|error| error.contains("Interrupted")));
        assert!(reconciled.finished_at.is_some());
        assert_eq!(reconciled.result, None);
        let untouched = invocation_by_id(&f.store, &finished.id).unwrap();
        assert_eq!(untouched, completed);
    }

    fn specialist_row_counts(f: &Fixture) -> (i64, i64) {
        let invocations: i64 = f
            .store
            .db
            .query_row(
                "SELECT COUNT(*) FROM task_specialist_invocations",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let recipients: i64 = f
            .store
            .db
            .query_row(
                "SELECT COUNT(*) FROM bot_threads WHERE substr(external_id,1,11)='specialist:'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        (invocations, recipients)
    }

    #[test]
    fn gateway_inbound_boundary_rejects_overbound_handoff_with_zero_mutation_and_keeps_exact_positive() {
        let max = crate::bots::gateway::MAX_INBOUND;
        let ascii = "a".repeat(max);
        assert_eq!(
            crate::bots::gateway::validate_exact_inbound(&ascii).unwrap(),
            ascii
        );
        assert!(crate::bots::gateway::validate_exact_inbound(&"a".repeat(max + 1))
            .unwrap_err()
            .contains("specialist_over_budget"));
        let unicode = "é".repeat(max);
        assert_eq!(
            crate::bots::gateway::validate_exact_inbound(&unicode).unwrap(),
            unicode,
            "the gateway limit counts characters, not bytes"
        );
        assert!(crate::bots::gateway::validate_exact_inbound(&"é".repeat(max + 1)).is_err());

        let f = fixture();
        let source = f.source_task("ask");
        let bot = f.bot_with_private_state();
        let over_patch = format!("@@ -1 +1 @@\n-{}\n+ok\n", "a".repeat(40 * 1024));
        let over_change = f.add_change_details(&source, "src/review.rs", &over_patch, json!({}));
        let overbound = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &over_change, "Review the frozen diff."),
            true,
            false,
        ));
        assert!(overbound.contains("specialist_over_budget"), "{overbound}");
        assert_eq!(specialist_row_counts(&f), (0, 0));

        let positive_change = f.add_change(&source);
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &positive_change, "Review the frozen diff."),
            true,
            false,
        )
        .unwrap();
        let invocation = &prepared.invocation;
        assert_eq!(
            invocation.artifact_sha256,
            sha256_hex(invocation.context_json.as_bytes())
        );
        assert!(!invocation.context_json.is_empty());
        assert_eq!(
            crate::bots::gateway::validate_exact_inbound(&prepared.prompt).unwrap(),
            prepared.prompt
        );
        assert_eq!(
            crate::bots::gateway::bounded_inbound_text(&prepared.prompt),
            prepared.prompt
        );
        assert!(prepared.prompt.chars().count() <= max);
        assert_eq!(specialist_row_counts(&f), (1, 1));
    }

    #[test]
    fn provenance_rejects_legacy_unattributed_concurrent_stale_and_wrong_worktree_before_admission() {
        let f = fixture();
        let source = f.source_task("ask");
        let bot = f.bot_with_private_state();

        let legacy = f.add_change(&source);
        f.edit_change_summary(&legacy, |summary| {
            let object = summary.as_object_mut().unwrap();
            object.remove("capturedCommit");
            object.remove("capturedWorktreePath");
        });
        let legacy_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &legacy, "Review legacy snapshot."),
            true,
            false,
        ));
        assert!(legacy_error.contains("specialist_change_invalid"), "{legacy_error}");

        let unattributed = f.add_change_details(
            &source,
            "src/review.rs",
            "@@ -1 +1 @@\n-old\n+new\n",
            json!({"attributed": false}),
        );
        let unattributed_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &unattributed, "Review unattributed snapshot."),
            true,
            false,
        ));
        assert!(unattributed_error.contains("specialist_change_invalid"), "{unattributed_error}");

        let concurrent = f.add_change_details(
            &source,
            "src/review.rs",
            "@@ -1 +1 @@\n-old\n+new\n",
            json!({"concurrent": true}),
        );
        let concurrent_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &concurrent, "Review concurrent snapshot."),
            true,
            false,
        ));
        assert!(concurrent_error.contains("specialist_change_invalid"), "{concurrent_error}");

        let other_worktree = f.root.join("other-worktree");
        std::fs::create_dir_all(&other_worktree).unwrap();
        let other_worktree = std::fs::canonicalize(&other_worktree)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let wrong_worktree = f.add_change_details(
            &source,
            "src/review.rs",
            "@@ -1 +1 @@\n-old\n+new\n",
            json!({"capturedWorktreePath": other_worktree}),
        );
        let worktree_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &wrong_worktree, "Review wrong worktree snapshot."),
            true,
            false,
        ));
        assert!(worktree_error.contains("different worktree"), "{worktree_error}");
        assert_eq!(specialist_row_counts(&f), (0, 0));

        let stale = f.add_change(&source);
        std::fs::write(f.repo.join("next.txt"), "advanced HEAD\n").unwrap();
        git(&f.repo, &["add", "next.txt"]);
        git(&f.repo, &["commit", "-q", "-m", "Advance HEAD"]);
        let advanced = git(&f.repo, &["rev-parse", "HEAD"]);
        assert_ne!(advanced, f.commit);
        let stale_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &stale, "Review stale snapshot."),
            true,
            false,
        ));
        assert!(stale_error.contains("stale"), "{stale_error}");
        assert_eq!(specialist_row_counts(&f), (0, 0));

        let frozen = f.add_change_details(
            &source,
            "src/review.rs",
            "@@ -1 +1 @@\n-old\n+new\n",
            json!({"capturedCommit": advanced.clone()}),
        );
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &frozen, "Review current frozen snapshot."),
            true,
            false,
        )
        .unwrap();
        assert_eq!(prepared.invocation.source_commit, advanced);
        assert!(prepared.prompt.contains(&advanced));
        assert!(prepared.prompt.contains(&std::fs::canonicalize(&f.repo).unwrap().to_string_lossy().to_string()));
        assert_eq!(specialist_row_counts(&f), (1, 1));
    }

    #[test]
    fn sensitive_patch_paths_and_private_recipient_memory_are_refused_or_omitted_before_provider() {
        let f = fixture();
        let source = f.source_task("ask");
        let bot = f.bot_with_private_state();

        let credential_patch = "@@ -1 +1 @@\n-old\n+const LEAK: &str = \"ghp_SYNTHETIC_CREDENTIAL_TOKEN_1234567890\";\n";
        let credential_change =
            f.add_change_details(&source, "src/review.rs", credential_patch, json!({}));
        let credential_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &credential_change, "Review this diff."),
            true,
            false,
        ));
        assert!(credential_error.contains("specialist_artifact_unsafe"), "{credential_error}");

        let sensitive_path = f.add_change_details(
            &source,
            ".env",
            "@@ -1 +1 @@\n-A=1\n+B=2\n",
            json!({}),
        );
        let path_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &sensitive_path, "Review this diff."),
            true,
            false,
        ));
        assert!(path_error.contains("sensitive path"), "{path_error}");

        let oversized_patch = format!("@@ -1 +1 @@\n+{}\n", "a".repeat(MAX_PATCH_BYTES));
        let oversized = f.add_change_details(&source, "src/review.rs", &oversized_patch, json!({}));
        let oversized_error = error(prepare_invocation(
            &f.store,
            &source,
            input(&bot, &oversized, "Review this diff."),
            true,
            false,
        ));
        assert!(oversized_error.contains("specialist_over_budget"), "{oversized_error}");
        assert_eq!(specialist_row_counts(&f), (0, 0));

        let positive_change = f.add_change(&source);
        let prepared = prepare_invocation(
            &f.store,
            &source,
            input(&bot, &positive_change, "Review the frozen diff."),
            true,
            false,
        )
        .unwrap();
        assert!(prepared.prompt.contains("not a guarantee"));
        let context: Value = serde_json::from_str(&prepared.invocation.context_json).unwrap();
        assert_eq!(context["contextPolicy"]["secretsScreened"], true);
        assert_eq!(context["contextPolicy"]["secretsGuaranteedAbsent"], false);
        assert!(context["contextPolicy"]["screeningLimitation"]
            .as_str()
            .unwrap()
            .contains("not a guarantee"));
        assert!(context["contextPolicy"].get("secretsIncluded").is_none());

        let (desktop, _) =
            crate::bots::thread_session(&f.store, &bot, DESKTOP, DESKTOP, "Reviewer · You")
                .unwrap();
        let scoped = crate::bots::gateway::specialist_scoped_turn(
            &f.store,
            &bot,
            &prepared.invocation.target_session_id,
            "HANDOFF_ONLY_TEXT",
        )
        .unwrap()
        .unwrap();
        assert!(scoped.contains("HANDOFF_ONLY_TEXT"));
        for private in [
            "BOT_PRIVATE_MEMORY",
            "BOT_PRIVATE_GOALS",
            "BOT_PRIVATE_SOUL",
            "mcp-local",
            "You have no saved memories yet",
        ] {
            assert!(!scoped.contains(private), "leaked private recipient context: {private}");
        }
        assert!(crate::bots::gateway::specialist_scoped_turn(
            &f.store,
            &bot,
            &desktop,
            "ordinary bot message",
        )
        .unwrap()
        .is_none(), "ordinary bot paths keep their existing brief policy");
        assert_eq!(specialist_row_counts(&f), (1, 1));
    }

    #[test]
    fn unattended_web_headless_and_team_paths_omit_and_deny_specialist_tool_without_mutation() {
        use crate::turn_origin::Origin;
        assert!(crate::agent_tools::task_specialist_tool_allowed(
            Origin::Attended,
            false,
            false
        ));
        for (origin, headless, excluded) in [
            (Origin::Unattended, false, false),
            (Origin::Attended, true, false),
            (Origin::Attended, false, true),
            (Origin::Unattended, true, true),
        ] {
            assert!(!crate::agent_tools::task_specialist_tool_allowed(
                origin, headless, excluded
            ));
        }
        let (denied_tools, denied_approvals) = crate::agent_tools::host_catalog_for(false);
        assert!(denied_tools.iter().all(|tool| tool["name"] != TOOL_NAME));
        assert!(!denied_approvals.contains(TOOL_NAME));
        let (allowed_tools, allowed_approvals) = crate::agent_tools::host_catalog_for(true);
        assert!(allowed_tools.iter().any(|tool| tool["name"] == TOOL_NAME));
        assert!(allowed_approvals.contains(TOOL_NAME));

        let f = fixture();
        let source = f.source_task("ask");
        let change_id = f.add_change(&source);
        let bot = f.bot_with_private_state();
        let args = json!({
            "botId": bot.id,
            "assignment": "Review the frozen diff.",
            "changeId": change_id,
            "acceptanceCriteria": "Return evidence."
        });
        let mut denied_args = args.clone();
        let dispatch_error = crate::agent_tools::validate_dispatch_for(
            TOOL_NAME,
            &mut denied_args,
            &source,
            false,
        )
        .unwrap_err();
        assert!(dispatch_error.contains("specialist_unavailable"), "{dispatch_error}");
        let denied = error(crate::agent_tools::task_specialist_call(false, &args));
        assert!(denied.contains("specialist_unavailable"), "{denied}");
        assert_eq!(specialist_row_counts(&f), (0, 0));

        let mut allowed_args = args.clone();
        assert!(crate::agent_tools::validate_dispatch_for(
            TOOL_NAME,
            &mut allowed_args,
            &source,
            true
        )
        .is_ok());
        let parsed = crate::agent_tools::task_specialist_call(true, &args).unwrap();
        assert_eq!(parsed.bot_id, bot.id);
        assert_eq!(parsed.change_id, change_id);
    }
}
