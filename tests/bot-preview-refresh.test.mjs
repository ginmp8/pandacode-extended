import test from 'node:test';
import assert from 'node:assert/strict';
import { createBotPreviewRefresh } from '../src/bot-preview-refresh.ts';

const bot = (id, extra = {}) => ({ id, projectId: `project-${id}`, paused: false, lastMessage: null, ...extra });
const message = at => ({ role: 'assistant', text: 'Reply', at });
function setup(initial) {
  let roster = initial;
  const pending = [];
  const refresh = createBotPreviewRefresh(() => new Promise((resolve, reject) => pending.push({ resolve, reject })), () => roster, next => { roster = next; });
  return { refresh, pending, get roster() { return roster; }, set roster(value) { roster = value; } };
}

test('a late preview read cannot restore removed or unpaused Council reviewers', async () => {
  const original = [bot('one'), bot('two')];
  const h = setup(original);
  const pending = h.refresh();
  h.roster = [bot('one', { paused: true })];
  h.pending[0].resolve(original);
  await pending;
  assert.deepEqual(h.roster, [bot('one', { paused: true })]);
});

test('message refresh does not change the authoritative roster or profile', async () => {
  const h = setup([bot('one', { paused: true }), bot('two')]);
  const pending = h.refresh();
  h.pending[0].resolve([bot('one', { lastMessage: message(1) }), bot('foreign')]);
  await pending;
  assert.deepEqual(h.roster, [bot('one', { paused: true, lastMessage: message(1) }), bot('two')]);
});

test('only the newest preview request can update an unchanged roster', async () => {
  const h = setup([bot('one')]);
  const old = h.refresh(), latest = h.refresh();
  h.pending[0].resolve([bot('one', { lastMessage: message(1) })]);
  await old;
  assert.equal(h.roster[0].lastMessage, null);
  h.pending[1].resolve([bot('one', { lastMessage: message(2) })]);
  await latest;
  assert.deepEqual(h.roster[0].lastMessage, message(2));
});

test('a failed read or a mismatched project cannot modify current previews', async () => {
  const h = setup([bot('one', { lastMessage: message(1) })]);
  const failed = h.refresh();
  h.pending[0].reject(new Error('offline'));
  await failed;
  const foreign = h.refresh();
  h.pending[1].resolve([bot('one', { projectId: 'other', lastMessage: message(2) })]);
  await foreign;
  assert.deepEqual(h.roster[0].lastMessage, message(1));
});
