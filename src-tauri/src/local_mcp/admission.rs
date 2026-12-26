//! Admission and revocation coordination shared with the contract harness.
use std::{collections::HashMap, sync::{Condvar, Mutex}};

#[derive(Default)]
pub(crate) struct AdmissionGate {
    lifecycle: Mutex<()>,
    state: Mutex<AdmissionState>,
    changed: Condvar,
}

/// An opaque generation reserved by the serialized listener lifecycle.
/// A connection must retain its original value rather than obtaining a fresh one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AdmissionEpoch(u64);

#[derive(Default)]
struct AdmissionState {
    enabled: bool,
    epoch: u64,
    epoch_exhausted: bool,
    blocked_clients: HashMap<String, usize>,
    active: HashMap<String, usize>,
    active_total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionError {
    #[cfg(any(target_os = "windows", test))]
    ServiceDisabled,
    #[cfg(any(target_os = "windows", test))]
    StaleConnection,
    #[cfg(any(target_os = "windows", test))]
    ClientBlocked,
    LockPoisoned,
}

impl std::fmt::Display for AdmissionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            #[cfg(any(target_os = "windows", test))]
            Self::ServiceDisabled => "service_disabled: app-wide local MCP is turned off.",
            #[cfg(any(target_os = "windows", test))]
            Self::StaleConnection => {
                "service_disabled: this local MCP connection was invalidated; reconnect."
            }
            #[cfg(any(target_os = "windows", test))]
            Self::ClientBlocked => {
                "client_not_granted: this Windows host client needs an owner grant in PandaCode."
            }
            Self::LockPoisoned => "Local MCP admission lock was poisoned.",
        })
    }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) struct AdmissionPermit<'a> {
    gate: &'a AdmissionGate,
    client_id: String,
}

#[cfg(any(target_os = "windows", test))]
impl Drop for AdmissionPermit<'_> {
    fn drop(&mut self) {
        let Ok(mut state) = self.gate.state.lock() else {
            return;
        };
        state.active_total = state.active_total.saturating_sub(1);
        let remove_client = if let Some(active) = state.active.get_mut(&self.client_id) {
            *active = active.saturating_sub(1);
            *active == 0
        } else {
            false
        };
        if remove_client {
            state.active.remove(&self.client_id);
        }
        self.gate.changed.notify_all();
    }
}

pub(crate) struct AdmissionBarrier<'a> {
    gate: &'a AdmissionGate,
    client_id: String,
}

impl AdmissionBarrier<'_> {
    pub(crate) fn wait_for_idle(&self) -> Result<(), AdmissionError> {
        let mut state = self
            .gate
            .state
            .lock()
            .map_err(|_| AdmissionError::LockPoisoned)?;
        while state.active.get(&self.client_id).copied().unwrap_or(0) != 0 {
            state = self
                .gate
                .changed
                .wait(state)
                .map_err(|_| AdmissionError::LockPoisoned)?;
        }
        Ok(())
    }
}

impl Drop for AdmissionBarrier<'_> {
    fn drop(&mut self) {
        let Ok(mut state) = self.gate.state.lock() else {
            return;
        };
        let remove_client = if let Some(blocks) = state.blocked_clients.get_mut(&self.client_id) {
            *blocks = blocks.saturating_sub(1);
            *blocks == 0
        } else {
            false
        };
        if remove_client {
            state.blocked_clients.remove(&self.client_id);
        }
        self.gate.changed.notify_all();
    }
}

impl AdmissionState {
    fn invalidate_epoch(&mut self) {
        if let Some(next) = self.epoch.checked_add(1) {
            self.epoch = next;
        } else {
            // Never wrap back around to a generation held by an old connection.
            self.epoch_exhausted = true;
        }
    }

    #[cfg(any(target_os = "windows", test))]
    fn check_connection(
        &self,
        epoch: AdmissionEpoch,
        app_enabled: bool,
    ) -> Result<(), AdmissionError> {
        if !self.enabled || !app_enabled || self.epoch_exhausted {
            return Err(AdmissionError::ServiceDisabled);
        }
        if self.epoch != epoch.0 {
            return Err(AdmissionError::StaleConnection);
        }
        Ok(())
    }
}

