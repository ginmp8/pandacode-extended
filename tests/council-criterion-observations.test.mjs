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
const inspect = (criteria, rows, round = 2, target = 9.6) =>
  inspectCriterionObservations(criteria, rows, round, target);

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
