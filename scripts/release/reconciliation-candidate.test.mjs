import assert from 'node:assert/strict';
import test from 'node:test';
import { reconciliationCandidate, resolveReleaseIdentity } from './resolve-release-identity.mjs';

const release = { version: '0.3.167', release_sha: 'a'.repeat(40), tree_sha: 'b'.repeat(40) };
const source = { version: '0.3.108', release_history: release,
  reconciliation_candidate: { ...release, status: 'unverified', source_commit: 'c'.repeat(40) } };
const request = { source, appVersion: release.version, sourceHistoryVersion: release.version,
  refType: 'branch', refName: 'reconcile/pr-119-into-pr-155', publishRequested: false,
  hasNotes: path => path === 'docs/extended/reconciliation-candidate.md' };

test('matching reconciliation build uses the ordinary application version and retains the publication guard', () => {
  const result = resolveReleaseIdentity(request);
  assert.equal(result.version, '0.3.167');
  assert.equal(result.reconciliation_candidate, 'true');
  assert.equal(result.artifact_label, undefined, 'artifact naming must use the application version');
  assert.equal(result.release_notes, 'docs/extended/reconciliation-candidate.md');
  assert.equal(result.release_title, 'PandaCode 0.3.167');
  assert.equal(source.version, '0.3.108', 'verified baseline remains unchanged');
});

test('a candidate cannot be built under the old version or a different source history', () => {
  assert.throws(() => resolveReleaseIdentity({ ...request, appVersion: '0.3.108' }), /does not match reconciliation candidate/);
  assert.throws(() => resolveReleaseIdentity({ ...request, sourceHistoryVersion: '0.3.168' }), /does not match reconciliation candidate/);
});

test('unverified candidate cannot publish, use a tag, or build on main or another branch', () => {
  for (const change of [{ publishRequested: true }, { refType: 'tag', refName: 'v0.3.167' },
      { refName: 'main' }, { refName: 'base/development' }]) {
    assert.throws(() => resolveReleaseIdentity({ ...request, ...change }), /publishing and tags are forbidden/);
  }
});

test('invalid candidate provenance fails closed and absent candidate retains the ordinary identity', () => {
  for (const change of [null, { ...source.reconciliation_candidate, status: 'verified' },
      { ...source.reconciliation_candidate, release_sha: 'd'.repeat(40) },
      { ...source.reconciliation_candidate, version: '0.3.168' },
      { ...source.reconciliation_candidate, source_commit: 'bad' }]) {
    assert.throws(() => reconciliationCandidate({ ...source, reconciliation_candidate: change }), /Invalid reconciliation candidate provenance/);
  }
  assert.equal(reconciliationCandidate({ version: '0.3.108' }), undefined);
  assert.throws(() => resolveReleaseIdentity({ ...request, hasNotes: () => false }), /candidate notes are missing/);
});
