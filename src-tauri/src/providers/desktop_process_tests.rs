//! Windows-only physical provider boundary test. No real CLI or GUI is launched.
use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use windows::Win32::{
    Foundation::{FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        GetProcessTimes, OpenProcess, TerminateProcess, WaitForSingleObject,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    },
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("pandacode-native-process-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        Self(root)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// Keep the actual process object, not a PID which could later be reused.
pub(crate) struct ObservedProcess(OwnedHandle);
impl ObservedProcess {
    fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }

    fn capture(line: &str, executable: &Path) -> Self {
        let fields: Vec<_> = line.splitn(3, '|').collect();
        assert_eq!(fields.len(), 3);
        let pid = fields[0].parse::<u32>().unwrap();
        let expected_birth = fields[1].parse::<u64>().unwrap();
        assert_eq!(
            Path::new(fields[2]).canonicalize().unwrap(),
            executable.canonicalize().unwrap(),
            "fixture executable identity differs"
        );
        // SAFETY: the successful constructor transfers a valid process handle.
        let handle = unsafe {
            OwnedHandle::from_raw_handle(
                OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, pid)
                    .unwrap().0,
            )
        };
        let (mut birth, mut exit, mut kernel, mut user) = (
            FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default(),
        );
        // SAFETY: the owned handle and all four output buffers remain valid.
        unsafe {
            GetProcessTimes(HANDLE(handle.as_raw_handle()), &mut birth, &mut exit, &mut kernel, &mut user).unwrap();
        }
        let actual_birth = (u64::from(birth.dwHighDateTime) << 32) | u64::from(birth.dwLowDateTime);
        assert_eq!(actual_birth, expected_birth, "PID was reused before capture");
        let owned = Self(handle);
        assert_eq!(unsafe { WaitForSingleObject(owned.handle(), 0) }, WAIT_TIMEOUT);
        owned
    }

    pub(crate) fn assert_exited(&self) {
        assert_eq!(unsafe { WaitForSingleObject(self.handle(), 5000) }, WAIT_OBJECT_0);
    }
}
impl Drop for ObservedProcess {
    fn drop(&mut self) {
        // Last-resort cleanup on assertion failure, not the success oracle.
        // Only exact observed fixture handles may be terminated.
        if unsafe { WaitForSingleObject(self.handle(), 0) } == WAIT_TIMEOUT {
            let _ = unsafe { TerminateProcess(self.handle(), 1) };
            let _ = unsafe { WaitForSingleObject(self.handle(), 5000) };
        }
    }
}

const ROOT_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$dir = $env:PANDACODE_DESKTOP_FIXTURE_DIR
[IO.File]::AppendAllText((Join-Path $dir 'starts.txt'), ("$PID" + [Environment]::NewLine))
# Initialization is sent only after the production runner registers the root.
[void][Console]::ReadLine()
$root = Get-Process -Id $PID
$leaf = Start-Process -FilePath $env:PANDACODE_DESKTOP_FIXTURE_EXE -ArgumentList @('--exact','providers::windows_job::tests::leaf_fixture') -NoNewWindow -PassThru -RedirectStandardOutput (Join-Path $dir 'leaf.out') -RedirectStandardError (Join-Path $dir 'leaf.err')
$rows = @(
    "$($root.Id)|$($root.StartTime.ToFileTimeUtc())|$($root.Path)"
    "$($leaf.Id)|$($leaf.StartTime.ToFileTimeUtc())|$($leaf.Path)"
)
[IO.File]::WriteAllLines((Join-Path $dir 'identities.tmp'), [string[]]$rows)
[IO.File]::Move((Join-Path $dir 'identities.tmp'), (Join-Path $dir 'identities.txt'))
$leaf.WaitForExit()
"#;

fn powershell() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe")
}

