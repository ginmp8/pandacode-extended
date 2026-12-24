//! Source-derived file-read policy for the active workspace image and text-search dispatchers.
//! Kept separate until the upstream file-method registry is integrated.
use crate::Result;
use std::path::{Path, PathBuf};

/// Files that commonly hold credentials, as lowercase name patterns (`*` matches any run of
/// characters). Below Full access a phone may see their names in `files.list` but cannot
/// read them, and `files.search`/`files.grep` leave them out.
const SECRET_FILES: &[&str] = &[
    ".env", ".env.*", ".envrc", ".dev.vars", "*.pem", "*.key", "id_rsa*", "id_ed25519*", "id_ecdsa*", "id_dsa*", ".npmrc", ".netrc", ".pypirc", "credentials", "credentials*.json", ".git-credentials", ".pgpass",
    "*.tfvars", "terraform.tfstate*", ".htpasswd", "*.p12", "*.pfx", "*.keystore", "*.jks", "kubeconfig", ".yarnrc.yml",
    "application_default_credentials.json", "*-credentials.json", "service-account*.json", "service_account*.json",
    ".vault-token", ".s3cfg", ".boto", "auth.json", "*.ovpn",
    // Round 11: MCP server configs carry tokens in `env`/headers; secrets files by convention.
    ".mcp.json", "secrets.*",
    // Round 12: env files named for their stage, and Firebase/GCP service-account keys.
    "*.env", "serviceaccountkey.json", "firebase-adminsdk*.json", "*-service-account*.json",
    // Round 16: PandaConnect's own secrets and grants, dot-credentials, signing and PuTTY keys,
    // GPG files and tool login configs.
    "connect-secrets.json", "connect-grants.json", ".credentials.json", "credentials.toml", "*.p8", "*.ppk", "*.gpg", ".terraformrc",
    // Round 17: Claude Code's user config (MCP servers with tokens) and shell/REPL histories,
    // which keep pasted tokens and `export KEY=...` lines.
    ".claude.json", ".zsh_history", ".bash_history", ".python_history",
    // Round 20: Gradle/Yarn/pip/rclone tokens, KeePass databases and the legacy Docker login.
    "gradle.properties", ".yarnrc", "pip.conf", "rclone.conf", "*.kdbx", ".dockercfg",
    // Round 22: more shell/REPL/database client histories and the ngrok agent config (authtoken).
    "fish_history", ".psql_history", ".mysql_history", ".node_repl_history", ".sqlite_history", ".irb_history", "ngrok.yml",
];
/// Files that hold credentials only in a known folder, as lowercase path endings
/// (`folder/name`, or more folders). Round 17: MCP server configs under each editor's or
/// agent's own name.
const SECRET_PATHS: &[&str] = &[
    ".kube/config", ".docker/config.json", "gh/hosts.yml", ".aws/config", ".claude/settings.local.json",
    ".cursor/mcp.json", ".vscode/mcp.json", ".roo/mcp.json", ".gemini/settings.json", ".codex/config.toml",
    // Round 20: Maven's server passwords and the `hub` CLI's GitHub token.
    ".m2/settings.xml", ".config/hub",
    // Round 21: Gemini and Qwen CLI logins, Azure's token cache, GitHub Copilot's app tokens,
    // and the Netlify and Cloudflare Wrangler CLI logins.
    ".gemini/oauth_creds.json", ".qwen/oauth_creds.json", ".azure/msal_token_cache.json", "github-copilot/apps.json", ".netlify/config.json",
    ".wrangler/config/default.toml",
    // Round 22: Hugging Face, GitHub Copilot, Firebase, Stripe and Fly.io CLI logins.
    ".huggingface/token", "huggingface/token", ".config/github-copilot/hosts.json", "configstore/firebase-tools.json", ".config/stripe/config.toml",
    ".fly/config.yml",
];
/// Round 21: a file name that is a secret anywhere below a folder sequence: gcloud's legacy
/// per-account credentials (`gcloud/legacy_credentials/<account>/adc.json`).
const SECRET_BELOW: &[(&[&str], &str)] = &[(&["gcloud", "legacy_credentials"], "adc.json")];
/// Folders whose every file is treated as a secret, wherever they sit in the path.
const SECRET_FOLDERS: &[&str] = &[".ssh", ".gnupg"];

