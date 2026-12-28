//! Live loose refs and SHA-1 objects only. No index timestamps, cache or Git fallback.
use super::*;
use crate::checkout::{checked_git_file_len, resolve_git_checkout, GitCheckout};
use sha1::Sha1;

fn read(dir: &CheckoutDir, name: &str, limit: u64) -> Option<Vec<u8>> {
    let file = dir.open_git_file(name)?;
    let len = checked_git_file_len(&file, limit)?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == len).then_some(bytes)
}

fn oid(s: &str) -> Option<String> {
    (s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) && !s.bytes().all(|b| b == b'0'))
        .then(|| s.to_ascii_lowercase())
}

fn head(git: &GitCheckout) -> Option<String> {
    let raw = String::from_utf8(read(&git.dir, "HEAD", 4096)?).ok()?;
    let value = raw.trim_end();
    let Some(branch) = value.strip_prefix("ref: refs/heads/") else {
        return oid(value);
    };
    if branch.split('/').any(|p| {
        p.is_empty()
            || p.starts_with('.')
            || p.ends_with('.')
            || p.contains("..")
            || p.ends_with(".lock")
            || !p
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    }) {
        return None;
    }
    let path = git
        .common()
        .canonical_path()
        .join("refs/heads")
        .join(branch);
    let parent = open_checkout_dir(path.parent()?).ok()?;
    oid(
        std::str::from_utf8(&read(&parent, path.file_name()?.to_str()?, 128)?)
            .ok()?
            .trim_end(),
    )
}

fn object(common: &Path, id: &str, kind: &str) -> Option<Vec<u8>> {
    const MAX: u64 = 1024 * 1024;
    let dir = open_checkout_dir(&common.join("objects").join(&id[..2])).ok()?;
    let compressed = read(&dir, &id[2..], MAX)?;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(compressed.as_slice())
        .take(MAX + 1)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.len() as u64 > MAX || format!("{:x}", Sha1::digest(&raw)) != id {
        return None;
    }
    let start = raw.iter().position(|b| *b == 0)? + 1;
    (raw[..start] == *format!("{kind} {}\0", raw.len() - start).as_bytes())
        .then(|| raw[start..].to_vec())
}

fn entry(mut tree: &[u8], name: &[u8]) -> Option<String> {
    while !tree.is_empty() {
        let end = tree.iter().position(|b| *b == 0)?;
        let hash = tree.get(end + 1..end + 21)?;
        if &tree[..end] == name {
            return Some(hash.iter().map(|b| format!("{b:02x}")).collect());
        }
        tree = &tree[end + 21..];
    }
    None
}

fn compare(common: &Path, id: &str, bytes: &[u8]) -> Option<&'static str> {
    let commit = object(common, id, "commit")?;
    let line = commit.split(|b| *b == b'\n').next()?;
    let root = oid(std::str::from_utf8(line.strip_prefix(b"tree ")?).ok()?)?;
    let folder = entry(&object(common, &root, "tree")?, b"40000 .pandacode")?;
    let blob = entry(&object(common, &folder, "tree")?, b"100644 checks.json")?;
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", bytes.len()));
    hash.update(bytes);
    Some(if format!("{:x}", hash.finalize()) == blob {
        "clean"
    } else {
        "edited"
    })
}

pub(super) fn observe(dir: &CheckoutDir, bytes: Option<&[u8]>) -> (Option<String>, &'static str) {
    let unknown = (None, "unknown");
    let Some(git) = resolve_git_checkout(dir) else {
        return unknown;
    };
    let Some(id) = head(&git) else { return unknown };
    let status = bytes
        .and_then(|b| compare(git.common().canonical_path(), &id, b))
        .unwrap_or("unknown");
    if head(&git).as_ref() != Some(&id) || git.verify_binding(dir, dir.canonical_path()).is_err() {
        return unknown;
    }
    (Some(id), status)
}