struct TestRun {
    agent: crate::RunningAgent,
    task: tokio::task::JoinHandle<Result<(), String>>,
    starts: Arc<AtomicUsize>,
}
impl Drop for TestRun {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl TestRun {
    fn start(root: &Path, epoch: crate::tray::OpenEpoch, current: Arc<Mutex<Option<crate::tray::OpenEpoch>>>, initially_stopped: bool) -> Self {
        let stopped = Arc::new(AtomicBool::new(initially_stopped));
        let starts = Arc::new(AtomicUsize::new(0));
        let (input, receiver) = tokio::sync::mpsc::unbounded_channel();
        let mut agent = crate::RunningAgent::new(input, stopped.clone());
        agent.native_desktop = Some(crate::NativeDesktopRun { epoch, assignment: true });
        let mut config = tests::config("codex");
        config.session_id = format!("native-physical-fixture-{}", uuid::Uuid::new_v4());
        config.cwd = root.to_owned();
        let mut command = Command::new(powershell());
        command.args(["-NoProfile", "-NonInteractive", "-Command", ROOT_SCRIPT]);
        command.env("PANDACODE_DESKTOP_FIXTURE_DIR", root);
        command.env("PANDACODE_DESKTOP_FIXTURE_EXE", std::env::current_exe().unwrap());
        command.env("PANDACODE_WINDOWS_JOB_LEAF", "1");
        let task = tokio::spawn(TEST_DESKTOP_PROVIDER_EPOCH.scope(
            (current, starts.clone()),
            DESKTOP_PROVIDER_RUN.scope(
                DesktopProviderRun { epoch, stopped },
                run_process_with_tools(config, Arc::new(|_| {}), receiver, command, Vec::new(), None),
            ),
        ));
        Self { agent, task, starts }
    }

