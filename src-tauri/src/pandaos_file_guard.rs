//! File guards extracted from the upstream PandaOS persistence implementation.
//! Used by secret storage; no PandaOS commands or remote permissions are registered here.
use crate::Result;
use std::{fs::{self, File, OpenOptions}, io::{ErrorKind, Read, Write}, path::{Path, PathBuf}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

const LOCK_POLL: Duration = Duration::from_millis(15);
const LOCK_TIMEOUT_ERROR: &str = "Timed out waiting for the PandaOS settings lock; another PandaCode window may be saving.";
const NOT_PLAIN_FILE: &str = "is a link, junction or folder, not a plain file";

#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

#[cfg(windows)]
fn windows_no_follow(options: &mut std::fs::OpenOptions) {
    use std::os::windows::fs::OpenOptionsExt;
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
}

/// A regular file and (on Windows) not a reparse point: checked on the opened handle, race-free.
pub(crate) fn is_plain_file(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_file()
}

/// Refuses a handle that is not a plain file (see `is_plain_file`).
fn ensure_plain_file(file: std::fs::File) -> std::io::Result<std::fs::File> {
    if is_plain_file(&file.metadata()?) {
        Ok(file)
    } else {
        Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, NOT_PLAIN_FILE))
    }
}

/// Never follows a symlink swapped in after the check, and never blocks on a FIFO (`O_NONBLOCK`).
pub(crate) fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    windows_no_follow(&mut options);
    options.open(path)
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[derive(Debug)]
pub(crate) enum WriteLock {
    Advisory { _file: File },
    Dot { _file: Box<DotLock> },
}

#[derive(Debug)]
pub(crate) struct DotLock {
    path: PathBuf,
    token: String,
    meta: fs::Metadata,
}

impl DotLock {
    pub(super) fn acquire(path: &Path, timeout: Duration) -> Result<Self> {
        let path = path.with_added_extension("dotlock");
        let deadline = Instant::now() + timeout;
        loop {
            match Self::create(&path) {
                Ok(lock) => return Ok(lock),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(LOCK_TIMEOUT_ERROR.into());
                    }
                    if !try_remove_stale_dotlock(&path, false).map_err(|error| format!("Could not inspect lock owner: {error}"))? {
                        std::thread::sleep(LOCK_POLL.min(remaining));
                    }
                }
                Err(error) => return Err(format!("Could not lock PandaOS targets: {error}")),
            }
        }
    }

    fn create(path: &Path) -> std::io::Result<Self> {
        if path.symlink_metadata().is_ok() {
            return Err(ErrorKind::AlreadyExists.into());
        }
        Self::publish(path, |from, to| fs::hard_link(from, to))
    }

    pub(super) fn publish(path: &Path, link: impl FnOnce(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<Self> {
        let token = uuid::Uuid::new_v4().to_string();
        let tmp = path.with_added_extension(format!("{token}.tmp"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&tmp)?;
        let published = (|| {
            let pid = std::process::id();
            writeln!(file, "pid={pid}\nts={}\ntoken={token}\nhost={}", now_ms(), current_host())?;
            if let Some(start) = process_start_time(pid) {
                writeln!(file, "start={start}")?;
            }
            file.sync_all()?;
            drop(file);
            let meta = fs::symlink_metadata(&tmp)?;
            match link(&tmp, path) {
                Err(error) if error.kind() == ErrorKind::Unsupported => rename_lock_exclusive(&tmp, path)?,
                result => result?,
            }
            Ok(Self { path: path.into(), token, meta })
        })();
        let _ = fs::remove_file(&tmp);
        published
    }

    fn remove_owned(&self) -> std::io::Result<()> {
        let file = open_regular(&self.path)?;
        if same_lock(&self.meta, &file.metadata()?) {
            let mut owner = String::new();
            file.take(512).read_to_string(&mut owner)?;
            if owner.lines().any(|line| line.strip_prefix("token=") == Some(self.token.as_str()))
                && same_lock(&self.meta, &fs::symlink_metadata(&self.path)?)
            {
                fs::remove_file(&self.path)?;
            }
        }
        Ok(())
    }
}

impl Drop for DotLock {
    fn drop(&mut self) {
        // A reclaimer checks that the owner died. A live owner can unlink directly.
        #[cfg(not(windows))]
        let _ = self.remove_owned();
        #[cfg(windows)]
        {
            let deadline = Instant::now() + Duration::from_secs(1);
            while let Err(error) = self.remove_owned() {
                let sharing_error = error.kind() == ErrorKind::PermissionDenied || error.raw_os_error() == Some(32);
                if !sharing_error || Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(LOCK_POLL);
            }
        }
    }
}

/// The alternate publication must also be atomic and refuse an occupied path.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn rename_lock_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: Both paths are valid NUL-terminated strings that live across the call.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let result = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE) };
    if result == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

#[cfg(windows)]
fn rename_lock_exclusive(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS}};
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: The strings are NUL-terminated. Zero flags disallow overwriting the destination.
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVE_FILE_FLAGS(0)) }
        .map_err(|error| std::io::Error::from_raw_os_error(error.code().0 & 0xffff))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn rename_lock_exclusive(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

fn try_remove_stale_dotlock(path: &Path, require_age: bool) -> std::io::Result<bool> {
    match reclaim_dotlock(path, require_age) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        result => result,
    }
}

