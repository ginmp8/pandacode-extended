import assert from 'node:assert/strict';
import test from 'node:test';
import type { DesignComment } from '../src/connect/api/design.ts';
import { threadOrder } from '../src/ui/design/geometry.ts';

const comment = (id: string, artboard: string): DesignComment => ({
  id, artboard, selector: 'body', bbox: { x: 0, y: 0, width: 24, height: 24 }, text: 'Hi', status: 'open', createdAt: 0,
});
const list = [comment('a', 'home.html'), comment('b', 'about.html')];

test('a stem route lists the comments returned for its board', () => {
  assert.deepEqual(threadOrder(list, 'home').map(c => c.id), ['a']);
});

test('a case-variant stem accepts a host-resolved board', () => {
  assert.deepEqual(threadOrder(list, 'Home').map(c => c.id), ['a']);
});

test('a full filename remains exact and unrelated boards stay excluded', () => {
  assert.deepEqual(threadOrder(list, 'home.html').map(c => c.id), ['a']);
  assert.deepEqual(threadOrder(list, 'Home.html').map(c => c.id), []);
  assert.deepEqual(threadOrder(list, 'none'), []);
});
