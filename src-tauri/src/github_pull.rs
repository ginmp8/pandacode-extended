//! A task's pull request: the detail view in the inspector, its diff, the PR an
//! agent opened during a turn, and manual linking. Everything runs through the
//! signed-in `gh` from the task's checkout, like the rest of `github.rs`.
//!
//! Each entry point has an `_as` variant taking the caller's [`Trust`]: the desktop keeps
//! `Trust::Desktop` through the plain names, and every PandaConnect path passes
//! `Trust::phone(full_access)` so the `git` that `gh` runs in the checkout gets the hardened
//! environment while "Full access for remote tasks" is off (docs/remote-access.md, Round-9 gates).
//! The `_as` variants also take the repository to pin (`owner/name`, passed as `--repo=…`):
//! phone paths must give one ([`pinned_repo`]), so in a fork checkout `gh` never picks
//! `upstream` or a `gh-resolved` remote (Round 21); the desktop passes `None`.
use serde::Serialize;
use std::{path::Path, time::Duration};

use crate::github::{excerpt, flag, json, names, run_gh_as, state_of, text, view_in_as, Repository, TIMEOUT};
use crate::storage::TaskLink;
use crate::workspace::Trust;

const DETAIL_FIELDS: &str = "number,title,body,state,isDraft,url,author,baseRefName,headRefName,additions,deletions,changedFiles,createdAt,updatedAt,mergedAt,mergeable,reviewDecision,labels,statusCheckRollup,files,commits,comments,reviews";
const LINK_FIELDS: &str = "number,title,state,url,isDraft,headRefName,headRepository,createdAt";
const BODY_LIMIT: usize = 64 * 1024;
const COMMENT_LIMIT: usize = 16 * 1024;
const MAX_COMMENTS: usize = 60;
const MAX_COMMITS: usize = 100;
const MAX_CANDIDATES: usize = 3;

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub name: String,
    /// success, failure, pending, skipped, or neutral.
    pub state: String,
    pub url: String,
}
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PullFile {
    pub path: String,
    pub additions: i64,
    pub deletions: i64,
}
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub oid: String,
    pub headline: String,
    pub author: String,
    pub date: String,
}
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    /// `comment` or `review`.
    pub kind: String,
    pub author: String,
    pub body: String,
    /// A review's verdict (approved, changes_requested, commented); empty for comments.
    pub state: String,
    pub created_at: String,
}
#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PullDetail {
    pub number: i64,
    pub title: String,
    pub body: String,
    pub body_truncated: bool,
    pub state: String,
    pub url: String,
    pub author: String,
    pub base: String,
    pub head: String,
    pub additions: i64,
    pub deletions: i64,
    pub changed_files: i64,
    pub created_at: String,
    pub updated_at: String,
    pub merged_at: String,
    pub mergeable: String,
    pub review_decision: String,
    pub labels: Vec<String>,
    pub checks: Vec<Check>,
    pub files: Vec<PullFile>,
    pub commits: Vec<Commit>,
    pub timeline: Vec<Comment>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullDiff {
    pub patch: String,
    pub truncated: bool,
}

fn number(value: &serde_json::Value, key: &str) -> i64 {
    value.get(key).and_then(|v| v.as_i64()).unwrap_or_default()
}
fn login(value: &serde_json::Value) -> String {
    value.get("author").map(|author| text(author, "login")).unwrap_or_default()
}
fn items(value: &serde_json::Value, key: &str) -> Vec<serde_json::Value> {
    value.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default()
}
fn lower(value: &serde_json::Value, key: &str) -> String {
    text(value, key).to_ascii_lowercase()
}

/// Check runs and commit statuses folded into one small vocabulary.
fn check(value: &serde_json::Value) -> Check {
    if text(value, "__typename") == "StatusContext" {
        let state = match lower(value, "state").as_str() {
            "success" => "success",
            "failure" | "error" => "failure",
            _ => "pending",
        };
        return Check { name: text(value, "context"), state: state.into(), url: text(value, "targetUrl") };
    }
    let state = if lower(value, "status") != "completed" {
        "pending"
    } else {
        match lower(value, "conclusion").as_str() {
            "success" => "success",
            "failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure" => "failure",
            "skipped" => "skipped",
            _ => "neutral",
        }
    };
    let (workflow, job) = (text(value, "workflowName"), text(value, "name"));
    let name = if workflow.is_empty() || workflow == job { job } else { format!("{workflow} / {job}") };
    Check { name, state: state.into(), url: text(value, "detailsUrl") }
}

fn comment(kind: &str, value: &serde_json::Value, date_key: &str) -> Comment {
    let (body, truncated) = excerpt(&text(value, "body"), COMMENT_LIMIT);
    Comment {
        kind: kind.into(),
        author: login(value),
        body: if truncated { format!("{body}\n\n[Comment truncated]") } else { body },
        state: if kind == "review" { lower(value, "state") } else { String::new() },
        created_at: text(value, date_key),
    }
}

