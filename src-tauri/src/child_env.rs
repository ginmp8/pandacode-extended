//! A Linux AppImage starts PandaCode with its own libraries and runtimes on the search paths
//! (`LD_LIBRARY_PATH`, `PYTHONHOME`, `GIO_*`, `GTK_*`, `XDG_DATA_DIRS`, `PATH`…), all pointing
//! into the mounted image. External tools must not inherit them: the system `/usr/bin/env`,
//! `curl` or `python3` then load the bundled copies and fail. Every spawn of an external
//! process applies `sanitize`, which drops those entries and is a no-op outside an AppImage.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Variables the AppImage runtime sets to describe itself.
const APPIMAGE_MARKERS: [&str; 4] = ["APPDIR", "APPIMAGE", "ARGV0", "OWD"];

/// Changes that undo the AppImage environment: `(name, Some(value))` sets, `(name, None)`
/// removes. Empty unless both `APPIMAGE` and an absolute `APPDIR` are present.
fn appimage_overrides(vars: &[(OsString, OsString)]) -> Vec<(OsString, Option<OsString>)> {
    let get = |name: &str| vars.iter().find(|(key, _)| key == name).map(|(_, value)| value);
    let (Some(_), Some(appdir)) = (get("APPIMAGE"), get("APPDIR")) else {
        return Vec::new();
    };
    let appdir = Path::new(appdir);
    if !appdir.is_absolute() || appdir.parent().is_none() {
        return Vec::new();
    }
    let inside = |entry: &OsStr| Path::new(entry).starts_with(appdir);
    vars.iter()
        .filter_map(|(key, value)| {
            if APPIMAGE_MARKERS.iter().any(|marker| key == marker) {
                return Some((key.clone(), None));
            }
            let entries: Vec<_> = std::env::split_paths(value).collect();
            if !entries.iter().any(|entry| inside(entry.as_os_str())) {
                return None;
            }
            let kept: Vec<_> = entries
                .into_iter()
                .filter(|entry| !entry.as_os_str().is_empty() && !inside(entry.as_os_str()))
                .collect();
            let joined = (!kept.is_empty()).then(|| std::env::join_paths(kept).ok()).flatten();
            Some((key.clone(), joined))
        })
        .collect()
}

pub(crate) trait EnvTarget {
    fn set_var(&mut self, key: &OsStr, value: &OsStr);
    fn remove_var(&mut self, key: &OsStr);
}

impl EnvTarget for std::process::Command {
    fn set_var(&mut self, key: &OsStr, value: &OsStr) {
        self.env(key, value);
    }
    fn remove_var(&mut self, key: &OsStr) {
        self.env_remove(key);
    }
}

impl EnvTarget for tokio::process::Command {
    fn set_var(&mut self, key: &OsStr, value: &OsStr) {
        self.env(key, value);
    }
    fn remove_var(&mut self, key: &OsStr) {
        self.env_remove(key);
    }
}

impl EnvTarget for portable_pty::CommandBuilder {
    fn set_var(&mut self, key: &OsStr, value: &OsStr) {
        self.env(key, value);
    }
    fn remove_var(&mut self, key: &OsStr) {
        self.env_remove(key);
    }
}

/// Removes this process's AppImage environment from a command about to start an external
/// tool. Does nothing on macOS and Windows, or on Linux outside an AppImage.
pub(crate) fn sanitize(command: &mut impl EnvTarget) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let vars: Vec<_> = std::env::vars_os().collect();
    for (key, value) in appimage_overrides(&vars) {
        match value {
            Some(value) => command.set_var(&key, &value),
            None => command.remove_var(&key),
        }
    }
}

