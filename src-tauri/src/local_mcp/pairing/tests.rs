use super::*;

#[test]
fn same_adapter_does_not_share_grants_or_receipts() {
    // The credentials represent two pairings through the same adapter.
    let (a, proof_a) = Pairing::issue();
    let (b, proof_b) = Pairing::issue();
    assert_ne!(a.id(), b.id());
    assert!(a.authenticate(&proof_b).is_none());
    assert!(b.authenticate(&proof_a).is_none());

    let first = a.authenticate(&proof_a).expect("A authenticated");
    let second = b.authenticate(&proof_b).expect("B authenticated");
    let receipt = ("submit_turn", "same-idempotency-key");
    let mut receipts = std::collections::HashMap::new();
    receipts.insert((first.id(), receipt), "A's original task");
    assert_eq!(receipts.get(&(second.id(), receipt)), None);
    let reconnect = a.authenticate(&proof_a).expect("A reconnected");
    assert_eq!(
        receipts.get(&(reconnect.id(), receipt)),
        Some(&"A's original task")
    );
}

#[test]
fn revoked_and_replaced_pairings_cannot_admit_new_work() {
    let (mut old, old_proof) = Pairing::issue();
    let original_id = old.authenticate(&old_proof).unwrap().id().to_owned();
    old.revoke();
    assert!(old.authenticate(&old_proof).is_none());

    let (replacement, replacement_proof) = Pairing::issue();
    assert_ne!(replacement.id(), original_id);
    assert!(replacement.authenticate(&old_proof).is_none());
    assert!(replacement.authenticate(&replacement_proof).is_some());
}

#[test]
fn malformed_credentials_fail_without_looking_like_a_client_identity() {
    let (a, proof) = Pairing::issue();
    assert_eq!(proof.len(), 64);
    assert!(a.authenticate(a.id()).is_none());
    assert!(a.authenticate("").is_none());
    assert!(a.authenticate(&"g".repeat(64)).is_none());
    assert!(a.authenticate(&"é".repeat(32)).is_none());
    assert!(a.id().starts_with("paired-v1:"));
}

#[test]
fn stored_pairing_reloads_the_same_namespace_and_revocation() {
    let (mut a, proof) = Pairing::issue();
    let reloaded = Pairing::restore(a.id(), a.verifier(), a.is_revoked()).unwrap();
    assert_eq!(reloaded.authenticate(&proof).unwrap().id(), a.id());
    a.revoke();
    let reloaded = Pairing::restore(a.id(), a.verifier(), a.is_revoked()).unwrap();
    assert!(reloaded.authenticate(&proof).is_none());
    assert!(Pairing::restore("legacy-adapter", a.verifier(), false).is_none());
    assert!(super::super::AuthenticatedClient::from_local_transport(a.id().to_owned()).is_err());
}
