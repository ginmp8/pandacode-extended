//! Scoped native Git delivery. Only the desktop owner can grant each action.
//! A prepared/accepted receipt is not proof of a local commit or remote write.
use crate::{github, workspace};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::{Path, PathBuf}, time::Duration};

type Result<T> = std::result::Result<T,String>;
const READ_LIMIT: usize = 1024*1024;
const READ_TIMEOUT: Duration = Duration::from_secs(15);

fn bytes(root: &Path, args: &[&str], limit: usize) -> Result<Vec<u8>> {
    let output=workspace::checked(workspace::run_git_bounded(root,args,limit,false,READ_TIMEOUT)?)?;
    if output.truncated {return Err("workspace_unavailable: Git evidence exceeded its bound.".into());}
    Ok(output.bytes)
}

fn line(root: &Path, args: &[&str]) -> Result<String> {
    let value=String::from_utf8(bytes(root,args,8192)?).map_err(|_|"Git evidence is not UTF-8.")?;
    let value=value.trim_end_matches(['\r','\n']);
    if value.is_empty() || value.contains(['\r','\n','\0']) {return Err("Expected exactly one Git value.".into());}
    Ok(value.to_owned())
}

fn oid(value: &str) -> bool {
    matches!(value.len(),40|64) && value.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn head(root: &Path) -> Result<String> {
    let value=line(root,&["rev-parse","--verify","HEAD^{commit}"])?;
    if !oid(&value) {return Err("Git did not return an exact commit identity.".into());}
    Ok(value)
}

fn digest(value: &[u8]) -> String {format!("{:x}",Sha256::digest(value))}

fn staged(root: &Path, head: &str) -> Result<Vec<u8>> {
    bytes(root,&["diff","--cached","--raw","-z","--no-abbrev","--no-renames","--no-ext-diff","--no-textconv","--ignore-submodules=none",head,"--"],READ_LIMIT)
}

fn no_git_operation(root: &Path) -> Result<()> {
    let directory=PathBuf::from(line(root,&["rev-parse","--absolute-git-dir"])?);
    for marker in ["MERGE_HEAD","CHERRY_PICK_HEAD","REVERT_HEAD","rebase-merge","rebase-apply","sequencer","BISECT_START"] {
        if directory.join(marker).try_exists().map_err(|_|"Git operation state unavailable.")? {
            return Err("workspace_busy: finish the existing Git operation first.".into());
        }
    }
    if !bytes(root,&["ls-files","--unmerged","-z"],READ_LIMIT)?.is_empty() {
        return Err("workspace_busy: resolve the unmerged index first.".into());
    }
    Ok(())
}

pub(super) struct Snapshot {
    branch: String,
    head: String,
    staged: Vec<u8>,
    status: workspace::GitStatus,
}

impl Snapshot {
    pub(super) fn receipt(&self,task: &str,status: &str) -> Value {
        json!({"taskId":task,"status":status,"branch":self.branch,"headSha":self.head,
            "stagedSha256":digest(&self.staged),"hasStagedChanges":!self.staged.is_empty(),
            "dirty":!self.status.files.is_empty(),"changedFiles":self.status.files.len(),
            "evidence":"local_git_snapshot","remoteVerified":false,"ciStatus":"not_checked"})
    }
}

pub(super) fn snapshot(root: &Path,branch: &str) -> Result<Snapshot> {
    let before=head(root)?;
    let status=workspace::git_status(root)?;
    let staged=staged(root,&before)?;
    if !status.is_repo || status.branch!=branch || head(root)?!=before {
        return Err("workspace_changed: the checkout changed during inspection.".into());
    }
    Ok(Snapshot{branch:branch.to_owned(),head:before,staged,status})
}

fn repository_name(value: &str) -> bool {
    let parts=value.split('/').collect::<Vec<_>>();
    parts.len()==2 && value.len()<=200 && parts.iter().all(|part|
        !part.is_empty() && *part!="." && *part!=".." &&
        part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'|b'.')))
}

fn origin_matches(url: &str, repository: &str) -> bool {
    ["https://github.com/","git@github.com:","ssh://git@github.com/"].iter().any(|prefix| {
        url.strip_prefix(*prefix).is_some_and(|tail|tail==repository || tail.strip_suffix(".git")==Some(repository))
    })
}

fn verify_origin(root: &Path, repository: &str) -> Result<()> {
    if !repository_name(repository) {return Err("invalid_arguments: provide a GitHub owner/repository.".into());}
    for args in [&["remote","get-url","--all","origin"][..],&["remote","get-url","--push","--all","origin"][..]] {
        // Single-line read rejects multiple URLs, mismatched fetch/push destinations,
        // embedded credentials, arbitrary hosts, and URL query/fragment tricks.
        if !origin_matches(&line(root,args)?,repository) {
            return Err("permission_denied: origin fetch and push must match the requested GitHub repository.".into());
        }
    }
    Ok(())
}

fn selected_paths(args: &Value, snapshot: &Snapshot) -> Result<Vec<String>> {
    let mut seen=HashSet::new();
    let items=args["paths"].as_array().ok_or("invalid_arguments: select changed files.")?;
    if items.is_empty() || items.len()>64 {return Err("invalid_arguments: select 1-64 files.".into());}
    items.iter().map(|item| {
        let path=item.as_str().ok_or("invalid_arguments: file path required.")?;
        if !seen.insert(path) || !snapshot.status.files.iter().any(|file|file.path==path) {
            return Err("workspace_changed: every selected path must be a distinct changed file.".into());
        }
        Ok(path.to_owned())
    }).collect()
}

pub(super) fn validate(root: &Path, operation: &str,args: &Value,snapshot: &Snapshot) -> Result<()> {
    if args["branch"].as_str()!=Some(snapshot.branch.as_str()) || args["expected_head"].as_str()!=Some(snapshot.head.as_str()) {
        return Err("workspace_changed: expected branch or HEAD does not match.".into());
    }
    no_git_operation(root)?;
    match operation {
        "stage_task_files" => {drop(selected_paths(args,snapshot)?);}
        "commit_task" => {
            if snapshot.staged.is_empty() || args["staged_sha256"].as_str()!=Some(digest(&snapshot.staged).as_str()) {
                return Err("workspace_changed: inspect and explicitly confirm the exact staged digest before committing.".into());
            }
            let message=args["message"].as_str().unwrap_or_default();
            if message.trim().is_empty() || message.len()>16*1024 || message.contains('\0') {
                return Err("invalid_arguments: invalid commit message.".into());
            }
        }
        "push_task" | "create_draft_pr" => {
            if !snapshot.status.files.is_empty() {return Err("workspace_changed: publication requires a clean checkout.".into());}
            verify_origin(root,args["repository"].as_str().unwrap_or_default())?;
            if operation=="create_draft_pr" {
                let base=args["base"].as_str().unwrap_or_default();
                let title=args["title"].as_str().unwrap_or_default();
                if base==snapshot.branch || base.is_empty() || base.starts_with('-') || title.trim().is_empty() ||
                    !base.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'/'|b'-'|b'_'|b'.')) ||
                    base.contains("..") {
                    return Err("invalid_arguments: choose a distinct valid base branch and title.".into());
                }
            }
        }
        _ => return Err("unsupported_tool: unknown delivery operation.".into()),
    }
    Ok(())
}

