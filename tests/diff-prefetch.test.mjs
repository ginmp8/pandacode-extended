import test from 'node:test';
import assert from 'node:assert/strict';
import { setBackgroundDiffsPaused, waitForBackgroundDiffs } from '../src/diff-prefetch.ts';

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