/// A recursive reclaim must meet this age threshold as well as prove the owner died.
const STALE_LOCK_AGE: Duration = Duration::from_secs(30);

/// Recheck the file and its owner under the reclaim lock so concurrent waiters can't unlink
/// a replacement. An abandoned reclaim lock itself needs the same protection before unlink.
fn reclaim_dotlock(path: &Path, require_age: bool) -> std::io::Result<bool> {
    // Only proven-dead owners need reclaim arbitration. Keep the file open so its
    // identity cannot be reused while we wait to check it again.
    let Some((_file, before)) = stale_dotlock(path, require_age)? else { return Ok(false) };
    let reclaim = path.with_added_extension("reclaim");
    let _guard = match DotLock::create(&reclaim) {
        Ok(guard) => guard,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            try_remove_stale_dotlock(&reclaim, true)?;
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    let Some((_current, after)) = stale_dotlock(path, require_age)? else { return Ok(false) };
    if same_lock(&before, &after) && same_lock(&before, &fs::symlink_metadata(path)?) {
        fs::remove_file(path)?;
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn stale_dotlock(path: &Path, require_age: bool) -> std::io::Result<Option<(File, fs::Metadata)>> {
    let file = open_regular(path).and_then(ensure_plain_file)?;
    let meta = file.metadata()?;
    let old = meta.modified().ok().and_then(|mtime| mtime.elapsed().ok()).is_some_and(|age| age > STALE_LOCK_AGE);
    if require_age && !old {
        return Ok(None);
    }
    let mut owner = String::new();
    (&file).take(512).read_to_string(&mut owner).or_else(|error| {
        if error.kind() == ErrorKind::InvalidData { Ok(0) } else { Err(error) }
    })?;
    // Age alone cannot distinguish a dead owner from a writer on another host.
    Ok((owner_is_gone(&owner) == Some(true)).then_some((file, meta)))
}

fn same_lock(before: &fs::Metadata, after: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            return false;
        }
    }
    is_plain_file(after) && before.len() == after.len() && before.modified().ok() == after.modified().ok()
}

pub(super) fn current_host() -> String {
    #[cfg(unix)]
    let host = {
        let mut buf = [0u8; 256];
        // SAFETY: The buffer is writable for the supplied length.
        let result = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
        (result == 0).then(|| std::ffi::CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok().map(str::to_owned)).flatten()
    };
    #[cfg(windows)]
    let host = std::env::var("COMPUTERNAME").ok();
    #[cfg(not(any(unix, windows)))]
    let host: Option<String> = None;
    host.filter(|host| !host.is_empty() && host.len() <= 255 && host.bytes().all(|byte| byte.is_ascii_graphic()))
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(target_os = "macos")]
pub(super) fn process_start_time(pid: u32) -> Option<u64> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: proc_pidinfo may write up to size bytes into the supplied buffer.
    let written = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    if written != size {
        return None;
    }
    // SAFETY: A complete PROC_PIDTBSDINFO response initialized the buffer.
    let info = unsafe { info.assume_init() };
    Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[cfg(target_os = "linux")]
pub(super) fn process_start_time(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The process name can contain spaces and parentheses. The suffix starts at field 3.
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

#[cfg(windows)]
fn windows_start_time(pid: u32) -> windows::core::Result<Option<u64>> {
    use windows::Win32::{Foundation::{CloseHandle, FILETIME}, System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION}};
    let (mut creation, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: No handle is inherited and GetProcessTimes receives writable FILETIMEs.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?;
    let result = unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) };
    let _ = unsafe { CloseHandle(handle) };
    Ok(result.ok().map(|()| (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime)))
}

