import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

const source = readFileSync(new URL('../src/file-explorer.ts', import.meta.url), 'utf8');
const { outputText } = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } });

function fixture() {
  const window = new EventTarget();
  const document = new EventTarget();
  document.hidden = false;
  document.querySelectorAll = () => [{ checkVisibility: () => true }];
  let interval;
  window.setInterval = fn => { interval = fn; return 1; };
  window.clearInterval = () => { interval = undefined; };
  window.clearTimeout = () => {};
  window.setTimeout = () => 1;
  let focused = true;
  const exports = {};
  new Function('exports','require','window','document',outputText)(
    exports, name => name === './window-focus' ? { windowFocused: () => focused, onWindowFocus: () => {} } : {}, window, document,
  );
  const requests = [];
  exports.setFilePollMounted(true);
  exports.createFileExplorer({
    refresh: () => new Promise(resolve => requests.push(resolve)),
    busy: () => false, report: error => { throw error; },
  });
  return {
    requests, tick: () => interval?.(),
    focus: () => { focused = true; window.dispatchEvent(new Event('focus')); },
    hide: () => { document.hidden = true; document.dispatchEvent(new Event('visibilitychange')); },
    show: () => { document.hidden = false; document.dispatchEvent(new Event('visibilitychange')); },
    unmount: () => exports.setFilePollMounted(false),
  };
}
const settle = () => new Promise(resolve => setImmediate(resolve));

test('returning focus during an in-flight poll queues one fresh read after it settles', async () => {
  const f = fixture();
  f.tick();
  assert.equal(f.requests.length,1);
  f.focus();
  f.focus();
  f.tick(); // ordinary periodic reads do not queue work
  assert.equal(f.requests.length,1);
  f.requests[0](false);
  await settle();
  assert.equal(f.requests.length,2);
  f.requests[1](false);
  await settle();
  assert.equal(f.requests.length,2);
});

test('queued focus refresh is dropped once the explorer becomes hidden or unmounted', async () => {
  for (const cancel of ['hide','unmount']) {
    const f = fixture();
    f.tick();
    f.focus();
    f[cancel]();
    f.requests[0](false);
    await settle();
    assert.equal(f.requests.length,1, cancel);
  }
});

test('showing an in-flight hidden explorer queues a single fresh visible read', async () => {
  const f = fixture();
  f.tick();
  f.hide();
  f.show();
  f.requests[0](false);
  await settle();
  assert.equal(f.requests.length,2);
  f.requests[1](false);
  await settle();
  assert.equal(f.requests.length,2);
});