impl AdmissionGate {
    #[cfg(any(target_os = "windows", test))]
    pub(crate) fn validate_connection_epoch(
        &self,
        epoch: AdmissionEpoch,
        app_enabled: bool,
    ) -> Result<(), AdmissionError> {
        let state = self
            .state
            .lock()
            .map_err(|_| AdmissionError::LockPoisoned)?;
        state.check_connection(epoch, app_enabled)
    }

    #[cfg(any(target_os = "windows", test))]
    pub(crate) fn admit(
        &self,
        client_id: &str,
        app_enabled: bool,
        epoch: AdmissionEpoch,
    ) -> Result<AdmissionPermit<'_>, AdmissionError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| AdmissionError::LockPoisoned)?;
        state.check_connection(epoch, app_enabled)?;
        if state.blocked_clients.contains_key(client_id) {
            return Err(AdmissionError::ClientBlocked);
        }
        state.active_total += 1;
        *state.active.entry(client_id.to_owned()).or_default() += 1;
        Ok(AdmissionPermit {
            gate: self,
            client_id: client_id.to_owned(),
        })
    }

    pub(crate) fn block_client(
        &self,
        client_id: &str,
    ) -> Result<AdmissionBarrier<'_>, AdmissionError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| AdmissionError::LockPoisoned)?;
        *state
            .blocked_clients
            .entry(client_id.to_owned())
            .or_default() += 1;
        Ok(AdmissionBarrier {
            gate: self,
            client_id: client_id.to_owned(),
        })
    }

    pub(crate) fn transition<R>(
        &self,
        enabled: bool,
        action: impl FnOnce(Option<AdmissionEpoch>) -> Result<R, String>,
    ) -> Result<R, String> {
        let _lifecycle = self
            .lifecycle
            .lock()
            .map_err(|_| "Local MCP lifecycle lock was poisoned.")?;
        if enabled {
            let (epoch, was_enabled) = {
                let state = self
                    .state
                    .lock()
                    .map_err(|_| "Local MCP admission lock was poisoned.")?;
                if state.epoch_exhausted {
                    return Err("Local MCP connection generation exhausted; restart PandaCode before enabling.".into());
                }
                (AdmissionEpoch(state.epoch), state.enabled)
            };
            // Reserve the generation for this listener before launching it, but
            // do not allow admission until the enable action has succeeded.
            let result = action(Some(epoch));
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Local MCP admission lock was poisoned.")?;
            if result.is_ok() {
                state.enabled = true;
            } else if !was_enabled {
                // A failed start may have handed the reserved generation to a
                // listener. It must not be revived by a subsequent enable.
                state.invalidate_epoch();
            }
            self.changed.notify_all();
            return result;
        }

        let mut state = self
            .state
            .lock()
            .map_err(|_| "Local MCP admission lock was poisoned.")?;
        if state.enabled {
            state.enabled = false;
            state.invalidate_epoch();
        }
        self.changed.notify_all();
        while state.active_total != 0 {
            state = self
                .changed
                .wait(state)
                .map_err(|_| "Local MCP admission lock was poisoned.")?;
        }
        drop(state);
        action(None)
    }

    #[cfg(test)]
    pub(crate) fn wait_for_enabled_for_test(&self, enabled: bool) {
        let mut state = self.state.lock().expect("admission state lock");
        while state.enabled != enabled {
            state = self.changed.wait(state).expect("admission state lock");
        }
    }

    #[cfg(test)]
    pub(crate) fn lifecycle_is_locked_for_test(&self) -> bool {
        match self.lifecycle.try_lock() {
            Ok(_guard) => false,
            Err(std::sync::TryLockError::WouldBlock) => true,
            Err(std::sync::TryLockError::Poisoned(_)) => true,
        }
    }
}

#[cfg(test)]
mod epoch_tests {
    use super::*;
    use std::sync::{mpsc, Arc};
    use std::thread;
    use std::time::Duration;

    fn enable(gate: &AdmissionGate) -> AdmissionEpoch {
        gate.transition(true, |epoch| Ok(epoch.expect("enable reserves an epoch")))
            .unwrap()
    }