#[cfg(windows)]
pub(super) fn process_start_time(pid: u32) -> Option<u64> {
    windows_start_time(pid).ok().flatten()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn process_start_time(_: u32) -> Option<u64> { None }

pub(super) fn owner_is_gone(owner: &str) -> Option<bool> {
    let field = |prefix| owner.lines().find_map(|line| line.strip_prefix(prefix));
    let host = field("host=")?;
    if host == "unknown" || host != current_host() {
        return None;
    }
    let pid = field("pid=")?.parse::<u32>().ok().filter(|&pid| pid != 0)?;
    #[cfg(unix)]
    let actual = {
        let local_pid = libc::pid_t::try_from(pid).ok()?;
        // SAFETY: Signal zero queries the positive PID without signaling it.
        if unsafe { libc::kill(local_pid, 0) } != 0 {
            return (std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)).then_some(true);
        }
        process_start_time(pid)?
    };
    #[cfg(windows)]
    let actual = match windows_start_time(pid) {
        Ok(start) => start?,
        Err(error) => return (error.code() == windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_INVALID_PARAMETER.0)).then_some(true),
    };
    #[cfg(not(any(unix, windows)))]
    let actual = process_start_time(pid)?;
    Some(actual != field("start=")?.parse::<u64>().ok()?)
}

pub(super) fn open_lock_file(path: &Path) -> Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    windows_no_follow(&mut options);
    options.open(path).and_then(ensure_plain_file).map_err(|e| format!("Could not lock PandaOS targets: {e}"))
}

