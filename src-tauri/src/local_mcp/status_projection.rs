//! Pure projection of native live state into the local MCP status contract.
use serde_json::{json, Value};

use super::task_contract::MAX_PENDING_DECISIONS;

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
    project_page(owned, stop_requested, native_status, settled_status, states, 0, MAX_PENDING_DECISIONS)
}

pub(super) fn project_page(
    owned: bool,
    stop_requested: bool,
    native_status: &str,
    settled_status: &str,
    states: &[(&str, LiveState)],
    offset: usize,
    limit: usize,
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
    for (id, state) in states {
        if !owned {
            continue;
        }
        if state.waiting_for_input {
            all.push(json!({"sessionId":id,"state":"waiting_for_input"}));
        }
        if state.has_pending_approvals {
            all.push(json!({"sessionId":id,"state":"approval_required"}));
        }
    }
    let total = all.len();
    let pending = all.into_iter().skip(offset).take(limit).collect::<Vec<_>>();
    Projection {
        execution_state,
        pending,
        total,
        omitted: total.saturating_sub(offset.saturating_add(limit)),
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

    #[test]
    fn decision_pages_reach_past_legacy_cap_and_report_live_page_bounds() {
        let ids = (0..40).map(|n| format!("session-{n:02}")).collect::<Vec<_>>();
        let states = ids.iter().map(|id| (id.as_str(), LiveState {
            live: true, waiting_for_input: true, has_pending_approvals: true,
        })).collect::<Vec<_>>();
        let second = project_page(true, false, "running", "running", &states, 64, 16);
        assert_eq!(second.total, 80);
        assert_eq!(second.pending.len(), 16);
        assert_eq!(second.pending[0], json!({"sessionId":"session-32","state":"waiting_for_input"}));
        assert_eq!(second.omitted, 0);
        let exact_legacy_boundary = project_page(true, false, "running", "running", &states, 0, 64);
        assert_eq!(exact_legacy_boundary.pending.len(), 64);
        assert_eq!(exact_legacy_boundary.total, 80);
        assert_eq!(exact_legacy_boundary.omitted, 16);
        let boundary = project_page(true, false, "running", "running", &states, 79, 1);
        assert_eq!(boundary.pending, vec![json!({"sessionId":"session-39","state":"approval_required"})]);
        assert_eq!(boundary.omitted, 0);
        let beyond = project_page(true, false, "running", "running", &states, 80, 8);
        assert!(beyond.pending.is_empty());
        assert_eq!(beyond.total, 80);
        assert_eq!(beyond.omitted, 0);
        let empty = project_page(true, false, "running", "running", &[], 0, 8);
        assert_eq!(empty.total, 0);
        assert!(empty.pending.is_empty());
        let exactly_full = project_page(true, false, "running", "running", &states[..32], 0, 64);
        assert_eq!(exactly_full.pending.len(), 64);
        assert_eq!(exactly_full.total, 64);
        assert_eq!(exactly_full.omitted, 0);
    }

    #[test]
    fn legacy_projection_matches_the_default_page() {
        let states = [
            ("session-a", LiveState { live: true, waiting_for_input: true, has_pending_approvals: true }),
            ("session-b", LiveState { live: true, waiting_for_input: false, has_pending_approvals: true }),
        ];
        let legacy = project(true, false, "running", "running", &states);
        let default_page = project_page(true, false, "running", "running", &states, 0, MAX_PENDING_DECISIONS);
        assert_eq!(legacy.execution_state, default_page.execution_state);
        assert_eq!(legacy.pending, default_page.pending);
        assert_eq!(legacy.total, default_page.total);
        assert_eq!(legacy.omitted, default_page.omitted);
    }

    #[test]
    fn page_slicing_keeps_same_session_rows_distinct_and_unowned_has_no_counts() {
        let states = [("session-a", LiveState { live: true, waiting_for_input: true, has_pending_approvals: true })];
        let approval = project_page(true, false, "running", "running", &states, 1, 1);
        assert_eq!(approval.pending, vec![json!({"sessionId":"session-a","state":"approval_required"})]);
        let unowned = project_page(false, false, "completed", "completed", &states, 0, 1);
        assert!(unowned.pending.is_empty());
        assert_eq!(unowned.total, 0);
        assert_eq!(unowned.omitted, 0);
        assert_eq!(unowned.execution_state, "running");
    }
}
