import test from 'node:test';
import assert from 'node:assert/strict';
import { createBotChannelRosterRefresh } from '../src/bot-channel-roster-refresh.ts';

function fixture() {
  const pendingBots = [], pendingChannels = [];
  let bots = ['removed-bot'], channels = ['old-channel'];
  const applied = [];
  const pending = list => new Promise((resolve, reject) => list.push({ resolve, reject }));
  const refresh = createBotChannelRosterRefresh(
    () => pending(pendingBots), () => pending(pendingChannels),
    (nextBots, nextChannels) => { bots = nextBots; channels = nextChannels; applied.push([bots, channels]); },
  );
  return { refresh, pendingBots, pendingChannels, applied, current: () => [bots, channels] };
}

test('a later partial roster read cannot restore a removed Council reviewer', async () => {
  const h = fixture();
  const older = h.refresh(), partial = h.refresh();
  h.pendingBots[1].reject(new Error('offline'));
  await Promise.resolve();
  h.pendingBots[0].resolve(['eligible-bot']);
  h.pendingChannels[0].resolve(['current-channel']);
  await older;
  h.pendingChannels[1].resolve(['unpaired-channel']);
  await partial;
  assert.deepEqual(h.current(), [['eligible-bot'], ['current-channel']]);
  assert.equal(h.applied.length, 1);
});

test('a later partial roster read cannot restore an archived Channel', async () => {
  const h = fixture();
  const older = h.refresh(), partial = h.refresh();
  h.pendingChannels[1].reject(new Error('offline'));
  await Promise.resolve();
  h.pendingBots[0].resolve(['eligible-bot']);
  h.pendingChannels[0].resolve([]);
  await older;
  h.pendingBots[1].resolve(['unpaired-bot']);
  await partial;
  assert.deepEqual(h.current(), [['eligible-bot'], []]);
  assert.equal(h.applied.length, 1);
});

test('a failed newer pair does not suppress an older successful pair', async () => {
  const h = fixture();
  const older = h.refresh(), failed = h.refresh();
  h.pendingBots[1].reject(new Error('offline'));
  h.pendingChannels[1].reject(new Error('offline'));
  await failed;
  assert.deepEqual(h.current(), [['removed-bot'], ['old-channel']]);
  h.pendingBots[0].resolve(['eligible-bot']);
  h.pendingChannels[0].resolve(['current-channel']);
  await older;
  assert.deepEqual(h.current(), [['eligible-bot'], ['current-channel']]);
  assert.equal(h.applied.length, 1);
});

test('a complete newer pair wins even when both lists are empty', async () => {
  const h = fixture();
  const older = h.refresh(), latest = h.refresh();
  h.pendingBots[1].resolve([]);
  h.pendingChannels[1].resolve([]);
  await latest;
  h.pendingBots[0].resolve(['removed-bot']);
  h.pendingChannels[0].resolve(['old-channel']);
  await older;
  assert.deepEqual(h.current(), [[], []]);
  assert.equal(h.applied.length, 1);
});

test('a failed pair still waits for both reads before a refresh completes', async () => {
  const h = fixture();
  let settled = false;
  const pending = h.refresh().then(() => { settled = true; });
  h.pendingBots[0].reject(new Error('offline'));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(settled, false);
  h.pendingChannels[0].resolve(['unpaired-channel']);
  await pending;
  assert.equal(h.applied.length, 0);
});