/// Polls a non-blocking advisory lock (exclusive for a save or delete, shared for a load) until
/// `timeout` (`Ok(false)`), so a stuck window never hangs this one while it holds the store mutex.
pub(super) fn poll_lock(file: &std::fs::File, exclusive: bool, timeout: Duration) -> std::io::Result<bool> {
    let deadline = Instant::now() + timeout;
    loop {
        match if exclusive { file.try_lock() } else { file.try_lock_shared() } {
            Ok(()) => return Ok(true),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(LOCK_POLL),
            Err(std::fs::TryLockError::WouldBlock) => return Ok(false),
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
    }
}

/// True when the file system cannot do advisory locks at all (some network or FUSE mounts).
pub(super) fn is_lock_unsupported(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    if matches!(error.raw_os_error(), Some(c) if c == libc::ENOLCK || c == libc::ENOSYS || c == libc::ENOTSUP || c == libc::EOPNOTSUPP) {
        return true;
    }
    error.kind() == std::io::ErrorKind::Unsupported
}

/// Whether the lock is held: `Ok(false)` only when `allow_unsupported` and the file system cannot
/// lock at all. A timeout or any other lock error fails.
pub(super) fn acquire_lock_or_unsupported(polled: std::io::Result<bool>, allow_unsupported: bool) -> Result<bool> {
    match polled {
        Ok(true) => Ok(true),
        Ok(false) => Err(LOCK_TIMEOUT_ERROR.into()),
        Err(error) if allow_unsupported && is_lock_unsupported(&error) => Ok(false),
        Err(error) => Err(format!("Could not lock PandaOS targets: {error}")),
    }
}

/// Use the same exclusive lock for every participant in a data transaction.
pub(crate) fn lock_file(path: &Path, data_path: &Path, timeout: Duration) -> Result<WriteLock> {
    let file = open_lock_file(path)?;
    if !force_dot_lock() && acquire_lock_or_unsupported(poll_lock(&file, true, timeout), true)? {
        Ok(WriteLock::Advisory { _file: file })
    } else {
        Ok(WriteLock::Dot { _file: Box::new(DotLock::acquire(data_path, timeout)?) })
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: makes `lock_file` on this thread behave as on a file system without advisory locks.
    pub(crate) static FORCE_DOT_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn force_dot_lock() -> bool {
    FORCE_DOT_LOCK.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn force_dot_lock() -> bool {
    false
}


#[cfg(test)]
mod tests {
use super::*;
const LOCK_TIMEOUT: Duration = Duration::from_secs(3);
fn temp_store() -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("pandacode-file-guard-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("settings.json");
    (dir, path)
}
#[test]
fn dot_lock_release_ignores_a_contended_reclaim_guard() {
    let (dir, path) = temp_store();
    let lock = DotLock::acquire(&path, LOCK_TIMEOUT).unwrap();
    let dotlock = path.with_added_extension("dotlock");
    let reclaim = dotlock.with_added_extension("reclaim");
    std::fs::copy(&dotlock, &reclaim).unwrap();
    drop(lock);
    assert!(!dotlock.exists());
    assert!(reclaim.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn held_dot_lock_times_out_and_can_be_reacquired_after_drop() {
    let (dir, path) = temp_store();
    let lock = DotLock::acquire(&path, LOCK_TIMEOUT).unwrap();
    let lock_path = path.with_extension("json.dotlock");
    assert!(lock_path.exists());
    assert!(std::fs::read_to_string(&lock_path).unwrap().starts_with(&format!("pid={}\nts=", std::process::id())));
    let start = Instant::now();
    assert_eq!(DotLock::acquire(&path, LOCK_TIMEOUT).unwrap_err(), LOCK_TIMEOUT_ERROR);
    assert!(start.elapsed() >= LOCK_TIMEOUT);
    assert!(lock_path.exists());
    drop(lock);
    assert!(!lock_path.exists());
    drop(DotLock::acquire(&path, LOCK_TIMEOUT).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dot_lock_publishes_the_complete_owner_and_never_overwrites() {
    let (dir, path) = temp_store();
    let path = path.with_added_extension("dotlock");
    let lock = DotLock::publish(&path, |temp, published| {
        assert!(!published.exists());
        let owner = std::fs::read_to_string(temp).unwrap();
        let lines: Vec<_> = owner.lines().collect();
        assert_eq!(lines[0], format!("pid={}", std::process::id()));
        assert!(lines[1].strip_prefix("ts=").unwrap().parse::<u64>().is_ok());
        assert!(uuid::Uuid::parse_str(lines[2].strip_prefix("token=").unwrap()).is_ok());
        assert_eq!(lines[3], format!("host={}", current_host()));
        if let Some(start) = process_start_time(std::process::id()) {
            assert_eq!(lines[4], format!("start={start}"));
        }
        std::fs::hard_link(temp, published)
    }).unwrap();
    let owner = std::fs::read(&path).unwrap();
    assert_eq!(DotLock::publish(&path, |from, to| std::fs::hard_link(from, to)).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&path).unwrap(), owner);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    drop(lock);
    assert!(!path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[test]
fn dot_lock_falls_back_to_exclusive_rename_only_when_linking_is_unsupported() {
    let (dir, path) = temp_store();
    let path = path.with_added_extension("dotlock");
    let unsupported = |_: &Path, _: &Path| Err(std::io::ErrorKind::Unsupported.into());
    let lock = DotLock::publish(&path, unsupported).unwrap();
    let owner = std::fs::read(&path).unwrap();
    assert_eq!(DotLock::publish(&path, unsupported).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&path).unwrap(), owner);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    drop(lock);
    assert!(!path.exists());

    let denied = |_: &Path, _: &Path| Err(std::io::ErrorKind::PermissionDenied.into());
    assert_eq!(DotLock::publish(&path, denied).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dropping_a_dot_lock_preserves_its_replacement() {
    let (dir, path) = temp_store();
    let lock_path = path.with_added_extension("dotlock");
    let original = DotLock::acquire(&path, LOCK_TIMEOUT).unwrap();
    std::fs::remove_file(&lock_path).unwrap();
    let replacement = DotLock::acquire(&path, LOCK_TIMEOUT).unwrap();
    let owner = std::fs::read(&lock_path).unwrap();
    drop(original);
    assert_eq!(std::fs::read(&lock_path).unwrap(), owner);
    drop(replacement);
    assert!(!lock_path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}


#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[test]
fn concurrent_dot_lock_reclaimers_keep_writers_exclusive() {
    use std::sync::{atomic::{AtomicUsize, Ordering}, Barrier};

    let (dir, path) = temp_store();
    let dotlock = path.with_added_extension("dotlock");
    let reclaim = dotlock.with_added_extension("reclaim");
    let old = SystemTime::now() - Duration::from_secs(31);
    let pid = std::process::id();
    let start = process_start_time(pid).unwrap();
    let owner = format!("host={}\npid={pid}\nstart={}\n", current_host(), if start == 1 { 2 } else { 1 });
    for orphan in [&dotlock, &reclaim] {
        std::fs::write(orphan, &owner).unwrap();
        std::fs::OpenOptions::new().write(true).open(orphan).unwrap().set_modified(old).unwrap();
    }

    let threads = 12;
    let start = Barrier::new(threads);
    let active = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                start.wait();
                let _lock = DotLock::acquire(&path, LOCK_TIMEOUT).unwrap();
                assert_eq!(active.fetch_add(1, Ordering::SeqCst), 0);
                std::thread::sleep(Duration::from_millis(10));
                assert_eq!(active.fetch_sub(1, Ordering::SeqCst), 1);
            });
        }
    });
    for lock in [&dotlock, &reclaim, &reclaim.with_added_extension("reclaim")] {
        assert!(!lock.exists(), "{lock:?} was left behind");
    }
    std::fs::remove_dir_all(dir).unwrap();
}


#[test]
fn dot_lock_preserves_aged_unverifiable_owners() {
    let (dir, path) = temp_store();
    let lock_path = path.with_added_extension("dotlock");
    let old = SystemTime::now() - Duration::from_secs(61);
    for owner in ["host=other-host.local\npid=999999\n", "host=unknown\npid=999999\n", "malformed"] {
        std::fs::write(&lock_path, owner).unwrap();
        std::fs::OpenOptions::new().write(true).open(&lock_path).unwrap().set_modified(old).unwrap();
        assert!(stale_dotlock(&lock_path, true).unwrap().is_none());
        assert!(DotLock::acquire(&path, Duration::from_millis(50)).is_err());
        assert_eq!(std::fs::read_to_string(&lock_path).unwrap(), owner);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[test]
fn dot_lock_checks_host_and_process_start_before_reclaiming() {
    let (dir, path) = temp_store();
    let lock_path = path.with_added_extension("dotlock");
    let pid = std::process::id();
    let host = current_host();
    let start = process_start_time(pid).unwrap();
    let timeout = Duration::from_millis(50);
    let foreign = "host=other-machine\npid=2147483647\nstart=1\n";
    assert_eq!(owner_is_gone(foreign), None);
    std::fs::write(&lock_path, foreign).unwrap();
    assert!(DotLock::acquire(&path, timeout).is_err());
    let matching = format!("host={host}\npid={pid}\nstart={start}\n");
    assert_eq!(owner_is_gone(&matching), Some(false));
    std::fs::write(&lock_path, matching).unwrap();
    std::fs::OpenOptions::new().write(true).open(&lock_path).unwrap().set_modified(SystemTime::now() - Duration::from_secs(61)).unwrap();
    assert!(DotLock::acquire(&path, timeout).is_err());
    let reused = format!("host={host}\npid={pid}\nstart={}\n", if start == 1 { 2 } else { 1 });
    assert_eq!(owner_is_gone(&reused), Some(true));
    std::fs::write(&lock_path, reused).unwrap();
    drop(DotLock::acquire(&path, LOCK_TIMEOUT).unwrap());
    assert!(!lock_path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

}
