//! Private, replaceable per-task metadata. Only the two signals cross IPC.
use crate::{
    checkout::{self, StoredCheckout},
    run_requests::{lock_agents, RegistryGuard},
    storage::Store,
    workspace, Agents, Result,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const UNAVAILABLE: &str = "Checkout comparison unavailable";
const BUDGET: Duration = Duration::from_secs(3);

#[derive(serde::Serialize, Debug, PartialEq)]
pub(crate) struct Delta {
    commit: bool,
    tracked: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Snapshot {
    incarnation: String,
    head: String,
    tracked: String,
}

fn incarnation(root: &Path) -> Result<String> {
    let dir = checkout::open_checkout_dir(root).map_err(|_| UNAVAILABLE)?;
    checkout::require_local_mount_in(&dir).map_err(|_| UNAVAILABLE)?;
    dir.git_incarnation().ok_or_else(|| UNAVAILABLE.into())
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = workspace::git_inspect(
        root,
        args,
        64 * 1024,
        BUDGET,
        workspace::Trust::phone(false),
    )
    .map_err(|_| UNAVAILABLE)?;
    if !out.status.success()
        || out.stdout.truncated
        || out.stderr.truncated
        || !out.stderr.bytes.is_empty()
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(out.stdout.bytes)
}

fn valid_oid(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn snapshot(root: &Path, expected: &str, previous: Option<&str>) -> Result<Snapshot> {
    workspace::with_verified_git(root, || {
        if incarnation(root)? != expected {
            return Err(UNAVAILABLE.into());
        }
        if let Some(id) = previous {
            if !valid_oid(id)
                || git(root, &["--no-replace-objects", "cat-file", "-t", id])? != b"commit\n"
            {
                return Err(UNAVAILABLE.into());
            }
        }
        let started = Instant::now();
        let mut remaining = 4 * 1024 * 1024u64;
        let data = git(
            root,
            &[
                "status",
                "--porcelain=v2",
                "--branch",
                "--no-ahead-behind",
                "-z",
                "-uno",
                "--no-renames",
                "--ignore-submodules=all",
            ],
        )?;
        let mut head = None;
        let mut digest = Sha256::new();
        for record in data.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            if let Some(oid) = record.strip_prefix(b"# branch.oid ") {
                head = std::str::from_utf8(oid).ok().filter(|s| valid_oid(s));
            } else if !record.starts_with(b"# ") {
                // Porcelain v2 type 1 has mW in field 6. Deletions have no
                // worktree bytes. Reject conflicts, links and other special modes.
                use std::io::Read;
                let fields: Vec<_> = record.splitn(9, |b| *b == b' ').collect();
                if fields.len() != 9 || fields[0] != b"1" || started.elapsed() >= BUDGET {
                    return Err(UNAVAILABLE.into());
                }
                digest.update(record);
                digest.update([0]);
                match fields[5] {
                    b"000000" => continue,
                    b"100644" | b"100755" => (),
                    _ => return Err(UNAVAILABLE.into()),
                }
                let path = Path::new(std::str::from_utf8(fields[8]).map_err(|_| UNAVAILABLE)?);
                if !path
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                {
                    return Err(UNAVAILABLE.into());
                }
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or(UNAVAILABLE)?;
                let parent = root.join(path.parent().ok_or(UNAVAILABLE)?);
                let (file, len) = checkout::with_local_only(|| {
                    checkout::open_checkout_dir(&parent)
                        .ok()?
                        .open_tracked_file(name, remaining)
                })
                .ok_or(UNAVAILABLE)?;
                let mut bytes = Vec::new();
                file.take(len + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| UNAVAILABLE)?;
                if bytes.len() as u64 != len {
                    return Err(UNAVAILABLE.into());
                }
                remaining -= len;
                digest.update(len.to_le_bytes());
                digest.update(bytes);
            }
        }
        if started.elapsed() >= BUDGET || incarnation(root)? != expected {
            return Err(UNAVAILABLE.into());
        }
        Ok(Snapshot {
            incarnation: expected.into(),
            head: head.ok_or(UNAVAILABLE)?.into(),
            tracked: format!("{:x}", digest.finalize()),
        })
    })
}

pub(crate) struct Binding {
    project: String,
    task: String,
    checkout: StoredCheckout,
    file: PathBuf,
}

pub(crate) struct Settlement<'a> {
    pub(crate) task: &'a str,
    pub(crate) token: &'a str,
    pub(crate) run_id: &'a str,
    pub(crate) successful: bool,
    pub(crate) was_stopped: bool,
    pub(crate) limited: bool,
    pub(crate) is_bot: bool,
}

// Keep the entry reserved while Git runs. Only the settling thread can publish,
// including the unavailable marker on timeout. A late worker loses its receiver.
fn settle_reserved<'a>(
    agents: &'a Agents,
    registry: RegistryGuard<'a>,
    task: &str,
    run_id: &str,
    capture: impl FnOnce() -> Option<Snapshot> + Send + 'static,
    publish: impl FnOnce(Option<Snapshot>),
) -> Option<RegistryGuard<'a>> {
    drop(registry);
    let (tx, rx) = std::sync::mpsc::channel();
    let value = std::thread::Builder::new()
        .spawn(move || {
            let _ = tx.send(capture());
        })
        .ok()
        .and_then(|_| rx.recv_timeout(BUDGET).ok())
        .flatten();
    let registry = lock_agents(agents).ok()?;
    if registry.get(task)?.run_id != run_id {
        return None;
    }
    publish(value);
    Some(registry)
}