/// Parse `gh pr view --json DETAIL_FIELDS`.
pub fn parse_detail(value: &serde_json::Value) -> Result<PullDetail, String> {
    let number = value.get("number").and_then(|v| v.as_i64()).ok_or("GitHub returned an unexpected pull request.")?;
    let (body, body_truncated) = excerpt(&text(value, "body"), BODY_LIMIT);
    let mut timeline: Vec<Comment> = items(value, "comments").iter().map(|c| comment("comment", c, "createdAt")).collect();
    // A review with neither text nor a verdict is a line-comment container; its lines live on GitHub.
    timeline.extend(
        items(value, "reviews")
            .iter()
            .map(|r| comment("review", r, "submittedAt"))
            .filter(|r| !r.body.trim().is_empty() || r.state != "commented"),
    );
    timeline.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    let skip = timeline.len().saturating_sub(MAX_COMMENTS);
    let commits = items(value, "commits");
    let skip_commits = commits.len().saturating_sub(MAX_COMMITS);
    Ok(PullDetail {
        number,
        title: text(value, "title"),
        body,
        body_truncated,
        state: state_of(value),
        url: text(value, "url"),
        author: login(value),
        base: text(value, "baseRefName"),
        head: text(value, "headRefName"),
        additions: self::number(value, "additions"),
        deletions: self::number(value, "deletions"),
        changed_files: self::number(value, "changedFiles"),
        created_at: text(value, "createdAt"),
        updated_at: text(value, "updatedAt"),
        merged_at: text(value, "mergedAt"),
        mergeable: lower(value, "mergeable"),
        review_decision: lower(value, "reviewDecision"),
        labels: names(value, "labels", "name"),
        checks: items(value, "statusCheckRollup").iter().map(check).collect(),
        files: items(value, "files")
            .iter()
            .map(|f| PullFile { path: text(f, "path"), additions: self::number(f, "additions"), deletions: self::number(f, "deletions") })
            .collect(),
        commits: commits
            .iter()
            .skip(skip_commits)
            .map(|c| Commit {
                oid: text(c, "oid").chars().take(7).collect(),
                headline: text(c, "messageHeadline"),
                author: c
                    .get("authors")
                    .and_then(|a| a.as_array())
                    .and_then(|a| a.first())
                    .map(|a| Some(text(a, "login")).filter(|l| !l.is_empty()).unwrap_or_else(|| text(a, "name")))
                    .unwrap_or_default(),
                date: text(c, "committedDate"),
            })
            .collect(),
        timeline: timeline.into_iter().skip(skip).collect(),
    })
}

/// Refused when a phone's pull request call has no GitHub repository to pin.
pub(crate) const NO_GITHUB_REMOTE: &str = "This project has no GitHub remote.";

/// The repository (`owner/name`) a phone's pull request call pins with `--repo=…`: the one in
/// the task's pull request link when it names one, else the checkout's base repository as `gh`
/// resolves it (Round 22, [`crate::github_hub::base_repo`]: the `gh-resolved` remote, then
/// `upstream`, then `origin`; it runs no Git). Refused without either.
pub(crate) fn pinned_repo(root: &Path, link_url: Option<&str>) -> Result<String, String> {
    link_url.and_then(repo_of_pull_url).or_else(|| crate::github_hub::base_repo(root)).ok_or_else(|| NO_GITHUB_REMOTE.to_owned())
}

/// `owner/name` of a `https://github.com/owner/name/pull/12` URL.
fn repo_of_pull_url(url: &str) -> Option<String> {
    let (repo, rest) = url.trim().split_once("/pull/")?;
    let number = rest.split(['/', '#', '?']).next()?;
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    crate::github_hub::repo_from_remote(repo)
}

/// The repository to pass: a phone (any [`Trust::Phone`]) must name one, so no phone path can
/// leave `gh` to pick a remote; the desktop's `None` keeps its old behaviour.
fn pin(repo: Option<&str>, trust: Trust) -> Result<Option<&str>, String> {
    let repo = repo.map(str::trim).filter(|repo| !repo.is_empty());
    if repo.is_none() && trust != Trust::Desktop {
        return Err(NO_GITHUB_REMOTE.into());
    }
    Ok(repo)
}

/// `gh pr <command> <number> [extra…] [--repo=<repo>]`.
fn pr_args(command: &str, number: i64, extra: &[&str], repo: Option<&str>) -> Vec<String> {
    let mut args = vec!["pr".to_owned(), command.to_owned(), number.to_string()];
    args.extend(extra.iter().map(|arg| (*arg).to_owned()));
    args.extend(repo.map(|repo| flag("repo", repo)));
    args
}

fn gh_pr(root: &Path, args: &[String], timeout: Duration, trust: Trust) -> Result<crate::workspace::Capture, String> {
    run_gh_as(root, &args.iter().map(String::as_str).collect::<Vec<_>>(), timeout, trust)
}

pub fn detail(root: &Path, number: i64) -> Result<PullDetail, String> {
    detail_as(root, None, number, Trust::Desktop)
}

/// [`detail`] with the caller's trust, in repository `repo` (required for a phone).
pub(crate) fn detail_as(root: &Path, repo: Option<&str>, number: i64, trust: Trust) -> Result<PullDetail, String> {
    parse_detail(&view_in_as(root, pin(repo, trust)?, "pull", number, DETAIL_FIELDS, trust)?)
}

/// The PR's unified diff; a very large one is cut and flagged rather than refused.
pub fn diff(root: &Path, number: i64) -> Result<PullDiff, String> {
    diff_as(root, None, number, Trust::Desktop)
}

/// [`diff`] with the caller's trust, in repository `repo` (required for a phone).
pub(crate) fn diff_as(root: &Path, repo: Option<&str>, number: i64, trust: Trust) -> Result<PullDiff, String> {
    let args = pr_args("diff", number, &["--color=never"], pin(repo, trust)?);
    let output = gh_pr(root, &args, Duration::from_secs(60), trust)?;
    Ok(PullDiff { patch: String::from_utf8_lossy(&output.bytes).into_owned(), truncated: output.truncated })
}

