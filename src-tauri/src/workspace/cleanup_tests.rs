use super::*;
use crate::{reserve_worktree_session, terminal, Agents, RunningAgent, Store};
use std::sync::{Arc, Mutex};

#[test]
fn cleanup_evidence_is_local_bounded_and_read_only() {
    let (parent, root) = crate::worktree_lock_tests::init_git_repo("cleanup");
    let store = Arc::new(Mutex::new(Store::open(Path::new(":memory:")).unwrap()));
    let agents: Agents = Default::default();
    let wt = create_worktree_with(&root, "topic", None, false).unwrap();
    let db = store.lock().unwrap();
    let project = db.add_project(&root).unwrap();
    let task = db
        .create_session(&project.id, "codex", "default", "ask")
        .unwrap();
    db.attach_canonical_worktree(&task.id, &wt.path, &wt.branch)
        .unwrap();
    drop(db);
    let git = |dir: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let isolated = [
        ("GIT_CONFIG_NOSYSTEM", "1"),
        (
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        ),
    ];
    let review = || {
        crate::workspace::tests::with_test_env(&isolated, || {
            preview(&store, &agents, &project.id).unwrap().items
        })
    };
    let item = || review().pop().unwrap();
    assert!(item().reasons.contains(&RefsUnknown));
    assert!(!item().reasons.contains(&Retained));
    let upstream = "refs/remotes/team/stack/base";
    git(
        &root,
        &["remote", "add", "team", "https://example.invalid/team"],
    );
    git(&root, &["config", "branch.pandacode/topic.remote", "team"]);
    git(
        &root,
        &[
            "config",
            "branch.pandacode/topic.merge",
            "refs/heads/stack/base",
        ],
    );
    assert!(item().reasons.contains(&RefsUnknown));
    git(&root, &["update-ref", "refs/remotes/team/HEAD", "HEAD"]);
    assert!(item().reasons.contains(&RefsUnknown));
    git(
        &root,
        &["config", "branch.pandacode/topic.merge", "refs/heads/HEAD"],
    );
    assert!(item().reasons.contains(&RefsUnknown));
    git(
        &root,
        &[
            "config",
            "branch.pandacode/topic.merge",
            "refs/heads/stack/base",
        ],
    );
    git(&root, &["update-ref", upstream, "HEAD"]);
    git(&wt.path, &["commit", "--allow-empty", "-m", "topic"]);
    let head = git(&wt.path, &["rev-parse", "HEAD"]);
    assert!(item().reasons.contains(&Ahead));
    git(&root, &["update-ref", upstream, &head]);
    let matched = item();
    assert_eq!(matched.upstream.as_deref(), Some(upstream));
    assert_eq!(matched.upstream_oid, Some(head.clone()));
    assert_eq!(matched.head, Some(head.clone()));
    assert!(matched.reasons.contains(&Retained) && matched.reasons.contains(&FreshnessUnknown));
    // Deterministically move the actual cached ref just after counting pinned commits.
    // A stale candidate must not expose retained evidence.
    crate::workspace::tests::with_test_env(&isolated, || {
        let deadline = Instant::now() + PREVIEW_BUDGET;
        let gate = Gate::read_before(&wt.path, deadline).unwrap();
        let mut row = Item {
            branch: wt.branch.clone(),
            ..Default::default()
        };
        let changed = std::cell::Cell::new(false);
        let result = evidence_from(&mut row, |args| {
            let bytes = read(&gate, &wt.path, args, 1024, deadline).ok()?;
            if args.contains(&"rev-list") {
                git(&root, &["update-ref", upstream, "HEAD"]);
                changed.set(true);
            }
            Some(
                std::str::from_utf8(&bytes)
                    .ok()?
                    .strip_suffix('\n')?
                    .to_owned(),
            )
        });
        assert!(changed.get());
        assert!(result.is_none());
        assert!(row.upstream_oid.is_none() && !row.reasons.contains(&Retained));
    });
    assert!(preview_before(&store, &agents, &project.id, Instant::now()).is_err());
    git(&root, &["update-ref", upstream, &head]);
    git(&root, &["commit", "--allow-empty", "-m", "other"]);
    git(&root, &["update-ref", upstream, "HEAD"]);
    git(&root, &["worktree", "lock", wt.path.to_str().unwrap()]);
    fs::write(wt.path.join("README.md"), "dirty").unwrap();
    fs::write(wt.path.join(".gitattributes"), "README.md filter=test\n").unwrap();
    git(&wt.path, &["add", "README.md", ".gitattributes"]);
    fs::write(wt.path.join("README.md"), "other").unwrap(); // same length, unstaged
    fs::write(wt.path.join(".gitignore"), "private-name\n").unwrap();
    fs::write(wt.path.join("private-name"), "secret").unwrap();
    let index = PathBuf::from(git(
        &wt.path,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    ));
    let snapshot = || {
        (
            fs::read(&index).unwrap(),
            git(&root, &["show-ref"]),
            git(&root, &["worktree", "list", "--porcelain"]),
        )
    };
    let before = snapshot();
    {
        let _guard = reserve_worktree_session(&agents, &task.id, "busy").unwrap();
        let _lease = terminal::register_test_harness(&task.id, "ask", &wt.path);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        agents.lock().unwrap().insert(
            task.id.clone(),
            RunningAgent::new(tx, Arc::new(false.into())),
        );
        let row = item();
        for reason in [
            ActiveAgent,
            LiveHarness,
            WorktreeOp,
            Locked,
            Staged,
            UnstagedUnknown,
            Untracked,
            Ignored,
            Ahead,
            Behind,
            Diverged,
            FreshnessUnknown,
        ] {
            assert!(row.reasons.contains(&reason), "{reason:?}");
        }
        assert!(!serde_json::to_string(&row)
            .unwrap()
            .contains("private-name"));
    }
    assert_eq!(before, snapshot());
    assert!(wt.path.join("private-name").exists());
    crate::workspace::tests::with_test_env(&isolated, || {
        let gate = Gate::read(&wt.path, Trust::phone(false)).unwrap();
        assert!(status(
            &gate,
            &wt.path,
            &mut Vec::new(),
            2,
            Instant::now() + PREVIEW_BUDGET
        )
        .is_err());
    });
    crate::workspace::tests::with_test_env(&isolated, || {
        let deadline = Instant::now() + PREVIEW_BUDGET;
        let gate = Gate::read_before(&wt.path, deadline).unwrap();
        // Preflight has already completed. A newly configured required filter
        // would make the old status command fail; no filter may run here.
        git(&root, &["config", "filter.test.clean", "false"]);
        git(&root, &["config", "filter.test.required", "true"]);
        let mut reasons = Vec::new();
        status(&gate, &wt.path, &mut reasons, STATUS_LIMIT, deadline).unwrap();
        for reason in [Staged, Ignored, Untracked] {
            assert!(reasons.contains(&reason));
        }
    });
    let filtered = item();
    assert!(filtered.reasons.contains(&UnstagedUnknown));
    assert!(filtered.reasons.contains(&Ignored) && filtered.reasons.contains(&Untracked));
    git(&root, &["config", "remote.team.promisor", "true"]);
    let incomplete = item();
    assert!(
        incomplete.reasons.contains(&RefsUnknown) && incomplete.reasons.contains(&StatusIncomplete)
    );
    git(&root, &["config", "--unset", "remote.team.promisor"]);
    let db = store.lock().unwrap();
    let duplicate = db
        .create_session(&project.id, "codex", "default", "ask")
        .unwrap();
    db.attach_canonical_worktree(&duplicate.id, &wt.path, &wt.branch)
        .unwrap();
    drop(db);
    assert!(review().is_empty());
    store
        .lock()
        .unwrap()
        .db
        .execute(
            "UPDATE sessions SET worktree_path=NULL WHERE id=?1",
            [&duplicate.id],
        )
        .unwrap();
    assert_eq!(review().len(), 1);
    let external = parent.join("external");
    git(
        &root,
        &[
            "worktree",
            "add",
            "-b",
            "pandacode/external",
            external.to_str().unwrap(),
        ],
    );
    for path in [&external, &root] {
        store
            .lock()
            .unwrap()
            .db
            .execute(
                "UPDATE sessions SET worktree_path=?1,worktree_branch='pandacode/external' WHERE id=?2",
                [path.to_str().unwrap(), task.id.as_str()],
            )
            .unwrap();
        assert!(review().is_empty());
    }
    git(&root, &["worktree", "unlock", wt.path.to_str().unwrap()]);
    fs::remove_dir_all(&wt.path).unwrap();
    let db = store.lock().unwrap();
    db.db
        .execute(
            "UPDATE sessions SET worktree_path=?1,worktree_branch=?2 WHERE id=?3",
            [wt.path.to_str().unwrap(), &wt.branch, &task.id],
        )
        .unwrap();
    drop(db);
    assert!(review().is_empty());
    assert!(preview(&store, &agents, &project.id).unwrap().truncated);
    let db = store.lock().unwrap();
    for n in 0..LIMIT {
        let other = db
            .create_session(&project.id, "codex", "default", "ask")
            .unwrap();
        db.attach_canonical_worktree(
            &other.id,
            &parent.join(format!("outside-{n}")),
            &format!("pandacode/other-{n}"),
        )
        .unwrap();
    }
    drop(db);
    assert!(preview(&store, &agents, &project.id).unwrap().truncated);
    fs::remove_dir_all(parent).unwrap();
}
