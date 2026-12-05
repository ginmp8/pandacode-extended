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
