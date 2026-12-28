import test from 'node:test';
import assert from 'node:assert/strict';
import { locatePrompt, promptChoices } from '../src/prompt-outline.ts';

test('menu pages cover interleaved IDs without dropping options at the 100-row menu cap', async () => {
  const rows = Array.from({ length: 210 }, (_, n) => ({ id: 630 - 3 * n, label: 'Same words' }));
  const choices = await promptChoices('local', async (command, { sessionId, beforeId }) => {
    assert.equal(command, 'prompt_outline');
    assert.equal(sessionId, 'local');
    return rows.filter(row => !beforeId || row.id < beforeId).slice(0, 100);
  }, () => {});
  let items = choices.items;
  choices.onOpen({ setItems: next => { items = next; } });
  const ids = [];
  for (;;) {
    assert.ok(items.length <= 100);
    ids.unshift(...items.map(item => Number(item.id)).filter(Boolean));
    if (items[0].id !== 'older') break;
    await choices.onSelect('older');
  }
  assert.deepEqual(ids, rows.map(row => row.id).reverse());
  await choices.onSelect('newer');
  assert.equal(items.length, 100);
});

const target = { id: 7, sessionId: 'local', role: 'user', content: 'ask', createdAt: 1 };
function fixture() {
  let mounted = false;
  const events = [];
  const host = {
    current: () => true, mounted: () => mounted, loaded: () => false,
    reveal: async () => { events.push('reveal'); return mounted = true; },
    read: async (command, args) => { events.push([command, args]); return [target]; },
    mount: () => { events.push('mount'); mounted = true; },
    land: () => events.push('land'), unavailable: () => events.push('unavailable'),
  };
  return { host, events, jump: () => locatePrompt('local', 7, host) };
}

test('mounted and cached rows stay local, a miss makes exactly one scoped read', async () => {
  const local = fixture();
  local.host.loaded = () => true;
  await local.jump();
  await local.jump();
  assert.deepEqual(local.events, ['reveal', 'land', 'land']);
  const cold = fixture();
  await cold.jump();
  assert.deepEqual(cold.events, [['prompt_window', { sessionId: 'local', messageId: 7 }], 'mount', 'land']);
});

test('missing, wrong role and foreign rows cannot replace the transcript', async () => {
  for (const rows of [[], [{ ...target, role: 'assistant' }], [target, { ...target, sessionId: 'elsewhere' }]]) {
    const f = fixture();
    f.host.read = async () => rows;
    await f.jump();
    assert.deepEqual(f.events, ['unavailable']);
  }
});

test('superseded reads cannot mount, land or report a stale error', async () => {
  for (const fail of [true, false]) {
    const f = fixture();
    const held = Promise.withResolvers();
    f.host.read = () => held.promise;
    const pending = f.jump();
    f.host.current = () => false;
    if (fail) held.reject(new Error('gone'));
    else held.resolve([target]);
    await pending;
    assert.deepEqual(f.events, []);
  }
});

test('malformed windows cannot mount partial or ambiguous rows', async () => {
  for (const rows of [[{ ...target, content: null }], [target, target], [target, { ...target, id: 6 }], [null]]) {
    const f = fixture();
    f.host.read = async () => rows;
    await f.jump();
    assert.deepEqual(f.events, ['unavailable']);
  }
});
