//! Local evidence only. A cached ref cannot establish publication or authorize removal.
use super::*;
use crate::{checkout, Agents, Store};
use Reason::*;

const LIMIT: usize = 24;
const PREVIEW_BUDGET: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Reason {
    ActiveAgent,
    LiveHarness,
    WorktreeOp,
    Locked,
    StatusIncomplete,
    Staged,
    UnstagedUnknown,
    Untracked,
    Ignored,
    RefsUnknown,
    Ahead,
    Behind,
    Diverged,
    Retained,
    FreshnessUnknown,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    branch: String,
    reasons: Vec<Reason>,
    head: Option<String>,
    upstream: Option<String>,
    upstream_oid: Option<String>,
    ahead: Option<u64>,
    behind: Option<u64>,
}

#[derive(Default, Serialize)]
pub(crate) struct Preview {
    items: Vec<Item>,
    truncated: bool,
}

#[derive(PartialEq)]
struct Candidate {
    id: String,
    path: PathBuf,
    branch: String,
    busy: bool,
}

// Check ownership across projects and beyond the display limit. Never hydrate task content.
fn candidates(store: &Store, project: &str) -> Result<(PathBuf, Vec<Candidate>), String> {
    let root = store.workspace_paths(project, None)?.0;
    let mut query = store.db.prepare(
        "SELECT id, worktree_path, worktree_branch, status IN ('running','waiting')
         FROM sessions AS s WHERE project_id=?1 AND remote_device IS NULL AND cloud IS NULL
         AND length(CAST(id AS BLOB)) BETWEEN 1 AND 256 AND length(CAST(worktree_path AS BLOB)) BETWEEN 1 AND 4096
         AND length(CAST(worktree_branch AS BLOB)) BETWEEN 1 AND 130
         AND NOT EXISTS (SELECT 1 FROM sessions o WHERE o.id<>s.id AND rtrim(o.worktree_path, '/')=s.worktree_path COLLATE NOCASE)
         AND NOT EXISTS (SELECT 1 FROM projects p WHERE p.path=s.worktree_path COLLATE NOCASE)
         ORDER BY id LIMIT ?2"
    ).map_err(|e| e.to_string())?;
    let rows = query
        .query_map(rusqlite::params![project, (LIMIT + 1) as i64], |r| {
            Ok(Candidate {
                id: r.get(0)?,
                path: PathBuf::from(r.get::<_, String>(1)?),
                branch: r.get(2)?,
                busy: r.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok((
        root,
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?,
    ))
}

pub(crate) fn preview(
    store: &Mutex<Store>,
    agents: &Agents,
    project: &str,
) -> Result<Preview, String> {
    checkout::with_local_only(|| {
        preview_before(store, agents, project, Instant::now() + PREVIEW_BUDGET)
    })
}

fn preview_before(
    store: &Mutex<Store>,
    agents: &Agents,
    project: &str,
    deadline: Instant,
) -> Result<Preview, String> {
    let snapshot = || {
        let db = store.lock().map_err(|_| "Store unavailable")?;
        candidates(&db, project)
    };
    remaining_inspection_time(deadline)?;
    let (main, rows) = snapshot()?;
    let mut result = Preview {
        truncated: rows.len() > LIMIT,
        ..Default::default()
    };
    if rows.is_empty() {
        return Ok(result);
    }
    let root = checkout::open_checkout_dir(&main)?;
    let main_path = root.canonical_path();
    if !fs::symlink_metadata(main_path.join(".git")).is_ok_and(|m| m.is_dir()) {
        return Ok(result);
    }
    for row in rows.iter().take(LIMIT) {
        if remaining_inspection_time(deadline).is_err() {
            result.truncated = true;
            break;
        }
        if !owned_layout(main_path, row) {
            continue;
        }
        let mut item = Item {
            branch: row.branch.clone(),
            reasons: vec![FreshnessUnknown, UnstagedUnknown],
            ..Default::default()
        };
        // Never enumerate unrelated registered paths (Git's worktree list can stat
        // them). Verify this owned path, its backlink and its administrative directory.
        // This read does not take mutation locks or open design recovery.
        let verified = checkout::with_project_worktree(main_path, &row.path, |common, token| {
            let original = checkout::open_checkout_dir(&row.path)?;
            let git =
                checkout::resolve_git_checkout(&original).ok_or(checkout::CHECKOUT_CHANGED)?;
            let locked = git.worktree_locked().ok_or(checkout::CHECKOUT_CHANGED)?;
            if locked {
                item.reasons.push(Locked);
            }
            with_verified_git_in_scope(&row.path, || inspect(&row.path, &mut item, deadline))?;
            checkout::with_project_worktree(main_path, &row.path, |current, live| {
                let current_root = checkout::open_checkout_dir(&row.path)?;
                let current_git = checkout::resolve_git_checkout(&current_root)
                    .ok_or(checkout::CHECKOUT_CHANGED)?;
                if token != live
                    || !current.identity().same_directory(&common.identity())
                    || !current_git
                        .dir
                        .identity()
                        .same_directory(&git.dir.identity())
                    || current_git.worktree_locked() != Some(locked)
                {
                    return Err(checkout::CHECKOUT_CHANGED.into());
                }
                checkout::recheck_live_checkout(&row.path, token)
            })
        });
        if verified.is_err() {
            result.truncated = true;
            continue;
        }
        if row.busy
            || crate::lock_agents(agents)
                .map_err(|_| "Agent state unavailable")?
                .contains_key(&row.id)
        {
            item.reasons.push(ActiveAgent)
        }
        if crate::terminal::has_live_harness(&row.id)? {
            item.reasons.push(LiveHarness)
        }
        if crate::refuse_worktree_op(&row.id).is_err() {
            item.reasons.push(WorktreeOp)
        }
        result.items.push(item);
    }
    if snapshot()? != (main, rows) {
        return Err("Ownership changed".into());
    }
    Ok(result)
}

fn owned_layout(main: &Path, row: &Candidate) -> bool {
    worktree_branch_name(&row.branch).ok().as_ref() == Some(&row.branch)
        && main
            .parent()
            .zip(main.file_name().and_then(|name| name.to_str()))
            .is_some_and(|(parent, name)| {
                parent
                    .join(format!("{name}-worktrees"))
                    .join(row.branch.replace('/', "-"))
                    == row.path
            })
}

fn read(
    gate: &Gate,
    path: &Path,
    args: &[&str],
    limit: usize,
    deadline: Instant,
) -> Result<Vec<u8>, String> {
    let out = gate.run(path, args, limit, remaining_inspection_time(deadline)?)?;
    if !out.status.success()
        || out.stdout.truncated
        || out.stderr.truncated
        || !out.stderr.bytes.is_empty()
    {
        return Err("Incomplete inspection".into());
    }
    Ok(out.stdout.bytes)
}

fn inspect(path: &Path, item: &mut Item, deadline: Instant) -> Result<(), String> {
    let Ok(gate) = Gate::read_before(path, deadline) else {
        item.reasons.extend([StatusIncomplete, RefsUnknown]);
        return Ok(());
    };
    let symbolic = read(&gate, path, &["symbolic-ref", "HEAD"], 256, deadline)?;
    if symbolic != format!("refs/heads/{}\n", item.branch).as_bytes() {
        return Err("Changed branch".into());
    }
    if status(&gate, path, &mut item.reasons, STATUS_LIMIT, deadline).is_err() {
        item.reasons.push(StatusIncomplete)
    }
    if evidence(&gate, path, item, deadline).is_none() {
        item.reasons.push(RefsUnknown)
    }
    Ok(())
}

// These index-only inventories do not invoke clean filters, even if a
// config/attribute changes after preflight. Unstaged tracked status remains
// explicitly unknown; never infer a clean working copy from an unchanged index.
fn status(
    gate: &Gate,
    path: &Path,
    reasons: &mut Vec<Reason>,
    limit: usize,
    deadline: Instant,
) -> Result<(), String> {
    let commands: &[(&[&str], Reason)] = &[
        (
            &["ls-files", "--others", "--exclude-standard", "-z"],
            Untracked,
        ),
        (
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "-z",
            ],
            Ignored,
        ),
        (
            &[
                "--no-replace-objects",
                "diff-index",
                "--cached",
                "--name-only",
                "--no-ext-diff",
                "--no-textconv",
                "--ignore-submodules=none",
                "-z",
                "HEAD",
                "--",
            ],
            Staged,
        ),
    ];
    let mut incomplete = false;
    for (args, reason) in commands {
        match read(gate, path, args, limit, deadline) {
            Ok(data) if data.is_empty() => (),
            Ok(data) if data.ends_with(&[0]) => {
                reasons.push(*reason);
            }
            _ => incomplete = true,
        }
    }
    if incomplete {
        Err("Incomplete index inventory".into())
    } else {
        Ok(())
    }
}

fn evidence(gate: &Gate, path: &Path, item: &mut Item, deadline: Instant) -> Option<()> {
    evidence_from(item, |args| {
        let bytes = read(gate, path, args, 1024, deadline).ok()?;
        let value = std::str::from_utf8(&bytes).ok()?.strip_suffix('\n')?;
        (!value.contains('\n')).then(|| value.to_owned())
    })
}

// The reader is injectable to deterministically test a ref moving between the
// two observations without introducing a writer or a timing-dependent fixture.
fn evidence_from(item: &mut Item, line: impl Fn(&[&str]) -> Option<String>) -> Option<()> {
    let oid = |name: &str| {
        let value = line(&["rev-parse", "--verify", name])?;
        (matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit()))
            .then_some(value)
    };
    let head = oid("HEAD")?;
    let local = format!("refs/heads/{}", item.branch);
    let tracking = line(&[
        "for-each-ref",
        "--format=%(upstream:remotename)%00%(upstream)",
        &local,
    ])?;
    let (remote, upstream) = tracking.split_once('\0')?;
    let name = upstream.strip_prefix(&format!("refs/remotes/{remote}/"))?;
    if remote.is_empty()
        || remote == "."
        || name == "HEAD"
        || upstream.len() > 512
        || upstream.chars().any(char::is_control)
    {
        return None;
    }
    let fields = line(&[
        "for-each-ref",
        "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(symref)",
        upstream,
    ])?;
    let mut parts = fields.split('\0');
    if parts.next()? != upstream {
        return None;
    }
    let cached = parts.next()?;
    if parts.next()? != "commit" || !parts.next()?.is_empty() || oid(upstream)? != cached {
        return None;
    }
    if line(&["rev-parse", "--is-shallow-repository"])? != "false" {
        return None;
    }
    let counts = line(&[
        "--no-replace-objects",
        "rev-list",
        "--left-right",
        "--count",
        &format!("{head}...{cached}"),
    ])?;
    let (left, right) = counts.split_once('\t')?;
    let ahead = left.parse::<u64>().ok()?;
    let behind = right.parse::<u64>().ok()?;
    // Count pinned commits, then recheck both exact refs and the configured upstream.
    // Do not display a stale proof if one changed in flight.
    if oid("HEAD")? != head
        || oid(upstream)? != cached
        || line(&[
            "for-each-ref",
            "--format=%(upstream:remotename)%00%(upstream)",
            &local,
        ])? != tracking
        || line(&[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(symref)",
            upstream,
        ])? != fields
    {
        return None;
    }
    item.head = Some(head);
    item.upstream = Some(upstream.to_owned());
    item.upstream_oid = Some(cached.to_owned());
    item.ahead = Some(ahead);
    item.behind = Some(behind);
    item.reasons.push(if ahead > 0 { Ahead } else { Retained });
    if behind > 0 {
        item.reasons.push(Behind);
        if ahead > 0 {
            item.reasons.push(Diverged)
        }
    }
    Some(())
}

#[cfg(test)]
#[path = "cleanup_tests.rs"]
mod tests;
