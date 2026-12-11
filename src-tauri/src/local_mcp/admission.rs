//! Admission and revocation coordination shared with the contract harness.
use std::{collections::HashMap, sync::{Condvar, Mutex}};

#[derive(Default)]
pub(crate) struct AdmissionGate {
    lifecycle: Mutex<()>,
    state: Mutex<AdmissionState>,
    changed: Condvar,
}

#[derive(Default)]
struct AdmissionState {
    enabled: bool,
    blocked_clients: HashMap<String, usize>,
    active: HashMap<String, usize>,
    active_total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmissionError {
    #[cfg(any(target_os = "windows", test))]
    ServiceDisabled,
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

impl AdmissionGate {
    #[cfg(any(target_os = "windows", test))]
    pub(crate) fn admit(
        &self,
        client_id: &str,
        app_enabled: bool,
    ) -> Result<AdmissionPermit<'_>, AdmissionError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| AdmissionError::LockPoisoned)?;
        if !state.enabled || !app_enabled {
            return Err(AdmissionError::ServiceDisabled);
        }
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
        action: impl FnOnce() -> Result<R, String>,
    ) -> Result<R, String> {
        let _lifecycle = self
            .lifecycle
            .lock()
            .map_err(|_| "Local MCP lifecycle lock was poisoned.")?;
        if enabled {
            let result = action()?;
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Local MCP admission lock was poisoned.")?;
            state.enabled = true;
            self.changed.notify_all();
            return Ok(result);
        }

        let mut state = self
            .state
            .lock()
            .map_err(|_| "Local MCP admission lock was poisoned.")?;
        state.enabled = false;
        self.changed.notify_all();
        while state.active_total != 0 {
            state = self
                .changed
                .wait(state)
                .map_err(|_| "Local MCP admission lock was poisoned.")?;
        }
        drop(state);
        action()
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