/// Native Git non-force push of one pinned SHA, never the possibly moving
/// local HEAD. Refuse the origin's default branch and any ambiguous readback.
fn push_to_origin(root: &Path, branch: &str, expected: &str) -> Result<()> {
    let default=String::from_utf8(bytes(root,&["ls-remote","--symref","--","origin","HEAD"],8192)?)
        .map_err(|_|"Git remote HEAD is unreadable.")?;
    let default=default.lines().find_map(|line|line.strip_prefix("ref: refs/heads/").and_then(|s|s.strip_suffix("\tHEAD")))
        .ok_or("Remote default branch is unavailable.")?;
    if default==branch {return Err("permission_denied: the remote default branch is not a delivery target.".into());}
    let reference=format!("refs/heads/{branch}");
    let refspec=format!("{expected}:{reference}");
    workspace::checked(workspace::run_git_bounded(root,
        &["-c","remote.origin.mirror=false","push","--no-force","--no-mirror","--no-follow-tags","--recurse-submodules=no","--porcelain","--","origin",&refspec],
        64*1024,true,Duration::from_secs(60))?)?;
    let remote=String::from_utf8(bytes(root,&["ls-remote","--exit-code","--refs","--","origin",&reference],8192)?)
        .map_err(|_|"Git remote branch is unreadable.")?;
    if remote.trim_end_matches(['\r','\n'])!=format!("{expected}\t{reference}") {
        return Err("Remote branch does not report the exact pushed commit.".into());
    }
    Ok(())
}

