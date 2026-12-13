import assert from 'node:assert/strict';
import { EventEmitter } from 'node:events';
import { test } from 'node:test';
import { capturePreviewBoot } from './preview-boot-diagnostics.mjs';

const setup = () => {
  const page = new EventEmitter(), lines = [];
  const stop = capturePreviewBoot(page, line => lines.push(line));
  const send = (type, value) => page.emit('console', { type: () => type, text: () => value });
  return { page, lines, stop, send };
};

test('logs only fixed numeric stages and stops on complete', () => {
  const { page, lines, send } = setup();
  send('debug', '[preview-boot] boot-start 10 0');
  send('debug', '[preview-boot] inspector-read-settled 42 3');
  send('debug', '[preview-boot] boot-complete 43 0');
  send('error', 'private detail');
  assert.deepEqual(lines, ['[preview-boot] boot-start 10 0', '[preview-boot] inspector-read-settled 42 3', '[preview-boot] boot-complete 43 0']);
  assert.equal(page.listenerCount('console'), 0);
  assert.equal(page.listenerCount('pageerror'), 0);
});

test('filters arbitrary console content and never reads error payload', () => {
  const { page, lines, send } = setup();
  send('debug', '[preview-boot] private-token 10 0');
  send('debug', '[preview-boot] boot-start 10 0 private-token');
  send('info', '[preview-boot] boot-start 10 0');
  page.emit('console', { type: () => 'error', text: () => { throw new Error('must not read payload'); } });
  page.emit('pageerror', new Error('private-token'));
  assert.deepEqual(lines, ['[preview-boot-error] console-error', '[preview-boot-error] pageerror']);
});

test('bounds output during a failed startup and supports explicit cleanup', () => {
  const { page, lines, send, stop } = setup();
  for (let i = 0; i < 100; i++) send('debug', `[preview-boot] thread-read-start ${i} 1`);
  for (let i = 0; i < 100; i++) page.emit('pageerror', new Error('private-token'));
  assert.equal(lines.length, 68);
  stop();
  send('debug', '[preview-boot] boot-start 10 0');
  assert.equal(lines.length, 68);
});
