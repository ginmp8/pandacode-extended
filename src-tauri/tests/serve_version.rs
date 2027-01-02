//! `pandacode serve --version` / `-V` must print the same single line as plain `--version`
//! without entering the host, and any combination with other flags must still fail through the
//! serve parser.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
const BOUNDED_STDOUT_MARKER: &str = "pandacode-bounded-runner-stdout-marker-9f3c2a";
const BOUNDED_STDERR_MARKER: &str = "pandacode-bounded-runner-stderr-marker-4d7e1b";

struct Isolated {
    root: PathBuf,
    capture: PathBuf,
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
        std::fs::create_dir(&path).expect("create isolated test directory");
        let root = path.canonicalize().unwrap_or(path);
        let capture = root.with_extension("capture");
        std::fs::create_dir(&capture).expect("create isolated capture directory");
        let directory = Self { root, capture };
        for name in [
            "home", "config", "data", "state", "cache", "roaming", "local",
        ] {
            std::fs::create_dir_all(directory.root.join(name))
                .expect("create isolated subdirectory");
        }
        directory
    }

    // On Windows this explicitly points USERPROFILE/APPDATA/LOCALAPPDATA at the
    // isolated directories. If Windows native profile resolution (for example
    // KnownFolder API calls) bypasses environment variables, this fixture does
    // not yet prove real Windows native-path confinement.
    fn configure_command(&self, command: &mut Command) {
        command.current_dir(&self.root);
        command.env("HOME", self.root.join("home"));
        command.env("XDG_CONFIG_HOME", self.root.join("config"));
        command.env("XDG_DATA_HOME", self.root.join("data"));
        command.env("XDG_STATE_HOME", self.root.join("state"));
        command.env("XDG_CACHE_HOME", self.root.join("cache"));
        #[cfg(windows)]
        {
            command.env("USERPROFILE", self.root.join("home"));
            command.env("APPDATA", self.root.join("roaming"));
            command.env("LOCALAPPDATA", self.root.join("local"));
        }
        for key in ["DISPLAY", "WAYLAND_DISPLAY"] {
            command.env_remove(key);
        }
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("PANDACODE_") {
                command.env_remove(key);
            }
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pandacode"));
        command.args(args);
        self.configure_command(&mut command);
        self.run_bounded(&mut command, Duration::from_secs(20))
            .expect("run bounded pandacode binary")
    }

    fn run_bounded(&self, command: &mut Command, budget: Duration) -> std::io::Result<Output> {
        let stdout_path = self.capture.join("stdout");
        let stderr_path = self.capture.join("stderr");
        let stdout_file = std::fs::File::create(&stdout_path)?;
        let stderr_file = std::fs::File::create(&stderr_path)?;
        command.stdin(std::process::Stdio::null());
        command.stdout(std::process::Stdio::from(stdout_file));
        command.stderr(std::process::Stdio::from(stderr_file));
        let mut child = command.spawn()?;
        let status = wait_bounded(&mut child, budget)?;
        Ok(Output {
            status,
            stdout: std::fs::read(stdout_path)?,
            stderr: std::fs::read(stderr_path)?,
        })
    }

    fn assert_no_app_data_files(&self) {
        let mut files = Vec::new();
        collect_files(&self.root, &mut files).expect("enumerate isolated app data");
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

fn poll_child(
    child: &mut std::process::Child,
    budget: std::time::Duration,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if start.elapsed() >= budget {
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn wait_bounded(
    child: &mut std::process::Child,
    budget: std::time::Duration,
) -> std::io::Result<std::process::ExitStatus> {
    let original_error = match poll_child(child, budget) {
        Ok(Some(status)) => return Ok(status),
        Ok(None) => None,
        Err(error) => Some(error),
    };
    let kill_error = child.kill().err();
    let cleanup = poll_child(child, std::time::Duration::from_secs(2));
    match cleanup {
        Ok(Some(_)) => match original_error {
            Some(error) => Err(error),
            None => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("owned child reaped after timeout of {budget:?}"),
            )),
        },
        Ok(None) => {
            let detail = match &original_error {
                Some(error) => format!("original poll error: {error}"),
                None => format!("timed out after {budget:?}"),
            };
            let kill_detail = match &kill_error {
                Some(error) => format!("; kill error: {error}"),
                None => String::new(),
            };
            Err(std::io::Error::other(format!(
                "owned child was not reaped within cleanup budget ({detail}{kill_detail})"
            )))
        }
        Err(cleanup_error) => {
            let detail = match &original_error {
                Some(error) => format!("original poll error: {error}"),
                None => format!("timed out after {budget:?}"),
            };
            let kill_detail = match &kill_error {
                Some(error) => format!("; kill error: {error}"),
                None => String::new(),
            };
            Err(std::io::Error::other(format!(
                "cleanup poll failed for owned child: {cleanup_error} ({detail}{kill_detail})"
            )))
        }
    }
}

#[test]
fn bounded_runner_fixture_child() {
    match std::env::var("PANDACODE_TEST_BOUNDED_CHILD").as_deref() {
        Ok("sleep") => std::thread::sleep(Duration::from_secs(10)),
        Ok("print") => {
            println!("{BOUNDED_STDOUT_MARKER}");
            eprintln!("{BOUNDED_STDERR_MARKER}");
        }
        _ => {}
    }
}

#[test]
fn timeout_reaps_owned_child() {
    let isolated = Isolated::new("timeout");
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command.args(["--exact", "bounded_runner_fixture_child", "--nocapture"]);
    isolated.configure_command(&mut command);
    command.env("PANDACODE_TEST_BOUNDED_CHILD", "sleep");
    command.stdin(Stdio::null());
    command.stdout(Stdio::null());
    command.stderr(Stdio::null());
    let mut child = command.spawn().expect("spawn fixture child");
    let start = std::time::Instant::now();
    let error = wait_bounded(&mut child, Duration::from_millis(300))
        .expect_err("fixture child should time out");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(
        child.try_wait().unwrap().is_some(),
        "timed-out child was not reaped"
    );
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "timeout cleanup took too long: {:?}",
        start.elapsed()
    );
}

