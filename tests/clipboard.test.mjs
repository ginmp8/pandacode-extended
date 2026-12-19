import test from 'node:test';
import assert from 'node:assert/strict';
import { copyToClipboard } from '../src/clipboard.ts';

function install(t, values) {
  for (const [key, value] of Object.entries(values)) {
    const old = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis, key, { configurable: true, writable: true, value });
    t.after(() => old ? Object.defineProperty(globalThis, key, old) : delete globalThis[key]);
  }
}

test('immediate text starts the native write in the initiating gesture', async t => {
  const calls = [];
  install(t, { navigator: { clipboard: { writeText: async text => { calls.push(text); } } } });
  const pending = copyToClipboard('hello');
  assert.deepEqual(calls, ['hello']);
  await pending;
});

test('async text reserves the ClipboardItem write before the value resolves', async t => {
  let resolve;
  let written;
  const value = new Promise(r => { resolve = r; });
  install(t, { ClipboardItem: class { constructor(data) { this.data = data; } }, navigator: { clipboard: { write: async ([item]) => { written = item; assert.equal(await (await item.data['text/plain']).text(), 'late'); } } } });
  const pending = copyToClipboard(value);
  assert.ok(written);
  resolve('late');
  await pending;
});

test('a failed ClipboardItem write retries the resolved value', async t => {
  const calls = [];
  install(t, { ClipboardItem: class {}, navigator: { clipboard: { write: async () => { throw Error('denied'); }, writeText: async text => { calls.push(text); } } } });
  await copyToClipboard(Promise.resolve('retry'));
  assert.deepEqual(calls, ['retry']);
});

test('a rejected text source never copies a replacement or stale value', async t => {
  let writes = 0;
  install(t, { ClipboardItem: undefined, navigator: { clipboard: { writeText: async () => { writes++; } } } });
  await assert.rejects(copyToClipboard(Promise.reject(Error('missing'))), /missing/);
  assert.equal(writes, 0);
});

function fallback(t, succeeds) {
  const events = [];
  const range = {};
  class Input {
    selectionStart = 1;
    selectionEnd = 3;
    selectionDirection = 'forward';
    closest(selector) { assert.equal(selector, 'dialog[open]'); return { append: f => events.push(['append', f.value]) }; }
    focus(options) { events.push(['focus', options.preventScroll]); }
    setSelectionRange(...args) { events.push(['selection', ...args]); }
  }
  const field = { style: {}, select: () => events.push('select'), remove: () => events.push('remove') };
  install(t, {
    navigator: { clipboard: { writeText: async () => { throw Error('denied'); } } },
    HTMLInputElement: Input, HTMLTextAreaElement: class {},
    document: { activeElement: new Input(), createElement: tag => { assert.equal(tag, 'textarea'); return field; }, execCommand: command => { assert.equal(command, 'copy'); events.push('copy'); return succeeds; } },
    window: { getSelection: () => ({ rangeCount: 1, getRangeAt: () => ({ cloneRange: () => range }), removeAllRanges: () => events.push('clear'), addRange: r => { assert.equal(r, range); events.push('range'); } }) },
  });
  return events;
}

for (const succeeds of [true, false]) {
  test(`textarea fallback restores focus and selection when copy ${succeeds ? 'succeeds' : 'fails'}`, async t => {
    const events = fallback(t, succeeds);
    if (succeeds) await copyToClipboard('fallback');
    else await assert.rejects(copyToClipboard('fallback'), /clipboard is unavailable/);
    assert.deepEqual(events, [['append', 'fallback'], 'select', 'copy', 'remove', ['focus', true], ['selection', 1, 3, 'forward'], 'clear', 'range']);
  });
}
