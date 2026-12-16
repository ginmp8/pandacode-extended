import test from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';
register('data:text/javascript,' + encodeURIComponent(`export async function resolve(spec, ctx, next) {
  if (spec.endsWith('.svg?raw')) return next("data:text/javascript,export default %27%27", ctx);
  if (/^\\.\\.?\\//.test(spec) && !/\\.[cm]?[jt]s$/.test(spec)) { try { return await next(spec + '.ts', ctx); } catch {} }
  return next(spec, ctx);
}`));
const { createPandaOsActions, createPandaOsState } = await import('../src/pandaos-actions.ts');
const status = (enabled, signedIn = true) => ({
  configured: true, signedIn, account: signedIn ? { login: 'test' } : undefined,
  device: { id: 'local', name: 'Local', fingerprint: 'local-fingerprint' },
  connectionEnabled: enabled, hostEnabled: false, notifyEnabled: false, remoteFullAccess: false, connected: enabled && signedIn,
});
const device = id => ({ id, name: id, platform: 'Linux', fingerprint: 'test-fingerprint', host: true, online: true, lastSeen: 1, current: false });
function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
function fixture(call) {
  const state = createPandaOsState();
  state.remote = status(true);
  const announcements = [], focus = [];
  const actions = createPandaOsActions({ state, host: { call, openUrl: async () => {} }, ui: {
    render() {}, announce(text) { announcements.push(text); }, canFocusSignIn: () => false,
    focusAfterSignIn(fromFlow) { focus.push(fromFlow); },
  } });
  return { state, actions, announcements, focus };
}

test('PandaOS drops a device reply that arrives after Connect is disabled', async () => {
  const reply = deferred();
  const { state, actions } = fixture(command => {
    assert.equal(command, 'remote_devices');
    return reply.promise;
  });
  const pending = actions.loadDevices();
  actions.onRemoteStatus(status(false));
  reply.resolve([device('old')]);
  await pending;
  assert.deepEqual(state.devices, []);
});

test('PandaOS ignores late presence while Connect is disabled or signed out', () => {
  const { state, actions } = fixture(() => { throw new Error('Unexpected call'); });
  actions.onRemoteStatus(status(false));
  actions.onPresence([device('late')]);
  assert.deepEqual(state.devices, []);
  actions.onRemoteStatus(status(true, false));
  actions.onPresence([device('signed-out')]);
  assert.deepEqual(state.devices, []);
});

test('PandaOS presence received while enabled supersedes a pending device snapshot', async () => {
  const reply = deferred();
  const { state, actions } = fixture(() => reply.promise);
  const pending = actions.loadDevices();
  actions.onPresence([device('new')]);
  reply.resolve([device('old')]);
  await pending;
  assert.deepEqual(state.devices.map(item => item.id), ['new']);
});

test('PandaOS does not clear a newer device snapshot when an older request fails', async () => {
  const old = deferred(), fresh = deferred();
  const queue = [old.promise, fresh.promise];
  const { state, actions } = fixture(() => queue.shift());
  const first = actions.loadDevices(), second = actions.loadDevices();
  fresh.resolve([device('new')]);
  await second;
  old.reject(new Error('old request failed'));
  await first;
  assert.deepEqual(state.devices.map(item => item.id), ['new']);
});

test('PandaOS initial status cannot undo a newer Connect-off event', async () => {
  const reply = deferred();
  let deviceCalls = 0;
  const { state, actions } = fixture(command => {
    if (command === 'remote_status') return reply.promise;
    if (command === 'pandaos_load') return Promise.reject(new Error('No saved setups in this fixture'));
    if (command === 'cloud_connections') return Promise.resolve([]);
    if (command === 'remote_devices') { deviceCalls++; return Promise.resolve([device('old')]); }
    throw new Error(`Unexpected command: ${command}`);
  });
  const pending = actions.load();
  actions.onRemoteStatus(status(false));
  reply.resolve(status(true));
  await pending;
  assert.equal(state.remote.connectionEnabled, false);
  assert.deepEqual(state.devices, []);
  assert.equal(deviceCalls, 0);
});

test('PandaOS lists devices normally when Connect is re-enabled', async () => {
  const reply = deferred();
  const { state, actions } = fixture(() => reply.promise);
  actions.onRemoteStatus(status(false));
  actions.onRemoteStatus(status(true));
  reply.resolve([device('fresh')]);
  await reply.promise;
  assert.deepEqual(state.devices.map(item => item.id), ['fresh']);
});

test('PandaOS does not announce successful sign-in after Connect is disabled during device loading', async () => {
  const reply = deferred(), started = deferred();
  const { state, actions, announcements, focus } = fixture(command => {
    if (command === 'remote_sign_in_start') return Promise.resolve({ userCode: 'TEST', verificationUri: 'https://example.test', expiresIn: 60 });
    if (command === 'remote_sign_in_finish') return Promise.resolve(status(true));
    if (command === 'remote_devices') { started.resolve(); return reply.promise; }
    throw new Error(`Unexpected command: ${command}`);
  });
  state.remote = status(true, false);
  const signingIn = actions.startSignIn('hero');
  await started.promise;
  actions.onRemoteStatus(status(false));
  reply.resolve([device('old')]);
  await signingIn;
  assert.deepEqual(state.devices, []);
  assert.equal(state.remote.connectionEnabled, false);
  assert.ok(!announcements.includes('Signed in to PandaCode Connect'));
  assert.deepEqual(focus, []);
});

test('PandaOS sign-in completion supersedes an older initial status reply', async () => {
  const reply = deferred();
  const { state, actions } = fixture(command => {
    if (command === 'remote_status') return reply.promise;
    if (command === 'pandaos_load') return Promise.reject(new Error('No saved setups in this fixture'));
    if (command === 'cloud_connections') return Promise.resolve([]);
    if (command === 'remote_sign_in_start') return Promise.resolve({ userCode: 'TEST', verificationUri: 'https://example.test', expiresIn: 60 });
    if (command === 'remote_sign_in_finish') return Promise.resolve(status(true));
    if (command === 'remote_devices') return Promise.resolve([device('fresh')]);
    throw new Error(`Unexpected command: ${command}`);
  });
  state.remote = status(true, false);
  const pending = actions.load();
  await actions.startSignIn('hero');
  reply.resolve(status(true, false));
  await pending;
  assert.equal(state.remote.signedIn, true);
  assert.deepEqual(state.devices.map(item => item.id), ['fresh']);
});

test('PandaOS does not focus a stale sign-in flow after a Connect-off event', async () => {
  const reply = deferred();
  const { actions, focus } = fixture(() => reply.promise);
  actions.onRemoteStatus(status(true));
  actions.onRemoteStatus(status(false));
  reply.resolve([device('old')]);
  await reply.promise;
  await Promise.resolve();
  assert.deepEqual(focus, []);
});