/// Pull request numbers in `text` that point at this repository, in order of appearance.
pub fn pull_numbers(text: &str, name_with_owner: &str) -> Vec<i64> {
    let haystack = text.to_ascii_lowercase();
    let needle = format!("github.com/{}/pull/", name_with_owner.to_ascii_lowercase());
    let mut found = Vec::new();
    for (start, _) in haystack.match_indices(&needle) {
        // `notgithub.com/...` is someone else's host.
        if haystack[..start].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
            continue;
        }
        let digits: String = haystack[start + needle.len()..].chars().take_while(char::is_ascii_digit).take(9).collect();
        if let Ok(number) = digits.parse::<i64>() {
            if number > 0 && !found.contains(&number) {
                found.push(number);
            }
        }
    }
    found
}

/// `12`, `#12`, or a pull request URL in this repository.
pub fn parse_reference(reference: &str, name_with_owner: &str) -> Result<i64, String> {
    let reference = reference.trim();
    let invalid = || "Enter a pull request number or its GitHub URL.".to_string();
    if let Ok(number) = reference.trim_start_matches('#').parse::<i64>() {
        return if number > 0 { Ok(number) } else { Err(invalid()) };
    }
    if !reference.contains("/pull/") {
        return Err(invalid());
    }
    pull_numbers(reference, name_with_owner)
        .first()
        .copied()
        .ok_or_else(|| format!("That pull request is not in {name_with_owner}."))
}

fn link_from(value: &serde_json::Value) -> Option<TaskLink> {
    let repo = value.get("headRepository").map(|head| text(head, "nameWithOwner")).unwrap_or_default();
    let branch = text(value, "headRefName");
    Some(TaskLink {
        origin: None,
        head_repository: crate::github_hub::valid_repo(&repo).ok(),
        head_branch: (!branch.is_empty()).then_some(branch),
        kind: "pull".into(),
        number: value.get("number")?.as_i64()?,
        url: text(value, "url"),
        title: text(value, "title"),
        state: state_of(value),
        checked_at: 0,
    })
}

/// Number of a `https://github.com/owner/name/pull/12` URL.
fn pull_url_number(url: &str) -> Option<i64> {
    let (_, rest) = url.trim().split_once("/pull/")?;
    rest.split(['/', '#', '?']).next()?.parse().ok()
}

/// Whether a PR mentioned in a turn is the turn's own work rather than a reference: its number
/// and URL must be the requested number in `repo`, its head exactly the checkout's non-empty
/// `branch`, and its head repository the checkout's push repository `head_repo`. A missing
/// head repository on either side fails closed. Recency is never evidence.
fn belongs_to_turn(value: &serde_json::Value, branch: &str, repo: &str, number: i64, head_repo: Option<&str>) -> bool {
    let (repo, url) = (repo.trim(), text(value, "url"));
    let actual_head = value.get("headRepository").map(|head| text(head, "nameWithOwner")).unwrap_or_default();
    !branch.is_empty()
        && !repo.is_empty()
        && value.get("number").and_then(serde_json::Value::as_i64) == Some(number)
        && pull_url_number(&url) == Some(number)
        && text(value, "headRefName") == branch
        && repo_of_pull_url(&url).is_some_and(|actual| actual.eq_ignore_ascii_case(repo))
        && head_repo.is_some_and(|expected| !actual_head.is_empty() && actual_head.eq_ignore_ascii_case(expected.trim()))
}

/// Only local Git reads. Sample again after all GitHub lookups, inside the write transaction.
#[derive(Debug, PartialEq)]
pub(crate) struct Checkout {
    pub branch: String,
    pub push: String,
    pub bases: Vec<String>,
}

impl Checkout {
    pub fn read(root: &Path, trust: Trust) -> Option<Self> {
        let branch = crate::workspace::pull_head_branch(root, trust)?;
        let push = crate::github_hub::push_repo(root)?;
        let bases = crate::github_hub::github_remotes(root);
        (!bases.is_empty()).then_some(Self { branch, push, bases })
    }

    pub fn accepts(&self, link: &TaskLink) -> bool {
        matches!(link.state.as_str(), "open" | "draft")
            && !self.branch.is_empty() && link.number > 0 && pull_url_number(&link.url) == Some(link.number)
            && repo_of_pull_url(&link.url).is_some_and(|base| self.bases.iter().any(|repo| repo.eq_ignore_ascii_case(&base)))
            && link.head_branch.as_ref() == Some(&self.branch)
            && link.head_repository.as_ref().is_some_and(|repo| repo.eq_ignore_ascii_case(&self.push))
    }

    /// A second GitHub read must still name this exact live PR; use its newer state.
    pub fn confirm_detail(&self, link: &mut TaskLink, detail: &PullDetail) -> bool {
        if detail.number != link.number || detail.url != link.url || detail.head != self.branch
            || !matches!(detail.state.as_str(), "open" | "draft") {
            return false;
        }
        link.state = detail.state.clone();
        self.accepts(link)
    }

    pub fn may_replace(&self, old: Option<&TaskLink>) -> bool {
        let Some(old) = old else { return true };
        match old.state.as_str() {
            "merged" | "closed" => matches!(old.origin.as_deref(), Some("auto" | "created")),
            "open" | "draft" if old.origin.as_deref() == Some("auto") => {
                let (Some(repo), Some(branch)) = (&old.head_repository, &old.head_branch) else { return false };
                crate::github_hub::valid_repo(repo).is_ok_and(|valid| &valid == repo)
                    && !branch.is_empty() && !branch.chars().any(char::is_whitespace)
                    && !branch.chars().any(char::is_control) && !self.branch.is_empty() && !self.push.is_empty()
                    && (branch != &self.branch || !repo.eq_ignore_ascii_case(&self.push))
            }
            _ => false,
        }
    }
}

