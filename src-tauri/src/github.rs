//! GitHub through the user's own `gh` CLI. PandaCode stores no tokens: every call
//! runs the signed-in CLI with a null stdin, bounded output, and a deadline, and
//! only ever from a project's checkout so the repository is the remote's.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::Path, process::Command, sync::atomic::{AtomicBool, Ordering}, time::Duration};

use crate::workspace::{checked, run_process, tool_git_env, Capture, Trust};

pub(crate) const OUTPUT_LIMIT: usize = 2 * 1024 * 1024;
const GH_INSTALL: &str = "brew install gh";
static INSTALLING: AtomicBool = AtomicBool::new(false);
const OBSERVE_OUTPUT_LIMIT: usize = 64 * 1024;
const BODY_LIMIT: usize = 4 * 1024;
const IMPORT_BODY_LIMIT: usize = 16 * 1024;
pub const MAX_REFERENCES: usize = 5;
pub(crate) const TIMEOUT: Duration = Duration::from_secs(30);
const OBSERVE_EVENT_KINDS: &[&str] = &[
    "issues.opened",
    "issues.edited",
    "issue_comment.created",
    "pull_request.opened",
    "pull_request_review.submitted",
    "check_run.completed",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObserveEvent {
    pub repository: String,
    pub actor: String,
    pub event_kind: String,
    pub subject_key: String,
    pub delivery_id: String,
    pub sequence: i64,
}

pub(crate) fn supports_observe_event(event_kind: &str) -> bool {
    OBSERVE_EVENT_KINDS.contains(&event_kind)
}

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    pub name_with_owner: String,
    pub default_branch: String,
    pub url: String,
}
#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GithubStatus {
    pub installed: bool,
    pub version: String,
    pub authenticated: bool,
    pub login: Option<String>,
    pub repo: Option<Repository>,
    pub error: Option<String>,
}
/// The GitHub CLI's own install surface, separate from [GithubStatus]: it needs no project.
#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GhCli {
    pub installed: bool,
    pub version: String,
    pub install: String,
    /// The detected executable; empty when gh is missing.
    pub path: String,
}
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub kind: String,
    pub number: i64,
    pub title: String,
    pub state: String,
    pub url: String,
    pub author: String,
}
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub number: i64,
    pub title: String,
    pub body: String,
    pub state: String,
    pub url: String,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub updated_at: String,
}
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub kind: String,
    pub number: i64,
    pub title: String,
    pub state: String,
    pub url: String,
    pub author: String,
    pub body: String,
    pub labels: Vec<String>,
    pub truncated: bool,
}
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LinkState {
    pub kind: String,
    pub number: i64,
    pub state: String,
    pub title: String,
    pub url: String,
}
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pub number: i64,
    pub url: String,
    pub title: String,
    pub state: String,
}
#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct IssueFilter {
    #[serde(default)]
    pub assigned_to_me: bool,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
}

/// `gh` as the user's shell finds it. Apps opened from Finder or the Dock inherit a
/// minimal PATH without Homebrew, so look where coding CLIs are found too, and pass that
/// PATH on for the `git` that `gh` runs. That `git` runs the checkout's hooks and filters, so
/// `gh` builds through `isolated_command` like every Git call (a web tab's or Connect's merge
/// runs isolated while computer use is on).
fn gh_base(root: &Path) -> Result<Command, String> {
    let program = crate::providers::tool_path("gh").unwrap_or_else(|| "gh".into());
    let mut command = crate::workspace::isolated_command(program.into(), Vec::new(), "the GitHub CLI")?;
    command.current_dir(root);
    if let Ok(path) = crate::providers::executable_path() {
        command.env("PATH", path);
    }
    Ok(command)
}
fn gh_command(root: &Path, args: &[&str]) -> Result<Command, String> {
    let mut command = gh_base(root)?;
    command
        .args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "cat")
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0");
    Ok(command)
}
pub(crate) fn run_gh(root: &Path, args: &[&str], timeout: Duration) -> Result<Capture, String> {
    run_gh_as(root, args, timeout, Trust::Desktop)
}
/// `gh` with the call's `trust`: for an untrusted phone the `git` that `gh` runs in the
/// checkout gets the closed gate's overrides ([`tool_git_env`]); Desktop adds nothing.
fn gh_trusted_command(root: &Path, args: &[&str], trust: Trust) -> Result<Command, String> {
    let mut command = gh_command(root, args)?;
    // The preflight and the delegated Git must inspect the same checkout and config.
    // Match workspace's Git environment isolation for an untrusted caller.
    if trust.untrusted() {
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("GIT_") {
                command.env_remove(key);
            }
        }
    }
    command.envs(tool_git_env(trust));
    Ok(command)
}
pub(crate) fn run_gh_as(root: &Path, args: &[&str], timeout: Duration, trust: Trust) -> Result<Capture, String> {
    checked(run_process(gh_trusted_command(root, args, trust)?, "GitHub CLI", OUTPUT_LIMIT, timeout)?)
}
/// SuperAgent-only effect runner. Ordinary Connect and GitHub calls retain
/// their existing behavior. A revoked runtime cannot keep a CLI process alive.
pub(crate) fn run_gh_guarded(
    root: &Path,
    args: &[&str],
    timeout: Duration,
    still_current: impl Fn() -> bool,
) -> Result<Capture, String> {
    checked(crate::workspace::run_process_guarded(
        gh_command(root, args)?, "GitHub CLI", OUTPUT_LIMIT, timeout, still_current,
    )?)
}

fn run_gh_limited(
    root: &Path,
    args: &[&str],
    limit: usize,
    timeout: Duration,
) -> Result<Capture, String> {
    checked(run_process(gh_command(root, args)?, "GitHub CLI", limit, timeout)?)
}
pub(crate) fn json(capture: &Capture) -> Result<serde_json::Value, String> {
    if capture.truncated {
        return Err("The GitHub response was too large to read.".into());
    }
    serde_json::from_slice(&capture.bytes).map_err(|_| "GitHub returned an unexpected response.".into())
}
pub(crate) fn text(value: &serde_json::Value, key: &str) -> String {
    value.get(key).and_then(|v| v.as_str()).unwrap_or_default().to_string()
}
pub(crate) fn names(value: &serde_json::Value, key: &str, field: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(|v| v.as_array())
        .map(|items| items.iter().filter_map(|item| item.get(field)?.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}
pub(crate) fn state_of(value: &serde_json::Value) -> String {
    let state = text(value, "state").to_ascii_lowercase();
    if state == "open" && value.get("isDraft").and_then(|v| v.as_bool()) == Some(true) {
        "draft".into()
    } else {
        state
    }
}
/// Cut at a character boundary and say so, so an excerpt never pretends to be whole.
pub(crate) fn excerpt(body: &str, limit: usize) -> (String, bool) {
    if body.len() <= limit {
        return (body.to_string(), false);
    }
    let mut end = limit;
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    (body[..end].to_string(), true)
}
fn valid_query(query: &str) -> Result<String, String> {
    let query = query.trim();
    if query.len() > 200 || query.contains('\0') {
        return Err("Shorten the GitHub search.".into());
    }
    Ok(query.to_string())
}
pub(crate) fn flag(name: &str, value: &str) -> String {
    // The `--flag=value` form keeps user text out of the CLI's option parser.
    format!("--{name}={value}")
}

fn observe_subject(subject_key: &str) -> Result<(&str, i64), String> {
    let Some((kind, number)) = subject_key.split_once(':') else {
        return Err("Choose an exact linked issue or pull request.".into());
    };
    if !matches!(kind, "issue" | "pull")
        || number.is_empty()
        || number.len() > 12
        || number.starts_with('0')
        || !number.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err("Choose an exact linked issue or pull request.".into());
    }
    let number = number.parse::<i64>().map_err(|_| "Invalid linked thread number.")?;
    if number <= 0 {
        return Err("Invalid linked thread number.".into());
    }
    Ok((kind, number))
}

fn observe_repository(repository: &str) -> Result<(&str, &str), String> {
    if repository.len() > 200 || repository != repository.to_ascii_lowercase() {
        return Err("The configured repository is not canonical.".into());
    }
    let Some((owner, name)) = repository.split_once('/') else {
        return Err("The configured repository is incomplete.".into());
    };
    let token = |value: &str| {
        !value.is_empty()
            && value.len() <= 100
            && !value.starts_with('.')
            && !value.contains("..")
            && value.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
            })
    };
    if !token(owner) || !token(name) {
        return Err("The configured repository is not a valid owner/name.".into());
    }
    Ok((owner, name))
}

