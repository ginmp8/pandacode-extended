//! `pandacode serve --version` / `-V` must print the same single line as plain `--version`
//! without entering the host, and any combination with other flags must still fail through the
//! serve parser.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Isolated {
    root: PathBuf,
}

impl Isolated {
    fn new(label: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "pandacode-serve-version-{label}-{}-{nanos}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create isolated test directory");
        let root = path.canonicalize().unwrap_or(path);
        let directory = Self { root };
        for name in ["home", "config", "data", "state", "cache"] {
            std::fs::create_dir_all(directory.root.join(name))
                .expect("create isolated subdirectory");
        }
        directory
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pandacode"));
        command.args(args);
        command.env("HOME", self.root.join("home"));
        command.env("XDG_CONFIG_HOME", self.root.join("config"));
        command.env("XDG_DATA_HOME", self.root.join("data"));
        command.env("XDG_STATE_HOME", self.root.join("state"));
        command.env("XDG_CACHE_HOME", self.root.join("cache"));
        for key in ["DISPLAY", "WAYLAND_DISPLAY"] {
            command.env_remove(key);
        }
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("PANDACODE_") {
                command.env_remove(key);
            }
        }
        command.output().expect("run pandacode binary")
    }

    fn assert_no_app_data_files(&self) {
        let mut files = Vec::new();
        collect_files(&self.root, &mut files);
        for path in files {
            // main.rs's pre-dispatch steps are side-effect free for these arguments:
            //   handle_disclaim_exec / handle_crash_guard / handle_usage_keychain_helper
            //     return false unless their own helper flag is argv[1];
            //   boot_mark only prints when PANDACODE_BOOT_TRACE=1 (PANDACODE_* are removed);
            //   raise_open_file_limit only calls setrlimit;
            //   prepare_environment only widens PATH;
            //   handle_cloud_bridge returns false because PANDACODE_CLOUD_BRIDGE is removed;
            //   linux_fonts::hide_colrv1_fonts (Linux only) writes the fontconfig override below.
            // So no app database or secret file may be created by the version path.
            let allowed_fontconfig = cfg!(target_os = "linux")
                && path
                    == self
                        .root
                        .join("cache")
                        .join("app.pandacode")
                        .join("fonts.conf");
            assert!(
                allowed_fontconfig,
                "version invocation created unexpected file: {}",
                path.display()
            );
        }
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_files(&path, files);
        } else {
            files.push(path);
        }
    }
}

fn expected_version_line() -> String {
    format!("pandacode {}\n", env!("CARGO_PKG_VERSION"))
}

#[test]
fn serve_version_flags_print_the_version_without_starting_the_host() {
    let directory = Isolated::new("serve");
    let expected = expected_version_line();
    for args in [&["serve", "--version"][..], &["serve", "-V"][..]] {
        let output = directory.run(args);
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        let stdout = std::str::from_utf8(&output.stdout).expect("stdout is UTF-8");
        assert_eq!(stdout, expected.as_str(), "{args:?}");
        assert!(
            output.stderr.is_empty(),
            "{args:?} wrote stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        directory.assert_no_app_data_files();
    }
}

#[test]
fn plain_version_flags_still_print_the_version() {
    let directory = Isolated::new("plain");
    let expected = expected_version_line();
    for args in [&["--version"][..], &["-V"][..]] {
        let output = directory.run(args);
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        let stdout = std::str::from_utf8(&output.stdout).expect("stdout is UTF-8");
        assert_eq!(stdout, expected.as_str(), "{args:?}");
        assert!(
            output.stderr.is_empty(),
            "{args:?} wrote stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        directory.assert_no_app_data_files();
    }
}

#[test]
fn serve_version_is_rejected_with_other_or_unknown_flags() {
    let cases: &[(&[&str], &str)] = &[
        (
            &["serve", "--version", "--port", "1234"],
            "Unknown flag `--version`.",
        ),
        // A valid leading serve flag does not admit `--version`; the parser rejects the
        // trailing version flag, and no version line is printed.
        (
            &["serve", "--sign-in", "--version"],
            "Unknown flag `--version`.",
        ),
        (&["serve", "-V", "--port", "1234"], "Unknown flag `-V`."),
        (
            &["serve", "--version", "--version"],
            "Unknown flag `--version`.",
        ),
        (&["serve", "-V", "--version"], "Unknown flag `-V`."),
        (&["serve", "--version=1"], "Unknown flag `--version=1`."),
        (&["serve", "--bogus"], "Unknown flag `--bogus`."),
    ];
    let version_line = expected_version_line();
    for &(args, expected_unknown) in cases {
        let directory = Isolated::new("rejected");
        let output = directory.run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(
            output.stdout.is_empty(),
            "{args:?} printed stdout: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.is_empty(), "{args:?} printed no diagnostic");
        assert!(
            stderr.contains(expected_unknown),
            "{args:?} stderr missing {expected_unknown:?}: {stderr}"
        );
        assert!(
            !stderr.contains(version_line.as_str()),
            "{args:?} leaked version line: {stderr}"
        );
        directory.assert_no_app_data_files();
    }
}
