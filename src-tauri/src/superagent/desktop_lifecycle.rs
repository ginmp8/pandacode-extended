//! Desktop window lifetime for native SuperAgent assignments, not ordinary tasks.
use std::sync::Mutex;

/// This lock never protects SQLite, the agent registry, a window operation,
/// or process shutdown. The UI updates it before starting background cleanup.
#[derive(Default)]
pub(crate) struct DesktopGate(Mutex<WindowIntent>);

#[derive(Default)]
struct WindowIntent {
    open: bool,
    epoch: u64,
    draining: Option<u64>,
}

impl DesktopGate {
    pub(crate) fn allows_work(&self) -> bool {
        self.0.lock().is_ok_and(|s| s.open && s.draining.is_none())
    }

    pub(crate) fn show(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.open = true;
        }
    }

    pub(crate) fn close(&self) -> Option<u64> {
        let mut state = self.0.lock().ok()?;
        state.open = false;
        state.epoch = state.epoch.checked_add(1)?;
        let epoch = state.epoch;
        state.draining = Some(epoch);
        Some(epoch)
    }

    pub(crate) fn drain_epoch(&self) -> Option<u64> {
        self.0.lock().ok()?.draining
    }

    pub(crate) fn settled(&self, epoch: u64) {
        if let Ok(mut state) = self.0.lock() {
            if state.draining == Some(epoch) {
                state.draining = None;
            }
        }
    }

    pub(crate) fn hide_if_still_closed(&self, epoch: u64) -> bool {
        self.0.lock().is_ok_and(|s| !s.open && s.epoch == epoch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_closed_and_reopen_cannot_overtake_pending_interrupts() {
        let gate = DesktopGate::default();
        assert!(!gate.allows_work());
        gate.show();
        assert!(gate.allows_work());
        let close = gate.close().unwrap();
        assert!(gate.hide_if_still_closed(close));
        gate.show();
        assert!(!gate.hide_if_still_closed(close));
        assert!(!gate.allows_work());
        gate.settled(close);
        assert!(gate.allows_work());
    }

    #[test]
    fn outdated_cleanup_cannot_activate_a_later_window_generation() {
        let gate = DesktopGate::default();
        gate.show();
        let first = gate.close().unwrap();
        gate.show();
        let newest = gate.close().unwrap();
        gate.show();
        gate.settled(first);
        assert_eq!(gate.drain_epoch(), Some(newest));
        assert!(!gate.allows_work());
        gate.settled(newest);
        assert!(gate.allows_work());
    }

    #[test]
    fn completing_cleanup_does_not_open_the_window() {
        let gate = DesktopGate::default();
        gate.show();
        let close = gate.close().unwrap();
        gate.settled(close);
        assert!(!gate.allows_work());
        assert!(gate.hide_if_still_closed(close));
    }
}