fn observe_timestamp(value: &serde_json::Value, field: &str) -> Result<i64, String> {
    let raw = value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or("GitHub did not return required event timestamp metadata.")?;
    let at = chrono::DateTime::parse_from_rfc3339(raw)
        .map_err(|_| "GitHub returned invalid event timestamp metadata.")?
        .timestamp_millis();
    if at <= 0 {
        return Err("GitHub returned invalid event timestamp metadata.".into());
    }
    Ok(at)
}

fn observe_edit_delivery_id(global_id: &str) -> Result<String, String> {
    if global_id.is_empty() || global_id.len() > 256 || !global_id.is_ascii() {
        return Err("GitHub did not return a stable issue edit ID.".into());
    }
    let digest = Sha256::digest(global_id.as_bytes());
    let hex = b"0123456789abcdef";
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        encoded.push(hex[(byte >> 4) as usize] as char);
        encoded.push(hex[(byte & 0x0f) as usize] as char);
    }
    Ok(format!("gh-issues-edited-{encoded}"))
}

/// Fetch one source-allowlisted event for one exact, already-linked issue/PR.
/// Queries select only bounded event identity, actor, status and ordering
/// metadata; they never select issue/PR text, comments, diffs or model content.
/// `gh auth status` runs first.
pub(crate) fn observe_event(
    root: &Path,
    repository: &str,
    subject_key: &str,
    event_kind: &str,
) -> Result<ObserveEvent, String> {
    observe_event_with(repository, subject_key, event_kind, |args, limit, timeout| {
        let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
        run_gh_limited(root, &borrowed, limit, timeout)
    })
}

/// Injectable CLI boundary for deterministic native tests. Production calls the
/// user's `gh` with the same bounded arguments and authenticated check.
pub(crate) fn observe_event_with(
    repository: &str,
    subject_key: &str,
    event_kind: &str,
    mut run: impl FnMut(&[String], usize, Duration) -> Result<Capture, String>,
) -> Result<ObserveEvent, String> {
    let (owner, name) = observe_repository(repository)?;
    let (subject_kind, number) = observe_subject(subject_key)?;
    if !supports_observe_event(event_kind) {
        return Err("This event class is not supported by manual Observe intake.".into());
    }
    if matches!(event_kind, "issues.opened" | "issues.edited") && subject_kind != "issue"
        || matches!(event_kind, "pull_request.opened" | "pull_request_review.submitted" | "check_run.completed")
            && subject_kind != "pull"
    {
        return Err("The linked thread kind does not match the configured event class.".into());
    }

    let auth_args = vec![
        "auth".to_string(),
        "status".to_string(),
        flag("hostname", "github.com"),
    ];
    run(&auth_args, OBSERVE_OUTPUT_LIMIT, Duration::from_secs(10))?;

    let fragments = match event_kind {
        "issues.opened" | "pull_request.opened" => {
            "... on Issue { fullDatabaseId number author { login } } \
             ... on PullRequest { fullDatabaseId number author { login } }"
        }
        "issues.edited" => {
            "... on Issue { number createdAt userContentEdits(last: 1) { nodes { id editedAt editor { login } } } }"
        }
        "issue_comment.created" => {
            "... on Issue { number comments(last: 1) { nodes { fullDatabaseId author { login } } } } \
             ... on PullRequest { number comments(last: 1) { nodes { fullDatabaseId author { login } } } }"
        }
        "pull_request_review.submitted" => {
            "... on PullRequest { number reviews(last: 1) { nodes { fullDatabaseId submittedAt author { login } } } }"
        }
        "check_run.completed" => {
            "... on PullRequest { number commits(last: 1) { nodes { commit { checkSuites(last: 1) { nodes { checkRuns(last: 1) { nodes { fullDatabaseId status completedAt checkSuite { app { slug } } } } } } } } }"
        }
        _ => unreachable!("the supported event list is exhaustive"),
    };
    let query = format!(
        "query($owner: String!, $name: String!, $number: Int!) {{ \
           repository(owner: $owner, name: $name) {{ nameWithOwner \
             issueOrPullRequest(number: $number) {{ __typename {fragments} }} \
           }} \
         }}"
    );
    let args = vec![
        "api".to_string(),
        "graphql".to_string(),
        flag("hostname", "github.com"),
        flag("raw-field", &format!("owner={owner}")),
        flag("raw-field", &format!("name={name}")),
        // `gh api --field` type-converts the validated numeric value so the
        // GraphQL Int variable is sent as a number rather than a string.
        flag("field", &format!("number={number}")),
        flag("raw-field", &format!("query={query}")),
    ];
    let capture = run(&args, OBSERVE_OUTPUT_LIMIT, TIMEOUT)?;
    let response = json(&capture)?;
    if let Some(errors) = response.get("errors") {
        if !errors.as_array().is_some_and(Vec::is_empty) {
            return Err("GitHub returned GraphQL errors for the configured thread.".into());
        }
    }
    let repo_node = response
        .pointer("/data/repository")
        .ok_or("GitHub did not return the configured repository metadata.")?;
    let actual_repository = text(repo_node, "nameWithOwner").to_ascii_lowercase();
    if actual_repository != repository {
        return Err("GitHub returned a different repository than the configured source.".into());
    }
    let thread = repo_node
        .get("issueOrPullRequest")
        .filter(|node| !node.is_null())
        .ok_or("GitHub did not return the exact linked thread.")?;
    let actual_kind = match text(thread, "__typename").as_str() {
        "Issue" => "issue",
        "PullRequest" => "pull",
        _ => return Err("GitHub returned an unsupported thread type.".into()),
    };
    let actual_number = thread
        .get("number")
        .and_then(serde_json::Value::as_i64)
        .ok_or("GitHub returned an invalid thread number.")?;
    let actual_subject = format!("{actual_kind}:{actual_number}");
    if actual_subject != subject_key {
        return Err("GitHub returned a different thread than the configured link.".into());
    }

    let (derived_kind, event_node) = match (event_kind, actual_kind) {
        ("issues.opened", "issue") => ("issues.opened", thread),
        ("issues.edited", "issue") => (
            "issues.edited",
            thread
                .pointer("/userContentEdits/nodes/0")
                .filter(|node| !node.is_null())
                .ok_or("GitHub returned no issue edit metadata for this thread.")?,
        ),
        ("pull_request.opened", "pull") => ("pull_request.opened", thread),
        ("issue_comment.created", "issue" | "pull") => (
            "issue_comment.created",
            thread
                .pointer("/comments/nodes/0")
                .filter(|node| !node.is_null())
                .ok_or("GitHub returned no comment metadata for this thread.")?,
        ),
        ("pull_request_review.submitted", "pull") => (
            "pull_request_review.submitted",
            thread
                .pointer("/reviews/nodes/0")
                .filter(|node| !node.is_null())
                .ok_or("GitHub returned no submitted review metadata for this pull request.")?,
        ),
        ("check_run.completed", "pull") => (
            "check_run.completed",
            thread
                .pointer("/commits/nodes/0/commit/checkSuites/nodes/0/checkRuns/nodes/0")
                .filter(|node| !node.is_null())
                .ok_or("GitHub returned no check run metadata for this pull request.")?,
        ),
        _ => return Err("The linked thread does not match the configured event class.".into()),
    };
    if derived_kind == "pull_request_review.submitted"
        && event_node.get("submittedAt").and_then(serde_json::Value::as_str).is_none()
    {
        return Err("GitHub returned a pending review rather than a submitted review.".into());
    }
    let sequence = match derived_kind {
        "issues.edited" => {
            let edited_at = observe_timestamp(event_node, "editedAt")?;
            let created_at = observe_timestamp(thread, "createdAt")?;
            if edited_at <= created_at {
                return Err("GitHub did not return an issue edit newer than the thread creation.".into());
            }
            edited_at
        }
        "check_run.completed" => {
            if text(event_node, "status") != "COMPLETED" {
                return Err("GitHub returned a check run that has not completed.".into());
            }
            let _completed_at = observe_timestamp(event_node, "completedAt")?;
            event_node
                .get("fullDatabaseId")
                .and_then(|value| value.as_i64().or_else(|| value.as_str()?.parse::<i64>().ok()))
                .filter(|id| *id > 0)
                .ok_or("GitHub did not return a stable check run ID.")?
        }
        _ => event_node
            .get("fullDatabaseId")
            .and_then(|value| value.as_i64().or_else(|| value.as_str()?.parse::<i64>().ok()))
            .filter(|id| *id > 0)
            .ok_or("GitHub did not return a stable event ID.")?,
    };
    let actor_path = match derived_kind {
        "issues.edited" => "/editor/login",
        // GitHub exposes the Check Suite's owning App in the native response;
        // its slug is the allowlist identity for this CI event class.
        "check_run.completed" => "/checkSuite/app/slug",
        _ => "/author/login",
    };
    let actor = event_node
        .pointer(actor_path)
        .and_then(serde_json::Value::as_str)
        .filter(|actor| {
            !actor.is_empty()
                && actor.len() <= 80
                && actor.is_ascii()
                && actor.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'[' | b']')
                })
        })
        .ok_or("GitHub did not return a usable event actor.")?
        .to_string();
    let event_slug = derived_kind.replace('.', "-");
    let delivery_id = if derived_kind == "issues.edited" {
        let global_id = event_node
            .get("id")
            .and_then(serde_json::Value::as_str)
            .ok_or("GitHub did not return a stable issue edit ID.")?;
        observe_edit_delivery_id(global_id)?
    } else {
        format!("gh-{event_slug}-{sequence}")
    };
    Ok(ObserveEvent {
        repository: actual_repository,
        actor,
        event_kind: derived_kind.into(),
        subject_key: actual_subject,
        delivery_id,
        sequence,
    })
}
/// A spawn failure means the CLI is absent; anything else is reported as is.
fn start_failure(error: &str) -> String {
    if error.starts_with("Could not start") {
        format!("GitHub CLI (gh) is not installed. Install it with `{GH_INSTALL}`.")
    } else {
        error.to_string()
    }
}