impl Binding {
    fn load(store: &Mutex<Store>, project: &str, task: &str) -> Result<Self> {
        let db = store.lock().map_err(|_| UNAVAILABLE)?;
        let checkout = StoredCheckout::from_store(&db, project, Some(task))?;
        let key = Sha256::digest(format!("{project}\0{task}").as_bytes());
        let file = db.path.with_file_name(format!("checkout-{key:x}.json"));
        Ok(Self {
            project: project.into(),
            task: task.into(),
            checkout,
            file,
        })
    }

    pub(crate) fn start(
        store: &Mutex<Store>,
        project: &str,
        task: &str,
        cwd: &Path,
    ) -> Option<(Self, String)> {
        let binding = Self::load(store, project, task).ok()?;
        let token = binding.checkout.with_resolved(incarnation).ok()?;
        (incarnation(cwd).ok()? == token).then_some((binding, token))
    }

    fn current(&self, store: &Mutex<Store>, task: &str, token: &str) -> bool {
        if self.task != task {
            return false;
        }
        let Ok(db) = store.lock() else { return false };
        let matches = StoredCheckout::from_store(&db, &self.project, Some(task))
            .is_ok_and(|checkout| checkout == self.checkout)
            && matches!(crate::bots::owner_of(&db, task), Ok(None));
        drop(db);
        matches
            && self
                .checkout
                .with_resolved(incarnation)
                .is_ok_and(|id| id == token)
    }

    pub(crate) fn settle<'a>(
        &self,
        store: &Mutex<Store>,
        settlement: Settlement<'_>,
        agents: &'a Agents,
        registry: RegistryGuard<'a>,
    ) -> Option<RegistryGuard<'a>> {
        let Settlement {
            task,
            token,
            run_id,
            successful,
            was_stopped,
            limited,
            is_bot,
        } = settlement;
        let current_run = registry.get(task)?.run_id == run_id;
        if successful && !was_stopped && !limited && !is_bot && current_run {
            return crate::blocking_snapshot(|| {
                if !self.current(store, task, token) {
                    return Some(registry);
                }
                let checkout = self.checkout.clone();
                let expected = token.to_owned();
                settle_reserved(
                    agents,
                    registry,
                    task,
                    run_id,
                    move || {
                        crate::disclaim::launching_as(true, || {
                            checkout
                                .with_resolved(|root| snapshot(root, &expected, None))
                                .ok()
                        })
                    },
                    |value| {
                        if self.current(store, task, token) {
                            self.publish(value);
                        }
                    },
                )
            });
        }
        current_run.then_some(registry)
    }

    fn publish(&self, value: Option<Snapshot>) {
        // Unavailable coverage supersedes the old baseline with null.
        if let (Some(dir), Ok(bytes)) = (self.file.parent(), serde_json::to_vec(&value)) {
            if crate::secret_store::write_atomic(dir, &self.file, "checkout", &bytes).is_err() {
                eprintln!("Could not save checkout comparison metadata.");
            }
        }
    }

    fn compare(&self) -> Result<Option<Delta>> {
        use std::io::Read;
        let mut bytes = Vec::new();
        let file = match fs::File::open(&self.file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            result => result.map_err(|_| UNAVAILABLE)?,
        };
        file.take(1024)
            .read_to_end(&mut bytes)
            .map_err(|_| UNAVAILABLE)?;
        let old: Snapshot = serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)?;
        let new = self
            .checkout
            .with_resolved(|root| snapshot(root, &old.incarnation, Some(&old.head)))?;
        let delta = Delta {
            commit: old.head != new.head,
            tracked: old.tracked != new.tracked,
        };
        Ok((delta.commit || delta.tracked).then_some(delta))
    }
}