fn draft_receipt(response: &Value,repository: &str,base: &str,branch: &str,expected: &str,task: &str) -> Result<Value> {
    let number=response["number"].as_u64().filter(|n|*n>0).ok_or("GitHub did not report a pull request number.")?;
    let url=format!("https://github.com/{repository}/pull/{number}");
    if response["draft"]!=true || response["state"]!="open" ||
        response["head"]["sha"]!=expected || response["head"]["ref"]!=branch ||
        response["head"]["repo"]["full_name"]!=repository ||
        response["base"]["ref"]!=base || response["base"]["repo"]["full_name"]!=repository ||
        response["html_url"]!=url {
        return Err("GitHub did not verify the exact open draft PR target.".into());
    }
    Ok(json!({"taskId":task,"status":"draft_pr_created","repository":repository,"branch":branch,
        "base":base,"headSha":expected,"number":number,"url":url,"draft":true,
        "remoteVerified":true,"ciStatus":"not_checked"}))
}

pub(super) fn execute(root: &Path, operation: &str,args: &Value,before: &Snapshot) -> Result<Value> {
    // Re-read just before native mutation; receipt admission does not freeze an
    // external OS process. A changed checkout is never silently substituted.
    let current=snapshot(root,&before.branch)?;
    if current.head!=before.head || current.staged!=before.staged {return Err("workspace_changed: checkout changed before delivery.".into());}
    validate(root,operation,args,&current)?;
    let task=args["task_id"].as_str().ok_or("task_id required")?;
    match operation {
        "stage_task_files" => {
            workspace::git_stage(root,selected_paths(args,&current)?,true)?;
            let after=snapshot(root,&before.branch)?;
            if after.head!=before.head {return Err("HEAD changed while staging.".into());}
            Ok(after.receipt(task,"staged"))
        }
        "commit_task" => {
            workspace::git_commit(root,args["message"].as_str().unwrap_or_default().to_owned())?;
            let after=snapshot(root,&before.branch)?;
            let parents=line(root,&["rev-list","--parents","-n","1",&after.head])?;
            let committed=bytes(root,&["diff-tree","-r","--raw","-z","--no-abbrev","--no-renames","--no-commit-id","--no-ext-diff","--no-textconv","--ignore-submodules=none",&before.head,&after.head,"--"],READ_LIMIT)?;
            if parents!=format!("{} {}",after.head,before.head) || committed!=before.staged {
                return Err("Commit does not match the confirmed staged content and parent.".into());
            }
            let mut result=after.receipt(task,"local_commit");
            result["parentSha"]=json!(before.head);
            result["committedStagedSha256"]=json!(digest(&committed));
            Ok(result)
        }
        "push_task" => {
            push_to_origin(root,&before.branch,&before.head)?;
            if head(root)?!=before.head {return Err("Local HEAD changed during publication.".into());}
            Ok(json!({"taskId":task,"status":"remote_branch_published","repository":args["repository"],
                "branch":before.branch,"headSha":before.head,"remoteVerified":true,"ciStatus":"not_checked"}))
        }
        "create_draft_pr" => {
            let repository=args["repository"].as_str().unwrap_or_default();
            let base=args["base"].as_str().unwrap_or_default();
            if github::verify_draft_pull_request_target(root,repository,&before.branch,base)?!=before.head {
                return Err("Pushed HEAD changed before draft creation.".into());
            }
            // Native authenticated GitHub CLI, fixed endpoint, explicitly raw
            // text fields (no @file expansion), no implicit push or fork.
            let endpoint=format!("repos/{repository}/pulls");
            let response=github::run_gh(root,&["api","--hostname","github.com","--method","POST",&endpoint,
                "--raw-field",&format!("head={}",before.branch),"--raw-field",&format!("base={base}"),
                "--raw-field",&format!("title={}",args["title"].as_str().unwrap_or_default()),
                "--raw-field",&format!("body={}",args["body"].as_str().unwrap_or_default()),
                "--field","draft=true"],Duration::from_secs(60)).and_then(|capture|github::json(&capture))?;
            draft_receipt(&response,repository,base,&before.branch,&before.head,task)
        }
        _ => Err("unsupported_tool: unknown delivery operation.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Fixture(PathBuf);
    impl Drop for Fixture {fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}

    #[test]
    fn native_commit_and_non_force_push_are_pinned_to_one_worktree() {
        let fixture=Fixture(std::env::temp_dir().join(format!("mcp-delivery-{}",uuid::Uuid::new_v4())));
        let main=fixture.0.join("main");
        let remote=fixture.0.join("remote.git");
        fs::create_dir_all(&main).unwrap();
        let main=main.canonicalize().unwrap();
        let git=|root: &Path,args: &[&str]| {bytes(root,args,8192).unwrap();};
        git(&main,&["init","-b","main"]);
        git(&main,&["config","user.name","MCP fixture"]);
        git(&main,&["config","user.email","mcp@example.invalid"]);
        git(&main,&["config","commit.gpgSign","false"]);
        git(&main,&["commit","--allow-empty","-m","initial"]);
        fs::create_dir_all(&remote).unwrap();
        git(&remote,&["init","--bare","-b","main"]);
        let remote_path=remote.to_str().unwrap();
        git(&main,&["remote","add","origin",remote_path]);
        git(&main,&["push","origin","main"]);
        let worktree=workspace::create_worktree_with(&main,"delivery",Some("main"),false).unwrap();
        let root=&worktree.path;
        let branch=&worktree.branch;
        workspace::verify_task_worktree(&main,root,branch).unwrap();
        assert!(workspace::verify_task_worktree(&main,&main,branch).is_err());
        assert!(workspace::verify_task_worktree(&main,root,"pandacode/other").is_err());
        fs::write(root.join("selected.txt"),"fixture").unwrap();
        fs::write(root.join("unselected.txt"),"keep unstaged").unwrap();
        let initial=snapshot(root,branch).unwrap();
        let stage=json!({"task_id":"task","branch":branch,"expected_head":initial.head,"paths":["selected.txt"]});
        let rejected=json!({"task_id":"task","branch":branch,"expected_head":initial.head,"paths":["../outside"]});
        assert!(validate(root,"stage_task_files",&rejected,&initial).is_err());
        let staged_receipt=execute(root,"stage_task_files",&stage,&initial).unwrap();
        let before=snapshot(root,branch).unwrap();
        let mut commit=json!({"task_id":"task","branch":branch,"expected_head":before.head,
            "staged_sha256":"0".repeat(64),"message":"fixture commit"});
        assert!(validate(root,"commit_task",&commit,&before).is_err());
        commit["staged_sha256"]=staged_receipt["stagedSha256"].clone();
        let result=execute(root,"commit_task",&commit,&before).unwrap();
        let next=result["headSha"].as_str().unwrap();
        assert_ne!(next,initial.head);
        assert_eq!(result["status"],"local_commit");
        assert_eq!(result["remoteVerified"],false);
        assert!(root.join("unselected.txt").exists());
        assert_eq!(snapshot(root,branch).unwrap().status.files.len(),1);
        fs::remove_file(root.join("unselected.txt")).unwrap();
        assert!(verify_origin(root,"owner/repo").is_err());
        push_to_origin(root,branch,next).unwrap();
        assert!(push_to_origin(root,branch,&initial.head).is_err());
        assert!(push_to_origin(root,"main",next).is_err());
        assert_eq!(line(&remote,&["rev-parse",&format!("refs/heads/{branch}")]).unwrap(),next);
    }

    #[test]
    fn draft_response_must_prove_identity_and_draft_state() {
        let head="a".repeat(40);
        let mut response=json!({"number":7,"html_url":"https://github.com/owner/repo/pull/7","draft":true,"state":"open",
            "head":{"sha":head,"ref":"pandacode/a","repo":{"full_name":"owner/repo"}},
            "base":{"ref":"main","repo":{"full_name":"owner/repo"}}});
        assert!(draft_receipt(&response,"owner/repo","main","pandacode/a",&head,"task").is_ok());
        response["draft"]=json!(false);
        assert!(draft_receipt(&response,"owner/repo","main","pandacode/a",&head,"task").is_err());
        assert!(origin_matches("git@github.com:owner/repo.git","owner/repo"));
        assert!(!origin_matches("https://github.com/owner/other.git","owner/repo"));
        assert!(!origin_matches("https://user:secret@github.com/owner/repo.git","owner/repo"));
        assert!(!repository_name("owner/../repo"));
    }
}
