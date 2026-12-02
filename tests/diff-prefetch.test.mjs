import test from 'node:test';
import assert from 'node:assert/strict';
import { preloadDiffsAfterPaint, setBackgroundDiffsPaused, waitForBackgroundDiffs } from '../src/diff-prefetch.ts';

const tick = () => new Promise(resolve => setImmediate(resolve));

test('background diff work remains paused across rapid Channel transitions', async () => {
  setBackgroundDiffsPaused(true);
  try {
    let released = 0;
    const pending = waitForBackgroundDiffs().then(() => released++);
    await tick();
    assert.equal(released, 0);
    setBackgroundDiffsPaused(false);
    setBackgroundDiffsPaused(true);
    await tick();
    assert.equal(released, 0);
    setBackgroundDiffsPaused(false);
    await pending;
    assert.equal(released, 1);
    await waitForBackgroundDiffs();
  } finally {
    setBackgroundDiffsPaused(false);
  }
});

test('speculative diff startup requires a live Changes view and coalesces repeated renders', t => {
  const frames = [], tasks = [];
  const originalFrame = globalThis.requestAnimationFrame;
  globalThis.requestAnimationFrame = callback => frames.push(callback);
  t.after(() => {
    if (originalFrame === undefined) delete globalThis.requestAnimationFrame;
    else globalThis.requestAnimationFrame = originalFrame;
    setBackgroundDiffsPaused(false);
  });
  t.mock.method(globalThis, 'setTimeout', callback => tasks.push(callback));
  let wanted = false;
  const isWanted = () => wanted;
  preloadDiffsAfterPaint(isWanted);
  assert.equal(frames.length, 0, 'a hidden Changes view must not queue speculative startup');
  wanted = true;
  preloadDiffsAfterPaint(isWanted);
  preloadDiffsAfterPaint(isWanted);
  assert.equal(frames.length, 1, 'multiple renders share one queued frame');
  frames.shift()();
  assert.equal(tasks.length, 1);
  wanted = false;
  tasks.shift()();
  wanted = true;
  preloadDiffsAfterPaint(isWanted);
  assert.equal(frames.length, 1, 'departed demand must not start the import or consume a later request');
  frames.shift()();
  setBackgroundDiffsPaused(true);
  tasks.shift()();
  preloadDiffsAfterPaint(isWanted);
  assert.equal(frames.length, 0, 'Channel navigation prevents queued background work');
  setBackgroundDiffsPaused(false);
  preloadDiffsAfterPaint(isWanted);
  assert.equal(frames.length, 1, 'a later eligible Changes view can warm normally');
  frames.shift()();
  wanted = false;
  tasks.shift()();
});