/// Whether `gh` is on the machine and which version it reports, without needing a project.
pub fn cli_status() -> GhCli {
    let path = crate::providers::tool_path("gh");
    let version = path.as_deref().and_then(|path| {
        let mut command = Command::new(path);
        command.arg("--version");
        let output = run_process(command, "GitHub CLI", 4096, Duration::from_secs(8)).ok().filter(|output| output.status.success())?;
        Some(crate::token_saver::version_line(&String::from_utf8_lossy(&output.stdout.bytes)))
    });
    GhCli {
        installed: version.is_some(),
        version: version.unwrap_or_default(),
        install: GH_INSTALL.into(),
        path: path.map(|path| path.to_string_lossy().into_owned()).unwrap_or_default(),
    }
}

#[tauri::command]
pub async fn gh_status() -> crate::Result<GhCli> {
    crate::blocking(|| Ok(cli_status())).await
}

#[tauri::command]
pub async fn gh_install() -> crate::Result<GhCli> {
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err("The GitHub CLI is already being installed.".into());
    }
    let result = crate::blocking(|| {
        let current = cli_status();
        if current.installed {
            return Ok(current);
        }
        let brew = crate::providers::tool_path("brew").ok_or_else(|| {
            format!("Homebrew is needed to install the GitHub CLI. Install Homebrew from brew.sh, or run `{GH_INSTALL}` another way.")
        })?;
        let mut command = Command::new(brew);
        command
            .args(["install", "gh"])
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("HOMEBREW_NO_INSTALL_CLEANUP", "1")
            .env("HOMEBREW_NO_ENV_HINTS", "1")
            .env("NONINTERACTIVE", "1");
        checked(run_process(command, "Homebrew", 1024 * 1024, Duration::from_secs(600))?)
            .map_err(|error| format!("Could not install the GitHub CLI: {}", error.lines().last().unwrap_or(&error)))?;
        let installed = cli_status();
        if !installed.installed {
            return Err("Homebrew finished, but gh was not found afterwards. Check that its bin folder is on PATH.".into());
        }
        Ok(installed)
    })
    .await;
    INSTALLING.store(false, Ordering::SeqCst);
    result
}

/// Whether `gh` exists, who is signed in, and which repository this checkout uses.
pub fn status(root: &Path) -> GithubStatus {
    let mut status = GithubStatus::default();
    let version = match run_gh(root, &["--version"], Duration::from_secs(10)) {
        Ok(output) => output,
        Err(error) => {
            status.error = Some(start_failure(&error));
            return status;
        }
    };
    status.installed = true;
    status.version = String::from_utf8_lossy(&version.bytes)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches("gh version ")
        .split(' ')
        .next()
        .unwrap_or_default()
        .to_string();
    let mut command = match gh_base(root) {
        Ok(command) => command,
        Err(error) => {
            status.error = Some(error);
            return status;
        }
    };
    command
        .args(["auth", "status"])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1");
    match run_process(command, "GitHub CLI", 64 * 1024, Duration::from_secs(20)) {
        Ok(output) => {
            let report = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout.bytes),
                String::from_utf8_lossy(&output.stderr.bytes)
            );
            status.authenticated = output.status.success();
            status.login = report.lines().find_map(|line| {
                let (_, rest) = line.split_once(" account ")?;
                rest.split_whitespace().next().map(str::to_string)
            });
            if !status.authenticated {
                status.error = Some("Sign in with `gh auth login` to connect GitHub.".into());
                return status;
            }
        }
        Err(error) => {
            status.error = Some(error);
            return status;
        }
    }
    match repository(root) {
        Ok(repo) => status.repo = Some(repo),
        Err(error) if error.is_empty() => {}
        Err(error) => status.error = Some(error),
    }
    status
}

/// The GitHub repository behind this checkout's remote; `Err("")` means none.
pub fn repository(root: &Path) -> Result<Repository, String> {
    let output = run_gh(
        root,
        &["repo", "view", "--json", "nameWithOwner,defaultBranchRef,url"],
        TIMEOUT,
    )
    .map_err(|error| {
        let lower = error.to_ascii_lowercase();
        if ["no git remote", "not a git repository", "could not determine", "none of the git remotes", "unable to determine base repository"]
            .iter()
            .any(|marker| lower.contains(marker))
        {
            String::new()
        } else {
            error
        }
    })?;
    let value = json(&output)?;
    let name_with_owner = text(&value, "nameWithOwner");
    if name_with_owner.is_empty() {
        return Err(String::new());
    }
    Ok(Repository {
        name_with_owner,
        default_branch: value
            .get("defaultBranchRef")
            .map(|v| text(v, "name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "main".into()),
        url: text(&value, "url"),
    })
}

fn item(kind: &str, value: &serde_json::Value) -> Option<Item> {
    Some(Item {
        kind: kind.into(),
        number: value.get("number")?.as_i64()?,
        title: text(value, "title"),
        state: state_of(value),
        url: text(value, "url"),
        author: value.get("author").map(|a| text(a, "login")).unwrap_or_default(),
    })
}
pub(crate) fn view(root: &Path, kind: &str, number: i64, fields: &str) -> Result<serde_json::Value, String> {
    view_as(root, kind, number, fields, Trust::Desktop)
}
/// [`view`] with the caller's trust (see [`run_gh_as`]).
pub(crate) fn view_as(root: &Path, kind: &str, number: i64, fields: &str, trust: Trust) -> Result<serde_json::Value, String> {
    view_in_as(root, None, kind, number, fields, trust)
}
/// `gh issue|pr view`'s arguments; with `repo` (`owner/name`) pinned by `--repo=…`, so `gh`
/// never picks `upstream` or a `gh-resolved` remote of a fork checkout (Round 18).
fn view_args(repo: Option<&str>, kind: &str, number: i64, fields: &str) -> Vec<String> {
    let command = if kind == "pull" { "pr" } else { "issue" };
    let mut args = vec![command.to_owned(), "view".to_owned(), number.to_string(), "--json".to_owned(), fields.to_owned()];
    args.extend(repo.map(|repo| flag("repo", repo)));
    args
}
/// [`view_as`] in repository `repo` (`owner/name`, the project's `origin`) when given: the
/// phone's `github.item` and `github.startTask` pass it.
pub(crate) fn view_in_as(root: &Path, repo: Option<&str>, kind: &str, number: i64, fields: &str, trust: Trust) -> Result<serde_json::Value, String> {
    let args = view_args(repo, kind, number, fields);
    let value = json(&run_gh_as(root, &args.iter().map(String::as_str).collect::<Vec<_>>(), TIMEOUT, trust)?)?;
    // The REST-style issue lookup can answer for a pull request; keep the kinds honest.
    if kind == "issue" && text(&value, "url").contains("/pull/") {
        return Err("This number is a pull request.".into());
    }
    Ok(value)
}

/// Open issues and pull requests matching the picker's query.
pub fn search(root: &Path, query: &str, limit: usize) -> Result<Vec<Item>, String> {
    search_as(root, query, limit, Trust::Desktop)
}
/// [`search`] with the caller's trust: the phone's `github.search` passes
/// `Trust::phone(full_access)` so `gh`'s `git` runs with the hardened environment.
pub(crate) fn search_as(root: &Path, query: &str, limit: usize, trust: Trust) -> Result<Vec<Item>, String> {
    let query = valid_query(query)?;
    let limit = limit.clamp(1, 20).to_string();
    let mut items = Vec::new();
    if let Ok(number) = query.trim_start_matches('#').parse::<i64>() {
        if number > 0 {
            for kind in ["issue", "pull"] {
                if let Ok(value) = view_as(root, kind, number, "number,title,state,url,author,isDraft", trust) {
                    items.extend(item(kind, &value));
                }
            }
            if !items.is_empty() {
                return Ok(items);
            }
        }
    }
    for (kind, command) in [("issue", "issue"), ("pull", "pr")] {
        let mut args = vec![command, "list", "--state", "open", "--limit", &limit, "--json", "number,title,state,url,author,isDraft"];
        let search = flag("search", &query);
        if !query.is_empty() {
            args.push(&search);
        }
        let value = json(&run_gh_as(root, &args, TIMEOUT, trust)?)?;
        items.extend(value.as_array().into_iter().flatten().filter_map(|v| item(kind, v)));
    }
    Ok(items)
}

/// Open issues for the board import dialog.
pub fn issues(root: &Path, filter: &IssueFilter) -> Result<Vec<Issue>, String> {
    let mut args: Vec<String> = ["issue", "list", "--state", "open", "--limit", "50", "--json", "number,title,body,state,url,labels,assignees,updatedAt"]
        .into_iter()
        .map(str::to_string)
        .collect();
    if filter.assigned_to_me {
        args.push(flag("assignee", "@me"));
    }
    if let Some(label) = filter.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        if label.len() > 100 || label.contains('\0') {
            return Err("Shorten the label filter.".into());
        }
        args.push(flag("label", label));
    }
    if let Some(query) = filter.query.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
        args.push(flag("search", &valid_query(query)?));
    }
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    let value = json(&run_gh(root, &borrowed, TIMEOUT)?)?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let (body, _) = excerpt(&text(v, "body"), IMPORT_BODY_LIMIT);
            Some(Issue {
                number: v.get("number")?.as_i64()?,
                title: text(v, "title"),
                body,
                state: state_of(v),
                url: text(v, "url"),
                labels: names(v, "labels", "name"),
                assignees: names(v, "assignees", "login"),
                updated_at: text(v, "updatedAt"),
            })
        })
        .collect())
}