/// System helper subprocesses (`/bin/ps`, Windows `powershell.exe`) run with a minimal
/// OS environment allowlist, deterministic C locale on Unix, and a pinned safe working
/// directory so they never inherit parent credentials or checkout-relative paths.
pub(crate) fn system_helper_env(command: &mut std::process::Command) {
    command.env_clear();
    #[cfg(unix)]
    {
        command.envs(unix_system_helper_vars());
    }
    #[cfg(windows)]
    {
        command.envs(windows_system_helper_vars(std::env::vars_os().collect()));
    }
    command.current_dir(system_helper_cwd());
}

#[cfg(any(unix, test))]
fn unix_system_helper_vars() -> Vec<(OsString, OsString)> {
    vec![
        ("LC_ALL".into(), "C".into()),
        ("PATH".into(), "/usr/bin:/bin".into()),
    ]
}

#[cfg(any(windows, test))]
fn windows_system_helper_vars(vars: Vec<(OsString, OsString)>) -> Vec<(OsString, OsString)> {
    const WINDOWS: &[&str] = &[
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "PATHEXT",
        "COMSPEC",
        "SystemDrive",
    ];
    vars.into_iter()
        .filter(|(key, _)| {
            key.to_str()
                .is_some_and(|key| WINDOWS.iter().any(|&name| key.eq_ignore_ascii_case(name)))
        })
        .collect()
}

fn system_helper_cwd() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/")
    }
    #[cfg(windows)]
    {
        std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.is_dir())
            .unwrap_or_else(std::env::temp_dir)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::env::temp_dir()
    }
}

