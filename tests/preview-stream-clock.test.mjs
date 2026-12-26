import test from 'node:test';
import assert from 'node:assert/strict';
import { previewNormalChunkEnd } from '../src/preview-stream-clock.ts';

const output = 'This is the browser preview. Your task and conversation are saved in this preview session, but no agent or shell is running here.\n\nOpen the native PandaCode app to work with your files using Claude Code, Codex, or Kimi Code. The desktop app connects to the CLI tools installed on your machine.';

function replay(callbackInterval) {
  let cursor = 0, elapsed = 0, toolRunning = true, toolAt = -1;
  const chunks = [];
  while (cursor < output.length) {
    const end = previewNormalChunkEnd(cursor, output.length, elapsed, toolRunning);
    assert.ok(end > cursor && end <= output.length);
    chunks.push(output.slice(cursor, end));
    cursor = end;
    if (toolRunning && cursor >= 130) { toolRunning = false; toolAt = cursor; }
    if (cursor < output.length) elapsed += callbackInterval;
  }
  return { text: chunks.join(''), chunks, elapsed, toolAt };
}

test('normal preview preserves every nominal chunk and tool completion boundary', () => {
  const result = replay(24);
  assert.equal(result.text, output);
  assert.equal(result.toolAt, 130);
  assert.ok(result.chunks.slice(0, -1).every(chunk => chunk.length === 13));
  assert.equal(result.elapsed, (Math.ceil(output.length / 13) - 1) * 24);
});

test('delayed callbacks catch up without losing output or moving the tool boundary', () => {
  const result = replay(250);
  assert.equal(result.text, output);
  assert.equal(result.toolAt, 130);
  assert.ok(result.elapsed < 1500, `stream took ${result.elapsed}ms despite a sub-second nominal schedule`);
  assert.ok(result.chunks.length < Math.ceil(output.length / 13));
});

test('an early callback advances and the final chunk never exceeds the output', () => {
  assert.equal(previewNormalChunkEnd(0, 100, -1, true), 13);
  assert.equal(previewNormalChunkEnd(286, 290, 5000, false), 290);
});
