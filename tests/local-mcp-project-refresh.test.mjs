import test from 'node:test';
import assert from 'node:assert/strict';
import { createProjectSnapshotRefresh } from '../src/project-snapshot-refresh.ts';

function fixture() {
  const draft = { id: 'open-draft', text: 'unfinished' };
  const state = { projects: ['initial'], draft, focus: 'prompt' };
  const reads = [];
  const publications = [];
  const reloads = [];
  let nextReloadError;
  const refresh = createProjectSnapshotRefresh(
    () => new Promise((resolve, reject) => reads.push({ resolve, reject })),
    projects => {
      state.projects = projects;
      publications.push([...projects]);
    },
    async () => {
      reloads.push([...state.projects]);
      if (nextReloadError) {
        const error = nextReloadError;
        nextReloadError = undefined;
        throw error;
      }
    },
  );
  return {
    state, draft, reads, publications, reloads, refresh,
    failNextReload(error) { nextReloadError = error; },
    assertOpenDraftUnchanged() {
      assert.strictEqual(state.draft, draft);
      assert.equal(state.draft.text, 'unfinished');
      assert.equal(state.focus, 'prompt');
    },
  };
}

test('MCP project notifications keep newer projects when an earlier read finishes last', async () => {
  const f = fixture();
  const older = f.refresh();
  const newer = f.refresh();
  f.reads[1].resolve(['p1', 'p2']);
  await newer;
  f.reads[0].resolve(['p1']);
  await older;
  assert.deepEqual(f.state.projects, ['p1', 'p2']);
  assert.deepEqual(f.publications, [['p1', 'p2']]);
  assert.deepEqual(f.reloads, [['p1', 'p2'], ['p1', 'p2']]);
  f.assertOpenDraftUnchanged();
});

test('MCP project notifications preserve ordinary sequential reads and reloads', async () => {
  const f = fixture();
  const first = f.refresh();
  f.reads[0].resolve(['p1']);
  await first;
  const second = f.refresh();
  f.reads[1].resolve(['p1', 'p2']);
  await second;
  assert.deepEqual(f.publications, [['p1'], ['p1', 'p2']]);
  assert.deepEqual(f.reloads, f.publications);
  f.assertOpenDraftUnchanged();
});

test('MCP project refresh propagates a newer read failure without discarding an earlier successful snapshot', async () => {
  const f = fixture();
  const error = new Error('newer read failed');
  const older = f.refresh();
  const newer = f.refresh();
  const failed = assert.rejects(newer, actual => actual === error);
  f.reads[1].reject(error);
  await failed;
  assert.deepEqual(f.state.projects, ['initial']);
  assert.deepEqual(f.reloads, []);
  f.reads[0].resolve(['p1']);
  await older;
  assert.deepEqual(f.publications, [['p1']]);
  assert.deepEqual(f.reloads, [['p1']]);
  f.assertOpenDraftUnchanged();
});

test('MCP project refresh propagates an older read failure without erasing newer projects', async () => {
  const f = fixture();
  const error = new Error('older read failed');
  const older = f.refresh();
  const failed = assert.rejects(older, actual => actual === error);
  const newer = f.refresh();
  f.reads[1].resolve(['p1', 'p2']);
  await newer;
  f.reads[0].reject(error);
  await failed;
  assert.deepEqual(f.state.projects, ['p1', 'p2']);
  assert.deepEqual(f.publications, [['p1', 'p2']]);
  assert.deepEqual(f.reloads, [['p1', 'p2']]);
  f.assertOpenDraftUnchanged();
});

test('MCP project refresh propagates a reload failure and handles the next notification', async () => {
  const f = fixture();
  const error = new Error('reload failed');
  f.failNextReload(error);
  const first = f.refresh();
  const failed = assert.rejects(first, actual => actual === error);
  f.reads[0].resolve(['p1']);
  await failed;
  assert.deepEqual(f.state.projects, ['p1']);
  const second = f.refresh();
  f.reads[1].resolve(['p1', 'p2']);
  await second;
  assert.deepEqual(f.publications, [['p1'], ['p1', 'p2']]);
  assert.deepEqual(f.reloads, f.publications);
  f.assertOpenDraftUnchanged();
});
