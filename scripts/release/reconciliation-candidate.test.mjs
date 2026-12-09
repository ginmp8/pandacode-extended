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

const note = 'e'.repeat(40);
const candidateSource = { ...release, source_commit: 'c'.repeat(40), release_note_sha: note };
const advancedHistory = { version: '0.3.1000', release_sha: 'f'.repeat(40), tree_sha: '1'.repeat(40),
  release_notes: { [release.version]: note, '0.3.1000': '2'.repeat(40) } };
const advancedSource = { ...source, release_history: advancedHistory, reconciliation_candidate_source: candidateSource };
const advancedRequest = { ...request, source: advancedSource, sourceHistoryVersion: advancedHistory.version };

test('history advances numerically without changing the pinned application candidate', () => {
  const identity = resolveReleaseIdentity(advancedRequest);
  assert.equal(identity.version, release.version);
  assert.equal(identity.release_version, release.version);
  assert.equal(identity.reconciliation_candidate, 'true');
  assert.equal(identity.release_notes, 'docs/extended/reconciliation-candidate.md');
  assert.equal(reconciliationCandidate(source).version, release.version, 'legacy equal-history input remains valid');
});

test('advanced history requires an independent coherent source tuple', () => {
  assert.throws(() => reconciliationCandidate({ ...source, release_history: advancedHistory }), /Invalid reconciliation candidate provenance/);
  for (const change of [null, [], { ...candidateSource, version: '0.3.168' },
      { ...candidateSource, source_commit: 'd'.repeat(40) }, { ...candidateSource, source_commit: 'not-a-sha' },
      { ...candidateSource, release_sha: '0'.repeat(40) }, { ...candidateSource, tree_sha: '0'.repeat(40) },
      { ...candidateSource, release_note_sha: 'bad' }]) {
    assert.throws(() => reconciliationCandidate({ ...advancedSource, reconciliation_candidate_source: change }), /Invalid reconciliation candidate provenance/);
  }
});

test('advanced candidate rejects preceding history, mismatched equal history, or altered/missing candidate note', () => {
  for (const change of [{ version: '0.3.99' }, { version: release.version }, { release_notes: {} },
      { release_notes: { [release.version]: '0'.repeat(40) } }]) {
    assert.throws(() => reconciliationCandidate({ ...advancedSource,
      release_history: { ...advancedHistory, ...change } }), /Invalid reconciliation candidate provenance/);
  }
});

test('advanced history still cannot substitute app/argv identity or bypass any candidate publication gate', () => {
  assert.throws(() => resolveReleaseIdentity({ ...advancedRequest, appVersion: advancedHistory.version }), /does not match reconciliation candidate/);
  assert.throws(() => resolveReleaseIdentity({ ...advancedRequest, sourceHistoryVersion: release.version }), /does not match reconciliation candidate history pin/);
  assert.throws(() => resolveReleaseIdentity({ ...advancedRequest, hasNotes: () => false }), /candidate notes are missing/);
  for (const change of [{ refType: 'tag', refName: 'v0.3.167' }, { refName: 'main' },
      { refName: 'base/development' }, { publishRequested: true }]) {
    assert.throws(() => resolveReleaseIdentity({ ...advancedRequest, ...change }), /publishing and tags are forbidden/);
  }
});