#[cfg(test)]
#[test]
fn system_helper_environment_excludes_parent_secrets_and_pins_cwd() {
    assert_eq!(
        unix_system_helper_vars(),
        [
            ("LC_ALL".into(), "C".into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ]
    );
    let win = windows_system_helper_vars(
        [
            ("SystemRoot", "C:\\Windows"),
            ("windir", "C:\\Windows"),
            ("TEMP", "C:\\Temp"),
            ("TMP", "C:\\Temp"),
            ("PATHEXT", ".COM;.EXE"),
            ("COMSPEC", "C:\\Windows\\System32\\cmd.exe"),
            ("SystemDrive", "C:"),
            ("OPENAI_API_KEY", "secret"),
            ("GITHUB_TOKEN", "secret"),
            ("AWS_SECRET_ACCESS_KEY", "secret"),
            ("LD_PRELOAD", "/tmp/evil.so"),
            ("HOME", "/Users/example"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect(),
    );
    assert_eq!(
        win,
        [
            ("SystemRoot".into(), "C:\\Windows".into()),
            ("windir".into(), "C:\\Windows".into()),
            ("TEMP".into(), "C:\\Temp".into()),
            ("TMP".into(), "C:\\Temp".into()),
            ("PATHEXT".into(), ".COM;.EXE".into()),
            ("COMSPEC".into(), "C:\\Windows\\System32\\cmd.exe".into()),
            ("SystemDrive".into(), "C:".into()),
        ]
    );

    let mut command = std::process::Command::new("helper");
    command.env("PANDACODE_TEST_SECRET", "must-be-cleared");
    system_helper_env(&mut command);
    assert_eq!(
        command.get_current_dir(),
        Some(system_helper_cwd().as_path())
    );
    #[cfg(unix)]
    {
        assert_eq!(command.get_current_dir(), Some(Path::new("/")));
        let envs: Vec<_> = command.get_envs().collect();
        assert_eq!(
            envs,
            [
                (OsStr::new("LC_ALL"), Some(OsStr::new("C"))),
                (OsStr::new("PATH"), Some(OsStr::new("/usr/bin:/bin"))),
            ]
        );
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs.iter().map(|(key, value)| (key.into(), value.into())).collect()
    }

    fn overrides(pairs: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        appimage_overrides(&vars(pairs))
            .into_iter()
            .map(|(key, value)| {
                (key.into_string().unwrap(), value.map(|value| value.into_string().unwrap()))
            })
            .collect()
    }

    #[test]
    fn appimage_entries_are_removed_and_the_rest_is_kept() {
        let mount = "/tmp/.mount_pandacjIIGkD";
        let found = overrides(&[
            ("APPIMAGE", "/home/me/.local/bin/pandacode"),
            ("APPDIR", mount),
            ("ARGV0", "pandacode"),
            ("OWD", "/home/me"),
            ("PATH", "/tmp/.mount_pandacjIIGkD/usr/bin:/home/me/.local/bin:/usr/bin"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_pandacjIIGkD/usr/lib:/tmp/.mount_pandacjIIGkD/lib"),
            ("PYTHONHOME", "/tmp/.mount_pandacjIIGkD/usr"),
            ("GDK_PIXBUF_MODULE_FILE", "/tmp/.mount_pandacjIIGkD/usr/lib/loaders.cache"),
            ("XDG_DATA_DIRS", "/tmp/.mount_pandacjIIGkD/usr/share:/usr/local/share:/usr/share"),
            // A sibling mount sharing the prefix is not inside APPDIR.
            ("OTHER", "/tmp/.mount_pandacjIIGkDx/lib"),
            ("HOME", "/home/me"),
        ]);
        assert_eq!(
            found,
            [
                ("APPIMAGE".into(), None),
                ("APPDIR".into(), None),
                ("ARGV0".into(), None),
                ("OWD".into(), None),
                ("PATH".into(), Some("/home/me/.local/bin:/usr/bin".into())),
                ("LD_LIBRARY_PATH".into(), None),
                ("PYTHONHOME".into(), None),
                ("GDK_PIXBUF_MODULE_FILE".into(), None),
                ("XDG_DATA_DIRS".into(), Some("/usr/local/share:/usr/share".into())),
            ]
        );
    }

    #[test]
    fn nothing_changes_outside_an_appimage() {
        let path = ("PATH", "/tmp/.mount_x/usr/bin:/usr/bin");
        assert!(overrides(&[path, ("HOME", "/home/me")]).is_empty());
        assert!(overrides(&[path, ("APPDIR", "/tmp/.mount_x")]).is_empty());
        assert!(overrides(&[path, ("APPIMAGE", "/a"), ("APPDIR", "relative")]).is_empty());
        assert!(overrides(&[path, ("APPIMAGE", "/a"), ("APPDIR", "/")]).is_empty());
    }

    #[test]
    fn system_helper_subprocess_runs_with_minimal_env_and_root_cwd() {
        let mut env_cmd = std::process::Command::new("/usr/bin/env");
        env_cmd.env("PANDACODE_TEST_SECRET", "must-not-leak");
        let env_out = crate::workspace::run_system_helper(
            env_cmd,
            "Helper env check",
            64 * 1024,
            std::time::Duration::from_secs(2),
        )
        .unwrap();
        assert!(env_out.status.success());
        let env_text = String::from_utf8(env_out.stdout.bytes).unwrap();
        let mut lines: Vec<&str> = env_text.lines().collect();
        lines.sort_unstable();
        assert!(lines.contains(&"LC_ALL=C"), "{lines:?}");
        assert!(lines.contains(&"PATH=/usr/bin:/bin"), "{lines:?}");
        assert!(
            !lines
                .iter()
                .any(|line| line.starts_with("PANDACODE_TEST_SECRET=")
                    || line.starts_with("HOME=")
                    || line.starts_with("OPENAI_API_KEY=")
                    || line.starts_with("GITHUB_TOKEN=")),
            "unexpected inherited env vars: {lines:?}"
        );

        let pwd_cmd = std::process::Command::new("/bin/pwd");
        let pwd_out = crate::workspace::run_system_helper(
            pwd_cmd,
            "Helper cwd check",
            4 * 1024,
            std::time::Duration::from_secs(2),
        )
        .unwrap();
        assert!(pwd_out.status.success());
        assert_eq!(String::from_utf8(pwd_out.stdout.bytes).unwrap().trim(), "/");
    }
}