/// Full references for `#123` mentions, resolved in parallel and bounded.
pub fn resolve(root: &Path, numbers: &[i64]) -> Result<Vec<Reference>, String> {
    let mut wanted: Vec<i64> = Vec::new();
    for number in numbers {
        if *number > 0 && !wanted.contains(number) {
            wanted.push(*number);
        }
        if wanted.len() == MAX_REFERENCES {
            break;
        }
    }
    // Each thread keeps the caller's unattended scope, so `gh` (and the Git it runs) stays isolated.
    let unattended = crate::disclaim::scoped_unattended();
    let results: Vec<Option<Reference>> = std::thread::scope(|scope| {
        let handles: Vec<_> = wanted
            .iter()
            .map(|number| {
                let number = *number;
                scope.spawn(move || crate::disclaim::launching_as(unattended, || {
                    for kind in ["issue", "pull"] {
                        if let Ok(value) = view(root, kind, number, "number,title,state,url,author,body,labels,isDraft") {
                            let (body, truncated) = excerpt(&text(&value, "body"), BODY_LIMIT);
                            return Some(Reference {
                                kind: kind.into(),
                                number,
                                title: text(&value, "title"),
                                state: state_of(&value),
                                url: text(&value, "url"),
                                author: value.get("author").map(|a| text(a, "login")).unwrap_or_default(),
                                body,
                                labels: names(&value, "labels", "name"),
                                truncated,
                            });
                        }
                    }
                    None
                }))
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().unwrap_or(None)).collect()
    });
    Ok(results.into_iter().flatten().collect())
}

fn link_repo(url: &str, kind: &str, number: i64) -> Option<String> {
    let path = match kind {
        "issue" => "issues",
        "pull" => "pull",
        _ => return None,
    };
    let repo = url.strip_prefix("https://github.com/")?.strip_suffix(&format!("/{path}/{number}"))?;
    if number <= 0 || number > i32::MAX as i64 || repo.trim() != repo { return None; }
    crate::github_hub::valid_repo(repo).ok().map(|name| name.to_ascii_lowercase())
}

/// Keep the 100-number budget across repositories, and bound sequential CLI calls.
pub(crate) fn refresh_updates(
    links: Vec<(String, crate::storage::TaskLink)>,
    remotes: &[String],
    mut fetch: impl FnMut(&str, &[i64]) -> Result<Vec<LinkState>, String>,
) -> Vec<crate::storage::LinkUpdate> {
    let mut groups = std::collections::BTreeMap::<String, Vec<_>>::new();
    for (sid, link) in links {
        let Some(repo) = link_repo(&link.url, &link.kind, link.number) else { continue };
        if !remotes.contains(&repo) || (groups.len() >= 4 && !groups.contains_key(&repo)) { continue; }
        groups.entry(repo).or_default().push((sid, link));
    }
    let mut remaining = 100;
    let mut updates = Vec::new();
    for (repo, tasks) in groups {
        if remaining == 0 { break; }
        let mut numbers: Vec<_> = tasks.iter().map(|(_, link)| link.number).collect();
        numbers.sort_unstable();
        numbers.dedup();
        numbers.truncate(remaining);
        remaining -= numbers.len();
        let Ok(states) = fetch(&repo, &numbers) else { continue };
        for (sid, link) in tasks {
            if let Some(state) = states.iter().find(|s| s.number == link.number && s.kind == link.kind) {
                updates.push((sid, link, state.state.clone(), state.title.clone()));
            }
        }
    }
    updates
}

pub(crate) fn link_states(root: &Path, repo: &str, numbers: &[i64]) -> Result<Vec<LinkState>, String> {
    let (owner, name) = repo.split_once('/').ok_or("The repository name is incomplete.")?;
    if numbers.is_empty() { return Ok(vec![]); }
    let fields = numbers
        .iter()
        .map(|number| format!("n{number}: issueOrPullRequest(number: {number}) {{ __typename ... on Issue {{ number title state url }} ... on PullRequest {{ number title state url isDraft }} }}"))
        .collect::<Vec<_>>()
        .join(" ");
    let query = format!("query($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{ {fields} }} }}");
    let owner_flag = flag("raw-field", &format!("owner={owner}"));
    let name_flag = flag("raw-field", &format!("name={name}"));
    let query_flag = flag("raw-field", &format!("query={query}"));
    // One deleted or transferred number makes gh exit 1 while still returning every
    // other node, so the data is read before the exit status is judged.
    let output = run_process(gh_command(root, &["api", "graphql", &owner_flag, &name_flag, &query_flag])?, "GitHub CLI", OUTPUT_LIMIT, TIMEOUT)?;
    let value = match json(&output.stdout) {
        Ok(value) if value.pointer("/data/repository").is_some() => value,
        _ => return checked(output).and_then(|capture| json(&capture)).map(|_| vec![]),
    };
    Ok(link_nodes(repo, numbers, &value["data"]["repository"]))
}

pub(crate) fn link_nodes(repo: &str, numbers: &[i64], repository: &serde_json::Value) -> Vec<LinkState> {
    numbers.iter().filter_map(|number| {
        let node = repository.get(format!("n{number}"))?;
        if node.get("number")?.as_i64()? != *number { return None; }
        let kind = match node.get("__typename")?.as_str()? {
            "Issue" => "issue",
            "PullRequest" => "pull",
            _ => return None,
        };
        let url = node.get("url")?.as_str()?;
        if link_repo(url, kind, *number)? != repo { return None; }
        let state = match node.get("state")?.as_str()? {
            "OPEN" if kind == "pull" && node.get("isDraft")?.as_bool()? => "draft",
            "OPEN" => "open",
            "CLOSED" => "closed",
            "MERGED" if kind == "pull" => "merged",
            _ => return None,
        };
        Some(LinkState {
            kind: kind.into(), number: *number, state: state.into(),
            title: node.get("title")?.as_str()?.into(), url: url.into(),
        })
    }).collect()
}

/// `gh pr create`'s arguments; user text goes as `--flag=value`. `repo` (`owner/name`, the
/// phone's) pins the repository as `--repo=…` (Round 21); the desktop passes `None`.
fn pr_create_args(repo: Option<&str>, title: &str, body: &str, base: &str, head: &str, draft: bool) -> Vec<String> {
    let mut args = vec!["pr".to_owned(), "create".to_owned(), flag("title", title), flag("body", body), flag("base", base), flag("head", head)];
    args.extend(repo.map(|repo| flag("repo", repo)));
    if draft {
        args.push("--draft".to_owned());
    }
    args
}

/// The `--head` for `gh pr create`: the bare branch, unless the base `repo` is pinned (a phone)
/// and the branch was pushed to another repository (`push`, a fork's `origin`), where GitHub
/// needs `<pushOwner>:<branch>` to find it (Round 23).
fn pull_head(repo: Option<&str>, push: Option<&str>, head: &str) -> String {
    match (repo, push) {
        (Some(repo), Some(push)) if !repo.eq_ignore_ascii_case(push) => match push.split_once('/') {
            Some((owner, _)) => format!("{owner}:{head}"),
            None => head.to_owned(),
        },
        _ => head.to_owned(),
    }
}

/// The repository a pull request is opened in: none (gh's choice, as before) for the desktop;
/// for a phone the checkout's base repository as `gh` resolves it (Round 22,
/// [`crate::github_hub::base_repo`]: the `gh-resolved` remote, then `upstream`, then `origin`),
/// pinned with `--repo=…` and refused without one (Round 21).
pub(crate) fn pull_create_repo(root: &Path, trust: Trust) -> Result<Option<String>, String> {
    if trust == Trust::Desktop {
        return Ok(None);
    }
    crate::github_hub::base_repo(root).map(Some).ok_or_else(|| crate::github_pull::NO_GITHUB_REMOTE.to_owned())
}

/// Open a pull request (a draft with `draft`) for an already pushed branch, with the caller's
/// trust (see [`run_gh_as`]): the phone's `pull.create` must not let `gh` run the checkout's git
/// hooks or filters with desktop trust; the desktop passes `Trust::Desktop` (plain `run_gh`).
pub(crate) fn create_pull_request_as(root: &Path, title: &str, body: &str, base: &str, head: &str, draft: bool, trust: Trust) -> Result<PullRequest, String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 256 {
        return Err("Give the pull request a title of up to 256 characters.".into());
    }
    if body.len() > 64 * 1024 {
        return Err("Shorten the pull request description.".into());
    }
    for reference in [base, head] {
        if reference.is_empty() || reference.len() > 200 || reference.starts_with('-') || reference.contains("..") {
            return Err("Choose valid base and head branches.".into());
        }
    }
    let repo = pull_create_repo(root, trust)?;
    let head = pull_head(repo.as_deref(), crate::github_hub::push_repo(root).as_deref(), head);
    let args = pr_create_args(repo.as_deref(), title, body, base, &head, draft);
    let output = run_gh_as(root, &args.iter().map(String::as_str).collect::<Vec<_>>(), Duration::from_secs(60), trust)?;
    let url = String::from_utf8_lossy(&output.bytes)
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with("https://"))
        .ok_or("GitHub did not return the pull request URL.")?
        .to_string();
    let number = url
        .rsplit('/')
        .next()
        .and_then(|segment| segment.parse().ok())
        .ok_or("GitHub returned an unexpected pull request URL.")?;
    Ok(PullRequest {
        number,
        url,
        title: title.to_string(),
        state: if draft { "draft" } else { "open" }.into(),
    })
}

