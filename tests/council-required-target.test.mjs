import test from 'node:test';
import assert from 'node:assert/strict';
import { seatVerdict } from '../src/council.ts';

const seat = (lens, score) => ({ createdAt: 100, council: { round: 1, lens, score } });
const snapshot = (workers, criteria, state = 'fixing', target = 9) => ({
  workers, councilSince: 100,
  config: { council: { target, maxRounds: 3, reviewers: 0, criteria } },
  councilStatus: { state, round: 1, target, lowest: 8, stale: false },
});
const criterion = (lens, target, required = true) => ({ id: lens, lens, target, required });

test('a required lens above the root target is not displayed as passing', () => {
  const security = seat('  SECURITY  ', 9.2), other = seat('Other', 8);
  const team = snapshot([security, other], [criterion('Security', 9.5)]);
  assert.deepEqual(seatVerdict(team, security), { text: 'Scored 9.2 · below 9.5', tone: 'below' });
});

test('a required lens meets its higher threshold without changing native state', () => {
  const security = seat('Security', 9.5);
  const team = snapshot([security], [criterion('Security', 9.5)]);
  assert.deepEqual(seatVerdict(team, security), { text: 'Scored 9.5 · at target', tone: 'at' });
  assert.equal(team.councilStatus.state, 'fixing');
});

test('an open round still displays the stricter threshold without a settled warning', () => {
  const security = seat('Security', 9.2);
  assert.deepEqual(seatVerdict(snapshot([security], [criterion('Security', 9.5)], 'reviewing'), security),
    { text: 'Scored 9.2 · below 9.5', tone: '' });
});

test('optional criteria and other lenses retain the legacy root target', () => {
  const security = seat('Security', 9.2), other = seat('Other', 9.2);
  const team = snapshot([security, other], [criterion('Security', 9.5, false), criterion('Unrelated', 10)]);
  assert.equal(seatVerdict(team, security).tone, 'at');
  assert.equal(seatVerdict(team, other).tone, 'at');
});

test('a lower required target cannot weaken the root target', () => {
  const security = seat('Security', 8.9);
  assert.deepEqual(seatVerdict(snapshot([security], [criterion('Security', 8)]), security),
    { text: 'Scored 8.9 · below 9.0', tone: 'below' });
});

test('unscored and non-criterion seats keep the ordinary row behavior', () => {
  const low = seat('A', 8), mid = seat('B', 8.8), pending = seat('C', null);
  const team = snapshot([low, mid, pending], []);
  assert.equal(seatVerdict(team, low).tone, 'below');
  assert.equal(seatVerdict(team, mid).tone, '');
  assert.equal(seatVerdict(team, pending), null);
});

test('historical seats do not acquire the current cycle criterion', () => {
  const security = { ...seat('Security', 9.2), createdAt: 99 };
  assert.equal(seatVerdict(snapshot([security], [criterion('Security', 9.5)]), security).tone, 'at');
});
