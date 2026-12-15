import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { pinnedComments, resolvedHidden, setResolvedHidden, threadOrder } from '../src/ui/design/geometry.ts';
import type { DesignComment } from '../src/connect/api/design.ts';

const board = (device: string, project: string, session: string, name = 'home.html') => JSON.stringify([device, project, session, name]);

test('resolved visibility defaults to show and is remembered only for that board', () => {
  const key = board('phone', 'project', 'task');
  const others = [board('other', 'project', 'task'), board('phone', 'other', 'task'), board('phone', 'project', 'other'), board('phone', 'project', 'task', 'other.html')];
  assert.equal(resolvedHidden(key), false);
  try {
    setResolvedHidden(key, true);
    assert.equal(resolvedHidden(key), true);
    for (const other of others) assert.equal(resolvedHidden(other), false);
    setResolvedHidden(key, false);
    assert.equal(resolvedHidden(key), false);
  } finally { setResolvedHidden(key, false); }
});

test('filtering an ordered thread leaves its open pin numbers and source comments intact', () => {
  const make = (id: string, status: DesignComment['status'], createdAt: number): DesignComment => ({
    id, artboard: 'home.html', status, createdAt, selector: 'body', text: id, bbox: { x: 0, y: 0, width: 0, height: 0 },
  });
  const comments = [make('resolved', 'resolved', 1), make('open', 'open', 2)];
  const thread = threadOrder(comments, 'home.html');
  const visible = thread.filter(c => c.status === 'open');
  assert.deepEqual(visible.map(c => [c.id, c.number]), [['open', 2]]);
  const reopened = threadOrder(comments.map(c => ({ ...c, status: 'open' as const })), 'home.html');
  assert.deepEqual(reopened.map(c => [c.id, c.number]), [['resolved', 1], ['open', 2]]);
  assert.deepEqual(pinnedComments(visible), pinnedComments(thread));
  assert.equal(thread.length, 2);
  assert.deepEqual(comments.map(c => c.status), ['resolved', 'open']);
});

test('the screen scopes the preference and retains the switch when every comment is hidden', () => {
  const source = readFileSync(new URL('../src/app/design.tsx', import.meta.url), 'utf8');
  assert.match(source, /const resolvedKey = JSON\.stringify\(\[device, t\.projectId \?\? '', t\.sessionId \?\? '', name\]\)/);
  assert.match(source, /resolvedChoice\?\.key === resolvedKey \? resolvedChoice\.hide : resolvedHidden\(resolvedKey\)/);
  assert.match(source, /const thread = hideResolved \? allThread\.filter\(c => c\.status === 'open'\) : allThread;/);
  assert.match(source, /thread\.length \|\| resolvedCount > 0 \? \(/);
  assert.match(source, /<Toggle value=\{hideResolved\} onValueChange=\{toggleResolved\} accessibilityLabel="Hide resolved comments"/);
  assert.match(source, /setResolvedHidden\(resolvedKey, hide\)/);
});