async fn bounded<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::time::timeout(BUDGET, crate::blocking_as(true, work))
        .await
        .map_err(|_| UNAVAILABLE)?
        .map_err(|_| UNAVAILABLE.into())
}

pub(crate) async fn compare(
    store: Arc<Mutex<Store>>,
    project: String,
    task: String,
) -> Result<Option<Delta>> {
    bounded(move || Binding::load(&store, &project, &task)?.compare()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent() -> crate::RunningAgent {
        let (input, _) = tokio::sync::mpsc::unbounded_channel();
        crate::RunningAgent::new(input, Arc::default())
    }

    #[test]
    fn capture_allows_other_admissions_and_cannot_settle_a_replacement() {
        let agents = Agents::default();
        let mut registry = lock_agents(&agents).unwrap();
        registry.insert("task".into(), agent());
        let original = registry["task"].run_id.clone();
        let expected = original.clone();
        let other = agents.clone();
        let mut published = false;
        let result = settle_reserved(
            &agents,
            registry,
            "task",
            &original,
            move || {
                let mut entries = lock_agents(&other).unwrap();
                assert_eq!(entries["task"].run_id, expected);
                entries.insert("unrelated".into(), agent());
                entries.insert("task".into(), agent());
                None
            },
            |_| published = true,
        );
        assert!(result.is_none());
        drop(result);
        assert!(!published);
        let entries = lock_agents(&agents).unwrap();
        assert!(entries.contains_key("unrelated"));
        assert_ne!(entries["task"].run_id, original);
    }

    #[test]
    fn timed_out_capture_cannot_publish_a_late_snapshot() {
        let agents = Agents::default();
        let mut registry = lock_agents(&agents).unwrap();
        registry.insert("task".into(), agent());
        let run_id = registry["task"].run_id.clone();
        let (release, waiting) = std::sync::mpsc::channel();
        let (finished, completion) = std::sync::mpsc::channel();
        let mut published = Vec::new();
        let result = settle_reserved(
            &agents,
            registry,
            "task",
            &run_id,
            move || {
                waiting.recv().unwrap();
                finished.send(()).unwrap();
                Some(Snapshot {
                    incarnation: "late".into(),
                    head: "old".into(),
                    tracked: "old".into(),
                })
            },
            |value| published.push(value.is_none()),
        );
        assert!(result.is_some());
        drop(result);
        assert_eq!(published, [true]);
        release.send(()).unwrap();
        completion.recv_timeout(BUDGET).unwrap();
        assert_eq!(published, [true]);
    }

    fn git_ok(root: &Path, args: &[&str]) {
        let out = workspace::run_git_bounded(root, args, 4096, false, BUDGET).unwrap();
        assert!(out.status.success(), "{args:?}");
    }

    #[test]
    fn task_baselines_are_local_read_only_and_bound_to_one_incarnation() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let root = dir.join("main");
        let other = dir.join("linked");
        fs::create_dir_all(&root).unwrap();
        git_ok(&root, &["init"]);
        let file = root.join("tracked file");
        fs::write(&file, "base").unwrap();
        git_ok(&root, &["add", "."]);
        let commit = |title| {
            git_ok(
                &root,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "--no-gpg-sign",
                    "-m",
                    title,
                ],
            )
        };
        commit("A");
        git_ok(
            &root,
            &["worktree", "add", "-b", "linked", other.to_str().unwrap()],
        );
        let db = Store::open(&dir.join("tasks.db")).unwrap();
        let project = db.add_project(&root).unwrap();
        let task = db
            .create_session(&project.id, "claude", "sonnet", "auto")
            .unwrap();
        let sibling = db
            .create_worktree_session_on(&task, &other, Some("linked"))
            .unwrap();
        let store = Mutex::new(db);
        let load = |id: &str| Binding::load(&store, &project.id, id).unwrap();
        let start = |id: &str, path: &Path| Binding::start(&store, &project.id, id, path).unwrap();
        let main = load(&task.id);
        assert_eq!(main.compare().unwrap(), None);
        fs::write(&file, "dirty").unwrap();
        let (first, token) = start(&task.id, &root);
        let agents = Agents::default();
        let settle = |binding: &Binding,
                      id: &str,
                      token: &str,
                      success,
                      stopped,
                      limited,
                      bot,
                      current: bool| {
            let mut registry = lock_agents(&agents).unwrap();
            registry.insert(id.into(), agent());
            let run_id = if current {
                registry[id].run_id.clone()
            } else {
                String::new()
            };
            let result = binding.settle(
                &store,
                Settlement {
                    task: id,
                    token,
                    run_id: &run_id,
                    successful: success,
                    was_stopped: stopped,
                    limited,
                    is_bot: bot,
                },
                &agents,
                registry,
            );
            assert_eq!(result.is_some(), current);
        };
        for (success, stopped, limited, bot, current) in [
            (false, false, false, false, true),
            (true, true, false, false, true),
            (true, false, true, false, true),
            (true, false, false, true, true),
            (true, false, false, false, false),
        ] {
            settle(
                &first, &task.id, &token, success, stopped, limited, bot, current,
            );
            assert!(!main.file.exists());
        }
        settle(&first, &sibling.id, &token, true, false, false, false, true);
        settle(&first, &task.id, "wrong", true, false, false, false, true);
        assert!(!main.file.exists());
        let before = fs::read(root.join(".git/index")).unwrap();
        settle(&first, &task.id, &token, true, false, false, false, true);
        assert!(main.file.exists());
        assert_eq!(fs::read(root.join(".git/index")).unwrap(), before);
        let (second, token) = start(&sibling.id, &other);
        settle(
            &second,
            &sibling.id,
            &token,
            true,
            false,
            false,
            false,
            true,
        );
        assert_eq!(main.compare().unwrap(), None);
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        fs::write(&file, "other").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), modified);
        assert_eq!(
            main.compare().unwrap(),
            Some(Delta {
                commit: false,
                tracked: true
            })
        );
        fs::write(&file, "dirty").unwrap();
        assert_eq!(main.compare().unwrap(), None);
        fs::write(root.join("new"), "new").unwrap();
        git_ok(&root, &["add", "new"]);
        commit("B");
        assert_eq!(
            main.compare().unwrap(),
            Some(Delta {
                commit: true,
                tracked: false
            })
        );
        fs::write(&file, "dirty again").unwrap();
        let baseline = fs::read(&main.file).unwrap();
        let index = fs::read(root.join(".git/index")).unwrap();
        for _ in 0..2 {
            assert_eq!(
                main.compare().unwrap(),
                Some(Delta {
                    commit: true,
                    tracked: true
                })
            );
            assert_eq!(load(&sibling.id).compare().unwrap(), None);
        }
        assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
        let (next, token) = start(&task.id, &root);
        settle(&next, &task.id, &token, true, false, false, false, true);
        assert_eq!(main.compare().unwrap(), None);
        let mut missing: Snapshot = serde_json::from_slice(&baseline).unwrap();
        missing.head = "0".repeat(40);
        fs::write(&main.file, serde_json::to_vec(&missing).unwrap()).unwrap();
        assert!(main.compare().is_err());
        fs::write(&main.file, baseline).unwrap();
        fs::rename(&other, dir.join("old")).unwrap();
        assert!(load(&sibling.id).compare().is_err());
        git_ok(
            &root,
            &[
                "worktree",
                "add",
                "-f",
                "-b",
                "replacement",
                other.to_str().unwrap(),
            ],
        );
        assert!(load(&sibling.id).compare().is_err());
        fs::rename(&root, dir.join("original")).unwrap();
        assert!(main.compare().is_err());
        fs::create_dir(&root).unwrap();
        git_ok(&root, &["init"]);
        assert!(main.compare().is_err());
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn timeout_is_unavailable() {
        let (tx, rx) = std::sync::mpsc::channel();
        let check = tokio::spawn(bounded(move || rx.recv().map_err(|_| "closed".into())));
        tokio::task::yield_now().await;
        tokio::time::advance(BUDGET + Duration::from_secs(1)).await;
        let result = check.await.unwrap();
        let _ = tx.send(());
        assert_eq!(result.unwrap_err(), UNAVAILABLE);
    }
}
