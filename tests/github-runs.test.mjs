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