const SECRET_REFUSED: &str = "This file may hold secrets. Give this phone Full access on the computer to open it.";
const HOME_ROOT_REFUSED: &str = "This project is your home folder; open files from it on this computer.";
const APP_DATA_ROOT_REFUSED: &str = "This project holds PandaCode's own data; open files from it on this computer.";
const HARD_LINK_REFUSED: &str = "This file is hard-linked elsewhere, so PandaCode won't open it from your phone.";
const IMAGE_LIMIT: u64 = 8 * 1024 * 1024;
const IMAGE_UNAVAILABLE: &str = "The image is missing or larger than 8 MB";
const FILE_CHANGED: &str = "This file changed while it was being opened. Try again.";

fn glob_match(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else { return false };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else { return rest.is_empty() };
    for part in middle {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// Whether a file name is one of the [`SECRET_FILES`].
fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_FILES.iter().any(|pattern| glob_match(pattern, &name))
}

/// Whether a path names a secret file: by its name ([`SECRET_FILES`]), by its folder and
/// name ([`SECRET_PATHS`]), or by lying under a [`SECRET_FOLDERS`] folder.
pub(super) fn is_secret_path(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str());
    if name.is_some_and(is_secret_name) {
        return true;
    }
    let under_secret_folder = path
        .parent()
        .is_some_and(|parent| parent.components().any(|part| part.as_os_str().to_str().is_some_and(|part| SECRET_FOLDERS.iter().any(|folder| part.eq_ignore_ascii_case(folder)))));
    if under_secret_folder {
        return true;
    }
    let parts: Vec<String> = path.components().filter_map(|part| part.as_os_str().to_str()).map(str::to_ascii_lowercase).collect();
    let joined = parts.join("/");
    let tail_matches = |pattern: &str| joined == pattern || joined.strip_suffix(pattern).is_some_and(|head| head.ends_with('/'));
    if SECRET_PATHS.iter().any(|pattern| tail_matches(pattern)) {
        return true;
    }
    let Some((name, folders)) = parts.split_last() else { return false };
    SECRET_BELOW.iter().any(|(below, file)| name == file && folders.windows(below.len()).any(|window| window.iter().zip(below.iter()).all(|(part, want)| part == want)))
}

/// Whether `root` is the file system root, `home`, or a folder that contains `home`. Both are
/// compared as given and canonicalized, so a symlinked or `..`-spelled root is caught too.
fn exposes_home(root: &Path, home: Option<&Path>) -> bool {
    let roots = path_forms(root);
    if roots.iter().any(|root| root.parent().is_none()) {
        return true;
    }
    let Some(home) = home.filter(|home| !home.as_os_str().is_empty()) else { return false };
    let homes = path_forms(home);
    roots.iter().any(|root| homes.iter().any(|home| home.starts_with(root)))
}

/// A path as given and, when it resolves, canonicalized (symlinks, `..`).
fn path_forms(path: &Path) -> Vec<PathBuf> {
    let mut forms = vec![path.to_path_buf()];
    if let Ok(resolved) = path.canonicalize() {
        forms.push(resolved);
    }
    forms
}

/// Round 23: whether `root` is, contains or sits inside the app data folder `data`
/// (`secret_store::dir()`, set at startup from Tauri's `app_data_dir`), in either spelling.
fn touches_app_data(root: &Path, data: Option<&Path>) -> bool {
    let Some(data) = data.filter(|data| !data.as_os_str().is_empty()) else { return false };
    let roots = path_forms(root);
    let datas = path_forms(data);
    roots.iter().any(|root| datas.iter().any(|data| data.starts_with(root) || root.starts_with(data)))
}