/// The PR a turn opened: mentioned in its output (newest first), in this repository and on
/// exactly the checkout's branch.
pub fn detect(root: &Path, repo: &Repository, turn: &[String], branch: &str, turn_started: i64) -> Result<Option<TaskLink>, String> {
    detect_as(root, repo, None, turn, branch, turn_started, Trust::Desktop)
}

/// [`detect`] with the caller's trust; each candidate is viewed in repository `pinned`
/// (required for a phone).
pub(crate) fn detect_as(root: &Path, repo: &Repository, pinned: Option<&str>, turn: &[String], branch: &str, _turn_started: i64, trust: Trust) -> Result<Option<TaskLink>, String> {
    // The desktop pins the repository too, so `gh` never resolves a different one.
    let pinned = pin(pinned, trust)?.or_else(|| Some(repo.name_with_owner.trim()).filter(|name| !name.is_empty()));
    if branch.is_empty() || !crate::github_hub::github_remotes(root).iter().any(|actual| actual.eq_ignore_ascii_case(&repo.name_with_owner)) {
        return Ok(None);
    }
    let mut candidates: Vec<i64> = Vec::new();
    for message in turn {
        for number in pull_numbers(message, &repo.name_with_owner).into_iter().rev() {
            if !candidates.contains(&number) {
                candidates.push(number);
            }
        }
    }
    let head_repo = crate::github_hub::push_repo(root);
    for number in candidates.into_iter().take(MAX_CANDIDATES) {
        let Ok(value) = view_in_as(root, pinned, "pull", number, LINK_FIELDS, trust) else { continue };
        if belongs_to_turn(&value, branch, &repo.name_with_owner, number, head_repo.as_deref()) {
            return Ok(link_from(&value));
        }
    }
    Ok(None)
}

/// Round 22: the phone's [`detect_as`] over every GitHub repository of the checkout (`repos`,
/// from [`crate::github_hub::github_remotes`]): a pull request link in any of them is a
/// candidate, newest mention first, and each lookup is pinned to the repository in its URL.
/// Refused with no repository (no phone path leaves `gh` to pick one).
pub(crate) fn detect_in_as(root: &Path, repos: &[String], turn: &[String], branch: &str, _turn_started: i64, trust: Trust) -> Result<Option<TaskLink>, String> {
    if repos.iter().all(|repo| repo.trim().is_empty()) {
        return Err(NO_GITHUB_REMOTE.into());
    }
    if branch.is_empty() { return Ok(None); }
    let mut candidates: Vec<(&str, i64)> = Vec::new();
    for message in turn {
        for (repo, number) in pull_refs(message, repos).into_iter().rev() {
            if !candidates.contains(&(repo, number)) {
                candidates.push((repo, number));
            }
        }
    }
    let head_repo = crate::github_hub::push_repo(root);
    for (repo, number) in candidates.into_iter().take(MAX_CANDIDATES) {
        let Ok(value) = view_in_as(root, pin(Some(repo), trust)?, "pull", number, LINK_FIELDS, trust) else { continue };
        if belongs_to_turn(&value, branch, repo, number, head_repo.as_deref()) {
            return Ok(link_from(&value));
        }
    }
    Ok(None)
}

/// Pull request links to any of `repos` in `text`, in order of appearance.
fn pull_refs<'a>(text: &str, repos: &'a [String]) -> Vec<(&'a str, i64)> {
    let haystack = text.to_ascii_lowercase();
    let mut found: Vec<(usize, &'a str, i64)> = Vec::new();
    for repo in repos.iter().map(|repo| repo.trim()).filter(|repo| !repo.is_empty()) {
        let needle = format!("github.com/{}/pull/", repo.to_ascii_lowercase());
        for (start, _) in haystack.match_indices(&needle) {
            if haystack[..start].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
                continue;
            }
            let digits: String = haystack[start + needle.len()..].chars().take_while(char::is_ascii_digit).take(9).collect();
            if let Ok(number) = digits.parse::<i64>() {
                if number > 0 {
                    found.push((start, repo, number));
                }
            }
        }
    }
    found.sort_by_key(|(start, ..)| *start);
    found.into_iter().map(|(_, repo, number)| (repo, number)).collect()
}

/// Look a pull request up so a manual link carries its real title and state.
pub fn lookup(root: &Path, repo: &str, number: i64) -> Result<TaskLink, String> {
    lookup_as(root, Some(repo), number, Trust::Desktop)
}

/// [`lookup`] with the caller's trust, in repository `repo` (required for a phone).
pub(crate) fn lookup_as(root: &Path, repo: Option<&str>, number: i64, trust: Trust) -> Result<TaskLink, String> {
    let args = pr_args("view", number, &["--json", LINK_FIELDS], pin(repo, trust)?);
    let value = gh_pr(root, &args, TIMEOUT, trust)
        .map_err(|error| if error.to_ascii_lowercase().contains("could not resolve") { format!("Pull request #{number} was not found.") } else { error })?;
    link_from(&json(&value)?).filter(|link| {
        link.number == number && pull_url_number(&link.url) == Some(number)
            && repo_of_pull_url(&link.url).is_some_and(|base| repo.is_none_or(|expected| base.eq_ignore_ascii_case(expected)))
    }).ok_or_else(|| "GitHub returned an unexpected pull request.".into())
}

/// The `gh pr merge` flag for a merge method the user picked; anything else is refused.
pub fn merge_flag(method: &str) -> Result<&'static str, String> {
    match method {
        "squash" => Ok("--squash"),
        "merge" => Ok("--merge"),
        "rebase" => Ok("--rebase"),
        _ => Err("Choose squash, merge or rebase.".into()),
    }
}