    async fn finish(&mut self, expected_starts: usize) {
        tokio::time::timeout(Duration::from_secs(15), &mut self.task)
            .await.expect("provider did not settle").unwrap().unwrap();
        assert_eq!(self.starts.load(Ordering::SeqCst), expected_starts);
    }
}

async fn capture_tree(root: &Path) -> (ObservedProcess, ObservedProcess) {
    let content = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Ok(content) = std::fs::read_to_string(root.join("identities.txt")) {
                break content;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.expect("inert provider/descendant did not start");
    let lines: Vec<_> = content.lines().collect();
    assert_eq!(lines.len(), 2);
    (
        ObservedProcess::capture(lines[0], &powershell()),
        ObservedProcess::capture(lines[1], &std::env::current_exe().unwrap()),
    )
}

// The gateway fixture deliberately replaces only the post-registration
// app/provider setup with an inert executable. It retains the real native
// registration's receiver, original epoch and Stop token.
pub(crate) struct GatewayProcessFixture {
    root: PathBuf,
    checkout: PathBuf,
    starts: Arc<AtomicUsize>,
    task: Mutex<Option<tokio::task::JoinHandle<Result<(), String>>>>,
}
tokio::task_local! {
    pub(crate) static TEST_NATIVE_GATEWAY_PROCESS: Arc<GatewayProcessFixture>;
}
impl GatewayProcessFixture {
    pub(crate) fn new(root: PathBuf, checkout: PathBuf) -> Self {
        std::fs::create_dir(&root).unwrap();
        Self {
            root, checkout, starts: Arc::new(AtomicUsize::new(0)),
            task: Mutex::new(None),
        }
    }

    pub(crate) fn start(
        &self, config: RunConfig, input: UnboundedReceiver<RunInput>,
        epoch: crate::tray::OpenEpoch, stopped: Arc<AtomicBool>,
    ) {
        assert_eq!(config.provider, "codex");
        assert_eq!(config.mode, "plan");
        assert!(config.reviewer_boundary && config.images.is_empty() && config.goal.is_none());
        assert_eq!(config.cwd.canonicalize().unwrap(), self.checkout.canonicalize().unwrap());
        let mut slot = self.task.lock().unwrap();
        assert!(slot.is_none(), "a second gateway call must never start a fixture");
        assert_eq!(self.starts.load(Ordering::SeqCst), 0);
        let mut command = Command::new(powershell());
        command.args(["-NoProfile", "-NonInteractive", "-Command", ROOT_SCRIPT]);
        // Only OS and scratch fixture variables; never the owner's provider environment.
        command.env_clear();
        for key in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command.env("TEMP", &self.root);
        command.env("TMP", &self.root);
        command.env("USERPROFILE", &self.root);
        command.env("PANDACODE_DESKTOP_FIXTURE_DIR", &self.root);
        command.env("PANDACODE_DESKTOP_FIXTURE_EXE", std::env::current_exe().unwrap());
        command.env("PANDACODE_WINDOWS_JOB_LEAF", "1");
        let current = Arc::new(Mutex::new(Some(epoch)));
        *slot = Some(tokio::spawn(TEST_DESKTOP_PROVIDER_EPOCH.scope(
            (current, self.starts.clone()),
            DESKTOP_PROVIDER_RUN.scope(
                DesktopProviderRun { epoch, stopped },
                run_process_with_tools(config, Arc::new(|_| {}), input, command, Vec::new(), None),
            ),
        )));
    }

    pub(crate) fn assert_not_started(&self) {
        assert_eq!(self.starts.load(Ordering::SeqCst), 0);
        assert!(self.task.lock().unwrap().is_none());
        assert!(!self.root.join("starts.txt").exists());
    }

    pub(crate) fn assert_started_once(&self) {
        assert_eq!(self.starts.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read_to_string(self.root.join("starts.txt")).unwrap().lines().count(), 1);
    }

    pub(crate) async fn capture_tree(&self) -> (ObservedProcess, ObservedProcess) {
        capture_tree(&self.root).await
    }

    pub(crate) async fn finish(&self) {
        let mut task = self.task.lock().unwrap().take().expect("winning fixture must have a runner");
        if let Ok(result) = tokio::time::timeout(Duration::from_secs(15), &mut task).await {
            result.unwrap().unwrap();
        } else {
            task.abort();
            let _ = task.await;
            panic!("gateway fixture did not settle after native Stop");
        }
        self.assert_started_once();
    }
}
impl Drop for GatewayProcessFixture {
    fn drop(&mut self) {
        if let Ok(slot) = self.task.get_mut() {
            if let Some(task) = slot.take() {
                task.abort();
            }
        }
    }
}

#[tokio::test]
async fn native_desktop_provider_physical_stop_and_epoch_rejection() {
    let epoch = crate::tray::OpenEpoch::test_value(17);
    let next = crate::tray::OpenEpoch::test_value(18);
    let current = Arc::new(Mutex::new(Some(epoch)));

    let denied = Scratch::new();
    let mut before = TestRun::start(&denied.0, epoch, current.clone(), true);
    before.finish(0).await;
    assert!(!denied.0.join("starts.txt").exists());

    // Actual RunningAgent::send(Stop), same flag and lease as production.
    let stopped = Scratch::new();
    let mut first = TestRun::start(&stopped.0, epoch, current.clone(), false);
    let (root, leaf) = capture_tree(&stopped.0).await;
    first.agent.send(RunInput::Stop).unwrap();
    first.finish(1).await;
    root.assert_exited();
    leaf.assert_exited();
    assert_eq!(std::fs::read_to_string(stopped.0.join("starts.txt")).unwrap().lines().count(), 1);

    // Only the epoch source is synthetic. Actual root/descendant, cancellation,
    // process-group cleanup and waits are the production runner and OS.
    let closed = Scratch::new();
    let mut second = TestRun::start(&closed.0, epoch, current.clone(), false);
    let (root, leaf) = capture_tree(&closed.0).await;
    with_desktop_provider_launch_lease(|| *current.lock().unwrap() = None);
    with_desktop_provider_launch_lease(|| *current.lock().unwrap() = Some(next));
    second.finish(1).await;
    root.assert_exited();
    leaf.assert_exited();

    let mut old = TestRun::start(&closed.0, epoch, current.clone(), false);
    old.finish(0).await;
    assert_eq!(std::fs::read_to_string(closed.0.join("starts.txt")).unwrap().lines().count(), 1);

    // Positive control: the new epoch admits a new, independently stoppable run.
    let fresh = Scratch::new();
    let mut third = TestRun::start(&fresh.0, next, current, false);
    let (root, leaf) = capture_tree(&fresh.0).await;
    third.agent.send(RunInput::Stop).unwrap();
    third.finish(1).await;
    root.assert_exited();
    leaf.assert_exited();
    assert_eq!(std::fs::read_to_string(fresh.0.join("starts.txt")).unwrap().lines().count(), 1);
}
