import test from 'node:test';
import assert from 'node:assert/strict';
import { previewHub } from '../src/preview-github-hub.ts';

const snapshot = previewHub.runs('orbit-labs/orbit');

test('preview returns the seven recent runs and their known total', () => {
  assert.equal(snapshot.totalCount, 7);
  assert.equal(snapshot.runs.length, 7);
  assert.deepEqual(previewHub.runs('empty'), { runs: [], totalCount: 0 });
});

test('only a consistent total establishes completeness before filtering', async () => {
  const { completeness } = await import('../src/github-runs.ts');
  assert.equal(completeness(snapshot), 'complete');
  assert.equal(completeness({ ...snapshot, totalCount: 51 }), 'partial');
  for (const totalCount of [undefined, null, '7', -1, 7.5, 6, NaN, 2 ** 53])
    assert.equal(completeness({ ...snapshot, totalCount }), 'unknown');
});

test('GitHub links win and only unique PR branches support fork inference and filtering', async () => {
  const { association, filterRuns } = await import('../src/github-runs.ts');
  const [linked, fork] = snapshot.runs;
  const pulls = [{ number: 127, head: fork.branch }];
  const ambiguous = [...pulls, { number: 128, head: fork.branch }];
  assert.deepEqual(association(linked, ambiguous.slice(1)), { number: 127, source: 'github' });
  assert.deepEqual(association(fork, pulls), { number: 127, source: 'inferred' });
  assert.deepEqual(fork.pulls, []);
  assert.equal(association(fork, ambiguous), undefined);
  assert.equal(association({ ...fork, event: 'push' }, pulls), undefined);
  const filter = { pull: 127, latest: false, event: '' };
  assert.deepEqual(filterRuns(snapshot.runs, pulls, filter, ''), [linked, fork]);
  assert.deepEqual(filterRuns(snapshot.runs, ambiguous, filter, ''), [linked]);
});

test('every explicit PR is searchable and filterable without adding branch matches', async () => {
  const { filterRuns } = await import('../src/github-runs.ts');
  const run = { ...snapshot.runs[0], pulls: [127, 130] };
  const pulls = [{ number: 131, head: run.branch }];
  const filter = { pull: 130, latest: false, event: '' };
  assert.deepEqual(filterRuns([run], pulls, filter, ''), [run]);
  assert.deepEqual(filterRuns([run], pulls, { ...filter, pull: 0 }, '#130'), [run]);
  assert.deepEqual(filterRuns([run], pulls, { ...filter, pull: 131 }, ''), []);
});

test('latest keeps a shared run once for any uncovered PR in its workflow', async () => {
  const { filterRuns } = await import('../src/github-runs.ts');
  const shared = { ...snapshot.runs[0], pulls: [127, 130] };
  const first = { ...shared, id: 1, pulls: [127] };
  const second = { ...shared, id: 2, pulls: [130] };
  const other = { ...second, id: 3, workflow: 'Other' };
  const latest = (runs, pull = 0) => filterRuns(runs, undefined, { pull, latest: true, event: '' }, '');
  assert.deepEqual(latest([first, shared, second, other]), [first, shared, other]);
  assert.deepEqual(latest([first, second, shared]), [first, second]);
  assert.deepEqual(latest([second, shared], 130), [second]);
  assert.deepEqual(latest([shared, second], 130), [shared]);
});

test('explicit PR links are unique in first-seen order', async () => {
  const { associations } = await import('../src/github-runs.ts');
  const run = { ...snapshot.runs[0], pulls: [127, 127] };
  const pulls = [{ number: 131, head: run.branch }];
  const link = number => ({ number, source: 'github' });
  assert.deepEqual(associations(run, pulls), [link(127)]);
  assert.deepEqual(associations({ ...run, pulls: [130, 127, 130] }, pulls), [link(130), link(127)]);
});

test('latest separates numeric branches from PRs in the same workflow', async () => {
  const { filterRuns } = await import('../src/github-runs.ts');
  const shared = { ...snapshot.runs[0], workflow: 'CI', pulls: [127, 130] };
  const push = { ...shared, id: 2, event: 'push', branch: '130', pulls: [] };
  const filter = { pull: 0, latest: true, event: '' };
  assert.deepEqual(filterRuns([shared, push], undefined, filter, ''), [shared, push]);
});
