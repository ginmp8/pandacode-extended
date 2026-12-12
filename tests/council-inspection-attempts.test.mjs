import test from 'node:test';
import assert from 'node:assert/strict';
import { inspectRootAttempts } from '../src/council-inspection-attempts.ts';

const reviewer = (workerId, round = 1, reviewerSource = 'direct_bot') => ({ workerId, round, reviewerSource });

test('distinct native worker identities remain visible across rounds and sources', () => {
  const rows = [reviewer('qa'), reviewer('security'), reviewer('qa-fresh', 2), reviewer('auto', 2, 'automatic')];
  const result = inspectRootAttempts(rows);
  assert.deepEqual(result.validAttempts, rows);
  assert.equal(result.malformedAttemptCount, 0);
  assert.deepEqual([...result.parentWorkerIds], rows.map(row => row.workerId));
});

test('duplicate root worker identities never count as independent reviewer attempts', () => {
  for (const duplicate of [reviewer('qa'), reviewer('qa', 2), reviewer('qa', 1, 'automatic')]) {
    const security = reviewer('security');
    const result = inspectRootAttempts([reviewer('qa'), security, duplicate]);
    assert.deepEqual(result.validAttempts, [security]);
    assert.equal(result.malformedAttemptCount, 2);
    // The omitted identity still fences child/composite identity collisions.
    assert.equal(result.parentWorkerIds.has('qa'), true);
  }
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