/// The user's home folder (`HOME`), when set.
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|home| !home.is_empty())
        .or_else(|| if cfg!(windows) { std::env::var_os("USERPROFILE").filter(|home| !home.is_empty()) } else { None })
        .map(PathBuf::from)
}

/// Round 22: refuses a checkout that [`exposes_home`] to a device below Full, for `files.*`,
/// `task.diff`, `turn.diff` and `task.workspaceImage`. Touches the file system (canonicalize),
/// so callers run it inside `blocking`.
pub(super) fn allow_root(root: &Path, full: bool) -> Result<()> {
    if !full && exposes_home(root, home_dir().as_deref()) {
        return Err(HOME_ROOT_REFUSED.into());
    }
    if !full && touches_app_data(root, crate::secret_store::dir()) {
        return Err(APP_DATA_ROOT_REFUSED.into());
    }
    Ok(())
}

/// Check the canonical target and read from one open handle. On Unix, compare the
/// pre-open and opened file identity and refuse multiple hard links. The final-component
/// no-follow and nonblocking flags reduce path-swap and FIFO risks; these checks do not
/// make concurrent directory replacement impossible. Windows also checks the actual opened
/// handle's link count and resolved path; other platforms retain the metadata fallback.
fn open_checked(root: &Path, path: &str, full: bool, not_regular: &str) -> Result<(PathBuf, std::fs::File)> {
    let base = root.canonicalize().map_err(|e| e.to_string())?;
    let target = root.join(path).canonicalize().map_err(|e| e.to_string())?;
    let inside = target.strip_prefix(&base).map_err(|_| "Symlink points outside the project")?;
    if inside.components().any(|part| part.as_os_str().to_str().is_some_and(super::host::names_git_dir)) {
        return Err("That file is not available.".into());
    }
    if !full && (is_secret_path(Path::new(path)) || is_secret_path(&target)) {
        return Err(SECRET_REFUSED.into());
    }
    // Before opening: opening a FIFO blocks until a writer appears, and a device never ends.
    let checked = std::fs::symlink_metadata(&target).map_err(|e| e.to_string())?;
    if !checked.is_file() {
        return Err(not_regular.into());
    }
    if link_count(&checked) > 1 {
        return Err(HARD_LINK_REFUSED.into());
    }
    let file = open_no_follow(&target).map_err(|_| FILE_CHANGED.to_owned())?;
    let opened = file.metadata().map_err(|e| e.to_string())?;
    if !opened.is_file() {
        return Err(not_regular.into());
    }
    if link_count(&opened) > 1 {
        return Err(HARD_LINK_REFUSED.into());
    }
    if !same_file(&opened, &checked) || target.canonicalize().ok().as_ref() != Some(&target) {
        return Err(FILE_CHANGED.into());
    }
    #[cfg(windows)]
    check_windows_handle(&file, &target)?;
    Ok((target, file))
}

/// Opens without following a symlink at the last component, and without blocking on a FIFO.
fn open_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        std::fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        std::fs::File::open(path)
    }
}

#[cfg(unix)]
fn link_count(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.nlink()
}
#[cfg(not(unix))]
fn link_count(_meta: &std::fs::Metadata) -> u64 {
    1
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}
#[cfg(not(unix))]
fn same_file(_a: &std::fs::Metadata, _b: &std::fs::Metadata) -> bool {
    true
}

#[cfg(windows)]
fn check_windows_handle(file: &std::fs::File, target: &Path) -> Result<()> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle, GetFinalPathNameByHandleW,
        GETFINALPATHNAMEBYHANDLE_FLAGS,
    };
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed file keeps the handle open and info is writable for this call.
    unsafe { GetFileInformationByHandle(handle, &mut info) }.map_err(|_| FILE_CHANGED.to_owned())?;
    if info.nNumberOfLinks != 1 {
        return Err(HARD_LINK_REFUSED.into());
    }
    let mut name = vec![0u16; target.as_os_str().encode_wide().count() + 2];
    // SAFETY: the borrowed file keeps the handle open and name is a writable buffer.
    let len = unsafe { GetFinalPathNameByHandleW(handle, &mut name, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) } as usize;
    if len == 0 || len >= name.len() {
        return Err(FILE_CHANGED.into());
    }
    let opened_path = std::ffi::OsString::from_wide(&name[..len]);
    if Path::new(&opened_path) != target {
        return Err(FILE_CHANGED.into());
    }
    Ok(())
}

