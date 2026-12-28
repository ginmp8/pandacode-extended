//! Read-only declarations. No relationship to the executable turn planner.
use crate::checkout::{open_checkout_dir, CheckoutDir};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
};

mod provenance;
#[cfg(test)]
mod tests;

const PATH: &str = ".pandacode/checks.json";
const LIMIT: u64 = 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    enabled: bool,
    gates: Vec<Gate>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Gate {
    id: String,
    runner: String,
    cwd: String,
    timeout_seconds: u16,
}

fn parse(root: &Path, bytes: &[u8]) -> Result<Vec<Gate>, &'static str> {
    const INVALID: &str = "Expected a version 1 checks manifest.";
    // Derived struct deserializers also accept positional arrays. Require JSON objects
    // and deserialize the original bytes so duplicate fields are still rejected.
    let value: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if !value["gates"]
        .as_array()
        .is_some_and(|g| g.iter().all(Value::is_object))
    {
        return Err(INVALID);
    }
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if manifest.version != 1
        || manifest.gates.len() > 16
        || (manifest.enabled && manifest.gates.is_empty())
    {
        return Err(INVALID);
    }
    let mut ids = HashSet::new();
    for gate in &manifest.gates {
        if !(1..=48).contains(&gate.id.len())
            || !gate
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            || !ids.insert(&gate.id)
        {
            return Err("Invalid or duplicate gate ID.");
        }
        if !matches!(gate.runner.as_str(), "npm-test" | "dotnet-test")
            || !(1..=600).contains(&gate.timeout_seconds)
        {
            return Err("Unsupported runner or timeout.");
        }
        let cwd = &gate.cwd;
        if cwd != "." {
            if cwd.len() > 240
                || cwd.split('/').any(|part| {
                    part.is_empty()
                        || part == "."
                        || part.ends_with('.')
                        || !part
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                })
            {
                return Err("Invalid relative working directory.");
            }
            let path = root.join(cwd);
            let dir =
                open_checkout_dir(&path).map_err(|_| "Working directory missing or linked.")?;
            if dir.canonical_path() != path || !dir.canonical_path().starts_with(root) {
                return Err("Working directory outside checkout.");
            }
        }
    }
    Ok(if manifest.enabled {
        manifest.gates
    } else {
        vec![]
    })
}

fn manifest(root: &Path) -> Result<Option<Vec<u8>>, &'static str> {
    const INVALID: &str =
        "Expected a regular checks.json of at most 16 KiB in an unlinked directory.";
    let Some(dir) = crate::checkout::open_checkout_dir_if_present(&root.join(".pandacode"))
        .map_err(|_| INVALID)?
    else {
        return Ok(None);
    };
    match root.join(PATH).symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() => (),
        _ => return Err(INVALID),
    }
    let mut file = dir.open_git_file("checks.json").ok_or(INVALID)?;
    let len = crate::checkout::checked_git_file_len(&file, LIMIT).ok_or(INVALID)?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() as u64 != len || crate::checkout::checked_git_file_len(&file, LIMIT) != Some(len)
    {
        return Err(INVALID);
    }
    Ok(Some(bytes))
}

fn preview(dir: &CheckoutDir) -> Value {
    let root = dir.canonical_path();
    let input = manifest(root);
    let bytes = input.as_ref().ok().and_then(|v| v.as_deref());
    let (head, status) = provenance::observe(dir, bytes);
    let mut result = json!({"path": PATH, "head": head, "status": status, "gates": [],
        "digest": bytes.map(|b| format!("{:x}", Sha256::digest(b)))});
    match input.and_then(|b| b.map(|b| parse(root, &b)).transpose()) {
        Ok(Some(gates)) => result["gates"] = json!(gates),
        Ok(None) => (),
        Err(error) => result["error"] = json!(error),
    }
    result
}

fn binding(
    store: &crate::storage::Store,
    project: &str,
    session: &str,
    worktree: Option<&str>,
    checkout: &str,
) -> Result<(PathBuf, Option<PathBuf>), String> {
    let paths = store.workspace_paths(project, Some(session))?;
    if paths.1.as_deref().map(Path::as_os_str) != worktree.map(std::ffi::OsStr::new)
        || paths.1.as_ref().unwrap_or(&paths.0).as_os_str() != std::ffi::OsStr::new(checkout)
    {
        return Err("Checkout changed.".into());
    }
    Ok(paths)
}

#[tauri::command]
pub(crate) async fn preview_checks(
    state: tauri::State<'_, crate::AppState>,
    project_id: String,
    session_id: String,
    worktree_path: Option<String>,
    checkout: String,
) -> Result<Value, String> {
    let current = || {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        binding(
            &store,
            &project_id,
            &session_id,
            worktree_path.as_deref(),
            &checkout,
        )
    };
    let paths = current()?;
    let (project, worktree) = paths.clone();
    let result = crate::blocking(move || discover(project, worktree)).await?;
    if current()? != paths {
        return Err("Checkout changed.".into());
    }
    Ok(result)
}

fn discover(project: PathBuf, worktree: Option<PathBuf>) -> Result<Value, String> {
    let root = crate::storage::resolve_workspace_root(project.clone(), worktree.clone())?;
    let dir = open_checkout_dir(worktree.as_ref().unwrap_or(&project))?;
    if dir.canonical_path() != root {
        return Err("Checkout unavailable.".into());
    }
    let registration = worktree
        .map(|_| {
            dir.registered_worktree_of(&project)
                .ok_or("Worktree unavailable.")
        })
        .transpose()?;
    let result = preview(&dir);
    if let Some(git) = registration {
        git.verify_binding(&dir, &root)?;
    } else if !dir
        .identity()
        .same_directory(&open_checkout_dir(&root)?.identity())
    {
        return Err("Checkout changed.".into());
    }
    Ok(result)
}
