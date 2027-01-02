use super::*;
use crate::workspace::BOUNDED_CALLS;
use std::{fs, io::Write};

const VALID: &str = r#"{"version":1,"enabled":true,"gates":[
{"id":"web","runner":"npm-test","cwd":"frontend","timeoutSeconds":60},
{"id":"api","runner":"dotnet-test","cwd":"backend","timeoutSeconds":90}]}"#;

fn fixture(test: impl FnOnce(&Path, &Path)) {
    let base = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(uuid::Uuid::new_v4().to_string());
    let a = base.join("a");
    let b = base.join("b");
    for root in [&a, &b] {
        for name in [".pandacode", "frontend", "backend"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join(PATH), VALID).unwrap();
    }
    let calls = BOUNDED_CALLS.get();
    test(&a, &b);
    assert_eq!(BOUNDED_CALLS.get(), calls);
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn closed_and_contained() {
    fixture(|a, b| {
        let dir = open_checkout_dir(a).unwrap();
        for (from, to) in [
            ("version\":1", "version\":2"),
            ("true", "true,\"shell\":true"),
            ("api", "web"),
            ("api", "a b"),
            ("npm-test", "sh"),
            (":60", ":601"),
            (":60", ":0"),
            ("frontend", "../b"),
            ("frontend", "/"),
            ("frontend", "missing"),
            ("frontend", ".pandacode/checks.json"),
            ("frontend", "a//b"),
            ("frontend", "frontend\",\"env\":\"x"),
        ] {
            fs::write(a.join(PATH), VALID.replace(from, to)).unwrap();
            let result = preview(&dir);
            assert!(result["error"].is_string(), "{to}");
            assert_eq!(result["gates"], json!([]));
        }
        fs::write(a.join(PATH), VALID.replace("true", "false")).unwrap();
        assert_eq!(preview(&dir)["gates"], json!([]));
        fs::write(a.join(PATH), vec![b' '; LIMIT as usize + 1]).unwrap();
        assert!(preview(&dir)["error"].is_string());
        fs::remove_file(a.join(PATH)).unwrap();
        assert!(preview(&dir)["error"].is_null());
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(b.join(PATH), a.join(PATH)).unwrap();
            assert!(preview(&dir)["error"].is_string());
            fs::remove_file(a.join(PATH)).unwrap();
            fs::write(a.join(PATH), VALID).unwrap();
            fs::remove_dir(a.join("frontend")).unwrap();
            symlink(b, a.join("frontend")).unwrap();
            assert!(preview(&dir)["error"].is_string());
        }
        let _ = b;
    });
}

#[test]
fn manifest_rejects_hard_links() {
    let mut result = Value::Null;
    fixture(|a, b| {
        fs::remove_file(a.join(PATH)).unwrap();
        fs::hard_link(b.join(PATH), a.join(PATH)).unwrap();
        result = preview(&open_checkout_dir(a).unwrap());
    });
    assert!(result["error"].is_string());
    assert_eq!(result["gates"], json!([]));
    assert!(result["digest"].is_null());
}

#[test]
fn exact_local_task_only() {
    fixture(|a, b| {
        let store = crate::storage::Store::open(Path::new(":memory:")).unwrap();
        let p = store.add_project(a).unwrap();
        let q = store.add_project(b).unwrap();
        let s = store
            .create_session(&p.id, "claude", "sonnet", "auto")
            .unwrap();
        let check = || binding(&store, &p.id, &s.id, None, &p.path);
        assert!(check().is_ok());
        assert!(binding(&store, &q.id, &s.id, None, &q.path).is_err());
        store
            .db
            .execute(
                "UPDATE sessions SET worktree_path=?1 WHERE id=?2",
                [&q.path, &s.id],
            )
            .unwrap();
        assert!(check().is_err());
        assert!(discover(a.into(), Some(b.into())).is_err());
        assert!(store.workspace_root(&p.id, Some(&s.id)).is_err());
        store
            .db
            .execute(
                "UPDATE sessions SET worktree_path=NULL,remote_device='other' WHERE id=?1",
                [&s.id],
            )
            .unwrap();
        assert!(check().is_err());
    });
}

// Construct actual loose objects without using a Git executable.
fn put(git: &Path, kind: &str, body: &[u8]) -> Vec<u8> {
    let raw = [format!("{kind} {}\0", body.len()).as_bytes(), body].concat();
    let hash = sha1::Sha1::digest(&raw);
    let id = format!("{hash:x}");
    let dir = git.join("objects").join(&id[..2]);
    fs::create_dir_all(&dir).unwrap();
    let mut writer = flate2::write::ZlibEncoder::new(
        fs::File::create(dir.join(&id[2..])).unwrap(),
        flate2::Compression::default(),
    );
    writer.write_all(&raw).unwrap();
    writer.finish().unwrap();
    hash.to_vec()
}

#[test]
fn shared_head_independent_bytes_and_no_cached_clean() {
    fixture(|a, b| {
        let git = a.join(".git");
        let linked = git.join("worktrees/b");
        fs::create_dir_all(&linked).unwrap();
        fs::write(b.join(".git"), "gitdir: ../a/.git/worktrees/b").unwrap();
        fs::write(linked.join("commondir"), "../..").unwrap();
        fs::write(linked.join("gitdir"), "../../../../b/.git").unwrap();
        let blob = put(&git, "blob", VALID.as_bytes());
        let inner = put(
            &git,
            "tree",
            &[b"100644 checks.json\0".as_slice(), &blob].concat(),
        );
        let tree = put(
            &git,
            "tree",
            &[b"40000 .pandacode\0".as_slice(), &inner].concat(),
        );
        let hex = |bytes: Vec<u8>| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let id = hex(put(
            &git,
            "commit",
            format!("tree {}\n\nfixture\n", hex(tree)).as_bytes(),
        ));
        fs::create_dir_all(git.join("refs/heads")).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(git.join("refs/heads/main"), &id).unwrap();
        fs::write(linked.join("HEAD"), &id).unwrap();
        let primary = open_checkout_dir(a).unwrap();
        let other = open_checkout_dir(b).unwrap();
        assert!(other.verified_worktree_token(a).is_some());
        let first = preview(&primary);
        assert_eq!(first["head"], id);
        assert_eq!(first["status"], "clean");
        assert_eq!(first["gates"].as_array().unwrap().len(), 2);
        assert_eq!(preview(&other), first);
        fs::write(b.join(PATH), format!("{VALID}\n")).unwrap();
        let edited = discover(a.into(), Some(b.into())).unwrap();
        assert_eq!(edited["head"], first["head"]);
        assert_ne!(edited["digest"], first["digest"]);
        assert_eq!(edited["status"], "edited");
        assert_eq!(preview(&primary), first);
        fs::remove_file(linked.join("HEAD")).unwrap();
        let stale = discover(a.into(), Some(b.into())).unwrap();
        assert!(stale["head"].is_null());
        assert_eq!(stale["status"], "unknown");
        assert_eq!(stale["digest"], edited["digest"]);
    });
}