/// Reads up to `limit` bytes from the handle; None when the file is (or grew) larger.
fn read_bounded(file: std::fs::File, limit: u64) -> Result<Option<Vec<u8>>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// Search walks the project without following symlinks. Apply the same remote file policy as
/// an image read before reading a match, including Git metadata aliases and actual link counts.
pub(super) fn checked_search_file(root: &Path, path: &Path, full: bool, limit: u64) -> Option<Vec<u8>> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.components().any(|part| part.as_os_str().to_str().is_some_and(super::host::names_git_dir)) {
        return None;
    }
    if !std::fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let (target, file) = open_checked(root, relative.to_str()?, full, "Not a regular file.").ok()?;
    // The search already admitted this canonical root. Refuse a root that moved or was
    // replaced by a link between walking it and opening this file.
    if !target.starts_with(root) || root.canonicalize().ok().as_deref() != Some(root) {
        return None;
    }
    if file.metadata().ok()?.len() > limit {
        return None;
    }
    read_bounded(file, limit).ok().flatten()
}

fn image_mime(target: &Path) -> Result<&'static str> {
    Ok(match target.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        _ => return Err("Only PNG, JPEG, GIF, WebP and SVG images can be shown".into()),
    })
}

pub(super) fn checked_image_data_url(root: &Path, path: &str, full: bool) -> Result<String> {
    use base64::Engine;
    allow_root(root, full)?;
    // Inspect and open the same file before deriving its MIME type.
    let (target, file) = open_checked(root, path, full, IMAGE_UNAVAILABLE)?;
    let mime = image_mime(&target)?;
    if file.metadata().map_err(|e| e.to_string())?.len() > IMAGE_LIMIT {
        return Err(IMAGE_UNAVAILABLE.into());
    }
    let bytes = read_bounded(file, IMAGE_LIMIT)?.ok_or(IMAGE_UNAVAILABLE)?;
    Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn workspace_images_refuse_secrets_git_and_hard_links() {
        let dir = std::env::temp_dir().join(format!("pandacode-files-image-{}", uuid::Uuid::new_v4().simple()));
        let outside = std::env::temp_dir().join(format!("pandacode-files-image-out-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(dir.join(".env"), "TOKEN=secret").unwrap();
        std::fs::write(dir.join(".git/config"), "[remote]").unwrap();
        std::fs::create_dir_all(dir.join(".git.")).unwrap();
        std::fs::write(dir.join(".git./sample.png"), "metadata").unwrap();
        std::os::unix::fs::symlink(".git./sample.png", dir.join("alias.png")).unwrap();
        std::fs::write(dir.join("plain.png"), "png-bytes").unwrap();
        std::fs::write(outside.join("id_rsa"), "PRIVATE KEY").unwrap();
        std::os::unix::fs::symlink(".env", dir.join("logo.png")).unwrap();
        std::os::unix::fs::symlink(".git/config", dir.join("git.png")).unwrap();
        std::fs::hard_link(outside.join("id_rsa"), dir.join("key.png")).unwrap();
        let dir = dir.canonicalize().unwrap();
        assert_eq!(checked_image_data_url(&dir, "logo.png", false).unwrap_err(), SECRET_REFUSED);
        assert_eq!(checked_image_data_url(&dir, "git.png", true).unwrap_err(), "That file is not available.");
        assert_eq!(checked_image_data_url(&dir, "alias.png", true).unwrap_err(), "That file is not available.");
        assert_eq!(checked_image_data_url(&dir, "key.png", true).unwrap_err(), HARD_LINK_REFUSED);
        assert!(checked_image_data_url(&dir, "plain.png", false).unwrap().starts_with("data:image/png;base64,"));
        assert_eq!(checked_search_file(&dir, &dir.join("plain.png"), false, 64), Some(b"png-bytes".to_vec()));
        assert!(checked_search_file(&dir, &dir.join("plain.png"), false, 1).is_none());
        assert!(checked_search_file(&dir, &dir.join(".env"), false, 64).is_none());
        assert!(checked_search_file(&dir, &dir.join(".git/config"), true, 64).is_none());
        assert!(checked_search_file(&dir, &dir.join("key.png"), true, 64).is_none());
        assert!(checked_search_file(&dir, &dir.join("alias.png"), true, 64).is_none());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[cfg(unix)]
    #[test]
    fn remote_images_refuse_escaped_links_and_oversized_files() {
        let root = std::env::temp_dir().join(format!("pandacode-remote-image-{}", uuid::Uuid::new_v4()));
        let outside = root.with_extension("png");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&outside, b"outside").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("escape.png")).unwrap();
        let large = std::fs::File::create(root.join("large.png")).unwrap();
        large.set_len(IMAGE_LIMIT + 1).unwrap();
        assert_eq!(checked_image_data_url(&root, "escape.png", true).unwrap_err(), "Symlink points outside the project");
        assert_eq!(checked_image_data_url(&root, "large.png", true).unwrap_err(), IMAGE_UNAVAILABLE);
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_file(outside).unwrap();
    }

    #[test]
    fn bounded_search_reads_a_regular_file_without_following_git_metadata() {
        let root = std::env::temp_dir().join(format!("pandacode-search-image-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("plain.txt"), b"needle").unwrap();
        std::fs::write(root.join("plain.png"), b"png-bytes").unwrap();
        std::fs::write(root.join(".git/config"), b"needle").unwrap();
        let root = root.canonicalize().unwrap();
        assert!(checked_image_data_url(&root, "plain.png", false).unwrap().starts_with("data:image/png;base64,"));
        assert_eq!(checked_search_file(&root, &root.join("plain.txt"), false, 64), Some(b"needle".to_vec()));
        assert!(checked_search_file(&root, &root.join("plain.txt"), false, 1).is_none());
        assert!(checked_search_file(&root, &root.join(".git/config"), true, 64).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn broad_roots_are_recognized_without_using_real_user_data() {
        let root = std::env::temp_dir().join(format!("pandacode-root-policy-{}", uuid::Uuid::new_v4()));
        let home = root.join("home");
        let data = home.join("app-data");
        let project = home.join("project");
        assert!(exposes_home(&root, Some(&home)));
        assert!(exposes_home(&home, Some(&home)));
        assert!(!exposes_home(&project, Some(&home)));
        assert!(touches_app_data(&home, Some(&data)));
        assert!(touches_app_data(&data.join("child"), Some(&data)));
        assert!(!touches_app_data(&project, Some(&data)));
    }

    #[test]
    fn active_host_image_read_uses_checked_policy() {
        let host = include_str!("host.rs");
        let arm = &host[host.find("Call::WorkspaceImage { session_id, path, variant, offset } =>").unwrap()..];
        let arm = &arm[..arm.find("\n        }\n").unwrap()];
        let check = arm.find("grants::check(app, from, \"task.workspaceImage\")?").unwrap();
        let scope = arm.find("files::device_from_has_full(app, from)").unwrap();
        let read = arm.find("files::checked_image_data_url(&root, &path, full)?").unwrap();
        assert!(check < scope && scope < read);
        let policy = include_str!("methods/files.rs");
        let full = &policy[policy.find("pub(crate) fn device_from_has_full(").unwrap()..];
        let full = &full[..full.find("\n}\n").unwrap()];
        assert!(full.contains("grants::check(app, from, FULL_PROBE).is_ok()"));
    }
}
