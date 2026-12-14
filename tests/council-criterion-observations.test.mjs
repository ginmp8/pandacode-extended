import test from 'node:test';
import assert from 'node:assert/strict';
import { inspectCriterionObservations } from '../src/council-criterion-observations.ts';

const criterion = (id, kind = 'reviewed_file_toml_valid') => ({
  id, lens: id, required: true, target: 9.5, evidenceRequired: true,
  nativeEvidence: { kind, path: 'Cargo.toml' },
});
const observation = (id, state = 'reviewed_file_toml_verified') => ({
  id, state, round: 2, rootScoredSeats: 1, lowestRootScore: 9.7,
});
const attempt = (lens, workerId = lens, extra = {}) => ({
  workerId, round: 2, lens, reviewerSource: 'automatic', status: 'completed', score: 9.7, abandoned: false, ...extra,
});
const inspect = (criteria, rows, round = 2, target = 9.6) =>
  inspectCriterionObservations(criteria, rows, round, target, criteria.map((item, index) => attempt(item.lens, `worker-${index}`)));

test('current native evidence and explicit non-pass observations remain visible', () => {
  const criteria = [criterion('toml'), criterion('pending')];
  const rows = [observation('toml'), { ...observation('pending', 'missing_root_score'), rootScoredSeats: 0, lowestRootScore: null }];
  assert.deepEqual(inspect(criteria, rows), { observations: rows, omittedCount: 0 });
  assert.deepEqual(inspect(criteria, undefined), { observations: [], omittedCount: 0 });
});

test('verified evidence must match the configured criterion kind and current round', () => {
  const good = observation('toml');
  const criteria = [criterion('toml'), criterion('kind'), criterion('stale')];
  const rows = [good, observation('kind', 'reviewed_file_json_verified'), { ...observation('stale'), round: 1 }, observation('unknown')];
  assert.deepEqual(inspect(criteria, rows), { observations: [good], omittedCount: 3 });
});

test('verified evidence cannot compensate for missing or below-target root scores', () => {
  const cases = [
    { ...observation('one'), rootScoredSeats: 0, lowestRootScore: null },
    { ...observation('one'), lowestRootScore: 9.55 },
    { ...observation('one'), lowestRootScore: 11 },
    { ...observation('one'), rootScoredSeats: -1 },
    { ...observation('one'), rootScoredSeats: 1.5 },
  ];
  for (const row of cases) assert.deepEqual(inspect([criterion('one')], [row]), { observations: [], omittedCount: 1 });
  assert.deepEqual(inspect([{ ...criterion('one'), target: 9.9 }], [observation('one')]), { observations: [], omittedCount: 1 });
  assert.deepEqual(inspect([criterion('one')], [observation('one')], 2, NaN), { observations: [], omittedCount: 1 });
});

test('duplicates and non-required evidence cannot masquerade as verified observations', () => {
  const one = observation('one');
  assert.deepEqual(inspect([criterion('one')], [one, { ...one, state: null }]), { observations: [], omittedCount: 2 });
  assert.deepEqual(inspect([criterion('one'), criterion('one')], [one]), { observations: [], omittedCount: 1 });
  for (const config of [{ ...criterion('one'), required: false }, { ...criterion('one'), evidenceRequired: false }, { ...criterion('one'), nativeEvidence: undefined }]) {
    assert.deepEqual(inspect([config], [one]), { observations: [], omittedCount: 1 });
  }
  assert.deepEqual(inspect([criterion('one')], { id: 'one' }), { observations: [], omittedCount: 1 });
});

test('all five actual native check kinds preserve their distinct labels', () => {
  const kinds = [
    ['pinned_input_integrity', 'pinned_input_integrity_verified'],
    ['reviewed_file_sha256', 'reviewed_file_sha256_verified'],
    ['reviewed_file_text_contains', 'reviewed_file_text_contains_verified'],
    ['reviewed_file_json_valid', 'reviewed_file_json_verified'],
    ['reviewed_file_toml_valid', 'reviewed_file_toml_verified'],
  ];
  const criteria = kinds.map(([kind]) => criterion(kind, kind));
  const rows = kinds.map(([kind, state]) => observation(kind, state));
  assert.deepEqual(inspect(criteria, rows), { observations: rows, omittedCount: 0 });
});

test('verified criterion requires the complete matching current root roster', () => {
  const one = observation('one');
  const check = attempts => inspectCriterionObservations([criterion('one')], [one], 2, 9.6, attempts);
  const genuine = attempt('  ONE  ', 'first');
  assert.deepEqual(check([genuine]), { observations: [one], omittedCount: 0 });
  for (const roster of [
    [],
    [attempt('other')],
    [attempt('one', 'old', { round: 1 })],
    [attempt('one', 'first', { score: 9.65 })],
    [genuine, attempt('one', 'second')],
    [genuine, attempt('one', 'pending', { status: 'running', score: null })],
    [genuine, attempt('one', 'invalid', { score: 11 })],
    [genuine, { ...genuine }],
    [genuine, attempt('one', 'malformed', { abandoned: undefined })],
  ]) assert.deepEqual(check(roster), { observations: [], omittedCount: 1 }, JSON.stringify(roster));
});

