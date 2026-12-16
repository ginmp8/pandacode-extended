import test from 'node:test';
import assert from 'node:assert/strict';
import { isHumanAcceptanceRecheck, applyCurrentReviewObservation as apply } from '../src/superagent-review-gate.ts';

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

test('a late inbox page cannot restore retired rows after a native refresh', async () => {
  let generation = 1, rows = ['prior'];
  const observed = generation;
  let release;
  const pending = new Promise(resolve => { release = resolve; });
  const result = apply(() => generation === observed, () => pending, value => { rows = value; });
  generation++;
  rows = [];
  release(['stale']);
  await result;
  assert.deepEqual(rows, []);
});

test('a late rejection cannot replace the error from a newer native refresh', async () => {
  let generation = 1, error = '';
  const observed = generation;
  let fail;
  const pending = new Promise((_resolve, reject) => { fail = reject; });
  const result = apply(() => generation === observed, () => pending, () => assert.fail('unexpected commit'))
    .catch(cause => { error = cause.message; });
  generation++;
  error = 'new native refresh failed';
  fail(new Error('old inbox read failed'));
  await result;
  assert.equal(error, 'new native refresh failed');
});

test('a current read commits its exact payload once', async () => {
  const commits = [];
  const page = [{id:'ticket',revision:4}];
  await apply(() => true, async () => page, value => commits.push(value));
  assert.equal(commits.length, 1);
  assert.equal(commits[0], page);
});

test('current read and commit errors remain visible', async () => {
  await assert.rejects(apply(() => true, async () => { throw new Error('native failure'); }, () => assert.fail('unexpected commit')), /native failure/);
  await assert.rejects(apply(() => true, async () => [], () => { throw new Error('validation failure'); }), /validation failure/);
});

test('filter changes retire an old decision snapshot without authorizing a replacement', async () => {
  let filter = 'a', decision = null;
  const observed = filter;
  let release;
  const pending = new Promise(resolve => { release = resolve; });
  const result = apply(() => filter === observed, () => pending, value => { decision = value; });
  filter = 'b';
  release({id:'old',revision:3,evidence:'old evidence'});
  await result;
  assert.equal(decision, null);
});
