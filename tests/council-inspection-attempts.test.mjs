import test from 'node:test';
import assert from 'node:assert/strict';
import { inspectRootAttempts } from '../src/council-inspection-attempts.ts';

const reviewer = (workerId, round = 1, reviewerSource = 'direct_bot') => ({ workerId, round, reviewerSource });

test('native worker identities remain visible across rounds and sources', () => {
  const rows = [reviewer('qa'), reviewer('security'), reviewer('qa', 2), reviewer('auto', 2, 'automatic')];
  const result = inspectRootAttempts(rows);
  assert.deepEqual(result.validAttempts, rows);
  assert.equal(result.malformedAttemptCount, 0);
  assert.deepEqual([...result.parentWorkerIds], ['qa', 'security', 'auto']);
});

test('duplicate root worker identities in the same round never count as independent reviewer attempts', () => {
  for (const duplicate of [reviewer('qa'), reviewer('qa', 1, 'automatic')]) {
    const security = reviewer('security');
    const result = inspectRootAttempts([reviewer('qa'), security, duplicate]);
    assert.deepEqual(result.validAttempts, [security]);
    assert.equal(result.malformedAttemptCount, 2);
    // The omitted identity still fences child/composite identity collisions.
    assert.equal(result.parentWorkerIds.has('qa'), true);
  }
});

test('a same-round conflict does not erase an independent historical round', () => {
  const historical = reviewer('qa', 1);
  const result = inspectRootAttempts([historical, reviewer('qa', 2), reviewer('qa', 2, 'automatic')]);
  assert.deepEqual(result.validAttempts, [historical]);
  assert.equal(result.malformedAttemptCount, 2);
  assert.deepEqual([...result.parentWorkerIds], ['qa']);
});

test('malformed rows and missing lists retain their existing fail-closed classification', () => {
  const good = reviewer('qa');
  const result = inspectRootAttempts([good, null, reviewer('bad', 0), reviewer('other', 1, 'nested_child')]);
  assert.deepEqual(result.validAttempts, [good]);
  assert.equal(result.malformedAttemptCount, 3);
  for (const value of [null, undefined, {}]) {
    const missing = inspectRootAttempts(value);
    assert.deepEqual(missing.validAttempts, []);
    assert.equal(missing.malformedAttemptCount, null);
  }
  assert.equal(inspectRootAttempts([]).malformedAttemptCount, 0);
});

test('a malformed source claiming the same round and worker makes both rows ambiguous', () => {
  const history = reviewer('qa', 1), current = reviewer('qa', 2), independent = reviewer('security', 2);
  for (const source of ['nested_child', '', null, undefined]) {
    const conflict = { ...current, reviewerSource: source };
    for (const rows of [[history, current, conflict, independent], [history, conflict, current, independent]]) {
      const result = inspectRootAttempts(rows);
      assert.deepEqual(result.validAttempts, [history, independent]);
      assert.equal(result.malformedAttemptCount, 2);
      assert.equal(result.parentWorkerIds.has('qa'), true);
    }
  }
});
