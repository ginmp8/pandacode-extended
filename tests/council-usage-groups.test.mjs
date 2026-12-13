import test from 'node:test';
import assert from 'node:assert/strict';
import { inspectUsageGroups } from '../src/council-usage-coverage.ts';

const row = (round, reviewerSource, usage = { uniqueAttempts: 1 }) => ({ round, reviewerSource, usage });

test('conflicting round and source groups are omitted in their entirety', () => {
  const duplicate = row(1, 'automatic');
  const good = row(1, 'direct_bot');
  const next = row(2, 'automatic');
  assert.deepEqual(inspectUsageGroups([duplicate, good, { ...duplicate, usage: { uniqueAttempts: 999 } }, next], false), [good, next]);
  assert.deepEqual(inspectUsageGroups([duplicate, good, { ...duplicate, usage: null }, next], false), [good, next]);
});

test('a composed group may identify child leaves, but a root group may not', () => {
  const root = row(1, 'automatic'), child = row(1, 'nested_child');
  assert.deepEqual(inspectUsageGroups([root, child], false), [root]);
  assert.deepEqual(inspectUsageGroups([root, child], true), [root, child]);
  assert.deepEqual(inspectUsageGroups([root, child, { ...child }], true), [root]);
});

test('invalid group identities and nonobject usage are omitted; other rounds are retained', () => {
  const good = row(3, 'direct_bot');
  const invalid = [null, row(0, 'automatic'), row('3', 'automatic'), row(1, 'unknown'), row(2, 'automatic', null), row(4, 'automatic', [])];
  assert.deepEqual(inspectUsageGroups([...invalid, good], true), [good]);
});

test('valid native group ordering and real zero counts are preserved', () => {
  const groups = [row(2, 'nested_child'), row(1, 'automatic', { uniqueAttempts: 0 }), row(2, 'automatic')];
  assert.deepEqual(inspectUsageGroups(groups, true), groups);
  assert.deepEqual(inspectUsageGroups([], true), []);
});