/// Merge the pull request on GitHub, then read it back so the task's link shows it merged.
/// Local branches and worktrees are left alone; GitHub's branch settings decide the rest.
pub fn merge(root: &Path, number: i64, method: &str) -> Result<TaskLink, String> {
    merge_as(root, None, number, method, Trust::Desktop)
}

/// [`merge`] with the caller's trust. `gh pr merge` may run `git` in the checkout (it updates
/// the local branch when it can), so a phone with the switch off is refused first when the
/// checkout's config names a program or it has submodules, as for the phone's own merges.
/// `repo` (required for a phone) pins the repository for the merge and the read-back.
pub(crate) fn merge_as(root: &Path, repo: Option<&str>, number: i64, method: &str, trust: Trust) -> Result<TaskLink, String> {
    let method_flag = merge_flag(method)?;
    let repo = pin(repo, trust)?;
    crate::workspace::refuse_untrusted_programs(root, trust)?;
    gh_pr(root, &pr_args("merge", number, &[method_flag], repo), Duration::from_secs(60), trust)?;
    lookup_as(root, repo, number, trust)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call's arguments: `rest` (after the opening parenthesis) up to its matching `)`.
    fn call_args(rest: &str) -> &str {
        let mut depth = 0usize;
        for (at, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => return &rest[..at],
                ')' => depth -= 1,
                _ => {}
            }
        }
        rest
    }

    /// Round 9: every PandaConnect path reaches a pull request with the phone's trust. The
    /// plain names keep `Trust::Desktop`, so `remote/` must call only the `_as` variants, and
    /// each of those calls must pass a trust.
    #[test]
    fn remote_code_reaches_pull_requests_only_with_a_trust() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src.join("remote/host.rs"), src.join("remote/start.rs")];
        // Every Rust file under `remote/methods`, nested method folders included.
        let mut dirs = vec![src.join("remote/methods")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    files.push(path);
                }
            }
        }
        let mut checked = 0;
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            let code = text.find("\n#[cfg(test)]\nmod tests {").map_or(text.as_str(), |end| &text[..end]);
            let name = file.display().to_string();
            for plain in ["detail", "diff", "detect", "lookup", "merge"] {
                assert!(!code.contains(&format!("github_pull::{plain}(")), "{name} calls github_pull::{plain} with the desktop's trust");
            }
            for variant in ["detail_as(", "diff_as(", "detect_as(", "lookup_as(", "merge_as(", "detect_in_as("] {
                let needle = format!("github_pull::{variant}");
                for (at, _) in code.match_indices(&needle) {
                    let args = call_args(&code[at + needle.len()..]);
                    assert!(args.to_ascii_lowercase().contains("trust"), "{name}: github_pull::{variant}{args}) passes no Trust");
                    assert!(!args.contains("Trust::Desktop"), "{name}: github_pull::{variant}{args}) passes the desktop's trust");
                    checked += 1;
                }
            }
        }
        assert!(checked >= 4, "the scan found the phone's pull request calls ({checked})");
    }

    #[test]
    fn a_merge_with_the_switch_off_refuses_a_checkout_that_names_a_program() {
        let dir = std::env::temp_dir().join(format!("pandacode-pull-merge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap().success());
        std::fs::write(dir.join(".gitmodules"), "[submodule \"x\"]\n\tpath = x\n\turl = https://example.com/x\n").unwrap();
        // Refused before `gh` runs at all, so this needs no network or sign-in.
        let refused = merge_as(&dir, Some("o/r"), 1, "squash", Trust::phone(false)).unwrap_err();
        assert!(refused.contains("submodules"), "{refused}");
        assert!(merge_as(&dir, Some("o/r"), 1, "bogus", Trust::phone(false)).unwrap_err().contains("squash"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Round 21: the phone's `task.pull`, `task.pullDiff`, `task.pullMerge` and
    /// `task.pullDetect` pin the repository: from the task's link, else the project's origin;
    /// without either they are refused before `gh` runs. The desktop's plain names are unchanged.
    #[test]
    fn phone_pull_requests_pin_the_repository() {
        assert_eq!(pr_args("diff", 4, &["--color=never"], Some("o/r")), ["pr", "diff", "4", "--color=never", "--repo=o/r"]);
        assert_eq!(pr_args("view", 4, &["--json", "url"], Some("o/r")), ["pr", "view", "4", "--json", "url", "--repo=o/r"]);
        assert_eq!(pr_args("merge", 4, &["--squash"], Some("o/r")), ["pr", "merge", "4", "--squash", "--repo=o/r"]);
        assert!(!pr_args("merge", 4, &["--squash"], None).iter().any(|arg| arg.starts_with("--repo")), "desktop calls are unchanged");
        assert_eq!(pin(None, Trust::Desktop), Ok(None));
        for trust in [Trust::phone(false), Trust::phone(true)] {
            assert_eq!(pin(None, trust).unwrap_err(), NO_GITHUB_REMOTE);
            assert_eq!(pin(Some("  "), trust).unwrap_err(), NO_GITHUB_REMOTE);
            assert_eq!(pin(Some("o/r"), trust), Ok(Some("o/r")));
        }
        // Refused before any `gh` (no network or sign-in needed).
        let dir = std::env::temp_dir().join(format!("pandacode-pull-pin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(diff_as(&dir, None, 1, Trust::phone(true)).unwrap_err(), NO_GITHUB_REMOTE);
        assert_eq!(detail_as(&dir, None, 1, Trust::phone(true)).unwrap_err(), NO_GITHUB_REMOTE);
        assert_eq!(lookup_as(&dir, None, 1, Trust::phone(true)).unwrap_err(), NO_GITHUB_REMOTE);
        assert_eq!(merge_as(&dir, None, 1, "squash", Trust::phone(true)).unwrap_err(), NO_GITHUB_REMOTE);
        let repo = Repository { name_with_owner: "o/r".into(), default_branch: String::new(), url: String::new() };
        assert_eq!(detect_as(&dir, &repo, None, &[], "", 0, Trust::phone(true)).unwrap_err(), NO_GITHUB_REMOTE);
        // The link's repository wins; then the project's origin; else refused.
        assert_eq!(pinned_repo(&dir, Some("https://github.com/up/stream/pull/12")), Ok("up/stream".into()));
        assert_eq!(pinned_repo(&dir, Some("https://example.com/x")).unwrap_err(), NO_GITHUB_REMOTE);
        assert_eq!(pinned_repo(&dir, None).unwrap_err(), NO_GITHUB_REMOTE);
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap().success());
        assert!(std::process::Command::new("git").args(["remote", "add", "origin", "git@github.com:me/fork.git"]).current_dir(&dir).status().unwrap().success());
        assert_eq!(pinned_repo(&dir, None), Ok("me/fork".into()));
        assert_eq!(pinned_repo(&dir, Some("https://github.com/me/fork/pull/x")), Ok("me/fork".into()), "a malformed link falls back to origin");
        assert_eq!(pinned_repo(&dir, Some("https://github.com/up/stream/pull/3#top")), Ok("up/stream".into()));
        // Round 22: a fork checkout pins what the desktop's `gh` resolves: `upstream`, unless a
        // `gh-resolved` remote says otherwise; the link's repository still wins.
        assert!(std::process::Command::new("git").args(["remote", "add", "upstream", "https://github.com/up/stream.git"]).current_dir(&dir).status().unwrap().success());
        assert_eq!(pinned_repo(&dir, None), Ok("up/stream".into()));
        assert_eq!(pinned_repo(&dir, Some("https://github.com/me/fork/pull/9")), Ok("me/fork".into()));
        assert!(std::process::Command::new("git").args(["config", "remote.origin.gh-resolved", "base"]).current_dir(&dir).status().unwrap().success());
        assert_eq!(pinned_repo(&dir, None), Ok("me/fork".into()));
        assert_eq!(detect_in_as(&dir, &[], &[], "", 0, Trust::phone(true)).unwrap_err(), NO_GITHUB_REMOTE);
        let repos = ["up/stream".to_owned(), "me/fork".to_owned()];
        let text = "Opened https://github.com/me/fork/pull/7, then https://github.com/Up/Stream/pull/12 and notgithub.com/up/stream/pull/5 or https://github.com/other/x/pull/3";
        assert_eq!(pull_refs(text, &repos), [("me/fork", 7), ("up/stream", 12)], "any remote's links, in order");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Round 21 source scan: every phone pull request call in `remote/` passes a pinned repo.
    #[test]
    fn remote_pull_request_calls_pass_a_pinned_repo() {
        let host = include_str!("remote/host.rs");
        let code = host.find("\n#[cfg(test)]\nmod tests {").map_or(host, |end| &host[..end]);
        let mut checked = 0;
        for variant in ["detail_as(", "diff_as(", "detect_as(", "lookup_as(", "merge_as("] {
            let needle = format!("github_pull::{variant}");
            for (at, _) in code.match_indices(&needle) {
                let args = call_args(&code[at + needle.len()..]);
                assert!(args.contains("Some(&repo)") || args.contains("Some(&pinned)"), "github_pull::{variant}{args}) pins no repository");
                checked += 1;
            }
        }
        assert!(checked >= 3, "{checked}");
        // Round 22: `task.pullDetect` looks in every GitHub remote, each lookup pinned to its URL's repo.
        let detect = &code[code.find("github_pull::detect_in_as(").expect("task.pullDetect")..];
        assert!(call_args(&detect["github_pull::detect_in_as(".len()..]).contains("&checkout.bases"));
        let candidate_scan = &code[code.find("async fn detect_pull(").expect("task.pullDetect entry")..code.find("github_pull::detect_in_as(").expect("task.pullDetect lookup")];
        assert!(candidate_scan.contains("let Some(checkout) = crate::github_pull::Checkout::read(root, trust)"));
        let source = include_str!("github_pull.rs").split("#[cfg(test)]").next().unwrap();
        let source = source.split_once("impl Checkout {").unwrap().1.split_once("pub fn accepts").unwrap().0;
        assert!(source.contains("workspace::pull_head_branch(root, trust)"));
        assert!(source.contains("github_hub::push_repo(root)"));
        assert!(source.contains("let bases = crate::github_hub::github_remotes(root)"));
        assert!(!candidate_scan.contains("pinned_repo("), "auto-detection must not add a stale link's unrelated repository");
        // Explicit linking and pinned detail continue to resolve the link's repository.
        assert!(code.contains("github_pull::pinned_repo(&root, url.as_deref())"));
        assert!(code.contains("github_pull::pinned_repo(root, Some(&link.url))"));
    }

    #[test]
    fn merge_accepts_only_known_methods() {
        assert_eq!(merge_flag("squash"), Ok("--squash"));
        assert_eq!(merge_flag("merge"), Ok("--merge"));
        assert_eq!(merge_flag("rebase"), Ok("--rebase"));
        assert!(merge_flag("--admin").is_err());
    }

    // Shaped like `gh pr view --json DETAIL_FIELDS` output.
    const RECORDED: &str = r#"{"number":42,"title":"Debounce search","body":"Reuses **one** index.","state":"OPEN","isDraft":false,"url":"https://github.com/o/r/pull/42","author":{"login":"octocat"},"baseRefName":"main","headRefName":"feat/debounce","additions":30,"deletions":4,"changedFiles":2,"createdAt":"2026-10-14T10:00:00Z","updatedAt":"2026-10-14T11:00:00Z","mergedAt":null,"mergeable":"MERGEABLE","reviewDecision":"APPROVED","labels":[{"name":"perf"}],
      "statusCheckRollup":[{"__typename":"CheckRun","name":"test","workflowName":"CI","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://x/1"},{"__typename":"CheckRun","name":"lint","workflowName":"lint","status":"IN_PROGRESS","conclusion":"","detailsUrl":""},{"__typename":"StatusContext","context":"vercel","state":"FAILURE","targetUrl":"https://v"}],
      "files":[{"path":"src/a.ts","additions":20,"deletions":4},{"path":"src/b.ts","additions":10,"deletions":0}],
      "commits":[{"oid":"abcdef1234567","messageHeadline":"Debounce","authors":[{"login":"octocat","name":"Octo"}],"committedDate":"2026-10-14T09:59:00Z"}],
      "comments":[{"author":{"login":"mara"},"body":"Looks good","createdAt":"2026-10-14T10:30:00Z"}],
      "reviews":[{"author":{"login":"devon"},"body":"","state":"APPROVED","submittedAt":"2026-10-14T10:45:00Z"},{"author":{"login":"devon"},"body":"","state":"COMMENTED","submittedAt":"2026-10-14T10:20:00Z"}]}"#;

    #[test]
    fn details_parse_recorded_gh_json() {
        let detail = parse_detail(&serde_json::from_str(RECORDED).unwrap()).unwrap();
        assert_eq!((detail.number, detail.state.as_str(), detail.head.as_str(), detail.base.as_str()), (42, "open", "feat/debounce", "main"));
        assert_eq!((detail.additions, detail.deletions, detail.changed_files), (30, 4, 2));
        assert_eq!(detail.review_decision, "approved");
        assert_eq!(detail.labels, vec!["perf"]);
        assert_eq!(detail.checks.iter().map(|c| (c.name.as_str(), c.state.as_str())).collect::<Vec<_>>(), vec![("CI / test", "success"), ("lint", "pending"), ("vercel", "failure")]);
        assert_eq!(detail.commits[0].oid, "abcdef1");
        assert_eq!(detail.commits[0].author, "octocat");
        // The empty COMMENTED review is dropped; the rest sort by time.
        assert_eq!(detail.timeline.iter().map(|c| (c.kind.as_str(), c.author.as_str(), c.state.as_str())).collect::<Vec<_>>(), vec![("comment", "mara", ""), ("review", "devon", "approved")]);
        assert!(parse_detail(&serde_json::json!({"title":"no number"})).is_err());
    }

    #[test]
    fn detection_detail_must_still_be_live_and_exact() {
        let mut detail = parse_detail(&serde_json::from_str(RECORDED).unwrap()).unwrap();
        let checkout = Checkout { branch: detail.head.clone(), push: "me/fork".into(), bases: vec![repo_of_pull_url(&detail.url).unwrap()] };
        let initial = TaskLink { kind: "pull".into(), number: detail.number, url: detail.url.clone(), title: detail.title.clone(), state: "open".into(), checked_at: 0, origin: None, head_repository: Some("me/fork".into()), head_branch: Some(detail.head.clone()) };
        for state in ["closed", "merged", "unknown"] {
            detail.state = state.into();
            let mut candidate = initial.clone();
            assert!(!checkout.confirm_detail(&mut candidate, &detail));
            assert_eq!(candidate, initial);
        }
        detail.state = "draft".into();
        let mut candidate = initial.clone();
        assert!(checkout.confirm_detail(&mut candidate, &detail));
        assert_eq!(candidate.state, "draft");
        detail.number += 1;
        assert!(!checkout.confirm_detail(&mut candidate, &detail));
    }

    #[test]
    fn pull_urls_match_only_this_repository() {
        let text = "Opened https://github.com/O/R/pull/12 (see also github.com/o/r/pull/7, https://github.com/o/other/pull/9, https://notgithub.com/o/r/pull/3, and https://github.com/o/r/pull/12 again)";
        assert_eq!(pull_numbers(text, "o/r"), vec![12, 7]);
        assert!(pull_numbers("https://github.com/o/r/pull/", "o/r").is_empty());
        assert!(pull_numbers("https://github.com/o/r/pulls", "o/r").is_empty());
    }

    #[test]
    fn references_accept_numbers_and_urls_of_this_repository() {
        assert_eq!(parse_reference(" #12 ", "o/r"), Ok(12));
        assert_eq!(parse_reference("12", "o/r"), Ok(12));
        assert_eq!(parse_reference("https://github.com/o/r/pull/34/files", "o/r"), Ok(34));
        assert!(parse_reference("https://github.com/o/x/pull/34", "o/r").unwrap_err().contains("not in o/r"));
        assert!(parse_reference("0", "o/r").is_err());
        assert!(parse_reference("feature branch", "o/r").is_err());
    }

    #[test]
    fn only_complete_auto_heads_can_prove_a_checkout_mismatch() {
        let checkout = Checkout { branch: "feature".into(), push: "me/fork".into(), bases: vec!["up/base".into()] };
        let mut link = link_from(&serde_json::json!({
            "number": 7, "url": "https://github.com/Up/Base/pull/7", "state": "OPEN", "isDraft": true,
            "headRepository": {"nameWithOwner": "Me/Fork"}, "headRefName": "feature"
        })).unwrap();
        assert!(checkout.accepts(&link));
        assert_eq!(link.state, "draft");
        link.origin = Some("auto".into());
        assert!(!checkout.may_replace(Some(&link)));
        link.head_branch = Some("Feature".into());
        assert!(checkout.may_replace(Some(&link)));
        assert!(!checkout.accepts(&link));
        link.head_branch = Some("feature".into());
        link.head_repository = Some("other/fork".into());
        assert!(checkout.may_replace(Some(&link)));
        assert!(!checkout.accepts(&link));
        for origin in [None, Some("created"), Some("manual"), Some("unknown")] {
            link.origin = origin.map(String::from);
            assert!(!checkout.may_replace(Some(&link)));
            if origin != Some("created") {
                for state in ["closed", "merged"] {
                    link.state = state.into();
                    assert!(!checkout.may_replace(Some(&link)));
                }
                link.state = "draft".into();
            }
        }
        link.origin = Some("auto".into());
        link.head_branch = None;
        assert!(!checkout.may_replace(Some(&link)));
        link.head_branch = Some("old".into());
        link.head_repository = None;
        assert!(!checkout.may_replace(Some(&link)));
        link.head_repository = Some("me/fork".into());
        link.head_branch = Some("feature".into());
        link.url = "https://github.com/unrelated/repo/pull/7".into();
        assert!(!checkout.accepts(&link));
        link.url = "https://github.com/up/base/pull/8".into();
        assert!(!checkout.accepts(&link));
    }

    #[test]
    fn checkout_resamples_branch_push_url_and_actual_remotes() {
        let dir = std::env::temp_dir().join(format!("pull-checkout-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q", "-b", "topic"]).current_dir(&dir).status().unwrap().success());
        let configure = |base: &str, push: &str| {
            std::fs::write(dir.join(".git/config"), format!("[remote \"origin\"]\n url = https://github.com/{base}.git\n pushurl = https://github.com/{push}.git\n")).unwrap();
        };
        configure("up/base", "me/fork");
        let read = || Checkout::read(&dir, Trust::Desktop).unwrap();
        let initial = read();
        assert_eq!(initial.branch, "topic");
        assert_eq!(initial.push, "me/fork");
        assert_eq!(initial.bases, vec!["up/base"]);
        configure("up/base", "other/fork");
        assert_ne!(initial, read());
        configure("other/base", "me/fork");
        assert_ne!(initial, read());
        configure("up/base", "me/fork");
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/changed\n").unwrap();
        assert_eq!(read().branch, "changed");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_turn_owns_only_the_requested_pr_of_this_repo_on_exactly_its_branch_and_head_repo() {
        let pr = |head: &str, url: &str, number: i64, head_repo: serde_json::Value| serde_json::json!({"headRefName": head, "url": url, "number": number, "headRepository": head_repo, "createdAt": "2099-01-01T00:00:00Z"});
        let own = || serde_json::json!({"nameWithOwner": "O/R"});
        let url = "https://github.com/o/r/pull/12";
        let ok = |value: serde_json::Value, branch: &str, repo: &str, number: i64, head: Option<&str>| belongs_to_turn(&value, branch, repo, number, head);
        // Same-repo PR on the checkout's branch; head repo matches case-insensitively.
        assert!(ok(pr("branch-A", url, 12, own()), "branch-A", "o/r", 12, Some("o/r")));
        assert!(ok(pr("branch-A", "https://github.com/O/R/pull/12", 12, own()), "branch-A", "o/r", 12, Some("o/r")));
        // A fork of the checkout's push repository into the base repository is valid.
        assert!(ok(pr("branch-A", url, 12, serde_json::json!({"nameWithOwner": "me/fork"})), "branch-A", "o/r", 12, Some("Me/Fork")));
        // An unrelated fork with the same branch name is refused.
        assert!(!ok(pr("branch-A", url, 12, serde_json::json!({"nameWithOwner": "x/r"})), "branch-A", "o/r", 12, Some("me/fork")));
        // Missing head metadata or push repository fails closed.
        assert!(!ok(pr("branch-A", url, 12, serde_json::Value::Null), "branch-A", "o/r", 12, Some("o/r")));
        assert!(!ok(serde_json::json!({"headRefName": "branch-A", "url": url, "number": 12}), "branch-A", "o/r", 12, Some("o/r")));
        assert!(!ok(pr("branch-A", url, 12, own()), "branch-A", "o/r", 12, None));
        // A URL number that differs from the response and request is refused.
        assert!(!ok(pr("branch-A", "https://github.com/o/r/pull/13", 12, own()), "branch-A", "o/r", 12, Some("o/r")));
        // A recent PR on another branch is only a reference.
        assert!(!ok(pr("branch-B", url, 12, own()), "branch-A", "o/r", 12, Some("o/r")));
        // Another base repository, a different number, or an empty URL is refused.
        assert!(!ok(pr("branch-A", "https://github.com/o/other/pull/12", 12, own()), "branch-A", "o/r", 12, Some("o/r")));
        assert!(!ok(pr("branch-A", url, 13, own()), "branch-A", "o/r", 12, Some("o/r")));
        assert!(!ok(pr("branch-A", "", 12, own()), "branch-A", "o/r", 12, Some("o/r")));
        // No branch or no repository is never a match.
        assert!(!ok(pr("", url, 12, own()), "", "o/r", 12, Some("o/r")));
        assert!(!ok(pr("branch-A", url, 12, own()), "branch-A", "", 12, Some("o/r")));
    }


}
