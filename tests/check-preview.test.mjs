import test from 'node:test';
import assert from 'node:assert/strict';
import { checkPreview } from '../src/check-preview.ts';

test('a late checkout or task cannot replace the current proposal', async () => {
  let selected = { projectId: 'p', sessionId: 'a', worktreePath: '/a', checkout: '/a' };
  const output = { textContent: '', isConnected: true };
  const pending = [];
  const preview = checkPreview(() => selected, (command, args) => {
    assert.equal(command, 'preview_checks');
    assert.deepEqual(args, selected);
    return new Promise(resolve => pending.push(resolve));
  });
  const a = preview.show(output);
  selected = { ...selected, worktreePath: '/b', checkout: '/b' };
  preview.sync();
  const b = preview.show(output);
  const data = { path: '.pandacode/checks.json', digest: 'abc', head: null, status: 'unknown',
    gates: [{ id: 'web', runner: 'npm-test', cwd: 'frontend', timeoutSeconds: 60 },
      { id: 'api', runner: 'dotnet-test', cwd: 'backend', timeoutSeconds: 90 }] };
  pending[1](data);
  await b;
  assert.match(output.textContent, /Available.*Not run.*\/b.*abc.*HEAD unknown.*web.*npm test.*frontend.*60.*api.*\.NET test.*backend.*90/s);
  pending[0]({ error: 'bad' });
  await a;
  assert.doesNotMatch(output.textContent, /Invalid/);
  const invalid = preview.show(output);
  pending[2]({ ...data, gates: [], error: 'bad' });
  await invalid;
  assert.match(output.textContent, /Invalid.*Not run/s);
  const late = preview.show(output);
  selected = { ...selected, sessionId: 'c' };
  pending[3](data);
  await late;
  assert.equal(output.textContent, '');
});

test('refresh clears prior bytes and cannot restore an older response', async () => {
  const selected = { projectId: 'p', sessionId: 's', checkout: '/a', worktreePath: null };
  const output = { textContent: '', isConnected: true };
  const pending = [];
  const preview = checkPreview(() => selected, () => new Promise(resolve => pending.push(resolve)));
  const read = preview.show(output);
  pending[0]({ path: '.pandacode/checks.json', head: 'abcd', digest: 'old', status: 'clean', gates: [] });
  await read;
  assert.match(output.textContent, /Missing or disabled.*old.*HEAD abcd.*clean/s);
  const slow = preview.show(output);
  assert.doesNotMatch(output.textContent, /old/);
  const latest = preview.show(output);
  pending[2]({ path: '.pandacode/checks.json', head: 'abcd', digest: 'new', status: 'edited', gates: [] });
  await latest;
  pending[1]({ error: 'stale', gates: [] });
  await slow;
  assert.match(output.textContent, /new.*HEAD abcd.*edited/s);
});
