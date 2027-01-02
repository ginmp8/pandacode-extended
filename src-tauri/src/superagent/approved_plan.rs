//! Reviewable, exact-version WorkItem proposals for the native SuperAgent.
//!
//! This module does not issue execution permission, call providers, mutate
//! storage, or represent a Council verdict. The native caller must derive
//! the binding from its current authorized Ticket, evidence and checkout;
//! never deserialize that binding from a renderer or a model response.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const MAX_PLAN_BYTES: usize = 16 * 1024;
const MAX_ITEMS: usize = 16;
const MAX_ID_BYTES: usize = 128;
const DOMAIN: &[u8] = b"pandacode.superagent.reviewable-work-item-plan.v1";

pub(super) type PlanDigest = [u8; 32];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PlanBinding {
    pub(super) ticket_id: String,
    pub(super) ticket_revision: i64,
    pub(super) policy_revision: i64,
    /// Digest of the originally issued native mandate identity and scope.
    /// Callers must never persist the raw mandate secret in review records.
    pub(super) mandate_sha256: PlanDigest,
    pub(super) coordinator_assignment_id: String,
    /// The persisted revision of the exact evidence read by the reviewer.
    pub(super) evidence_revision: i64,
    pub(super) evidence_sha256: PlanDigest,
    pub(super) project_id: String,
    /// A native fingerprint of the authorized checkout identity. It must be
    /// derived from a resolved checkout, never from a request-supplied path.
    pub(super) checkout_identity_sha256: PlanDigest,
    /// Exact authorized Git object, not a moving branch, tag, or other ref.
    pub(super) checkout_commit: String,
    /// The read-only #163 baseline pins one Worker; no route switching here.
    pub(super) worker_bot_id: String,
    /// Supplied by the trusted native policy, not by the proposal or review.
    pub(super) max_work_items: u8,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PlanError {
    InvalidBinding,
    PlanTooLarge,
    InvalidJson,
    ItemLimit,
    InvalidItem,
    DuplicateId,
    UnauthorizedWorker,
    InvalidDependency,
    MissingDependency,
    Cycle,
    StaleBinding,
    ReviewMismatch,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FrozenPlan {
    binding: PlanBinding,
    review_sha256: PlanDigest,
}

impl FrozenPlan {
    pub(super) fn review_sha256(&self) -> PlanDigest {
        self.review_sha256
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct WorkItem {
    pub(super) request_key: String,
    pub(super) summary: String,
    pub(super) parent_request_key: Option<String>,
    #[serde(default)]
    pub(super) dependency_request_keys: Vec<String>,
    pub(super) worker_bot_id: String,
    pub(super) routing_reason: String,
}

/// A validated match to the exact frozen review, not a mandate/assignment.
/// A native writer still needs reviewed actor provenance, transactional
/// revision CAS, the checkout lease, and every existing execution guard.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct AcceptedPlan {
    work_items: Vec<WorkItem>,
}

impl AcceptedPlan {
    /// Stable topological order; the original dependency keys are retained.
    pub(super) fn work_items(&self) -> &[WorkItem] {
        &self.work_items
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_BYTES && id.bytes().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.')
    })
}

fn valid_text(s: &str, limit: usize) -> bool {
    !s.is_empty() && s.len() <= limit && s.trim() == s && !s.chars().any(char::is_control)
}

fn validate_binding(binding: &PlanBinding) -> Result<(), PlanError> {
    if ![
        binding.ticket_id.as_str(),
        binding.coordinator_assignment_id.as_str(),
        binding.project_id.as_str(),
        binding.worker_bot_id.as_str(),
    ].iter().all(|id| valid_id(id))
        || binding.ticket_revision < 0
        || binding.policy_revision < 0
        || binding.evidence_revision < 0
        || binding.evidence_revision > binding.ticket_revision
        || binding.mandate_sha256 == [0; 32]
        || binding.evidence_sha256 == [0; 32]
        || binding.checkout_identity_sha256 == [0; 32]
        || !matches!(binding.checkout_commit.len(), 40 | 64)
        || !binding.checkout_commit.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || binding.checkout_commit.bytes().all(|b| b==b'0')
        || !(1..=MAX_ITEMS).contains(&usize::from(binding.max_work_items))
    {
        return Err(PlanError::InvalidBinding);
    }
    Ok(())
}

fn framed(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn review_digest(binding: &PlanBinding, raw: &[u8]) -> PlanDigest {
    let mut hash = Sha256::new();
    framed(&mut hash, DOMAIN);
    framed(&mut hash, binding.ticket_id.as_bytes());
    framed(&mut hash, &binding.ticket_revision.to_be_bytes());
    framed(&mut hash, &binding.policy_revision.to_be_bytes());
    framed(&mut hash, &binding.mandate_sha256);
    framed(&mut hash, binding.coordinator_assignment_id.as_bytes());
    framed(&mut hash, &binding.evidence_revision.to_be_bytes());
    framed(&mut hash, &binding.evidence_sha256);
    framed(&mut hash, binding.project_id.as_bytes());
    framed(&mut hash, &binding.checkout_identity_sha256);
    framed(&mut hash, binding.checkout_commit.as_bytes());
    framed(&mut hash, binding.worker_bot_id.as_bytes());
    framed(&mut hash, &[binding.max_work_items]);
    framed(&mut hash, raw);
    hash.finalize().into()
}

fn decode_and_sort(raw: &[u8], binding: &PlanBinding) -> Result<Vec<WorkItem>, PlanError> {
    if raw.len() > MAX_PLAN_BYTES {
        return Err(PlanError::PlanTooLarge);
    }

    let mut by_key = BTreeMap::new();
    let items: Vec<WorkItem> = serde_json::from_slice(raw).map_err(|_| PlanError::InvalidJson)?;
    if items.is_empty() || items.len() > usize::from(binding.max_work_items) {
        return Err(PlanError::ItemLimit);
    }

    for item in items {
        if !valid_id(&item.request_key) || !valid_text(&item.summary, 1000)
            || !valid_text(&item.routing_reason, 512)
        {
            return Err(PlanError::InvalidItem);
        }
        if item.worker_bot_id != binding.worker_bot_id {
            return Err(PlanError::UnauthorizedWorker);
        }
        let parent_edge = if item.parent_request_key.is_some() { 1 } else { 0 };
        if item.dependency_request_keys.len() + parent_edge >= MAX_ITEMS {
            return Err(PlanError::InvalidDependency);
        }
        if by_key.insert(item.request_key.clone(), item).is_some() {
            return Err(PlanError::DuplicateId);
        }
    }

    let mut dependencies = BTreeMap::<String, BTreeSet<String>>::new();
    for (key, item) in &by_key {
        let mut seen = BTreeSet::new();
        for dependency in item.parent_request_key.iter().chain(item.dependency_request_keys.iter()) {
            if dependency == key || !valid_id(dependency) || !seen.insert(dependency.clone()) {
                return Err(PlanError::InvalidDependency);
            }
            if !by_key.contains_key(dependency) {
                return Err(PlanError::MissingDependency);
            }
        }
        dependencies.insert(key.clone(), seen);
    }

    let mut ordered = Vec::with_capacity(by_key.len());
    while let Some(next) = dependencies.iter()
        .find_map(|(key, predecessors)| predecessors.is_empty().then(|| key.clone()))
    {
        dependencies.remove(&next);
        // Both maps are populated from the same validated keys.
        ordered.push(by_key.remove(&next).ok_or(PlanError::InvalidDependency)?);
        for predecessors in dependencies.values_mut() {
            predecessors.remove(&next);
        }
    }

    if !dependencies.is_empty() {
        return Err(PlanError::Cycle);
    }
    Ok(ordered)
}

/// Capture the proposal shown by the trusted review path, before review.
/// Store its original raw bytes and exact binding; a preview cannot approve it.
pub(super) fn freeze_reviewable_plan(raw: &[u8], binding: &PlanBinding) -> Result<FrozenPlan, PlanError> {
    validate_binding(binding)?;
    decode_and_sort(raw, binding)?;
    Ok(FrozenPlan { binding: binding.clone(), review_sha256: review_digest(binding, raw) })
}

/// Check a receipt from the already-authenticated native review action
/// against the prior frozen plan plus a freshly read native binding. Digest
/// knowledge alone cannot authenticate a reviewer or create a write grant.
pub(super) fn accept_reviewed_plan(
    raw: &[u8], frozen: &FrozenPlan, current: &PlanBinding, reviewed_sha256: PlanDigest,
) -> Result<AcceptedPlan, PlanError> {
    validate_binding(current)?;
    if current != &frozen.binding {
        return Err(PlanError::StaleBinding);
    }
    if raw.len() > MAX_PLAN_BYTES {
        return Err(PlanError::PlanTooLarge);
    }
    if reviewed_sha256 != frozen.review_sha256 || review_digest(current, raw) != frozen.review_sha256 {
        return Err(PlanError::ReviewMismatch);
    }
    Ok(AcceptedPlan { work_items: decode_and_sort(raw, current)? })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn binding() -> PlanBinding {
        PlanBinding {
            ticket_id: "ticket".into(),
            ticket_revision: 4,
            policy_revision: 2,
            mandate_sha256: [9; 32],
            coordinator_assignment_id: "coordinator-original".into(),
            evidence_revision: 3,
            evidence_sha256: [7; 32],
            project_id: "project".into(),
            checkout_identity_sha256: [8; 32],
            checkout_commit: "1".repeat(40),
            worker_bot_id: "worker".into(),
            max_work_items: 4,
        }
    }

    fn node(key: &str, parents: &[&str]) -> serde_json::Value {
        json!({
            "requestKey": key, "summary": "Implement and verify the scoped change",
            "dependencyRequestKeys": parents,
            "workerBotId": "worker", "routingReason": "The admitted Worker owns this checkout."
        })
    }

    #[test]
    fn frozen_plan_accepts_exact_review_with_stable_forward_dependency_order() {
        let mut integration = node("integrate", &["unit"]);
        integration["parentRequestKey"] = json!("feature");
        let raw = serde_json::to_vec(&json!([
            integration, node("unit", &["feature"]), node("feature", &[]), node("docs", &[])
        ])).unwrap();

        let current = binding();
        let frozen = freeze_reviewable_plan(&raw, &current).unwrap();
        let accepted = accept_reviewed_plan(&raw, &frozen, &current, frozen.review_sha256()).unwrap();

        let keys: Vec<_> = accepted.work_items().iter().map(|item| item.request_key.as_str()).collect();
        assert_eq!(keys, ["docs", "feature", "unit", "integrate"]);
        let item = accepted.work_items().last().unwrap();
        assert_eq!(item.parent_request_key.as_deref(), Some("feature"));
        assert_eq!(item.dependency_request_keys.as_slice(), &["unit".to_owned()]);
    }

    #[test]
    fn stale_checkout_evidence_policy_mandate_or_worker_invalidates_frozen_review() {
        let current = binding();
        let raw = serde_json::to_vec(&json!([node("feature", &[])])).unwrap();
        let frozen = freeze_reviewable_plan(&raw, &current).unwrap();

        let mutations: [fn(&mut PlanBinding); 12] = [
            |b| b.ticket_id.push('2'),
            |b| b.ticket_revision += 1,
            |b| b.policy_revision += 1,
            |b| b.mandate_sha256[0] ^= 1,
            |b| b.coordinator_assignment_id.push('2'),
            |b| b.evidence_revision -= 1,
            |b| b.evidence_sha256[0] ^= 1,
            |b| b.project_id.push('2'),
            |b| b.checkout_identity_sha256[0] ^= 1,
            |b| b.checkout_commit = "2".repeat(40),
            |b| b.worker_bot_id.push('2'),
            |b| b.max_work_items -= 1,
        ];
        for mutate in mutations {
            let mut changed = current.clone();
            mutate(&mut changed);
            assert_eq!(
                accept_reviewed_plan(&raw, &frozen, &changed, frozen.review_sha256()),
                Err(PlanError::StaleBinding)
            );
        }
        let mut checkout_ref = current.clone();
        checkout_ref.checkout_commit = "main".into();
        assert_eq!(freeze_reviewable_plan(&raw, &checkout_ref), Err(PlanError::InvalidBinding));
    }

    #[test]
    fn exact_bytes_and_the_exact_review_receipt_are_required() {
        let current = binding();
        let raw = serde_json::to_vec(&json!([node("feature", &[])])).unwrap();
        let frozen = freeze_reviewable_plan(&raw, &current).unwrap();
        let mut same_semantics = raw.clone();
        same_semantics.push(b'\n');
        assert_eq!(
            accept_reviewed_plan(&same_semantics, &frozen, &current, frozen.review_sha256()),
            Err(PlanError::ReviewMismatch)
        );
        let mut other = node("feature", &[]);
        other["summary"] = json!("Different scope");
        let edited = serde_json::to_vec(&json!([other])).unwrap();
        assert_eq!(
            accept_reviewed_plan(&edited, &frozen, &current, frozen.review_sha256()),
            Err(PlanError::ReviewMismatch)
        );
        assert_eq!(
            accept_reviewed_plan(&raw, &frozen, &current, [0; 32]),
            Err(PlanError::ReviewMismatch)
        );
    }

    #[test]
    fn rejects_cycles_missing_and_duplicate_ids_or_edges() {
        let mut dual = node("b", &["a"]);
        dual["parentRequestKey"] = json!("a");
        for (items, error) in [
            (json!([node("a",&["b"]),node("b",&["a"]),node("unrelated",&[])]), PlanError::Cycle),
            (json!([node("a",&["absent"])]), PlanError::MissingDependency),
            (json!([node("a",&[]),node("a",&[])]), PlanError::DuplicateId),
            (json!([node("a",&["a"])]), PlanError::InvalidDependency),
            (json!([node("a",&[]),node("b",&["a","a"])]), PlanError::InvalidDependency),
            (json!([node("a",&[]),dual]), PlanError::InvalidDependency),
        ] {
            let raw = serde_json::to_vec(&items).unwrap();
            assert_eq!(freeze_reviewable_plan(&raw, &binding()), Err(error));
        }
    }

    #[test]
    fn rejects_over_budget_or_attempts_to_select_scope_or_permissions() {
        let current = binding();
        let mut other_worker = node("feature", &[]);
        other_worker["workerBotId"] = json!("unadmitted-worker");
        let mut tool_grant = node("feature", &[]);
        tool_grant["allowedTools"] = json!(["shell"]);
        let mut checkout_path = node("feature", &[]);
        checkout_path["checkoutPath"] = json!("/untrusted");
        for (items, error) in [
            (json!([other_worker]), PlanError::UnauthorizedWorker),
            (json!([tool_grant]), PlanError::InvalidJson),
            (json!([checkout_path]), PlanError::InvalidJson),
            (json!([]), PlanError::ItemLimit),
            (json!([node("a",&[]),node("b",&[]),node("c",&[]),node("d",&[]),node("e",&[])]), PlanError::ItemLimit),
        ] {
            let raw = serde_json::to_vec(&items).unwrap();
            assert_eq!(freeze_reviewable_plan(&raw, &current), Err(error));
        }
        assert_eq!(
            freeze_reviewable_plan(&vec![b' '; MAX_PLAN_BYTES+1], &current),
            Err(PlanError::PlanTooLarge)
        );
    }
}