    #[test]
    fn disabling_invalidates_a_connection_permanently_but_repeated_enable_does_not() {
        let gate = AdmissionGate::default();
        let old = gate.transition(true, |epoch| {
            let epoch = epoch.expect("enable reserves an epoch");
            assert_eq!(
                gate.validate_connection_epoch(epoch, true),
                Err(AdmissionError::ServiceDisabled)
            );
            Ok(epoch)
        }).unwrap();
        assert_eq!(enable(&gate), old);
        assert!(gate.validate_connection_epoch(old, true).is_ok());
        drop(gate.admit("host", true, old).unwrap());

        gate.transition(false, |epoch| {
            assert!(epoch.is_none());
            Ok(())
        }).unwrap();
        assert_eq!(
            gate.validate_connection_epoch(old, true),
            Err(AdmissionError::ServiceDisabled)
        );
        let disabled_epoch = gate.state.lock().unwrap().epoch;
        gate.transition(false, |_| Ok(())).unwrap();
        assert_eq!(gate.state.lock().unwrap().epoch, disabled_epoch);

        let fresh = enable(&gate);
        assert_ne!(old, fresh);
        assert_eq!(
            gate.validate_connection_epoch(old, true),
            Err(AdmissionError::StaleConnection)
        );
        assert!(matches!(
            gate.admit("host", true, old),
            Err(AdmissionError::StaleConnection)
        ));
        assert!(matches!(
            gate.admit("host", false, fresh),
            Err(AdmissionError::ServiceDisabled)
        ));
        let barrier = gate.block_client("host").unwrap();
        assert!(matches!(
            gate.admit("host", true, fresh),
            Err(AdmissionError::ClientBlocked)
        ));
        barrier.wait_for_idle().unwrap();
        drop(barrier);
        drop(gate.admit("host", true, fresh).unwrap());
    }

    #[test]
    fn failed_initial_enable_never_authorizes_its_reserved_connection() {
        let gate = AdmissionGate::default();
        let mut failed_epoch = None;
        assert!(gate.transition(true, |epoch| {
            failed_epoch = epoch;
            assert_eq!(
                gate.validate_connection_epoch(epoch.unwrap(), true),
                Err(AdmissionError::ServiceDisabled)
            );
            Err::<(), _>("fixture enable failure".into())
        }).is_err());
        let failed = failed_epoch.unwrap();
        let fresh = enable(&gate);
        assert_eq!(
            gate.validate_connection_epoch(failed, true),
            Err(AdmissionError::StaleConnection)
        );
        assert!(matches!(
            gate.admit("host", true, failed),
            Err(AdmissionError::StaleConnection)
        ));
        drop(gate.admit("host", true, fresh).unwrap());
    }

    #[test]
    fn disable_drains_existing_permits_without_reopening_old_connections() {
        let gate = Arc::new(AdmissionGate::default());
        let old = enable(&gate);
        let admitted = gate.admit("host", true, old).unwrap();
        let (stopped_tx, stopped_rx) = mpsc::channel();
        let disable_gate = Arc::clone(&gate);
        let disable = thread::spawn(move || {
            disable_gate.transition(false, |_| {
                stopped_tx.send(()).unwrap();
                Ok(())
            }).unwrap();
        });
        gate.wait_for_enabled_for_test(false);
        assert!(gate.lifecycle_is_locked_for_test());
        assert!(matches!(
            gate.admit("host", true, old),
            Err(AdmissionError::ServiceDisabled)
        ));
        assert!(stopped_rx.try_recv().is_err(), "listener stopped before active permit drained");
        drop(admitted);
        stopped_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        disable.join().unwrap();

        let fresh = enable(&gate);
        assert!(matches!(
            gate.admit("host", true, old),
            Err(AdmissionError::StaleConnection)
        ));
        drop(gate.admit("host", true, fresh).unwrap());
    }

    #[test]
    fn exhausted_generation_disables_and_never_reuses_a_token() {
        let gate = AdmissionGate::default();
        gate.state.lock().unwrap().epoch = u64::MAX;
        let last = enable(&gate);
        drop(gate.admit("host", true, last).unwrap());
        gate.transition(false, |_| Ok(())).unwrap();
        assert_eq!(
            gate.validate_connection_epoch(last, true),
            Err(AdmissionError::ServiceDisabled)
        );
        assert!(gate.transition::<()>(true, |_| panic!("exhausted listener must not start")).is_err());
        assert!(matches!(
            gate.admit("host", true, last),
            Err(AdmissionError::ServiceDisabled)
        ));
    }
}
