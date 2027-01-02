//! Reconciled read-only files.grep endpoint for the active typed host dispatcher.
//! Keep workspace resolution, file reads and the device grant independent of wire-supplied authority.
use crate::{AppState, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::Manager;

const MAX_GREP_FILES: usize = 100;
const MAX_GREP_LINES: usize = 500;
const MAX_QUERY: usize = 512;

#[derive(Debug, PartialEq)]
enum Target {
    Project(String),
    Task(String),
}

#[derive(Debug, PartialEq)]
pub(crate) struct Grep {
    target: Target,
    query: String,
    match_case: bool,
    whole_word: bool,
    regex: bool,
}

fn flag(params: &Value, key: &str) -> Result<bool> {
    match params.get(key).filter(|v| !v.is_null()) {
        None => Ok(false),
        Some(value) => value.as_bool().ok_or_else(|| format!("Invalid {key}.")),
    }
}

impl Grep {
    pub(super) fn parse(params: &Value) -> Result<Self> {
        let target = if params.get("sessionId").is_some_and(|v| !v.is_null()) {
            Target::Task(super::host::id_param(params, "sessionId")?)
        } else if params.get("projectId").is_some_and(|v| !v.is_null()) {
            Target::Project(super::host::id_param(params, "projectId")?)
        } else {
            return Err("Choose a project or a task.".into());
        };
        let query = params.get("query").and_then(Value::as_str).unwrap_or_default();
        if query.trim().is_empty() || query.len() > MAX_QUERY || query.contains('\0') {
            return Err("Search for 1 to 512 characters.".into());
        }
        Ok(Self {
            target,
            query: query.to_owned(),
            match_case: flag(params, "matchCase")?,
            whole_word: flag(params, "wholeWord")?,
            regex: flag(params, "regex")?,
        })
    }

    #[allow(dead_code, reason = "Legacy regression fixture; production dispatch uses remote::methods::files")]
    pub(super) async fn run(self, app: &tauri::AppHandle, from: &str) -> Result<Value> {
        let grant = super::grants::scope_revision(app, from);
        let full = match grant.0 {
            Some("full") => true,
            Some("view" | "control") => false,
            _ => return Err("This device is not approved.".into()),
        };
        let store = app.state::<AppState>().store.clone();
        let reply = crate::blocking(move || {
            let root = {
                let store = store.lock().map_err(|e| e.to_string())?;
                resolve_root(&store, &self.target)?
            };
            checked_grep(&root, &self, full)
        }).await?;
        // A downgrade, revocation or replacement while the search ran must not return an
        // answer produced under its former grant (including a batched read).
        if super::grants::scope_revision(app, from) != grant {
            return Err("This device's access changed. Try again.".into());
        }
        Ok(reply)
    }
}

fn resolve_root(store: &crate::storage::Store, target: &Target) -> Result<PathBuf> {
    match target {
        Target::Task(session_id) => {
            let task = super::host::workspace_session_from(store, session_id)?;
            store.workspace_root(&task.project_id, Some(session_id))
        }
        Target::Project(project_id) => {
            if crate::bots::project_ids(store)?.contains(project_id) {
                return Err("That project belongs to a bot.".into());
            }
            store.workspace_root(project_id, None)
        }
    }
}

fn checked_grep(root: &Path, request: &Grep, full: bool) -> Result<Value> {
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    super::workspace_image::allow_root(&root, full)?;
    let result = super::methods::files::with_file_root_protection(full, || {
        crate::workspace::search_text_for_phone(
            &root, &request.query, request.match_case, request.whole_word, request.regex,
            |rel| super::methods::files::grep_path_allowed(rel, full),
        )
    })?;
    let result = serde_json::to_value(result).map_err(|e| e.to_string())?;
    Ok(bound_grep(result, MAX_GREP_FILES, MAX_GREP_LINES))
}

fn bound_grep(result: Value, max_files: usize, max_lines: usize) -> Value {
    let mut truncated = result["truncated"].as_bool().unwrap_or(false);
    let mut lines = 0;
    let mut files = Vec::new();
    for file in result["files"].as_array().map(Vec::as_slice).unwrap_or_default() {
        if files.len() >= max_files || lines >= max_lines {
            truncated = true;
            break;
        }
        let matches = file["matches"].as_array().map(Vec::as_slice).unwrap_or_default();
        let keep = matches.len().min(max_lines - lines);
        truncated |= keep < matches.len();
        lines += keep;
        files.push(json!({"path": file["path"], "matches": &matches[..keep]}));
    }
    while json!({"files": files}).to_string().len() > super::host::PAGE_BUDGET - 1024 && !files.is_empty() {
        files.pop();
        truncated = true;
    }
    json!({"files": files, "truncated": truncated})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_search_checks_scope_git_and_hard_links_before_reading() {
        let fixture = std::env::temp_dir().join(format!("pandacode-remote-grep-{}", uuid::Uuid::new_v4()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
        }
        let _cleanup = Cleanup(fixture.clone());
        let root = fixture.join("project");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("plain.txt"), "needle ordinary").unwrap();
        std::fs::write(root.join(".env"), "needle credential").unwrap();
        std::fs::write(root.join(".git/config"), "needle git metadata").unwrap();
        std::fs::write(fixture.join("outside.txt"), "needle outside").unwrap();
        std::fs::hard_link(fixture.join("outside.txt"), root.join("alias.txt")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(fixture.join("outside.txt"), root.join("symlink.txt")).unwrap();
        let request = Grep::parse(&json!({"projectId":"p1","query":"needle"})).unwrap();
        for full in [false, true] {
            let reply = checked_grep(&root, &request, full).unwrap();
            let paths: Vec<_> = reply["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
            assert!(paths.contains(&"plain.txt"), "{paths:?}");
            assert_eq!(paths.contains(&".env"), full, "{paths:?}");
            assert!(!paths.iter().any(|p| p.starts_with(".git") || *p == "alias.txt" || *p == "symlink.txt"), "{paths:?}");
        }
    }

    #[test]
    fn a_grep_reply_respects_file_line_and_wire_budgets() {
        let result = json!({"files":[{"path":"a","matches":[{"line":1},{"line":2}]},{"path":"b","matches":[{"line":1}]}],"truncated":false});
        let reply = bound_grep(result, 1, 1);
        assert_eq!(reply["files"].as_array().unwrap().len(), 1);
        assert_eq!(reply["files"][0]["matches"].as_array().unwrap().len(), 1);
        assert_eq!(reply["truncated"], true);
        let large = json!({"files":[{"path":"a","matches":[{"text":"x".repeat(super::super::host::PAGE_BUDGET)}]}],"truncated":false});
        assert_eq!(bound_grep(large, 100, 500)["files"], json!([]));
    }

    #[test]
    fn a_task_target_takes_precedence_and_invalid_flags_are_refused() {
        let request = Grep::parse(&json!({"projectId":"p1","sessionId":"s1","query":"needle","regex":true})).unwrap();
        assert_eq!(request.target, Target::Task("s1".into()));
        assert!(request.regex);
        assert!(Grep::parse(&json!({"projectId":"p1","query":"needle","wholeWord":1})).is_err());
    }
}
