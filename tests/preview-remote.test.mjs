import test from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';

register('data:text/javascript,' + encodeURIComponent(`export async function resolve(spec, ctx, next) {
  if (/^\\.\\.?\\//.test(spec) && !/\\.[cm]?[jt]s$/.test(spec)) { try { return await next(spec + '.ts', ctx); } catch {} }
  return next(spec, ctx);
}`));

test('remote preview never publishes devices while paused or signed out', async t => {
  const previous = globalThis.window;
  globalThis.window = { __signInDelay: 1 };
  t.after(() => { globalThis.window = previous; });
  const { invokeRemote } = await import('../src/preview-remote.ts');
  const presence = [];
  const call = (command, args = {}) => invokeRemote(command, args, (name, payload) => {
    if (name === 'remote://presence') presence.push(payload);
  });
  await call('remote_status');
  await call('orchestration_status');
  await call('remote_set_connection_enabled', { enabled: true });
  await call('remote_sign_in_start');
  await call('remote_sign_in_finish');
  assert.ok((await call('remote_devices')).length > 0);
  await call('remote_set_connection_enabled', { enabled: false });
  presence.length = 0;
  window.__remoteOnline('dev-studio', false);
  window.__machineHost('dev-mini', true);
  await call('remote_set_host_enabled', { enabled: true });
  assert.deepEqual(presence, [[], [], []]);
  assert.deepEqual(await call('remote_targets'), []);
  await call('remote_set_connection_enabled', { enabled: true });
  assert.ok((await call('remote_devices')).length > 0);
  await call('remote_sign_out');
  presence.length = 0;
  window.__remoteOnline('dev-studio', true);
  window.__remoteRevoke('dev-laptop');
  assert.deepEqual(presence, [[], []]);
  assert.deepEqual(await call('remote_devices'), []);
});

test('signing out cancels a pending preview sign-in', async t => {
  const previous = globalThis.window;
  globalThis.window = { __signInDelay: 60_000 };
  t.after(() => { globalThis.window = previous; });
  const { invokeRemote } = await import('../src/preview-remote.ts');
  const call = (command, args = {}) => invokeRemote(command, args, () => {});
  await call('remote_set_connection_enabled', { enabled: true });
  await call('remote_sign_in_start');
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const finish = call('remote_sign_in_finish');
  const outcome = finish.then(() => 'signed in', error => error.message);
  await call('remote_sign_out');
  t.mock.timers.tick(60_000);
  assert.equal(await outcome, 'Sign-in cancelled');
  assert.equal((await call('remote_status')).signedIn, false);
});

test('revoking a remote device removes its link and keeps it absent after presence refresh', async t => {
  const previous = globalThis.window;
  globalThis.window = { __signInDelay: 1 };
  t.after(() => { globalThis.window = previous; });
  const { invokeRemote } = await import('../src/preview-remote.ts');
  const events = [];
  const call = (command, args = {}) => invokeRemote(command, args, (name, payload) => events.push({ name, payload }));
  const deviceId = 'dev-nas';
  await call('remote_status');
  await call('remote_set_connection_enabled', { enabled: true });
  await call('remote_sign_in_start');
  await call('remote_sign_in_finish');
  try {
    assert.ok((await call('remote_targets')).some(device => device.deviceId === deviceId));
    await call('orchestration_set_link', { deviceId, access: 'read' });
    events.length = 0;
    await call('remote_revoke_device', { deviceId });
    assert.ok(events.some(event => event.name === 'remote://presence' && !event.payload.some(device => device.id === deviceId)));
    assert.ok(events.some(event => event.name === 'orchestration://status' && !event.payload.links.some(link => link.deviceId === deviceId)));
    assert.ok(!(await call('remote_devices')).some(device => device.id === deviceId));
    assert.ok(!(await call('remote_targets')).some(device => device.deviceId === deviceId));
    window.__remoteOnline(deviceId, true);
    await call('remote_set_connection_enabled', { enabled: false });
    await call('remote_set_connection_enabled', { enabled: true });
    assert.ok(!(await call('remote_devices')).some(device => device.id === deviceId));
    assert.ok(!(await call('remote_targets')).some(device => device.deviceId === deviceId));
    await assert.rejects(call('orchestration_set_link', { deviceId, access: 'read' }), /Turn on remote control/);
  } finally {
    await call('remote_sign_out');
  }
});

// Each race gets a fresh ordinary Connect module so earlier sign-ins cannot mask its outcome.
async function signInRace(t) {
  const previous = globalThis.window;
  globalThis.window = { __signInDelay: 400 };
  t.after(() => { globalThis.window = previous; });
  const { invokeRemote } = await import(`../src/preview-remote.ts?case=${encodeURIComponent(t.name)}`);
  const events = [];
  const call = (command, args = {}) => invokeRemote(command, args, (name, payload) => events.push({ name, payload }));
  t.mock.timers.enable({ apis: ['setTimeout'] });
  await call('remote_set_connection_enabled', { enabled: true });
  await call('remote_sign_in_start');
  return { call, events };
}

// Observe rejections immediately, including a superseded finish that rejects before the next action.
function finishSignIn(call) {
  return call('remote_sign_in_finish').then(value => ({ value }), error => ({ error }));
}

test('a new preview sign-in start retires the earlier pending finish', async t => {
  const { call, events } = await signInRace(t);
  const old = finishSignIn(call);
  await call('remote_sign_in_start');
  t.mock.timers.tick(400);
  assert.match((await old).error?.message ?? '', /cancel/i);
  assert.equal((await call('remote_status')).signedIn, false);
  assert.deepEqual(await call('remote_devices'), []);
  const current = finishSignIn(call);
  await Promise.resolve();
  t.mock.timers.tick(400);
  assert.equal((await current).value?.signedIn, true);
  assert.equal(events.filter(e => e.name === 'remote://status' && e.payload.signedIn).length, 1);
});

test('cancelling overlapping preview finishes retires both polls', async t => {
  const { call, events } = await signInRace(t);
  const first = finishSignIn(call);
  const second = finishSignIn(call);
  await call('remote_sign_in_cancel');
  t.mock.timers.tick(400);
  for (const result of await Promise.all([first, second])) {
    assert.match(result.error?.message ?? '', /cancel/i);
  }
  assert.equal((await call('remote_status')).signedIn, false);
  assert.deepEqual(await call('remote_devices'), []);
  assert.equal(events.some(e => e.name === 'remote://status' && e.payload.signedIn), false);
});

test('pausing Connect retires an unfinished sign-in without reviving it on resume', async t => {
  const { call, events } = await signInRace(t);
  const old = finishSignIn(call);
  await call('remote_set_connection_enabled', { enabled: false });
  await call('remote_set_connection_enabled', { enabled: true });
  t.mock.timers.tick(400);
  assert.match((await old).error?.message ?? '', /cancel/i);
  assert.equal((await call('remote_status')).signedIn, false);
  assert.deepEqual(await call('remote_devices'), []);
  assert.equal(events.some(e => e.name === 'remote://status' && e.payload.signedIn), false);
});
