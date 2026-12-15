import test from 'node:test';
import assert from 'node:assert/strict';
import { createTaskBotLinks } from '../src/task-bot-links.ts';

function fixture() {
  const reads = [];
  const links = createTaskBotLinks(() => new Promise((resolve, reject) => reads.push({ resolve, reject })));
  return { links, reads };
}

test('an older task-link refresh cannot overwrite a newer roster', async () => {
  const { links, reads } = fixture();
  const old = links.refresh(), fresh = links.refresh();
  reads[1].resolve({ task: 'new-executor' });
  await fresh;
  reads[0].resolve({ task: 'old-executor' });
  await old;
  assert.equal(links.get('task'), 'new-executor');
});

test('a delayed refresh retains an acknowledged executor assignment and unrelated native links', async () => {
  const { links, reads } = fixture();
  const pending = links.refresh();
  links.set('task', 'executor');
  reads[0].resolve({ other: 'other-bot' });
  await pending;
  assert.equal(links.get('task'), 'executor');
  assert.equal(links.has('task'), true);
  assert.equal(links.get('other'), 'other-bot');
});

test('a delayed refresh cannot resurrect an acknowledged removal', async () => {
  const { links, reads } = fixture();
  links.set('task', 'executor');
  const pending = links.refresh();
  links.delete('task');
  reads[0].resolve({ task: 'executor', other: 'other-bot' });
  await pending;
  assert.equal(links.has('task'), false);
  assert.equal(links.get('other'), 'other-bot');
});

test('a fresh native read after a local assignment remains authoritative', async () => {
  const { links, reads } = fixture();
  const pending = links.refresh();
  links.set('task', 'executor');
  const fresh = links.refresh();
  reads[1].resolve({});
  await fresh;
  reads[0].resolve({ task: 'old-executor' });
  await pending;
  assert.equal(links.has('task'), false);
});

test('a failed newer read does not erase acknowledged links or prevent an older successful read', async () => {
  const { links, reads } = fixture();
  const old = links.refresh(), failed = links.refresh();
  links.set('task', 'executor');
  reads[1].reject(new Error('unavailable'));
  await failed;
  assert.equal(links.get('task'), 'executor');
  reads[0].resolve({ other: 'other-bot' });
  await old;
  assert.equal(links.get('task'), 'executor');
  assert.equal(links.get('other'), 'other-bot');
});
