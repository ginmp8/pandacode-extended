import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

// Exercise the real controller's last admission check before it hands off to the
// native, exclusive installer. The native installer owns locking, signing and restart.
const mocks = {
  './bridge': 'export const nativeDesktop=true, preview=false; export const call=(...args)=>globalThis.__appUpdateFixture.call(...args);',
  './project-links': 'export const PROJECT_LINKS={releases:"https://example.invalid"};',
  './error-text': 'export const errorText=(cause)=>String(cause);',
  '@tauri-apps/api/app': 'export const getVersion=async()=>"1";',
  '@tauri-apps/api/core': 'export class Channel {}',
  '@tauri-apps/plugin-updater': 'export const check=async()=>globalThis.__appUpdateFixture.update;',
};
const controllerURL = new URL('../src/app-updates.ts', import.meta.url).href;
const hooks = registerHooks({ resolve(specifier, context, nextResolve) {
  if (context.parentURL === controllerURL) {
    if (specifier === './app-updates-policy') return nextResolve(new URL('../src/app-updates-policy.ts', import.meta.url).href, context);
    if (Object.hasOwn(mocks, specifier)) return { url: 'data:text/javascript,' + encodeURIComponent(mocks[specifier]), shortCircuit: true };
  }
  return nextResolve(specifier, context);
} });
const { startAppUpdates } = await import(controllerURL);
test.after(() => hooks.deregister());
const flush = () => new Promise(resolve => setImmediate(resolve));

async function fixture(t, initial = 'automatic') {
  let now = 1_000_000, busy = false, tick, onInput, installs = 0, downloads = 0;
  const previous = new Map();
  function replace(name, value) {
    previous.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, { configurable: true, writable: true, value });
  }
  t.after(() => {
    for (const [name, descriptor] of previous) {
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else delete globalThis[name];
    }
  });
  t.mock.method(Date, 'now', () => now);
  replace('localStorage', { getItem: () => initial, setItem() {} });
  replace('addEventListener', (_name, callback) => { onInput = callback; });
  replace('window', { setTimeout: () => 1, clearTimeout() {}, setInterval(callback) { tick = callback; return 2; }, clearInterval() {} });
  replace('__appUpdateFixture', {
    update: { rid: 7, version: '0.4.0' },
    async call(command, args) {
      if (command === 'app_update_install_supported') return true;
      if (command === 'app_update_publish') return;
      if (command === 'app_update_download') { assert.equal(args.rid, 7); downloads++; return 8; }
      if (command === 'app_update_install') { assert.equal(args.rid, 8); installs++; return true; }
      throw new Error('Unexpected command: ' + command);
    },
  });
  const app = startAppUpdates({ busy: () => busy, notify() {} });
  await app.check();
  function beforeNativeInstall(action) {
    const unsubscribe = app.subscribe(() => {
      if (app.state.kind === 'installing') { unsubscribe(); action(); }
    });
  }
  return { app, beforeNativeInstall, tick: async () => { tick(); await flush(); },
    idle: () => { now += 120_001; }, input: () => onInput(), busy: value => { busy = value; },
    counts: () => [installs, downloads] };
}

for (const mode of ['off', 'notify']) {
  test('switching to ' + mode + ' before native install prevents automatic dispatch', async t => {
    const f = await fixture(t);
    assert.equal(f.app.state.kind, 'ready');
    f.beforeNativeInstall(() => f.app.setMode(mode));
    f.idle(); await f.tick();
    assert.deepEqual(f.counts(), [0, 1]);
    assert.equal(f.app.state.kind, 'ready');
    await f.tick();
    assert.deepEqual(f.counts(), [0, 1]);
    await f.app.restart();
    assert.deepEqual(f.counts(), [1, 1]);
  });
}

test('an agent starting before native admission defers installation until idle and not busy', async t => {
  const f = await fixture(t);
  f.beforeNativeInstall(() => f.busy(true));
  f.idle(); await f.tick();
  assert.deepEqual(f.counts(), [0, 1]);
  assert.equal(f.app.state.kind, 'ready');
  f.busy(false); await f.tick();
  assert.deepEqual(f.counts(), [1, 1]);
});

test('new user input before native admission defers automatic installation until idle again', async t => {
  const f = await fixture(t);
  f.beforeNativeInstall(f.input);
  f.idle(); await f.tick();
  assert.deepEqual(f.counts(), [0, 1]);
  await f.tick();
  assert.deepEqual(f.counts(), [0, 1]);
  f.idle(); await f.tick();
  assert.deepEqual(f.counts(), [1, 1]);
});

test('an explicitly requested update in Off mode still installs without waiting for idle', async t => {
  const f = await fixture(t, 'off');
  assert.equal(f.app.state.kind, 'available');
  await f.app.restart();
  assert.deepEqual(f.counts(), [1, 1]);
});
