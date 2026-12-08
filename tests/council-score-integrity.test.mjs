import test from 'node:test';
import assert from 'node:assert/strict';
import { seatScore, councilRounds, firstAndFinal, seatVerdict } from '../src/council.ts';

const seat = (score, lens = 'Security', round = 1) => ({
  name: lens, createdAt: 100, status: 'completed', council: { round, lens, score },
});
const team = workers => ({
  workers, councilSince: 100,
  config: { council: { target: 9, maxRounds: 3, reviewers: 0 } },
  councilStatus: { state: 'fixing', round: 1, target: 9, lowest: 8, stale: false },
});

test('scores outside the native 0-10 range are not reported reviewer scores', () => {
  for (const score of [-0.1, 10.1, 100, NaN, Infinity, -Infinity, null, undefined, '10']) {
    assert.equal(seatScore(seat(score)), null, String(score));
  }
});

test('invalid high scores cannot render a passing reviewer verdict', () => {
  const invalid = seat(10.1);
  assert.equal(seatVerdict(team([invalid]), invalid), null);
});

test('invalid scores do not contaminate round minima or lens history', () => {
  const rounds = councilRounds(team([seat(-1), seat(8.2, 'QA'), seat(12, 'QA', 2)]));
  assert.deepEqual(rounds.map(round => round.lowest), [8.2, null]);
  assert.deepEqual(firstAndFinal(rounds), [{ lens: 'QA', first: 8.2, final: 8.2 }]);
});

test('an abandoned seat with an invalid score does not count as a scored seat', () => {
  const rounds = councilRounds(team([{ ...seat(11), abandoned: true }, seat(8, 'QA')]));
  assert.equal(rounds[0].seats.length, 1);
  assert.equal(rounds[0].lowest, 8);
});

test('valid boundaries, fractional values and native status are preserved', () => {
  for (const score of [0, 0.1, 8.2, 9, 10]) assert.equal(seatScore(seat(score)), score);
  const valid = seat(10), snapshot = team([valid]);
  assert.equal(seatVerdict(snapshot, valid).tone, 'at');
  assert.equal(snapshot.councilStatus.state, 'fixing');
});
