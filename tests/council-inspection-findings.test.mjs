import test from 'node:test';
import assert from 'node:assert/strict';
import { inspectRootFindings, validTaskFinding } from '../src/council-inspection-findings.ts';

const claim = (id, cycleId = 'task:1000', round = 1) => ({
  schemaVersion: 1, id, cycleId, round, workerId: 'reviewer', reportMessageId: 22,
  lens: 'Security', severity: 'high', category: 'authorization', title: id,
  explanation: 'Reviewer report', artifactRevision: null,
  verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false,
});
const inspect = (current, history = []) => inspectRootFindings(current, history, 'task', 1000);

test('distinct current and historical findings retain their own rounds and identities', () => {
  const current = [claim('one'), claim('two', 'task:1000', 2)];
  const history = [claim('old', 'task:800'), claim('earlier-turn')];
  assert.deepEqual(inspect(current, history), { currentFindings: current, historyFindings: history, omittedFindingCount: 0 });
});

test('a duplicate finding ID cannot represent two independent root claims', () => {
  const good = claim('independent');
  const one = claim('collision');
  const two = { ...one, title: 'Conflicting report', round: 2 };
  for (const rows of [[one, good, two], [two, good, one]]) {
    assert.deepEqual(inspect(rows), { currentFindings: [good], historyFindings: [], omittedFindingCount: 2 });
  }
});

test('a root finding ID cannot be both current and historical', () => {
  const one = claim('collision');
  const old = claim('independent-history', 'task:800');
  assert.deepEqual(inspect([one], [{ ...one, cycleId: 'task:800' }, old]), {
    currentFindings: [], historyFindings: [old], omittedFindingCount: 2,
  });
});

test('a malformed duplicate must not make a competing claim look unique', () => {
  const one = claim('collision');
  assert.deepEqual(inspect([one, { ...one, severity: null }]), {
    currentFindings: [], historyFindings: [], omittedFindingCount: 2,
  });
});

test('root reviewer claims cannot assert independent evidence or location verification', () => {
  const good = claim('valid');
  const forged = [{ ...claim('verified'), evidenceVerified: true },
    { ...claim('location'), locationVerified: true },
    { ...claim('refs'), verifiedEvidenceRefs: ['untrusted-reference'] }];
  assert.deepEqual(inspect([good, ...forged]), {
    currentFindings: [good], historyFindings: [], omittedFindingCount: 3,
  });
});

test('foreign and malformed claims stay omitted, while old snapshots may omit lists', () => {
  const good = claim('valid');
  assert.deepEqual(inspect([good, claim('foreign', 'other:1000'), null, claim('invalid-round', 'task:1000', 0)]), {
    currentFindings: [good], historyFindings: [], omittedFindingCount: 3,
  });
  assert.deepEqual(inspect(undefined, undefined), { currentFindings: [], historyFindings: [], omittedFindingCount: 0 });
});

test('child claim validation rejects evidence provenance not emitted by native reviewer reports', () => {
  const good = claim('child-valid', 'child:1000');
  assert.equal(validTaskFinding(good, 'child', 1000, false), true);
  for (const invalid of [
    { ...good, verifiedEvidenceRefs: ['untrusted-reference'] },
    { ...good, verifiedEvidenceRefs: null },
    { ...good, verifiedEvidenceRefs: undefined },
    { ...good, evidenceVerified: true },
    { ...good, locationVerified: true },
  ]) {
    assert.equal(validTaskFinding(invalid, 'child', 1000, false), false);
  }
});

test('explicit malformed finding collections cannot look like an empty verified projection', () => {
  const current = claim('valid');
  const history = claim('historical', 'task:800');
  for (const malformed of [null, {}, 'not a list', 0, false]) {
    assert.deepEqual(inspect(malformed, [history]), {
      currentFindings: [], historyFindings: [history], omittedFindingCount: 1,
    });
    assert.deepEqual(inspect([current], malformed), {
      currentFindings: [current], historyFindings: [], omittedFindingCount: 1,
    });
    assert.deepEqual(inspect(malformed, malformed), {
      currentFindings: [], historyFindings: [], omittedFindingCount: 2,
    });
  }
  assert.deepEqual(inspectRootFindings(undefined, undefined, 'task', 1000), {
    currentFindings: [], historyFindings: [], omittedFindingCount: 0,
  });
  assert.deepEqual(inspect([], []), {
    currentFindings: [], historyFindings: [], omittedFindingCount: 0,
  });
});

test('native report message identity must be a positive safe integer', () => {
  const good = claim('valid');
  const invalidIds = [undefined, null, '22', 0, -1, 1.5, NaN, Infinity, Number.MAX_SAFE_INTEGER + 1];
  const malformed = invalidIds.map((reportMessageId, i) => ({ ...claim(`malformed-${i}`), reportMessageId }));
  assert.deepEqual(inspect([good, ...malformed]), {
    currentFindings: [good], historyFindings: [], omittedFindingCount: malformed.length,
  });
  for (const reportMessageId of invalidIds) {
    assert.equal(validTaskFinding({ ...claim('child', 'child:1000'), reportMessageId }, 'child', 1000, false), false);
  }
});

test('a noncanonical cycle spelling cannot impersonate a native cycle', () => {
  const good = claim('valid');
  const old = claim('old', 'task:800');
  assert.deepEqual(inspect([good, claim('alias', 'task:01000')], [old, claim('old-alias', 'task:0800')]), {
    currentFindings: [good], historyFindings: [old], omittedFindingCount: 2,
  });
  assert.equal(validTaskFinding(claim('child', 'child:01000'), 'child', 1000, false), false);
});