/// A pull request review's verdict, as `gh pr review` takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReviewEvent {
    Approve,
    RequestChanges,
    Comment,
}

impl ReviewEvent {
    /// `approve`, `request_changes` or `comment` (the phone's `pull.review` `event`).
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "approve" => Some(Self::Approve),
            "request_changes" => Some(Self::RequestChanges),
            "comment" => Some(Self::Comment),
            _ => None,
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Self::Approve => "--approve",
            Self::RequestChanges => "--request-changes",
            Self::Comment => "--comment",
        }
    }

    /// GitHub refuses a change request or a comment review without text.
    pub(crate) fn needs_body(self) -> bool {
        !matches!(self, Self::Approve)
    }
}

/// `gh pr review <number> --approve|--request-changes|--comment [--body=…]`: the body only as
/// `--body=value`, so review text never reaches the CLI's option parser.
/// `--repo=<repo>` pins the project's `origin` repository (Round 18).
fn pr_review_args(repo: &str, number: i64, event: ReviewEvent, body: &str) -> Vec<String> {
    let mut args = vec!["pr".to_owned(), "review".to_owned(), number.to_string(), flag("repo", repo), event.flag().to_owned()];
    if !body.is_empty() {
        args.push(flag("body", body));
    }
    args
}

/// Review pull request `number` with the caller's trust (see [`run_gh_as`]): the phone's
/// `pull.review` must not let `gh` run the checkout's git hooks or filters with desktop trust.
/// `repo` (`owner/name`) is the project's `origin`, passed as `--repo=…`.
pub(crate) fn review_pull_as(root: &Path, repo: &str, number: i64, event: ReviewEvent, body: &str, trust: Trust) -> Result<(), String> {
    let body = body.trim();
    if number <= 0 {
        return Err("Choose a pull request to review.".into());
    }
    if repo.trim().is_empty() {
        return Err("This project has no GitHub remote.".into());
    }
    if event.needs_body() && body.is_empty() {
        return Err("Write a comment for this review.".into());
    }
    let args = pr_review_args(repo, number, event, body);
    run_gh_as(root, &args.iter().map(String::as_str).collect::<Vec<_>>(), TIMEOUT, trust)?;
    Ok(())
}

fn valid_draft_pr_repository(repository: &str) -> bool {
    if repository.len() > 200 {
        return false;
    }
    let mut parts = repository.split('/');
    let owner = parts.next().unwrap_or_default();
    let name = parts.next().unwrap_or_default();
    let valid_component = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
            })
    };
    parts.next().is_none() && valid_component(owner) && valid_component(name)
}

fn valid_draft_pr_branch(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 200
        && !branch.starts_with('-')
        && !branch.ends_with('.')
        && !branch.ends_with('/')
        && !branch.contains("..")
        && !branch.contains("//")
        && !branch.contains("@{")
        && !branch.bytes().any(|byte| {
            !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'/'))
        })
}

fn encode_path_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    encoded
}

fn branch_sha(
    root: &Path,
    repository: &str,
    branch: &str,
    run_gh: &mut impl FnMut(&Path, &[&str], Duration) -> Result<Capture, String>,
) -> Result<String, String> {
    let endpoint = format!(
        "repos/{repository}/branches/{}",
        encode_path_component(branch)
    );
    let value = run_gh(root, &["api", &endpoint], TIMEOUT).and_then(|capture| json(&capture))?;
    let name = text(&value, "name");
    let sha = value
        .get("commit")
        .map(|commit| text(commit, "sha"))
        .unwrap_or_default();
    if name != branch
        || !(40..=64).contains(&sha.len())
        || !sha.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("GitHub did not verify the exact branch in the selected repository.".into());
    }
    Ok(sha)
}

/// Revalidate the Ticket project's actual repository and pushed head. The base
/// must be an existing branch in that same repository. This function only
/// performs reads; it never pushes or creates a branch.
pub(crate) fn verify_draft_pull_request_target(
    root: &Path,
    repository: &str,
    head: &str,
    base: &str,
) -> Result<String, String> {
    let mut run_gh = |root: &Path, args: &[&str], timeout| run_gh(root, args, timeout);
    verify_draft_pull_request_target_with(root, repository, head, base, &mut run_gh)
}

