import test from 'node:test';
import assert from 'node:assert/strict';
import { createTeamReadFence } from '../src/team-read-fence.ts';

test('a configured then removed team invalidates an in-flight read even when the cache returns to null', () => {
  const teams = new Map([['task', null]]);
  const fence = createTeamReadFence(teams);
  const finish = fence.begin('task');
  fence.invalidate('task'); teams.set('task', { revision: 1 });
  fence.invalidate('task'); teams.set('task', null);
  assert.equal(finish(), false);
});

test('a repeated removal invalidates all older reads but not a new read', () => {
  const teams = new Map([['task', null]]);
  const fence = createTeamReadFence(teams);
  const first = fence.begin('task'), second = fence.begin('task');
  fence.invalidate('task'); teams.set('task', null);
  const fresh = fence.begin('task');
  assert.equal(first(), false);
  assert.equal(second(), false);
  assert.equal(fresh(), true);
});

test('unrelated native events do not invalidate an unchanged task read', () => {
  const teams = new Map([['task', null]]);
  const fence = createTeamReadFence(teams);
  const finish = fence.begin('task');
  fence.invalidate('other'); teams.set('other', null);
  assert.equal(finish(), true);
});

test('cache replacement and eviction retain the original identity check', () => {
  const snapshot = { revision: 1 };
  const teams = new Map([['task', snapshot]]);
  const fence = createTeamReadFence(teams);
  const replaced = fence.begin('task');
  teams.set('task', { revision: 2 });
  assert.equal(replaced(), false);
  const evicted = fence.begin('task');
  teams.delete('task');
  assert.equal(evicted(), false);
});

test('concurrent unchanged reads and subsequent reads remain eligible', () => {
  const teams = new Map([['task', null]]);
  const fence = createTeamReadFence(teams);
  const first = fence.begin('task'), second = fence.begin('task');
  assert.equal(first(), true);
  assert.equal(second(), true);
  assert.equal(fence.begin('task')(), true);
});
