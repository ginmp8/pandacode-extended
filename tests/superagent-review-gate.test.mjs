import test from 'node:test';
import assert from 'node:assert/strict';
import { isHumanAcceptanceRecheck } from '../src/superagent-review-gate.ts';

test('human acceptance requires the explicit native recheck gate', () => {
  assert.equal(isHumanAcceptanceRecheck('native_recheck_required'), true);
  for (const gate of ['council_required', 'effects_unresolved', 'assignment_inconsistent',
    'read_only_change_observed', 'scoped_creation_unverified', 'not_pending']) {
    assert.equal(isHumanAcceptanceRecheck(gate), false, gate);
  }
});

test('missing, malformed and future native gate values fail closed', () => {
  for (const gate of [undefined, null, '', 'future_native_gate', true, 0, {}, [],
    ' native_recheck_required', 'NATIVE_RECHECK_REQUIRED']) {
    assert.equal(isHumanAcceptanceRecheck(gate), false);
  }
});
