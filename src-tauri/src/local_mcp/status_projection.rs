//! Pure projection of native live state into the local MCP status contract.
use serde_json::{json, Value};

pub(super) const MAX_PENDING_DECISIONS: usize = 64;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct LiveState {
    pub live: bool,
    pub waiting_for_input: bool,
    pub has_pending_approvals: bool,
}

pub(super) struct Projection {
    pub execution_state: String,
    pub pending: Vec<Value>,
    pub total: usize,
    pub omitted: usize,
}

pub(super) fn project(
    owned: bool,
    stop_requested: bool,
    native_status: &str,
    settled_status: &str,
    states: &[(&str, LiveState)],
) -> Projection {
    let live = states.iter().any(|(_, state)| state.live);
    let waiting = owned && states.iter().any(|(_, state)| state.waiting_for_input);
    let approval = owned && states.iter().any(|(_, state)| state.has_pending_approvals);
    let execution_state =
        if stop_requested && (live || matches!(native_status, "running" | "waiting")) {
            "cancelling".to_owned()
        } else if waiting {
            "waiting_for_input".to_owned()
        } else if approval {
            "approval_required".to_owned()
        } else if live {
            "running".to_owned()
        } else {
            settled_status.to_owned()
        };
    let mut all = Vec::new();
    let mut total = 0;
    for (id, state) in states {
        if !owned {
            continue;
        }
        if state.waiting_for_input {
            total += 1;
            if all.len() < MAX_PENDING_DECISIONS {
                all.push(json!({"sessionId":id,"state":"waiting_for_input"}));
            }
        }
        if state.has_pending_approvals {
            total += 1;
            if all.len() < MAX_PENDING_DECISIONS {
                all.push(json!({"sessionId":id,"state":"approval_required"}));
            }
        }
    }
    Projection {
        execution_state,
        pending: all,
        total,
        omitted: total.saturating_sub(MAX_PENDING_DECISIONS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_owned_session_exposes_independent_input_and_approval_decisions() {
        let states = [(
            "session-a",
            LiveState {
                live: true,
                waiting_for_input: true,
                has_pending_approvals: true,
            },
        )];
        let projection = project(true, false, "running", "running", &states);
        assert_eq!(
            projection.pending,
            vec![
                json!({"sessionId":"session-a","state":"waiting_for_input"}),
                json!({"sessionId":"session-a","state":"approval_required"}),
            ]
        );
        assert_eq!(projection.execution_state, "waiting_for_input");
    }

    #[test]
    fn canonical_state_precedence_and_unowned_visibility_are_stable() {
        let both = [(
            "s",
            LiveState {
                live: true,
                waiting_for_input: true,
                has_pending_approvals: true,
            },
        )];
        assert_eq!(
            project(true, true, "running", "running", &both).execution_state,
            "cancelling"
        );
        assert_eq!(
            project(true, false, "running", "running", &both).execution_state,
            "waiting_for_input"
        );
        let approval = [(
            "s",
            LiveState {
                live: true,
                waiting_for_input: false,
                has_pending_approvals: true,
            },
        )];
        assert_eq!(
            project(true, false, "running", "running", &approval).execution_state,
            "approval_required"
        );
        let running = [(
            "s",
            LiveState {
                live: true,
                ..LiveState::default()
            },
        )];
        assert_eq!(
            project(true, false, "completed", "completed", &running).execution_state,
            "running"
        );
        assert_eq!(
            project(false, false, "completed", "completed", &both).execution_state,
            "running"
        );
        assert!(project(false, false, "completed", "completed", &both).pending.is_empty());
        assert_eq!(
            project(true, false, "turn_completed", "turn_completed", &[]).execution_state,
            "turn_completed"
        );
        // Native raw running/waiting remains cancelling even if the saved stage is completed.
        assert_eq!(
            project(true, true, "running", "completed", &[]).execution_state,
            "cancelling"
        );
        assert_eq!(
            project(true, true, "waiting", "completed", &[]).execution_state,
            "cancelling"
        );

    }

    #[test]
    fn omitted_input_still_sets_canonical_state() {
        let ids = (0..=MAX_PENDING_DECISIONS).map(|n| format!("s{n:03}")).collect::<Vec<_>>();
        let mut states = ids[..MAX_PENDING_DECISIONS].iter().map(|id| (id.as_str(), LiveState {
            live: true, has_pending_approvals: true, waiting_for_input: false,
        })).collect::<Vec<_>>();
        states.push((ids[MAX_PENDING_DECISIONS].as_str(), LiveState {
            live: true, waiting_for_input: true, has_pending_approvals: false,
        }));
        let projection = project(true, false, "running", "running", &states);
        assert_eq!(projection.execution_state, "waiting_for_input");
        assert_eq!(projection.omitted, 1);
        assert_eq!(projection.total, MAX_PENDING_DECISIONS + 1);
        assert!(projection.pending.iter().all(|item| item["state"] == "approval_required"));
    }

    #[test]
    fn pending_preview_is_bounded_with_exact_total_and_omitted_count() {
        let ids = (0..100).map(|n| format!("s{n:03}")).collect::<Vec<_>>();
        let states = ids.iter()
            .map(|id| {
                (
                    id.as_str(),
                    LiveState {
                        live: true,
                        waiting_for_input: true,
                        has_pending_approvals: true,
                    },
                )
            })
            .collect::<Vec<_>>();
        let projection = project(true, false, "idle", "idle", &states);
        assert_eq!(projection.execution_state, "waiting_for_input");
        assert_eq!(projection.pending.len(), MAX_PENDING_DECISIONS);
        assert_eq!(projection.total, 200);
        assert_eq!(projection.omitted, 200 - MAX_PENDING_DECISIONS);
        assert_eq!(projection.pending[0]["sessionId"], "s000");
        assert_eq!(projection.pending[1]["state"], "approval_required");
    }
}
