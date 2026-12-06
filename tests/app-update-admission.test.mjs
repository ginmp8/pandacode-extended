import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';

// Exercise the actual controller and policy. Only native IPC, the updater plugin,
// browser scheduling and unused view dependencies are replaced.
const mocks = {
  './bridge': 'export const nativeDesktop=true, preview=false; export const call=(...args)=>globalThis.__appUpdateFixture.call(...args);',
  './about-settings': 'export const PROJECT_LINKS={releases:"https://example.invalid"};',
  './error-text': 'export const errorText=(cause)=>String(cause);',
  './dom': 'export const icon=()=>"";',
  './motion': 'export const enterView=()=>{};',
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
  let now = 1_000_000, busy = false, tick, onInput, installs = 0, restarts = 0, signs = 0;
  let releaseSign;
  const signing = new Promise(resolve => { releaseSign = resolve; });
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
  replace('window', { setTimeout() {}, setInterval(callback) { tick = callback; } });
  replace('__appUpdateFixture', {
    update: { version: '0.4.0', async download() {}, async install() { installs++; } },
    async call(command) {
      if (command === 'app_update_install_supported') return true;
      if (command === 'local_sign_app') { if (++signs === 1) await signing; return; }
      if (command === 'restart_app') { restarts++; return; }
      throw new Error(`Unexpected command: ${command}`);
    },
  });
  const app = startAppUpdates({ busy: () => busy, notify() {} });
  await app.check();
  return {
    app, releaseSign, tick: () => tick(), idle: () => { now += 120_001; },
    input: () => onInput(), busy: value => { busy = value; },
    counts: () => [installs, restarts], signs: () => signs,
  };
}

for (const mode of ['off', 'notify']) {
  test(`switching to ${mode} during automatic pre-install signing does not install`, async t => {
    const f = await fixture(t);
    assert.equal(f.app.state.kind, 'ready');
    f.idle(); f.tick();
    assert.equal(f.signs(), 1);
    f.app.setMode(mode);
    f.releaseSign(); await flush();
    assert.deepEqual(f.counts(), [0, 0]);
    assert.equal(f.app.state.kind, 'ready');
    f.tick(); await flush();
    assert.deepEqual(f.counts(), [0, 0]);
    await f.app.restart();
    assert.deepEqual(f.counts(), [1, 1]);
  });
}

test('an agent starting during signing defers installation until idle and not busy', async t => {
  const f = await fixture(t);
  f.idle(); f.tick();
  assert.equal(f.signs(), 1);
  f.busy(true); f.releaseSign(); await flush();
  assert.deepEqual(f.counts(), [0, 0]);
  assert.equal(f.app.state.kind, 'ready');
  f.busy(false); f.tick(); await flush();
  assert.deepEqual(f.counts(), [1, 1]);
});

test('new user input during automatic signing defers installation until idle again', async t => {
  const f = await fixture(t);
  f.idle(); f.tick();
  assert.equal(f.signs(), 1);
  f.input(); f.releaseSign(); await flush();
  assert.deepEqual(f.counts(), [0, 0]);
  f.tick(); await flush();
  assert.deepEqual(f.counts(), [0, 0]);
  f.idle(); f.tick(); await flush();
  assert.deepEqual(f.counts(), [1, 1]);
});

test('an explicitly requested update in Off mode still installs without waiting for idle', async t => {
  const f = await fixture(t, 'off');
  assert.equal(f.app.state.kind, 'available');
  const completion = f.app.restart();
  await flush();
  assert.equal(f.signs(), 1);
  f.releaseSign(); await completion;
  assert.deepEqual(f.counts(), [1, 1]);
});
