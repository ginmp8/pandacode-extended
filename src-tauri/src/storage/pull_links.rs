//! The decision and write share the caller's Store lock and a SQLite writer transaction.
use super::{resolve_workspace_root, Result, Session, Store, TaskLink};
use crate::github_pull::Checkout;
use crate::workspace::Trust;
use std::path::PathBuf;

impl Session {
    pub(crate) fn can_detect_pull(&self) -> bool {
        self.pull_request.as_ref().is_none_or(|link| {
            (matches!(link.origin.as_deref(), Some("created" | "auto")) && matches!(link.state.as_str(), "merged" | "closed"))
                || (matches!(link.state.as_str(), "open" | "draft")
                    && link.origin.as_deref() == Some("auto")
                    && link.head_repository.is_some()
                    && link.head_branch.is_some())
        })
    }
}

impl Store {
    // Future databases are never repaired here. If they lack our additive columns,
    // retain the pre-73 read projection with no evidence for automatic replacement.
    pub(crate) fn prepare_link_read(&self, sql: &str) -> rusqlite::Result<rusqlite::CachedStatement<'_>> {
        self.db.prepare_cached(sql).or_else(|error| {
            let version: i64 = self.db.pragma_query_value(None, "user_version", |row| row.get(0))?;
            if version <= super::SCHEMA_VERSION {
                return Err(error);
            }
            let legacy = sql
                .replace("l.origin,l.head_repository,l.head_branch", "NULL,NULL,NULL")
                .replace("origin,head_repository,head_branch", "NULL,NULL,NULL");
            self.db.prepare_cached(&legacy)
        })
    }
}

#[derive(PartialEq)]
pub(crate) struct PullSnapshot {
    sid: String,
    project: String,
    worktree_branch: Option<String>,
    paths: (PathBuf, Option<PathBuf>),
    pub root: PathBuf,
    pub original: Option<TaskLink>,
}

impl PullSnapshot {
    pub fn capture(store: &Store, task: &Session) -> Result<Self> {
        let paths = store.workspace_paths(&task.project_id, Some(&task.id))?;
        Ok(Self {
            sid: task.id.clone(),
            project: task.project_id.clone(),
            root: resolve_workspace_root(paths.0.clone(), paths.1.clone())?,
            worktree_branch: task.worktree_branch.clone(),
            paths,
            original: task.pull_request.clone(),
        })
    }

    pub fn save(&self, store: &Store, checkout: &Checkout, candidate: &TaskLink, trust: Trust) -> Result<Option<Session>> {
        self.save_with(store, checkout, candidate, || Checkout::read(&self.root, trust).as_ref() == Some(checkout))
    }

