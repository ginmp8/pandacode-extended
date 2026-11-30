//! Agents registry lock tracking, extracted from the upstream run-request module.
//! Keep worker approval behavior independent until its authorization contracts are reconciled.
use super::{storage::Store, Result, RunningAgent};
use std::{collections::HashMap, sync::Mutex};

/// The agents registry's guard. Debug builds count it per thread so `record_request_event` can
/// assert the sink never runs under the lock; release builds use the plain guard.
#[cfg(not(debug_assertions))]
pub(crate) type RegistryGuard<'a> = std::sync::MutexGuard<'a, HashMap<String, RunningAgent>>;

#[cfg(debug_assertions)]
thread_local! {
    static REGISTRY_HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(debug_assertions)]
pub(crate) struct RegistryGuard<'a>(std::sync::MutexGuard<'a, HashMap<String, RunningAgent>>);

#[cfg(debug_assertions)]
impl<'a> RegistryGuard<'a> {
    fn new(guard: std::sync::MutexGuard<'a, HashMap<String, RunningAgent>>) -> Self {
        REGISTRY_HELD.with(|held| held.set(held.get() + 1));
        Self(guard)
    }
}

#[cfg(debug_assertions)]
impl Drop for RegistryGuard<'_> {
    fn drop(&mut self) {
        REGISTRY_HELD.with(|held| held.set(held.get().saturating_sub(1)));
    }
}

#[cfg(debug_assertions)]
impl std::ops::Deref for RegistryGuard<'_> {
    type Target = HashMap<String, RunningAgent>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(debug_assertions)]
impl std::ops::DerefMut for RegistryGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// Whether this thread holds the agents registry through `lock_agents` (debug builds).
#[cfg(debug_assertions)]
pub(crate) fn registry_held() -> bool {
    REGISTRY_HELD.with(|held| held.get() > 0)
}

/// Locks the agents registry; in debug builds the guard marks this thread as its holder.
pub(crate) fn lock_agents(agents: &Mutex<HashMap<String, RunningAgent>>) -> std::sync::LockResult<RegistryGuard<'_>> {
    #[cfg(debug_assertions)]
    return match agents.lock() {
        Ok(guard) => Ok(RegistryGuard::new(guard)),
        Err(poison) => Err(std::sync::PoisonError::new(RegistryGuard::new(poison.into_inner()))),
    };
    #[cfg(not(debug_assertions))]
    agents.lock()
}

/// The store's guard from `lock_store`. Debug builds count it per thread so the remote state's
/// lock can assert it is never taken while the store is (remote code locks remote, then store).
#[cfg(not(debug_assertions))]
pub(crate) type StoreGuard<'a> = std::sync::MutexGuard<'a, Store>;

#[cfg(debug_assertions)]
thread_local! {
    static STORE_HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(debug_assertions)]
pub(crate) struct StoreGuard<'a>(std::sync::MutexGuard<'a, Store>);

#[cfg(debug_assertions)]
impl Drop for StoreGuard<'_> {
    fn drop(&mut self) {
        STORE_HELD.with(|held| held.set(held.get().saturating_sub(1)));
    }
}

#[cfg(debug_assertions)]
impl std::ops::Deref for StoreGuard<'_> {
    type Target = Store;
    fn deref(&self) -> &Store {
        &self.0
    }
}

/// Whether this thread holds the store through `lock_store` (debug builds).
#[cfg(debug_assertions)]
pub(crate) fn store_held() -> bool {
    STORE_HELD.with(|held| held.get() > 0)
}

/// Locks the store; in debug builds the guard marks this thread as its holder. Used where the
/// remote state is read nearby (ponytail: only those paths are tracked, not every store lock).
pub(crate) fn lock_store(store: &Mutex<Store>) -> Result<StoreGuard<'_>> {
    let guard = store.lock().map_err(|e| e.to_string())?;
    #[cfg(debug_assertions)]
    {
        STORE_HELD.with(|held| held.set(held.get() + 1));
        Ok(StoreGuard(guard))
    }
    #[cfg(not(debug_assertions))]
    Ok(guard)
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    #[test]
    fn the_registry_guard_marks_only_its_own_thread() {
        let registry: Mutex<HashMap<String, RunningAgent>> = Mutex::default();
        assert!(!registry_held());
        let guard = lock_agents(&registry).unwrap();
        assert!(registry_held());
        assert!(std::thread::spawn(|| !registry_held()).join().unwrap(), "another thread is not marked");
        drop(guard);
        assert!(!registry_held());
    }

}
