import test from 'node:test';
import assert from 'node:assert/strict';

async function fixture(t) {
  globalThis.window = { __relayManual: true, setTimeout, clearTimeout };
  t.after(() => { delete globalThis.window; });
  const { previewRelay, previewRelayView, previewRelayConnecting } = await import(`../src/preview-relay.ts?case=${encodeURIComponent(t.name)}`);
  const switches = [];
  const host = { emit() {}, status: () => ({ relay: previewRelayView(), relayConnecting: previewRelayConnecting() }), switchTo: on => switches.push(on) };
  const start = id => previewRelay('remote_relay_connect_start', { attemptId: id, endpoint: { kind: 'url', url: `https://${id}.example.test` } }, host);
  const finish = id => previewRelay('remote_relay_connect_finish', { attemptId: id }, host);
  const cancel = id => previewRelay('remote_relay_connect_cancel', { attemptId: id }, host);
  return { start, finish, cancel, switches, previewRelayView, previewRelayConnecting };
}

test('cancelled relay approval cannot switch the active relay', async t => {
  const f = await fixture(t);
  f.start('old');
  const result = f.finish('old');
  const rejected = assert.rejects(result, /cancelled/i);
  const approve = window.__relayApprove;
  assert.equal(f.cancel('old').cancelled, true);
  await rejected;
  approve();
  assert.deepEqual(f.switches, []);
  assert.equal(f.previewRelayView().kind, 'connect');
});

test('retired relay callbacks cannot consume a newer attempt', async t => {
  const f = await fixture(t);
  f.start('old');
  const old = f.finish('old');
  const rejected = assert.rejects(old, /cancelled/i);
  const oldApprove = window.__relayApprove;
  const oldFail = window.__relayFail;
  f.start('new');
  await rejected;
  const current = f.finish('new');
  const approve = window.__relayApprove;
  oldApprove();
  oldFail('late error');
  assert.deepEqual(f.switches, []);
  assert.equal(window.__relayApprove, approve);
  assert.equal(f.previewRelayConnecting(), true);
  approve();
  await current;
  assert.equal(f.previewRelayView().name, 'new.example.test');
});

test('a duplicate relay finish cannot replace the current poll', async t => {
  const f = await fixture(t);
  f.start('one');
  const current = f.finish('one');
  const approve = window.__relayApprove;
  const duplicate = f.finish('one');
  duplicate.catch(() => {});
  assert.equal(window.__relayApprove, approve);
  await assert.rejects(duplicate, /Start connecting to PandaOS first/);
  approve();
  await current;
  assert.deepEqual(f.switches, [true]);
});

test('successful relay finish retires its attempt and callback', async t => {
  const f = await fixture(t);
  f.start('one');
  const current = f.finish('one');
  const approve = window.__relayApprove;
  approve();
  await current;
  approve();
  assert.deepEqual(f.switches, [true]);
  assert.equal(f.cancel('one').cancelled, false);
});

test('approval winning the cancel race remains successful', async t => {
  const f = await fixture(t);
  f.start('one');
  const current = f.finish('one');
  window.__relayCommitBeforeCancel = true;
  assert.equal(f.cancel('one').cancelled, false);
  await current;
  assert.deepEqual(f.switches, [true]);
  assert.equal(f.previewRelayView().name, 'one.example.test');
});
