import assert from 'node:assert/strict';
import test from 'node:test';
import { resolveReleaseIdentity } from './resolve-release-identity.mjs';

const request = { refType: 'branch', refName: 'reconcile/pr-119-into-pr-155', hasNotes: () => true };

test('a reconciliation build refuses an application older than the imported upstream history', () => {
  assert.throws(() => resolveReleaseIdentity({ ...request, appVersion: '0.3.108', sourceHistoryVersion: '0.3.167' }), /0\.3\.108.*0\.3\.167/);
});

test('a reconciliation build accepts the matching source version', () => {
  assert.equal(resolveReleaseIdentity({ ...request, appVersion: '0.3.167', sourceHistoryVersion: '0.3.167' }).version, '0.3.167');
});

test('a reconciliation build cannot omit or corrupt its source version', () => {
  for (const sourceHistoryVersion of [undefined, 'bad']) {
    assert.throws(() => resolveReleaseIdentity({ ...request, appVersion: '0.3.167', sourceHistoryVersion }), /SemVer/);
  }
});

test('ordinary branch and tag builds retain their existing identity', () => {
  assert.equal(resolveReleaseIdentity({ ...request, refName: 'base/development', appVersion: '0.3.108', sourceHistoryVersion: '0.3.167' }).version, '0.3.108');
  assert.equal(resolveReleaseIdentity({ ...request, refType: 'tag', refName: 'v0.3.108', appVersion: '0.3.108', sourceHistoryVersion: '0.3.167' }).version, '0.3.108');
});
