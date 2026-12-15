//! Serialize the last native SuperAgent spawn with desktop process shutdown.
use std::sync::{Mutex, atomic::{AtomicU8, Ordering}};

static DESKTOP_PROVIDER_LAUNCH_LEASE: Mutex<()> = Mutex::new(());

/// The exit path takes only this lease, then releases it before touching
/// Store, Agents, UI, or provider cleanup. A terminal shutdown never regresses.
pub(crate) fn begin_desktop_shutdown(shutdown: &AtomicU8) -> bool {
    begin_shutdown_under(&DESKTOP_PROVIDER_LAUNCH_LEASE, shutdown)
}

fn begin_shutdown_under(lease: &Mutex<()>, shutdown: &AtomicU8) -> bool {
    // Revocation remains possible even if a prior launch panicked.
    let _lease = lease.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    shutdown.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_ok()
}

/// The caller must already hold any native Store/transaction authority.
/// Both closures must be synchronous; no extra locks or process waits here.
pub(crate) fn spawn_desktop_provider_if_current<T>(
    still_current: impl FnOnce() -> bool,
    spawn: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    spawn_under_desktop_lease(&DESKTOP_PROVIDER_LAUNCH_LEASE, still_current, spawn)
}

fn spawn_under_desktop_lease<T>(
    lease: &Mutex<()>, still_current: impl FnOnce() -> bool,
    spawn: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let _lease = lease.lock().map_err(|_| "Desktop launch lease unavailable.".to_string())?;
    if !still_current() {
        return Err("policy_unsupported: native SuperAgent launch was stopped or the desktop is shutting down.".into());
    }
    spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, TryLockError};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn shutdown_before_spawn_never_calls_the_launch_closure() {
        let lease = Mutex::new(());
        let shutdown = AtomicU8::new(0);
        assert!(begin_shutdown_under(&lease, &shutdown));
        let result = spawn_under_desktop_lease(&lease,
            || shutdown.load(Ordering::SeqCst) == 0,
            || -> Result<(), String> { panic!("launch after shutdown") });
        assert!(result.is_err());
    }

    #[test]
    fn shutdown_cannot_overtake_a_reserved_synchronous_spawn() {
        let lease = Mutex::new(());
        let shutdown = AtomicU8::new(0);
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let (attempted_tx, attempted_rx) = mpsc::channel();
        thread::scope(|scope| {
            let lease_ref = &lease;
            let shutdown_ref = &shutdown;
            let launch = scope.spawn(move || spawn_under_desktop_lease(lease_ref,
                || shutdown_ref.load(Ordering::SeqCst) == 0, || {
                    entered_tx.send(()).unwrap();
                    resume_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                    Ok(shutdown_ref.load(Ordering::SeqCst))
                }));
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let protected = matches!(lease.try_lock(), Err(TryLockError::WouldBlock));
            let exit = scope.spawn(|| {
                attempted_tx.send(()).unwrap();
                begin_shutdown_under(&lease, &shutdown)
            });
            attempted_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            resume_tx.send(()).unwrap();
            let observed = launch.join().unwrap().unwrap();
            assert!(exit.join().unwrap());
            assert!(protected, "physical launch ran without the shutdown lease");
            assert_eq!(observed, 0);
            assert_eq!(shutdown.load(Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn repeated_or_terminal_shutdown_is_not_a_new_transition() {
        let lease = Mutex::new(());
        let shutdown = AtomicU8::new(0);
        assert!(begin_shutdown_under(&lease, &shutdown));
        assert!(!begin_shutdown_under(&lease, &shutdown));
        shutdown.store(2, Ordering::SeqCst);
        assert!(!begin_shutdown_under(&lease, &shutdown));
        assert_eq!(shutdown.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn poisoned_lease_denies_launch_but_allows_shutdown() {
        let lease = Mutex::new(());
        let shutdown = AtomicU8::new(0);
        thread::scope(|scope| {
            assert!(scope.spawn(|| {
                let _guard = lease.lock().unwrap();
                panic!("poison the test lease");
            }).join().is_err());
        });
        let result = spawn_under_desktop_lease(&lease, || true,
            || -> Result<(), String> { panic!("launch with poisoned authority") });
        assert!(result.is_err());
        assert!(begin_shutdown_under(&lease, &shutdown));
        assert_eq!(shutdown.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn launch_failure_releases_lease_without_changing_shutdown() {
        let lease = Mutex::new(());
        let shutdown = AtomicU8::new(0);
        let result: Result<(), String> = spawn_under_desktop_lease(&lease,
            || true, || Err("spawn failed".into()));
        assert_eq!(result.unwrap_err(), "spawn failed");
        assert_eq!(shutdown.load(Ordering::SeqCst), 0);
        assert!(begin_shutdown_under(&lease, &shutdown));
    }

    #[cfg(unix)]
    #[test]
    fn disposable_native_child_launches_only_before_shutdown() {
        let shutdown = AtomicU8::new(0);
        let mut child = spawn_desktop_provider_if_current(
            || shutdown.load(Ordering::SeqCst) == 0,
            || std::process::Command::new("/bin/sh").args(["-c", "exit 0"])
                .spawn().map_err(|error| error.to_string()),
        ).unwrap();
        assert!(begin_desktop_shutdown(&shutdown));
        assert!(child.wait().unwrap().success());
        let rejected: Result<(), String> = spawn_desktop_provider_if_current(
            || shutdown.load(Ordering::SeqCst) == 0,
            || panic!("second process launched after shutdown"),
        );
        assert!(rejected.is_err());
    }
}