pub(crate) fn verify_draft_pull_request_target_with(
    root: &Path,
    repository: &str,
    head: &str,
    base: &str,
    run_gh: &mut impl FnMut(&Path, &[&str], Duration) -> Result<Capture, String>,
) -> Result<String, String> {
    if !valid_draft_pr_branch(head) || !valid_draft_pr_branch(base) || head == base {
        return Err("Choose distinct valid head and base branches.".into());
    }
    if !valid_draft_pr_repository(repository) {
        return Err("Provide one exact GitHub repository in owner/name form.".into());
    }

    let status = crate::workspace::git_status(root, Trust::Desktop)?;
    if !status.is_repo || status.branch != head {
        return Err("The head must be the active Ticket worker's current repository branch.".into());
    }
    if !status.files.is_empty() {
        return Err("The active Ticket checkout must be clean before creating a draft pull request.".into());
    }
    let local_head = crate::workspace::checked(crate::workspace::run_git_bounded(
        root,
        &["rev-parse", "HEAD"],
        256,
        false,
        Duration::from_secs(10),
    )?)?;
    let local_head = String::from_utf8(local_head.bytes)
        .map_err(|_| "Git returned an unreadable local head commit.")?;
    let local_head = local_head.trim();
    if !(40..=64).contains(&local_head.len())
        || !local_head.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("Git did not return an exact local head commit.".into());
    }

    let remote = run_gh(
        root,
        &["repo", "view", "--json", "nameWithOwner,defaultBranchRef,url"],
        TIMEOUT,
    )
    .and_then(|capture| json(&capture))?;
    if text(&remote, "nameWithOwner") != repository {
        return Err("The repository must match the active Ticket project's GitHub remote.".into());
    }
    let pushed_head = branch_sha(root, repository, head, run_gh)?;
    if pushed_head != local_head {
        return Err("The active Ticket head is not pushed at its current commit.".into());
    }
    branch_sha(root, repository, base, run_gh)?;
    Ok(pushed_head)
}

