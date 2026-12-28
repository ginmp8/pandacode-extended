//! Owner-visible, fail-closed state for the Windows named-pipe listener.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ListenerAvailability {
    #[default]
    Disabled,
    Starting,
    Retrying,
    Ready,
    Ended,
}

impl ListenerAvailability {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Starting => "starting",
            Self::Retrying => "retrying",
            Self::Ready => "ready",
            Self::Ended => "ended",
        }
    }
}

pub(crate) struct ListenerState<E> {
    epoch: Option<E>,
    availability: ListenerAvailability,
}

impl<E> Default for ListenerState<E> {
    fn default() -> Self {
        Self {
            epoch: None,
            availability: ListenerAvailability::Disabled,
        }
    }
}

impl<E: Copy + Eq> ListenerState<E> {
    pub(crate) fn begin(&mut self, epoch: E) {
        self.epoch = Some(epoch);
        self.availability = ListenerAvailability::Starting;
    }

    pub(crate) fn update(&mut self, epoch: E, availability: ListenerAvailability) -> bool {
        if self.epoch != Some(epoch)
            || availability == ListenerAvailability::Disabled
            || self.availability == ListenerAvailability::Ended
        {
            return false;
        }
        self.availability = availability;
        true
    }

    pub(crate) fn disable(&mut self) {
        self.epoch = None;
        self.availability = ListenerAvailability::Disabled;
    }

    pub(crate) fn snapshot(&self, enabled: bool) -> ListenerAvailability {
        if !enabled {
            ListenerAvailability::Disabled
        } else {
            self.availability
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_labels_are_explicit_and_disabled_overrides_ready() {
        assert_eq!(ListenerAvailability::Disabled.as_str(), "disabled");
        assert_eq!(ListenerAvailability::Starting.as_str(), "starting");
        assert_eq!(ListenerAvailability::Retrying.as_str(), "retrying");
        assert_eq!(ListenerAvailability::Ready.as_str(), "ready");
        assert_eq!(ListenerAvailability::Ended.as_str(), "ended");
        let mut state = ListenerState::default();
        state.begin(1);
        assert!(state.update(1, ListenerAvailability::Ready));
        assert_eq!(state.snapshot(false), ListenerAvailability::Disabled);
    }

    #[test]
    fn listener_status_tracks_creation_retry_recovery_and_disable() {
        let mut state = ListenerState::default();
        assert_eq!(state.snapshot(true), ListenerAvailability::Disabled);
        state.begin(4);
        assert_eq!(state.snapshot(true), ListenerAvailability::Starting);
        assert!(state.update(4, ListenerAvailability::Retrying));
        assert_eq!(state.snapshot(true), ListenerAvailability::Retrying);
        assert!(state.update(4, ListenerAvailability::Ready));
        assert_eq!(state.snapshot(true), ListenerAvailability::Ready);
        state.disable();
        assert_eq!(state.snapshot(true), ListenerAvailability::Disabled);
    }

    #[test]
    fn old_listener_cannot_change_new_epoch_or_restore_readiness_after_end() {
        let mut state = ListenerState::default();
        state.begin(8);
        assert!(state.update(8, ListenerAvailability::Ready));
        assert!(state.update(8, ListenerAvailability::Ended));
        assert!(!state.update(8, ListenerAvailability::Ready));
        state.begin(9);
        assert_eq!(state.snapshot(true), ListenerAvailability::Starting);
        assert!(!state.update(8, ListenerAvailability::Ready));
        assert_eq!(state.snapshot(true), ListenerAvailability::Starting);
    }
}
