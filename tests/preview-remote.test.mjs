import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

// Vite resolves the extensionless preview import; Node's test runner needs its suffix.
async function fixture(t) {
  const hooks = registerHooks({ resolve(specifier, context, nextResolve) {
    return nextResolve(specifier === './preview-relay' ? './preview-relay.ts' : specifier, context);
  } });
  globalThis.window = { __signInDelay: 400 };
  t.after(() => { delete globalThis.window; });
  let invokeRemote;
  try { ({ invokeRemote } = await import(`../src/preview-remote.ts?case=${encodeURIComponent(t.name)}`)); }
  finally { hooks.deregister(); }
  const events = [];
  const call = (command, args = {}) => invokeRemote(command, args, (name, payload) => events.push({ name, payload }));
  return { call, events };
}

async function begin(call) {
  await call('remote_set_connection_enabled', { enabled: true });
  await call('remote_sign_in_start');
}

// Capture rejection immediately so a cancelled flow cannot become an unhandled rejection.
function finish(call) {
  return call('remote_sign_in_finish').then(value => ({ value }), error => ({ error }));
}

test('a new preview sign-in start retires the earlier pending finish', async t => {
  const { call } = await fixture(t);
  t.mock.timers.enable({ apis: ['setTimeout'] });
  await begin(call);
  const old = finish(call);
  await call('remote_sign_in_start');
  t.mock.timers.tick(400);
  assert.match((await old).error?.message ?? '', /cancel/i);
  assert.equal((await call('remote_status')).signedIn, false);
  const current = finish(call);
  await Promise.resolve();
  t.mock.timers.tick(400);
  assert.equal((await current).value?.signedIn, true);
});

test('cancelling overlapping preview finishes retires both polls', async t => {
  const { call } = await fixture(t);
  t.mock.timers.enable({ apis: ['setTimeout'] });
  await begin(call);
  const first = finish(call);
  const second = finish(call);
  await call('remote_sign_in_cancel');
  t.mock.timers.tick(400);
  for (const result of await Promise.all([first, second])) {
    assert.match(result.error?.message ?? '', /cancel/i);
  }
  assert.equal((await call('remote_status')).signedIn, false);
});

test('preview sign-out cancels an unfinished sign-in', async t => {
  const { call } = await fixture(t);
  t.mock.timers.enable({ apis: ['setTimeout'] });
  await begin(call);
  const old = finish(call);
  await call('remote_sign_out');
  t.mock.timers.tick(400);
  assert.match((await old).error?.message ?? '', /cancel/i);
  assert.equal((await call('remote_status')).signedIn, false);
});

test('preview presence never repopulates devices while Connect is off or signed out', async t => {
  const { call, events } = await fixture(t);
  t.mock.timers.enable({ apis: ['setTimeout'] });
  await begin(call);
  const current = finish(call);
  await Promise.resolve();
  t.mock.timers.tick(400);
  assert.equal((await current).value?.signedIn, true);
  await call('remote_status');
  await call('orchestration_status');
  await call('remote_set_connection_enabled', { enabled: false });
  events.length = 0;
  window.__remoteOnline('dev-studio', false);
  window.__machineHost('dev-mini', true);
  window.__remoteRevoke('dev-laptop');
  await call('remote_set_host_enabled', { enabled: true });
  assert.deepEqual(events.filter(e => e.name === 'remote://presence').map(e => e.payload), [[], [], [], []]);
  assert.deepEqual(await call('remote_devices'), []);
  await call('remote_set_connection_enabled', { enabled: true });
  const devices = await call('remote_devices');
  assert.ok(devices.length > 0);
  assert.equal(devices.find(d => d.id === 'dev-studio').online, false);
  assert.equal(devices.find(d => d.id === 'dev-mini').host, true);
  assert.equal(devices.some(d => d.id === 'dev-laptop'), false);
  await call('remote_sign_out');
  events.length = 0;
  window.__remoteOnline('dev-studio', true);
  assert.deepEqual(events.filter(e => e.name === 'remote://presence').map(e => e.payload), [[]]);
});