#[cfg(test)]
mod tests {
    fn env_of(command: &std::process::Command, key: &str) -> Option<String> {
        command.get_envs().find(|(k, _)| *k == key).and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    #[test]
    fn phone_gh_calls_carry_the_hardened_git_env_and_desktop_calls_do_not() {
        use crate::workspace::Trust;
        let root = std::path::Path::new("/tmp");
        let desktop = super::gh_trusted_command(root, &["issue", "list"], Trust::Desktop).unwrap();
        assert_eq!(env_of(&desktop, "GIT_CONFIG_COUNT"), None);
        let trusted_phone = super::gh_trusted_command(root, &["issue", "list"], Trust::phone(true)).unwrap();
        assert_eq!(env_of(&trusted_phone, "GIT_CONFIG_COUNT"), None, "Full access on keeps Desktop trust");
        let phone = super::gh_trusted_command(root, &["issue", "list"], Trust::phone(false)).unwrap();
        let count: usize = env_of(&phone, "GIT_CONFIG_COUNT").expect("hardened env").parse().unwrap();
        assert!(count > 0);
        for (key, value) in crate::workspace::tool_git_env(Trust::phone(false)) {
            assert_eq!(env_of(&phone, &key).as_deref(), Some(value.as_str()), "{key}");
        }
        assert_eq!(env_of(&phone, "GH_PROMPT_DISABLED").as_deref(), Some("1"), "keeps the base gh env");
    }

    #[test]
    fn a_phone_pull_request_runs_gh_with_the_phone_trust() {
        let source = include_str!("github.rs");
        let body = &source[source.find("pub(crate) fn create_pull_request_as(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert!(body.contains("run_gh_as(root, &args.iter().map(String::as_str).collect::<Vec<_>>(), Duration::from_secs(60), trust)?"));
        assert!(!body.contains("run_gh(root"));
        let lib = include_str!("lib.rs");
        let push = &lib[lib.find("pub(crate) fn push_and_open_pull(").unwrap()..];
        let push = &push[..push.find("\n}\n").unwrap()];
        assert!(push.contains("github::create_pull_request_as(root, title, body, base, &status.branch, draft, trust)?"));
    }

    #[test]
    fn pr_review_keeps_user_text_in_flags_and_runs_with_the_phone_trust() {
        use super::ReviewEvent;
        let args = super::pr_review_args("o/r", 7, ReviewEvent::RequestChanges, "--approve");
        assert_eq!(args, ["pr", "review", "7", "--repo=o/r", "--request-changes", "--body=--approve"]);
        assert_eq!(super::pr_review_args("o/r", 7, ReviewEvent::Approve, ""), ["pr", "review", "7", "--repo=o/r", "--approve"]);
        assert_eq!(super::pr_review_args("o/r", 7, ReviewEvent::Comment, "hi").get(4).map(String::as_str), Some("--comment"));
        assert_eq!(ReviewEvent::parse("request_changes"), Some(ReviewEvent::RequestChanges));
        assert_eq!(ReviewEvent::parse("--approve"), None);
        assert!(ReviewEvent::Comment.needs_body() && !ReviewEvent::Approve.needs_body());
        let root = std::path::Path::new("/tmp");
        assert!(super::review_pull_as(root, "o/r", 7, ReviewEvent::Comment, "  ", crate::workspace::Trust::phone(false)).is_err());
        assert!(super::review_pull_as(root, "o/r", 0, ReviewEvent::Approve, "", crate::workspace::Trust::phone(false)).is_err());
        assert_eq!(super::review_pull_as(root, "", 7, ReviewEvent::Approve, "", crate::workspace::Trust::phone(false)).unwrap_err(), "This project has no GitHub remote.");
        let source = include_str!("github.rs");
        let body = &source[source.find("pub(crate) fn review_pull_as(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert!(body.contains("run_gh_as(root, &args.iter().map(String::as_str).collect::<Vec<_>>(), TIMEOUT, trust)?"));
        assert!(!body.contains("run_gh(root"));
    }

    #[test]
    fn phone_views_pin_the_projects_repository() {
        let args = super::view_args(Some("o/r"), "pull", 5, "number,title");
        assert_eq!(args, ["pr", "view", "5", "--json", "number,title", "--repo=o/r"]);
        assert_eq!(super::view_args(Some("o/r"), "issue", 5, "url")[0], "issue");
        assert!(!super::view_args(None, "issue", 5, "url").iter().any(|arg| arg.starts_with("--repo")), "desktop views are unchanged");
    }

    /// Round 21: the phone's `pull.create` opens the pull request in the project's `origin`
    /// (`--repo=…`), and is refused without a GitHub origin; the desktop's `gh pr create` is unchanged.
    #[test]
    fn phone_pull_requests_open_in_the_projects_repository() {
        let args = super::pr_create_args(Some("me/fork"), "T", "", "main", "feature", false);
        assert!(args.contains(&"--repo=me/fork".to_owned()), "{args:?}");
        assert!(!super::pr_create_args(None, "T", "", "main", "feature", false).iter().any(|arg| arg.starts_with("--repo")), "desktop unchanged");
        let dir = std::env::temp_dir().join(format!("pandacode-pr-create-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap().success());
        assert_eq!(super::pull_create_repo(&dir, Trust::Desktop), Ok(None));
        assert_eq!(super::pull_create_repo(&dir, Trust::phone(true)).unwrap_err(), crate::github_pull::NO_GITHUB_REMOTE);
        // Refused before `gh` runs (no network or sign-in needed).
        assert_eq!(super::create_pull_request_as(&dir, "T", "", "main", "feature", false, Trust::phone(true)).unwrap_err(), crate::github_pull::NO_GITHUB_REMOTE);
        assert!(std::process::Command::new("git").args(["remote", "add", "origin", "https://github.com/me/fork.git"]).current_dir(&dir).status().unwrap().success());
        assert_eq!(super::pull_create_repo(&dir, Trust::phone(false)), Ok(Some("me/fork".into())));
        // Round 22: a fork checkout opens it where the desktop's `gh` would: `upstream`, unless
        // `gh repo set-default` marked another remote.
        assert!(std::process::Command::new("git").args(["remote", "add", "upstream", "git@github.com:up/stream.git"]).current_dir(&dir).status().unwrap().success());
        assert_eq!(super::pull_create_repo(&dir, Trust::phone(false)), Ok(Some("up/stream".into())));
        assert!(std::process::Command::new("git").args(["config", "remote.origin.gh-resolved", "base"]).current_dir(&dir).status().unwrap().success());
        assert_eq!(super::pull_create_repo(&dir, Trust::phone(false)), Ok(Some("me/fork".into())));
        let source = include_str!("github.rs");
        let body = &source[source.find("pub(crate) fn create_pull_request_as(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert!(body.contains("let args = pr_create_args(repo.as_deref(),"));
        assert!(body.contains("pull_head(repo.as_deref(), crate::github_hub::push_repo(root).as_deref(), head)"));
        // `pull.create` checks before it pushes anything.
        let git = include_str!("remote/methods/git.rs");
        let open = &git[git.find("async fn open_pull(").unwrap()..];
        let open = &open[..open.find("\n}\n").unwrap()];
        assert!(open.find("github::pull_create_repo(").unwrap() < open.find("push_and_open_pull(").unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Round 23: a fork checkout pushes to its `origin`, so the phone's pull request names the
    /// head as `<owner>:<branch>`; a same-repository checkout and the desktop are unchanged.
    #[test]
    fn phone_pull_requests_from_a_fork_name_the_fork_head() {
        assert_eq!(super::pull_head(Some("up/stream"), Some("me/fork"), "feature"), "me:feature");
        assert_eq!(super::pull_head(Some("me/fork"), Some("me/fork"), "feature"), "feature", "same repository");
        assert_eq!(super::pull_head(Some("Me/Fork"), Some("me/fork"), "feature"), "feature", "names match case-insensitively");
        assert_eq!(super::pull_head(None, Some("me/fork"), "feature"), "feature", "desktop unchanged");
        assert_eq!(super::pull_head(Some("up/stream"), None, "feature"), "feature", "no GitHub push remote");
        let args = super::pr_create_args(Some("up/stream"), "T", "", "main", &super::pull_head(Some("up/stream"), Some("me/fork"), "feature"), false);
        assert!(args.contains(&"--head=me:feature".to_owned()) && args.contains(&"--repo=up/stream".to_owned()), "{args:?}");
        let dir = std::env::temp_dir().join(format!("pandacode-pr-fork-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(&dir).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["remote", "add", "origin", "https://github.com/me/fork.git"]);
        git(&["remote", "add", "upstream", "git@github.com:up/stream.git"]);
        let base = super::pull_create_repo(&dir, Trust::phone(false)).unwrap();
        assert_eq!(base.as_deref(), Some("up/stream"));
        assert_eq!(super::pull_head(base.as_deref(), crate::github_hub::push_repo(&dir).as_deref(), "feature"), "me:feature");
        git(&["remote", "remove", "upstream"]);
        let base = super::pull_create_repo(&dir, Trust::phone(false)).unwrap();
        assert_eq!(super::pull_head(base.as_deref(), crate::github_hub::push_repo(&dir).as_deref(), "feature"), "feature");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pr_create_marks_drafts_and_keeps_user_text_in_flags() {
        let args = super::pr_create_args(None, "-t", "--body", "main", "feature", true);
        assert_eq!(&args[..2], ["pr", "create"]);
        assert!(args.iter().skip(2).all(|arg| arg.starts_with("--")), "{args:?}");
        assert_eq!(args.last().map(String::as_str), Some("--draft"));
        assert!(!super::pr_create_args(None, "t", "", "main", "feature", false).contains(&"--draft".to_owned()));
    }

    #[cfg(unix)]
    #[test]
    fn gh_runs_with_the_tool_search_path_even_from_a_minimal_gui_path() {
        // Finder and the Dock start apps with PATH=/usr/bin:/bin; gh must still find Homebrew.
        let command = super::gh_command(std::path::Path::new("/"), &["--version"]).unwrap();
        let path = command.get_envs().find(|(key, _)| *key == "PATH").and_then(|(_, value)| value).expect("gh gets a PATH");
        let dirs: Vec<_> = std::env::split_paths(path).collect();
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
            assert!(dirs.contains(&std::path::PathBuf::from(dir)), "{dir} is searched");
        }
    }

    use super::*;

    #[test]
    fn refresh_skips_unconfigured_and_invalid_links_and_bounds_queries() {
        let task = |owner: &str, number| (format!("{owner}-{number}"), crate::storage::TaskLink {
            kind: "pull".into(), number, url: format!("https://github.com/{owner}/r/pull/{number}"),
            state: "open".into(), title: String::new(), checked_at: 0,
        });
        let remotes = ["a", "b", "c", "d", "e"].map(|owner| format!("{owner}/r"));
        let invalid = vec![task("unknown", 7), task("a", 0), task("a", i64::MAX)];
        refresh_updates(invalid, &remotes, |_, _| panic!("no valid local links"));
        let mut links = vec![task("a", 1), task("b", 1), task("c", 1), task("d", 1), task("e", 1)];
        let mut calls = 0;
        refresh_updates(links.clone(), &remotes, |_, _| {
            calls += 1;
            Ok(Vec::new())
        });
        assert_eq!(calls, 4);
        links.extend((1..110).map(|n| task("d", n)));
        let mut sizes = Vec::new();
        refresh_updates(links, &remotes, |_, numbers| {
            sizes.push(numbers.len());
            Ok(Vec::new())
        });
        assert_eq!(sizes, [1, 1, 1, 97]);
    }

    #[test]
    fn refresh_rejects_unbound_links_and_malformed_nodes() {
        let url = "https://github.com/o/r/pull/7";
        for bad in ["http://github.com/o/r/pull/7", "https://a@github.com/o/r/pull/7",
            "https://github.com/o/%72/pull/7", "https://github.com/o/r/issues/7",
            "https://github.com/o/r/pull/07", "https://github.com/o/r/pull/8"] {
            assert!(link_repo(bad, "pull", 7).is_none());
        }
        for suffix in ["/", "/files", "?x", "#x"] {
            assert!(link_repo(&format!("{url}{suffix}"), "pull", 7).is_none());
        }
        let mut data = serde_json::json!({
            "n7":{"number":7,"__typename":"PullRequest","url":url,"state":"MERGED","title":""},
            "n8":null, "n9":{"number":9,"__typename":"Issue","url":"https://github.com/o/r/issues/9","state":"OPEN","title":"ok"}
        });
        let parse = |data: &serde_json::Value| link_nodes("o/r", &[7, 8, 9], data);
        assert_eq!(parse(&data).len(), 2);
        for (key, bad) in [("url", "https://github.com/up/r/pull/7"), ("url", "https://github.com/o/r/pull/7#x"),
            ("state", "UNKNOWN"), ("__typename", "Issue"), ("number", "7")] {
            let mut wrong = data.clone();
            wrong["n7"][key] = bad.into();
            assert_eq!(parse(&wrong).len(), 1);
        }
        data["n7"]["number"] = 8.into();
        assert_eq!(parse(&data)[0].number, 9);
    }

    #[test]
    fn draft_pr_target_validation_rejects_unsafe_inputs_without_processes() {
        for repository in ["", "owner", "owner/repo/extra", "../repo", "owner/ bad", "owner/repo\\n"] {
            assert!(!valid_draft_pr_repository(repository), "{repository:?}");
        }
        for branch in ["", "-rf", "a..b", "a//b", "a@{1", "a.lock!", "with space", "trailing."] {
            assert!(!valid_draft_pr_branch(branch), "{branch:?}");
        }
        for (repo, head, base) in [
            ("owner/repo", "-invalid", "main"),
            ("owner/repo", "feat/test", "feat/test"),
            ("owner/repo/other", "feat/test", "main"),
        ] {
            let result = verify_draft_pull_request_target_with(
                Path::new("."), repo, head, base,
                &mut |_, _, _| panic!("invalid draft PR target invoked GitHub"),
            );
            assert!(result.is_err(), "{repo:?}/{head:?}/{base:?}");
        }
    }

    #[test]
    fn draft_pr_branch_readback_requires_exact_branch_and_valid_commit() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let mut calls = 0;
        let result = branch_sha(
            Path::new("."), "owner/repo", "feat/test",
            &mut |_, args, timeout| {
                assert_eq!(timeout, TIMEOUT);
                assert_eq!(args, ["api", "repos/owner/repo/branches/feat%2Ftest"]);
                calls += 1;
                Ok(Capture {
                    bytes: serde_json::json!({"name":"feat/test","commit":{"sha":sha}})
                        .to_string().into_bytes(),
                    truncated: false,
                })
            },
        ).unwrap();
        assert_eq!(result, sha);
        assert_eq!(calls, 1);
        for response in [
            serde_json::json!({"name":"feat/other","commit":{"sha":sha}}),
            serde_json::json!({"name":"feat/test","commit":{"sha":"not-a-sha"}}),
        ] {
            assert!(branch_sha(Path::new("."), "owner/repo", "feat/test",
                &mut |_, _, _| Ok(Capture {
                    bytes: response.to_string().into_bytes(),
                    truncated: false,
                })).is_err());
        }
    }

    #[test]
    fn excerpts_cut_on_character_boundaries_and_flag_truncation() {
        let body = "héllo wörld".repeat(500);
        let (short, truncated) = excerpt(&body, 4096);
        assert!(truncated);
        assert!(short.len() <= 4096);
        assert!(body.starts_with(&short));
        assert_eq!(excerpt("small", 4096), ("small".into(), false));
    }

    #[test]
    fn items_read_gh_json_and_lower_case_states() {
        let value: serde_json::Value = serde_json::from_str(r#"{"number":12,"title":"Login bug","state":"OPEN","url":"https://github.com/o/r/issues/12","author":{"login":"octocat"},"labels":[{"name":"bug"}]}"#).unwrap();
        let parsed = item("issue", &value).unwrap();
        assert_eq!(parsed.number, 12);
        assert_eq!(parsed.state, "open");
        assert_eq!(parsed.author, "octocat");
        assert_eq!(names(&value, "labels", "name"), vec!["bug"]);
        let draft: serde_json::Value = serde_json::from_str(r#"{"number":3,"state":"OPEN","isDraft":true,"url":"","title":""}"#).unwrap();
        assert_eq!(state_of(&draft), "draft");
        assert!(item("pull", &serde_json::json!({"title":"missing number"})).is_none());
    }

    #[test]
    fn user_text_travels_as_flag_values_and_is_bounded() {
        assert_eq!(flag("search", "-rf --exec"), "--search=-rf --exec");
        assert!(valid_query(&"x".repeat(201)).is_err());
        assert_eq!(valid_query("  login bug ").unwrap(), "login bug");
    }

    #[test]
    fn observe_issues_edited_uses_only_latest_edit_identity_actor_and_time() {
        let payload = serde_json::json!({
            "data": { "repository": { "nameWithOwner": "test/fixture",
                "issueOrPullRequest": { "__typename": "Issue", "number": 42,
                    "createdAt": "2025-02-03T04:00:00Z",
                    "userContentEdits": { "nodes": [{
                        "id": "VXNlckNvbnRlbnRFZGl0OjEyMw==",
                        "editedAt": "2025-02-03T04:05:06.789Z",
                        "editor": { "login": "trusted-editor" }
                    }] }
                }
            } }
        }).to_string();
        let mut calls = Vec::new();
        let event = observe_event_with("test/fixture", "issue:42", "issues.edited", |args, limit, timeout| {
            assert!(limit <= OBSERVE_OUTPUT_LIMIT);
            assert!(timeout <= TIMEOUT);
            calls.push(args.to_vec());
            if args.first().map(String::as_str) == Some("auth") {
                Ok(Capture { bytes: b"Logged in".to_vec(), truncated: false })
            } else {
                Ok(Capture { bytes: payload.as_bytes().to_vec(), truncated: false })
            }
        }).unwrap();

        assert!(supports_observe_event("issues.edited"));
        assert_eq!(event.event_kind, "issues.edited");
        assert_eq!(event.actor, "trusted-editor");
        assert_eq!(event.subject_key, "issue:42");
        assert_eq!(event.sequence,
            chrono::DateTime::parse_from_rfc3339("2025-02-03T04:05:06.789Z").unwrap().timestamp_millis());
        assert_eq!(event.delivery_id, observe_edit_delivery_id("VXNlckNvbnRlbnRFZGl0OjEyMw==").unwrap());
        assert!(event.delivery_id.starts_with("gh-issues-edited-"));
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], vec!["auth", "status", "--hostname=github.com"]);
        let query = calls[1].join(" ");
        assert!(query.contains("userContentEdits") && query.contains("editedAt") && query.contains("editor { login }"));
        assert!(!query.contains("title") && !query.contains("body") && !query.contains("diff"));
    }

    #[test]
    fn observe_check_run_completed_is_pull_bound_and_requires_completed_native_metadata() {
        let payload = serde_json::json!({
            "data": { "repository": { "nameWithOwner": "test/fixture",
                "issueOrPullRequest": { "__typename": "PullRequest", "number": 42,
                    "commits": { "nodes": [{ "commit": { "checkSuites": { "nodes": [{
                        "checkRuns": { "nodes": [{
                            "fullDatabaseId": 9876,
                            "status": "COMPLETED",
                            "completedAt": "2025-02-03T04:05:06Z",
                            "checkSuite": { "app": { "slug": "trusted-checker" } }
                        }] }
                    }] } } }] }
                }
            } }
        }).to_string();
        let mut calls = Vec::new();
        let event = observe_event_with("test/fixture", "pull:42", "check_run.completed", |args, limit, timeout| {
            assert!(limit <= OBSERVE_OUTPUT_LIMIT);
            assert!(timeout <= TIMEOUT);
            calls.push(args.to_vec());
            if args.first().map(String::as_str) == Some("auth") {
                Ok(Capture { bytes: b"Logged in".to_vec(), truncated: false })
            } else {
                Ok(Capture { bytes: payload.as_bytes().to_vec(), truncated: false })
            }
        }).unwrap();

        assert!(supports_observe_event("check_run.completed"));
        assert_eq!(event.event_kind, "check_run.completed");
        assert_eq!(event.actor, "trusted-checker");
        assert_eq!(event.subject_key, "pull:42");
        assert_eq!(event.delivery_id, "gh-check_run-completed-9876");
        assert_eq!(event.sequence, 9876);
        assert_eq!(calls.len(), 2);
        let query = calls[1].join(" ");
        assert!(query.contains("checkSuites") && query.contains("checkRuns") && query.contains("app { slug }"));
        assert!(!query.contains("title") && !query.contains("body") && !query.contains("conclusion"));

        let pending_payload = serde_json::json!({
            "data": { "repository": { "nameWithOwner": "test/fixture",
                "issueOrPullRequest": { "__typename": "PullRequest", "number": 42,
                    "commits": { "nodes": [{ "commit": { "checkSuites": { "nodes": [{
                        "checkRuns": { "nodes": [{
                            "fullDatabaseId": 9877, "status": "IN_PROGRESS",
                            "completedAt": null,
                            "checkSuite": { "app": { "slug": "trusted-checker" } }
                        }] }
                    }] } } }] }
                }
            } }
        }).to_string();
        let mut pending_calls = 0;
        assert!(observe_event_with("test/fixture", "pull:42", "check_run.completed", |args, _, _| {
            pending_calls += 1;
            if args.first().map(String::as_str) == Some("auth") {
                Ok(Capture { bytes: b"Logged in".to_vec(), truncated: false })
            } else {
                Ok(Capture { bytes: pending_payload.as_bytes().to_vec(), truncated: false })
            }
        }).is_err());
        assert_eq!(pending_calls, 2, "an unfinished check run is rejected after one bounded read");

        let mut wrong_thread_calls = 0;
        assert!(observe_event_with("test/fixture", "issue:42", "check_run.completed", |_, _, _| {
            wrong_thread_calls += 1;
            Err("unexpected GitHub call".into())
        }).is_err());
        assert_eq!(wrong_thread_calls, 0, "a check run source cannot fetch an issue thread");
        assert!(!supports_observe_event("check_suite.completed"));
    }

    /// Read-only check against the real CLI; run with `cargo test -- --ignored github::` when gh is signed in.
    #[test]
    #[ignore]
    fn live_cli_shapes_match_the_parsers() {
        let root = std::env::current_dir().unwrap();
        let status = status(&root);
        assert!(status.installed && status.authenticated, "{status:?}");
        let repo = status.repo.expect("this checkout has a GitHub remote");
        assert!(!repo.default_branch.is_empty());
        let states = link_states(&root, "cli/cli", &[1, 999_999_999]).unwrap();
        assert_eq!(states.len(), 1, "a missing number is skipped, not fatal: {states:?}");
        assert_eq!(states[0].number, 1);
        assert!(["issue", "pull"].contains(&states[0].kind.as_str()));
    }

    #[test]
    fn a_missing_cli_is_named_and_other_failures_pass_through() {
        assert_eq!(start_failure("Could not start GitHub CLI: No such file or directory"), "GitHub CLI (gh) is not installed. Install it with `brew install gh`.");
        assert_eq!(start_failure("GitHub CLI operation timed out. Check the repository before retrying."), "GitHub CLI operation timed out. Check the repository before retrying.");
    }
    #[test]
    fn the_cli_status_is_installable_and_names_the_brew_formula() {
        let status = super::cli_status();
        assert_eq!(status.install, "brew install gh");
        // Installed means both the executable and the version it printed were found.
        if status.installed {
            assert!(!status.version.is_empty(), "{status:?}");
            assert!(std::path::Path::new(&status.path).is_file(), "{status:?}");
        } else {
            assert!(status.version.is_empty(), "{status:?}");
        }
        // The shape serializes camelCase for the settings row.
        let json = serde_json::to_value(&status).unwrap();
        for key in ["installed", "version", "install", "path"] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
    }
}