test('verified criterion rejects a counted abandoned seat but ignores abandoned unscored seats', () => {
  const one = observation('one');
  const genuine = attempt('one', 'first');
  const check = attempts => inspectCriterionObservations([criterion('one')], [one], 2, 9.6, attempts);
  assert.deepEqual(check([genuine, attempt('one', 'retired', { abandoned: true, score: null, status: 'stopped' })]), { observations: [one], omittedCount: 0 });
  assert.deepEqual(check([genuine, attempt('one', 'scored', { abandoned: true, score: 8 })]), { observations: [], omittedCount: 1 });
});

test('verified criterion uses the exact minimum of distinct matching seats in the current round', () => {
  const row = { ...observation('one'), rootScoredSeats: 2, lowestRootScore: 9.65 };
  const roster = [
    attempt('one', 'a', { score: 9.9 }),
    attempt('ONE', 'b', { score: 9.65, reviewerSource: 'direct_bot' }),
    attempt('other', 'c', { score: 8 }),
    attempt('one', 'a', { round: 1, score: 7 }),
  ];
  const check = attempts => inspectCriterionObservations([criterion('one')], [row], 2, 9.6, attempts);
  assert.deepEqual(check(roster), { observations: [row], omittedCount: 0 });
  assert.deepEqual(check([{ ...roster[0], reviewerSource: 'nested_child' }, ...roster.slice(1)]), { observations: [], omittedCount: 1 });
  assert.deepEqual(check(undefined), { observations: [], omittedCount: 1 });
});


test('abandoned scored reviewers cannot attest any native criterion evidence kind', () => {
  const kinds = [
    ['pinned_input_integrity', 'pinned_input_integrity_verified'],
    ['reviewed_file_sha256', 'reviewed_file_sha256_verified'],
    ['reviewed_file_text_contains', 'reviewed_file_text_contains_verified'],
    ['reviewed_file_json_valid', 'reviewed_file_json_verified'],
    ['reviewed_file_toml_valid', 'reviewed_file_toml_verified'],
  ];
  for (const [kind, state] of kinds) {
    const row = { ...observation('one', state), rootScoredSeats: 2, lowestRootScore: 9.65 };
    const config = [criterion('one', kind)];
    const live = [attempt('one', 'a'), attempt('ONE', 'b', { score: 9.65 })];
    const inspect = (row, roster) => inspectCriterionObservations(config, [row], 2, 9.6, roster);
    assert.deepEqual(inspect(row, live), { observations: [row], omittedCount: 0 }, kind);
    const retired = [live[0], { ...live[1], abandoned: true }];
    assert.deepEqual(inspect(row, retired), { observations: [], omittedCount: 1 }, kind);
    const unverified = { ...row, state: 'native_evidence_unverified' };
    assert.deepEqual(inspect(unverified, retired), { observations: [unverified], omittedCount: 0 }, kind);
    assert.deepEqual(inspect(row, [...live, attempt('one', 'old', { round: 1, abandoned: true }), attempt('other', 'unrelated', { abandoned: true })]), { observations: [row], omittedCount: 0 }, kind);
  }
});

test('a supplied native observation array must cover every configured criterion', () => {
  const criteria = [criterion('required'), { ...criterion('optional'), required: false }];
  const required = observation('required');
  const optional = { ...observation('optional', 'optional'), rootScoredSeats: 0, lowestRootScore: null };
  assert.deepEqual(inspect(criteria, []), { observations: [], omittedCount: 2 });
  assert.deepEqual(inspect(criteria, [required]), { observations: [required], omittedCount: 1 });
  assert.deepEqual(inspect(criteria, [optional]), { observations: [optional], omittedCount: 1 });
  assert.deepEqual(inspect(criteria, [required, optional]), { observations: [required, optional], omittedCount: 0 });
  assert.deepEqual(inspect([], []), { observations: [], omittedCount: 0 });
  assert.deepEqual(inspect(criteria, undefined), { observations: [], omittedCount: 0 });
});

test('missing criteria and invalid supplied rows are counted independently without double counting', () => {
  const criteria = [criterion('present'), criterion('missing')];
  const valid = observation('present');
  const malformed = { ...valid, state: null };
  assert.deepEqual(inspect(criteria, [malformed]), { observations: [], omittedCount: 2 });
  assert.deepEqual(inspect(criteria, [valid, malformed]), { observations: [], omittedCount: 3 });
  assert.deepEqual(inspect(criteria, [valid, observation('unknown')]), { observations: [valid], omittedCount: 2 });
});
