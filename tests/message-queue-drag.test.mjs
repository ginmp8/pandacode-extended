import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
const hooks = registerHooks({ resolve(specifier, context, next) {
  if (context.parentURL?.endsWith('/src/message-queue.ts')) {
    if (specifier === './dom') return next(new URL('../src/dom.ts', import.meta.url).href, context);
    if (specifier === './app-mentions') return { url: 'data:text/javascript,export const unattendedMarks = () => undefined;', shortCircuit: true };
  }
  return next(specifier, context);
} });
test.after(() => hooks.deregister());

// A minimal DOM double lets us replace a composer list between drag events deterministically.
// The production interaction listeners and reorder algorithm are exercised, not reimplemented.
const handlers = new Map();
const live = { textContent: '' };
let lists = [];
globalThis.document = {
  addEventListener(type, handler) { handlers.set(type, handler); },
  querySelectorAll() { return lists.flatMap(list => list.rows); },
  getElementById() { return live; },
};
globalThis.requestAnimationFrame = () => 0;
const { onQueueReorder } = await import('../src/message-queue.ts');

function list(sessionId, ids, movable = true) {
  const result = { dataset: { queueSessionId: sessionId }, rows: [], querySelectorAll() { return this.rows; } };
  result.rows = ids.map(id => {
    const classes = new Set();
    return {
      dataset: { queueId: id }, parentElement: result,
      closest(selector) { return selector === '.queue-list' ? result : this; },
      getAttribute(name) { return name === 'draggable' ? String(movable) : null; },
      classList: { contains: value => classes.has(value), add: value => classes.add(value), remove: (...values) => values.forEach(value => classes.delete(value)), toggle: (value, force) => force ? classes.add(value) : classes.delete(value) },
    };
  });
  return result;
}
function fire(type, target) {
  let prevented = false;
  handlers.get(type)({ target, preventDefault() { prevented = true; } });
  return prevented;
}
function fixture() {
  const calls = [];
  onQueueReorder(async (row, ids) => { calls.push({ row, ids }); return true; });
  fire('dragend', null);
  const before = list('main', ['a', 'b']);
  lists = [before];
  fire('dragstart', before.rows[1]);
  return { before, calls };
}

test('queue drag survives a redraw of the same session and saves using the current row', () => {
  const { calls } = fixture();
  const current = list('main', ['a', 'b']);
  lists = [current];
  assert.equal(fire('dragover', current.rows[0]), true);
  assert.equal(fire('drop', current.rows[0]), true);
  assert.deepEqual(calls, [{ row: current.rows[1], ids: ['b', 'a'] }]);
});

test('queue drag cannot move an entry into another session even if an ID matches', () => {
  const { calls } = fixture();
  const other = list('side', ['a', 'b']);
  lists = [other];
  assert.equal(fire('dragover', other.rows[0]), false);
  assert.equal(fire('drop', other.rows[0]), false);
  assert.deepEqual(calls, []);
});

test('queue drag refuses an entry that was removed or became immovable during the redraw', () => {
  const { calls } = fixture();
  for (const current of [list('main', ['a', 'c']), list('main', ['a', 'b'], false)]) {
    lists = [current];
    assert.equal(fire('dragover', current.rows[0]), false);
    assert.equal(fire('drop', current.rows[0]), false);
  }
  assert.deepEqual(calls, []);
});

test('queue drag still works without a redraw and cancels after dragend', () => {
  const { before, calls } = fixture();
  assert.equal(fire('dragover', before.rows[0]), true);
  assert.equal(fire('drop', before.rows[0]), true);
  assert.deepEqual(calls, [{ row: before.rows[1], ids: ['b', 'a'] }]);
  fire('dragend', null);
  assert.equal(fire('drop', before.rows[0]), false);
  assert.equal(calls.length, 1);
});

test('a completed queue drop consumes its identity even if dragend never bubbles', () => {
  const { calls } = fixture();
  const current = list('main', ['a', 'b']);
  lists = [current];
  assert.equal(fire('drop', current.rows[0]), true);
  assert.equal(fire('dragover', current.rows[0]), false);
  assert.equal(fire('drop', current.rows[0]), false);
  assert.equal(calls.length, 1);
});

test('a new unrelated dragstart invalidates the previous queue drag', () => {
  const { before, calls } = fixture();
  fire('dragstart', { closest() { return null; } });
  assert.equal(fire('dragover', before.rows[0]), false);
  assert.equal(fire('drop', before.rows[0]), false);
  assert.deepEqual(calls, []);
});