    fn save_with(&self, store: &Store, checkout: &Checkout, candidate: &TaskLink, still_current: impl FnOnce() -> bool) -> Result<Option<Session>> {
        if !checkout.accepts(candidate)
            || !checkout.may_replace(self.original.as_ref())
            || self.original.as_ref().is_some_and(|old| old.url == candidate.url)
        {
            return Ok(None);
        }
        let tx = rusqlite::Transaction::new_unchecked(&store.db, rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let task = store.session(&self.sid)?;
        if task.project_id != self.project
            || task.worktree_branch != self.worktree_branch
            || task.pull_request != self.original
            || store.workspace_paths(&self.project, Some(&self.sid))? != self.paths
            || store.workspace_root(&self.project, Some(&self.sid))? != self.root
        {
            return Ok(None);
        }
        // Both the Store mutex and BEGIN IMMEDIATE may have waited since the first sample.
        if !still_current() {
            return Ok(None);
        }
        let updated = store.write_link(&self.sid, "pull", Some(candidate), Some("auto"), true)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Some(updated))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{id, tests_sessions::empty_session, SCHEMA_VERSION};

    impl PullSnapshot {
        fn save_fixture(&self, store: &Store, checkout: &Checkout, candidate: &TaskLink) -> Result<Option<Session>> {
            self.save_with(store, checkout, candidate, || {
                assert!(!store.db.is_autocommit());
                true
            })
        }
    }

    fn checkout(branch: &str) -> Checkout {
        Checkout { branch: branch.into(), push: "fork/repo".into(), bases: vec!["base/repo".into()] }
    }

    fn candidate(number: i64, branch: &str) -> TaskLink {
        TaskLink {
            kind: "pull".into(),
            number,
            url: format!("https://github.com/base/repo/pull/{number}"),
            title: "Change".into(),
            state: "open".into(),
            checked_at: 0,
            origin: None,
            head_repository: Some("Fork/Repo".into()),
            head_branch: Some(branch.into()),
        }
    }

    fn snapshot(store: &Store, sid: &str) -> PullSnapshot {
        PullSnapshot::capture(store, &store.session(sid).unwrap()).unwrap()
    }

    #[test]
    fn metadata_refresh_keeps_manual_evidence_and_failed_reselection_rolls_back() {
        let (store, task) = empty_session();
        let sid = &task.id;
        let pin = store.save_lookup_pull(sid, &candidate(1, "old")).unwrap().pull_request.unwrap();
        store.update_link_states(&task.project_id, &[("pull".into(), 1, "closed".into(), "Updated".into())]).unwrap();
        let refreshed = snapshot(&store, sid);
        let link = refreshed.original.as_ref().unwrap();
        assert_eq!(link.state, "closed");
        assert_eq!(link.origin, pin.origin);
        assert_eq!(link.head_repository, pin.head_repository);
        assert_eq!(link.head_branch, pin.head_branch);
        let next = candidate(2, "new");
        assert!(refreshed.save_fixture(&store, &checkout("new"), &next).unwrap().is_none());
        store.db.execute_batch("CREATE TRIGGER reject_origin BEFORE UPDATE OF origin ON task_links
            WHEN NEW.origin IS NOT NULL BEGIN SELECT RAISE(ABORT,'reject evidence'); END;").unwrap();
        assert!(store.set_task_link(sid, "pull", Some(&next)).is_err());
        assert_eq!(store.session(sid).unwrap().pull_request, refreshed.original);
    }

    #[test]
    fn v72_manual_upsert_invalidates_auto_even_for_identical_url_after_reopen() {
        // Exact set_task_link SQL from 2915fb1b, run through a separate legacy connection.
        const V72: &str = "INSERT INTO task_links(session_id,kind,number,url,title,state,checked_at) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(session_id,kind) DO UPDATE SET number=excluded.number,url=excluded.url,title=excluded.title,state=excluded.state,checked_at=excluded.checked_at";
        let dir = std::env::temp_dir().join(id());
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.sqlite");
        let store = Store::open(&path).unwrap();
        let project = store.add_project(&dir).unwrap();
        let sid = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap().id;
        drop(store);
        for number in [1, 2] {
            let store = Store::open(&path).unwrap();
            store.set_task_link(&sid, "pull", None).unwrap();
            let auto = snapshot(&store, &sid).save_fixture(&store, &checkout("old"), &candidate(1, "old"))
                .unwrap().unwrap().pull_request.unwrap();
            assert_eq!(auto.origin.as_deref(), Some("auto"));
            drop(store);
            let legacy = rusqlite::Connection::open(&path).unwrap();
            let pin = candidate(number, "old");
            legacy.execute(V72, rusqlite::params![sid, "pull", number, pin.url, auto.title, auto.state, auto.checked_at]).unwrap();
            drop(legacy);
            let store = Store::open(&path).unwrap();
            for state in ["open", "closed", "merged"] {
                store.db.execute("UPDATE task_links SET state=?1", [state]).unwrap();
                let task = store.session(&sid).unwrap();
                let link = task.pull_request.as_ref().unwrap();
                assert_eq!(link.url, pin.url);
                assert_eq!((&link.origin, &link.head_repository, &link.head_branch), (&None, &None, &None));
                assert!(!task.can_detect_pull());
                assert!(snapshot(&store, &sid).save_fixture(&store, &checkout("new"), &candidate(3, "new")).unwrap().is_none());
                assert_eq!(store.session(&sid).unwrap().pull_request, task.pull_request);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_rechecks_live_branch_push_and_stored_branch_before_replacing() {
        let dir = std::env::temp_dir().join(id());
        std::fs::create_dir_all(&dir).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q", "-b", "new"]).current_dir(&dir).status().unwrap().success());
        let configure = |push: &str| {
            std::fs::write(dir.join(".git/config"), format!("[remote \"origin\"]\n url = https://github.com/base/repo.git\n pushurl = https://github.com/{push}.git\n")).unwrap();
        };
        configure("fork/repo");
        let store = Store::open(&dir.join("store.sqlite")).unwrap();
        let project = store.add_project(&dir).unwrap();
        let sid = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap().id;
        snapshot(&store, &sid).save_fixture(&store, &checkout("old"), &candidate(1, "old")).unwrap().unwrap();
        let pending = snapshot(&store, &sid);
        let read = || Checkout::read(&pending.root, Trust::Desktop).unwrap();
        let initial = read();
        let save = || pending.save(&store, &initial, &candidate(2, "new"), Trust::Desktop).unwrap();
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/changed\n").unwrap();
        assert_eq!(read().branch, "changed");
        assert!(save().is_none());
        assert_eq!(store.session(&sid).unwrap().pull_request, pending.original);
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/new\n").unwrap();
        configure("other/repo");
        assert_eq!(read().push, "other/repo");
        assert!(save().is_none());
        assert_eq!(store.session(&sid).unwrap().pull_request, pending.original);
        configure("fork/repo");
        assert_eq!(read(), initial);
        store.db.execute("UPDATE sessions SET worktree_branch='changed' WHERE id=?1", [&sid]).unwrap();
        assert!(save().is_none());
        assert_eq!(store.session(&sid).unwrap().pull_request, pending.original);
        store.db.execute("UPDATE sessions SET worktree_branch=NULL WHERE id=?1", [&sid]).unwrap();
        let saved = save().unwrap().pull_request.unwrap();
        assert_eq!(saved.number, 2);
        assert_eq!(saved.origin.as_deref(), Some("auto"));
        assert_eq!(saved.head_branch.as_deref(), Some("new"));
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rotation_requires_live_candidate_and_distinct_url_even_across_repos() {
        let (store, task) = empty_session();
        let sid = &task.id;
        let mut old = candidate(1, "old");
        old.state = "closed".into();
        store.save_created_pull(sid, &old).unwrap();
        let pending = snapshot(&store, sid);
        let mut current = checkout("new");
        current.bases.push("other/repo".into());
        let mut next = candidate(1, "new");
        assert!(pending.save_fixture(&store, &current, &next).unwrap().is_none());
        next.url = "https://github.com/other/repo/pull/1".into();
        for state in ["closed", "merged", "unknown"] {
            next.state = state.into();
            assert!(pending.save_fixture(&store, &current, &next).unwrap().is_none());
        }
        next.state = "draft".into();
        let saved = pending.save_fixture(&store, &current, &next).unwrap().unwrap().pull_request.unwrap();
        assert_eq!(saved.url, next.url);
    }

    #[test]
    fn v72_partial_and_complete_upgrades_preserve_unknown_and_verified_links() {
        let dir = std::env::temp_dir().join(id());
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.sqlite");
        let store = Store::open(&path).unwrap();
        let project = store.add_project(&dir).unwrap();
        let sid = store.create_session(&project.id, "claude", "sonnet", "auto").unwrap().id;
        store
            .db
            .execute_batch(
                "DROP TRIGGER task_links_clear_evidence; ALTER TABLE task_links DROP COLUMN origin;
            ALTER TABLE task_links DROP COLUMN head_repository;
            ALTER TABLE task_links DROP COLUMN head_branch;
            PRAGMA user_version=72;",
            )
            .unwrap();
        store
            .db
            .execute(
                "INSERT INTO task_links(session_id,kind,number,url,state) VALUES
            (?1,'pull',1,'https://github.com/base/repo/pull/1','open')",
                [&sid],
            )
            .unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        let old = snapshot(&store, &sid);
        let legacy = old.original.as_ref().unwrap();
        assert_eq!((&legacy.origin, &legacy.head_repository, &legacy.head_branch), (&None, &None, &None));
        assert!(old.save_fixture(&store, &checkout("new"), &candidate(2, "new")).unwrap().is_none());
        store.db.execute_batch("DROP TRIGGER task_links_clear_evidence; ALTER TABLE task_links DROP COLUMN head_branch; PRAGMA user_version=72;").unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        store.set_task_link(&sid, "pull", None).unwrap();
        let saved = snapshot(&store, &sid)
            .save_fixture(&store, &checkout("new"), &candidate(2, "new"))
            .unwrap()
            .unwrap()
            .pull_request
            .unwrap();
        assert_eq!(saved.origin.as_deref(), Some("auto"));
        store.db.execute_batch("PRAGMA user_version=72;").unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), SCHEMA_VERSION);
        assert_eq!(store.session(&sid).unwrap().pull_request.as_ref(), Some(&saved));
        assert_eq!(store.sessions().unwrap()[0].pull_request.as_ref(), Some(&saved));
        assert_eq!(store.display_sessions().unwrap()[0].pull_request.as_ref(), Some(&saved));
        assert_eq!(store.project_links(&project.id).unwrap()[0].1, saved);
        store.db.execute_batch("DROP TRIGGER task_links_clear_evidence; ALTER TABLE task_links DROP COLUMN head_branch;").unwrap();
        store.db.pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert!(store.session(&sid).unwrap().pull_request.unwrap().origin.is_none());
        assert!(store.db.prepare("SELECT head_branch FROM task_links").is_err());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stale_auto_can_move_but_manual_reselection_and_created_pins_win() {
        let (store, task) = empty_session();
        let sid = &task.id;
        let first = candidate(1, "old");
        let next = candidate(2, "new");
        let original = snapshot(&store, sid);
        original.save_fixture(&store, &checkout("old"), &first).unwrap().unwrap();
        assert!(original.save_fixture(&store, &checkout("new"), &next).unwrap().is_none());
        let pending = snapshot(&store, sid);
        assert!(pending.save_fixture(&store, &checkout("old"), &candidate(3, "old")).unwrap().is_none());
        assert!(pending.save_fixture(&store, &checkout("new"), &next).unwrap().is_some());
        let pending = snapshot(&store, sid);
        let echoed = pending.original.as_ref().unwrap();
        let manual = store.set_task_link(sid, "pull", Some(echoed)).unwrap().pull_request.unwrap();
        assert_eq!(manual.origin.as_deref(), Some("manual"));
        assert!(manual.head_repository.is_none() && manual.head_branch.is_none());
        assert!(pending.save_fixture(&store, &checkout("old"), &first).unwrap().is_none());
        assert!(snapshot(&store, sid).save_fixture(&store, &checkout("old"), &first).unwrap().is_none());
        let created = store.save_created_pull(sid, &next).unwrap().pull_request.unwrap();
        assert_eq!(created.origin.as_deref(), Some("created"));
        assert!(snapshot(&store, sid).save_fixture(&store, &checkout("old"), &first).unwrap().is_none());
        let verified = store.save_lookup_pull(sid, &next).unwrap().pull_request.unwrap();
        assert_eq!(verified.origin.as_deref(), Some("manual"));
        let mut merged = candidate(2, "different");
        merged.state = "merged".into();
        let saved = store.record_merge(sid, &merged).unwrap().pull_request.unwrap();
        assert_eq!(saved.head_branch, verified.head_branch);
        assert_eq!(saved.origin, verified.origin);
        assert_eq!(saved.state, "merged");
        assert!(!store.session(sid).unwrap().can_detect_pull());
        assert!(snapshot(&store, sid).save_fixture(&store, &checkout("old"), &first).unwrap().is_none());
        store.save_created_pull(sid, &merged).unwrap();
        assert!(snapshot(&store, sid).save_fixture(&store, &checkout("old"), &first).unwrap().is_some());
        assert_eq!(store.record_merge(sid, &merged).unwrap().pull_request.unwrap().number, 1);
    }

    #[test]
    fn same_url_origin_alone_and_changed_worktree_each_cancel_detection() {
        let (store, task) = empty_session();
        let sid = &task.id;
        snapshot(&store, sid).save_fixture(&store, &checkout("old"), &candidate(1, "old")).unwrap().unwrap();
        let pending = snapshot(&store, sid);
        store.db.execute("UPDATE task_links SET origin='manual' WHERE session_id=?1", [sid]).unwrap();
        let save = || pending.save_fixture(&store, &checkout("new"), &candidate(2, "new")).unwrap();
        assert!(save().is_none());
        store.db.execute("UPDATE task_links SET origin='auto' WHERE session_id=?1", [sid]).unwrap();
        // A refresh could also have changed just the state, with the same URL and origin.
        store.db.execute("UPDATE task_links SET state='closed' WHERE session_id=?1", [sid]).unwrap();
        assert!(save().is_none());
        store.db.execute("UPDATE task_links SET state='open' WHERE session_id=?1", [sid]).unwrap();
        let other = std::env::temp_dir().join(id());
        std::fs::create_dir_all(&other).unwrap();
        let project = store.add_project(&other).unwrap();
        store.db.execute("UPDATE sessions SET project_id=?2 WHERE id=?1", [sid, &project.id]).unwrap();
        assert!(save().is_none());
        store.db.execute("UPDATE sessions SET project_id=?2 WHERE id=?1", [sid, &task.project_id]).unwrap();
        std::fs::remove_dir_all(other).unwrap();
        store.db.execute("UPDATE sessions SET worktree_path='other' WHERE id=?1", [sid]).unwrap();
        assert!(save().is_none());
        assert_eq!(store.session(sid).unwrap().pull_request, pending.original);
    }

    #[test]
    fn ipc_cannot_supply_evidence_and_damaged_evidence_is_not_actionable() {
        let (store, task) = empty_session();
        let mut wire = serde_json::to_value(candidate(1, "old")).unwrap();
        wire["origin"] = "auto".into();
        let input: TaskLink = serde_json::from_value(wire).unwrap();
        assert_eq!((input.origin, input.head_repository, input.head_branch), (None, None, None));
        store.save_lookup_pull(&task.id, &candidate(1, "old")).unwrap();
        store.db.execute_batch("UPDATE task_links SET head_branch=X'FF'").unwrap();
        let shown = store.display_session(&task.id).unwrap();
        assert!(shown.unreadable_fields.contains(&"pullRequest"));
        assert!(shown.pull_request.unwrap().head_branch.is_none());
        assert!(store.session(&task.id).is_err());
        assert!(store.sessions().is_err());
        assert!(store.project_links(&task.project_id).is_err());
    }
}
