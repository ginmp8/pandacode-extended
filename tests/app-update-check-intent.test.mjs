import test from 'node:test';
import assert from 'node:assert/strict';
import { register } from 'node:module';

// Exercise the real updater controller; only the browser/native network boundary is replaced.
const modules = {
  './bridge': `export const nativeDesktop = true, preview = false; export const call = (...args) => globalThis.__updateFixture.call(...args);`,
  './project-links': `export const PROJECT_LINKS = { releases: 'https://example.test/releases' };`,
  './error-text': `export const errorText = (cause, fallback) => cause?.message ?? fallback;`,
  '@tauri-apps/api/app': 'export const getVersion = async () => "1";',
  '@tauri-apps/plugin-updater': `export const check = () => globalThis.__updateFixture.check();`,
};
register('data:text/javascript,' + encodeURIComponent(`const modules = ${JSON.stringify(modules)};
export async function resolve(spec, ctx, next) {
  if (ctx.parentURL?.endsWith('/src/app-updates.ts')) {
    if (Object.hasOwn(modules, spec)) return { url: 'data:text/javascript,' + encodeURIComponent(modules[spec]), shortCircuit: true };
    if (spec === './app-updates-policy') return next(spec + '.ts', ctx);
  }
  return next(spec, ctx);
}`));
const { startAppUpdates } = await import('../src/app-updates.ts');

function deferred() {
  let resolve;
  const promise = new Promise(yes => { resolve = yes; });
  return { promise, resolve };
}

function fixture(t, savedMode) {
  const known = deferred();
  const scheduled = [];
  let requests = 0;
  const replacements = {
    __updateFixture: {
      call(command) {
        if (command === 'app_update_publish') return Promise.resolve();
        assert.equal(command, 'app_update_install_supported');
        return known.promise;
      },
      async check() { requests++; return null; },
    },
    localStorage: { getItem: () => savedMode, setItem() {} },
    addEventListener() {},
    window: { setTimeout: fn => scheduled.push(fn), clearTimeout() {}, setInterval() {}, clearInterval() {} },
  };
  for (const [key, value] of Object.entries(replacements)) {
    const old = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis, key, { configurable: true, writable: true, value });
    t.after(() => old ? Object.defineProperty(globalThis, key, old) : delete globalThis[key]);
  }
  const updates = startAppUpdates({ busy: () => false, notify() {} });
  return { updates, known, scheduled, requests: () => requests };
}

function settled(updates) {
  if (updates.state.kind !== 'checking') return Promise.resolve();
  return new Promise(resolve => {
    const unsubscribe = updates.subscribe(() => {
      if (updates.state.kind !== 'checking') { unsubscribe(); resolve(); }
    });
  });
}

for (const mode of ['automatic', 'notify']) {
  test(`${mode}: switching Off before native readiness prevents a background release request`, { timeout: 3000 }, async t => {
    const { updates, known, scheduled, requests } = fixture(t, mode);
    scheduled[0]();
    assert.equal(updates.state.kind, 'checking');
    updates.setMode('off');
    const done = settled(updates);
    known.resolve(true);
    await done;
    assert.equal(requests(), 0);
    assert.equal(updates.state.kind, 'idle');
  });
}

test('Off does not disable an explicit check', { timeout: 3000 }, async t => {
  const { updates, known, scheduled, requests } = fixture(t, 'off');
  assert.equal(scheduled.length, 0, 'Off schedules no automatic check');
  assert.equal(requests(), 0);
  const done = updates.check();
  known.resolve(true);
  await done;
  assert.equal(requests(), 1);
  assert.equal(updates.state.kind, 'current');
});

test('an explicit check can join a pending background check after switching Off', { timeout: 3000 }, async t => {
  const { updates, known, scheduled, requests } = fixture(t, 'automatic');
  scheduled[0]();
  updates.setMode('off');
  const done = updates.check();
  known.resolve(true);
  await done;
  assert.equal(requests(), 1);
  assert.equal(updates.state.kind, 'current');
});

test('enabling then disabling updates before native readiness does not authorize a background request', { timeout: 3000 }, async t => {
  const { updates, known, requests } = fixture(t, 'off');
  updates.setMode('automatic');
  updates.setMode('off');
  const done = settled(updates);
  known.resolve(true);
  await done;
  assert.equal(requests(), 0);
  assert.equal(updates.state.kind, 'idle');
});

test('re-enabling an automatic check preserves the upstream request path', { timeout: 3000 }, async t => {
  const { updates, known, scheduled, requests } = fixture(t, 'automatic');
  scheduled[0]();
  updates.setMode('off');
  updates.setMode('automatic');
  const done = settled(updates);
  known.resolve(true);
  await done;
  assert.equal(requests(), 1);
  assert.equal(updates.state.kind, 'current');
});