#[test]
fn bounded_runner_captures_output_without_app_writes() {
    let isolated = Isolated::new("capture");
    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command.args(["--exact", "bounded_runner_fixture_child", "--nocapture"]);
    isolated.configure_command(&mut command);
    command.env("PANDACODE_TEST_BOUNDED_CHILD", "print");
    let output = isolated
        .run_bounded(&mut command, Duration::from_secs(5))
        .expect("run bounded fixture child");
    assert!(
        output.status.success(),
        "fixture child failed: {:?}",
        output.status
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains(BOUNDED_STDOUT_MARKER),
        "stdout missing marker: {stdout}"
    );
    assert!(
        stderr.contains(BOUNDED_STDERR_MARKER),
        "stderr missing marker: {stderr}"
    );
    isolated.assert_no_app_data_files();
}

impl Drop for Isolated {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.capture);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect_files(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

#[test]
fn collect_files_reports_missing_directory() {
    let isolated = Isolated::new("missing-dir");
    let mut files = Vec::new();
    assert!(collect_files(&isolated.root.join("missing"), &mut files).is_err());
}

fn configured_env(command: &Command, name: &str) -> Option<std::ffi::OsString> {
    command
        .get_envs()
        .find(|(key, _)| key.to_string_lossy() == name)
        .and_then(|(_, value)| value.map(|value| value.to_os_string()))
}

#[test]
fn configured_command_isolates_environment_and_working_directory() {
    let isolated = Isolated::new("configured");
    let mut command = Command::new("pandacode-not-launched");
    isolated.configure_command(&mut command);

    assert_eq!(
        command.get_current_dir(),
        Some(isolated.root.as_path()),
        "working directory"
    );
    for (key, subdir) in [
        ("HOME", "home"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_CACHE_HOME", "cache"),
    ] {
        assert_eq!(
            configured_env(&command, key),
            Some(isolated.root.join(subdir).into_os_string()),
            "{key}"
        );
    }
    #[cfg(windows)]
    for (key, subdir) in [
        ("USERPROFILE", "home"),
        ("APPDATA", "roaming"),
        ("LOCALAPPDATA", "local"),
    ] {
        assert_eq!(
            configured_env(&command, key),
            Some(isolated.root.join(subdir).into_os_string()),
            "{key}"
        );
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
