import test from 'node:test';
import assert from 'node:assert/strict';
import { readdir, readFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { collectImpactPaths, parseModuleImports, isImpactCurrent, canAttachImpact } from '../src/impact-paths.ts';

const fixtureRoot = path.resolve(fileURLToPath(new URL('./fixtures/impact-paths', import.meta.url)));

function assertSafe(rel, allowRoot) {
  assert.equal(typeof rel, 'string');
  assert.ok(!rel.startsWith('/'), `absolute path ${rel}`);
  assert.ok(!rel.includes('\\'), `backslash path ${rel}`);
  assert.ok(!rel.split('/').includes('..'), `traversal path ${rel}`);
  if (!allowRoot) assert.notEqual(rel, '');
}

function fsReader() {
  const calls = { list: [], read: [] };
  return {
    calls,
    async list(rel) {
      assertSafe(rel, true);
      calls.list.push(rel);
      const dir = rel ? path.join(fixtureRoot, ...rel.split('/')) : fixtureRoot;
      const entries = await readdir(dir, { withFileTypes: true });
      return entries.map(entry => ({ path: rel ? `${rel}/${entry.name}` : entry.name, isDir: entry.isDirectory() }));
    },
    async read(rel) {
      assertSafe(rel, false);
      calls.read.push(rel);
      return readFile(path.join(fixtureRoot, ...rel.split('/')), 'utf8');
    },
  };
}

async function fixtureLine(rel, line) {
  const content = await readFile(path.join(fixtureRoot, ...rel.split('/')), 'utf8');
  return content.split('\n')[line - 1].trimEnd();
}

function memReader(files) {
  const paths = Object.keys(files).sort();
  const dirs = new Set(['']);
  for (const file of paths) {
    const parts = file.split('/');
    for (let i = 1; i < parts.length; i++) dirs.add(parts.slice(0, i).join('/'));
  }
  const calls = { list: [], read: [] };
  return {
    calls,
    async list(dir) {
      calls.list.push(dir);
      if (dir !== '' && !dirs.has(dir)) return [];
      const prefix = dir ? `${dir}/` : '';
      const childDirs = [...dirs]
        .filter(entry => entry && entry !== dir && entry.startsWith(prefix) && !entry.slice(prefix.length).includes('/'))
        .map(entry => ({ path: entry, isDir: true }));
      const childFiles = paths
        .filter(entry => entry.startsWith(prefix) && !entry.slice(prefix.length).includes('/'))
        .map(entry => ({ path: entry, isDir: false }));
      return [...childDirs, ...childFiles];
    },
    async read(file) {
      calls.read.push(file);
      if (!(file in files)) throw new Error(`Unexpected read: ${file}`);
      return files[file];
    },
  };
}

const SEARCH = 'src/features/search/index.ts';

test('changed module shows real direct importer and test/entrypoint anchors; comments and strings are not edges', async () => {
  const reader = fsReader();
  const result = await collectImpactPaths([{ path: SEARCH, index: ' ', working: 'M' }], reader);
  assert.equal(result.schema, 1);
  assert.equal(result.source, 'local-working-tree');
  assert.equal(result.label, 'Local working tree snapshot');
  assert.equal(result.changed.find(entry => entry.path === SEARCH).status, 'modified');

  const searchPaths = result.paths.filter(entry => entry.changed === SEARCH);
  assert.deepEqual(searchPaths.map(entry => [
    entry.importer.path,
    entry.importer.line,
    entry.endpoint?.kind ?? null,
    entry.endpoint?.path ?? null,
  ]), [
    ['src/app/main.ts', 1, 'entrypoint', 'src/app/main.ts'],
    ['src/features/search/search.test.ts', 1, 'test', 'src/features/search/search.test.ts'],
  ]);
  for (const chain of searchPaths) {
    assert.equal(chain.verified, true);
    assert.equal(chain.status, 'modified');
    assert.equal(chain.importer.text, await fixtureLine(chain.importer.path, chain.importer.line));
    assert.equal(chain.importer.text, chain.importer.path === 'src/app/main.ts'
      ? "import { search } from '../features/search/index.ts';"
      : "import { search } from './index.ts';");
    assert.ok(chain.endpoint);
    assert.equal(chain.endpoint.text, await fixtureLine(chain.endpoint.path, chain.endpoint.line));
  }
  assert.ok(!result.paths.some(entry => entry.importer.path.includes('Mention')));
  assert.ok(!result.unresolved.some(entry => entry.from.includes('Mention')));
  assert.equal(result.filesScanned, 12);
  assert.ok(result.bytesRead > 0);
  assert.equal(result.truncated, false);
});

test('scanner skips comments, strings and templates and classifies imports', async () => {
  assert.deepEqual(parseModuleImports(await readFile(path.join(fixtureRoot, 'src/components/Mention.ts'), 'utf8'), 'src/components/Mention.ts'), []);
  const source = [
    "import { a } from './a.ts';",
    "export * from './b.ts';",
    "import './side.ts';",
    "const text = \"import x from './fake.ts'\";",
    'const tpl = `import y from "./fake2.ts" ${1 + 1}`;',
    "// import z from './fake3.ts'",
    "const dyn = import('./dynamic.ts');",
    'const expr = import(moduleName);',
    "const pkg = import('react');",
  ].join('\n');
  assert.deepEqual(parseModuleImports(source, 'src/x.ts'), [
    { specifier: './a.ts', line: 1, kind: 'static' },
    { specifier: './b.ts', line: 2, kind: 're-export' },
    { specifier: './side.ts', line: 3, kind: 'static' },
    { specifier: './dynamic.ts', line: 7, kind: 'dynamic-import' },
    { specifier: '<dynamic>', line: 8, kind: 'dynamic-expression' },
  ]);
});

test('dynamic, missing, deleted and renamed-origin references are distinct and never verified', async () => {
  const reader = fsReader();
  const changed = [
    { path: SEARCH, index: ' ', working: 'M' },
    { path: 'src/legacy/gone.ts', index: ' ', working: 'D' },
    { path: 'src/legacy/new-name.ts', index: 'R', working: ' ', origPath: 'src/legacy/old-name.ts' },
  ];
  const result = await collectImpactPaths(changed, reader);

  const dynamic = result.unresolved.find(entry => entry.kind === 'dynamic-import');
  assert.ok(dynamic);
  assert.equal(dynamic.from, 'src/components/Dynamic.ts');
  assert.equal(dynamic.specifier, '../features/search/index.ts');
  assert.equal(dynamic.line, 2);
  assert.equal(dynamic.detail, 'Dynamic import; not verified');
  assert.equal(dynamic.text, await fixtureLine(dynamic.from, dynamic.line));
  assert.ok(!result.paths.some(entry => entry.importer.path === 'src/components/Dynamic.ts' || entry.endpoint?.path === 'src/components/Dynamic.ts'));

  const missing = result.unresolved.find(entry => entry.kind === 'missing');
  assert.ok(missing);
  assert.equal(missing.from, 'src/legacy/missing-user.ts');
  assert.equal(missing.specifier, './missing-file.ts');
  assert.equal(missing.line, 1);

  const deleted = result.unresolved.find(entry => entry.kind === 'deleted');
  assert.ok(deleted);
  assert.equal(deleted.from, 'src/legacy/gone-user.ts');
  assert.equal(deleted.specifier, './gone.ts');
  assert.equal(deleted.detail, 'Deleted file');

  const renamed = result.unresolved.find(entry => entry.kind === 'renamed');
  assert.ok(renamed);
  assert.equal(renamed.from, 'src/legacy/old-name-user.ts');
  assert.equal(renamed.specifier, './old-name.ts');
  assert.match(renamed.detail, /src\/legacy\/new-name\.ts/);

  const outside = result.unresolved.find(entry => entry.kind === 'outside-scope');
  assert.ok(outside);
  assert.equal(outside.from, 'src/components/Outside.ts');
  assert.equal(outside.specifier, '../../../outside.ts');
  assert.ok(!reader.calls.read.includes('../../../outside.ts'));

  const goneSummary = result.changed.find(entry => entry.path === 'src/legacy/gone.ts');
  assert.equal(goneSummary.status, 'deleted');
  assert.equal(goneSummary.verifiedPaths, 0);
  assert.ok(!result.paths.some(entry => entry.changed === 'src/legacy/gone.ts'));
  assert.ok(!reader.calls.read.includes('src/legacy/gone.ts'));

  const renamedSummary = result.changed.find(entry => entry.path === 'src/legacy/new-name.ts');
  assert.equal(renamedSummary.status, 'renamed');
  assert.equal(renamedSummary.origPath, 'src/legacy/old-name.ts');
  assert.equal(renamedSummary.verifiedPaths, 1);
  const renamedPaths = result.paths.filter(entry => entry.changed === 'src/legacy/new-name.ts');
  assert.equal(renamedPaths.length, 1);
  assert.equal(renamedPaths[0].status, 'renamed');
  assert.equal(renamedPaths[0].origPath, 'src/legacy/old-name.ts');
  assert.equal(renamedPaths[0].importer.path, 'src/legacy/new-name-user.ts');
  assert.equal(renamedPaths[0].importer.line, 1);
  assert.equal(renamedPaths[0].importer.text, await fixtureLine('src/legacy/new-name-user.ts', 1));
  assert.equal(renamedPaths[0].endpoint, undefined);
});

test('snapshot digest is deterministic, provenance is local, and staleness/attachment follow candidate and digest', async () => {
  const changed = [{ path: SEARCH, index: ' ', working: 'M' }];
  const first = await collectImpactPaths(changed, fsReader(), { candidate: 'c0ffee1234567890' });
  const second = await collectImpactPaths(changed, fsReader(), { candidate: 'c0ffee1234567890' });
  assert.equal(first.snapshotDigest, second.snapshotDigest);
  assert.match(first.snapshotDigest, /^[0-9a-f]{64}$/);
  assert.equal(first.source, 'local-working-tree');
  assert.equal(first.candidate, 'c0ffee1234567890');
  assert.equal(first.evidenceId, `impact:c0ffee1234567890:${first.snapshotDigest}`);

  const local = await collectImpactPaths(changed, fsReader());
  assert.equal(local.candidate, undefined);
  assert.equal(local.evidenceId, `impact:local:${local.snapshotDigest}`);
  assert.equal(local.snapshotDigest, first.snapshotDigest);

  assert.equal(isImpactCurrent(first, { candidate: 'c0ffee1234567890', snapshotDigest: first.snapshotDigest }), true);
  assert.equal(isImpactCurrent(first, { candidate: null, snapshotDigest: first.snapshotDigest }), false);
  assert.equal(isImpactCurrent(first, { candidate: 'c0ffee1234567890', snapshotDigest: '0'.repeat(64) }), false);
  assert.equal(isImpactCurrent(local, { candidate: undefined, snapshotDigest: local.snapshotDigest }), true);
  assert.equal(isImpactCurrent(local, { candidate: '', snapshotDigest: local.snapshotDigest }), true);

  assert.equal(canAttachImpact(first, { candidate: 'c0ffee1234567890' }), true);
  assert.equal(canAttachImpact(first, { candidate: 'c0ffee1234567890' }, false), true);
  assert.equal(canAttachImpact(first, { candidate: 'different' }), false);
  assert.equal(canAttachImpact(first, { candidate: null }), true);
  assert.equal(canAttachImpact(first, { candidate: '' }), true);
  assert.equal(canAttachImpact(first, { candidate: 'c0ffee1234567890' }, true), false);
  assert.equal(canAttachImpact(local, { candidate: 'different' }), false);
  assert.equal(canAttachImpact(local, {}), true);

  const filesA = {
    'src/a.ts': 'export const a = 1;\n',
    'src/b.ts': "import { a } from './a.ts';\n",
  };
  const filesB = { ...filesA, 'src/b.ts': "import { a } from './a.ts';\n// changed\nexport const b = a;\n" };
  const resultA = await collectImpactPaths([{ path: 'src/a.ts', index: ' ', working: 'M' }], memReader(filesA));
  const resultA2 = await collectImpactPaths([{ path: 'src/a.ts', index: ' ', working: 'M' }], memReader(filesA));
  const resultB = await collectImpactPaths([{ path: 'src/a.ts', index: ' ', working: 'M' }], memReader(filesB));
  assert.equal(resultA.snapshotDigest, resultA2.snapshotDigest);
  assert.notEqual(resultA.snapshotDigest, resultB.snapshotDigest);
  assert.equal(resultA.paths.length, 1);
  assert.equal(resultA.paths[0].importer.path, 'src/b.ts');
});

test('bounds and scope: limits truncate, outside paths are never read, and output is deterministically sorted', async () => {
  const changed = [{ path: SEARCH, index: ' ', working: 'M' }];
  const limitedFiles = await collectImpactPaths(changed, fsReader(), { limits: { maxFiles: 1 } });
  assert.equal(limitedFiles.truncated, true);
  assert.ok(limitedFiles.skipped.some(entry => entry.reason === 'file-limit'));
  assert.ok(limitedFiles.filesScanned <= 1);

  const limitedBytes = await collectImpactPaths(changed, fsReader(), { limits: { maxTotalBytes: 60 } });
  assert.equal(limitedBytes.truncated, true);
  assert.ok(limitedBytes.skipped.some(entry => entry.reason === 'size-limit'));

  const limitedResults = await collectImpactPaths([
    { path: SEARCH, index: ' ', working: 'M' },
    { path: 'src/legacy/new-name.ts', index: 'R', working: ' ', origPath: 'src/legacy/old-name.ts' },
  ], fsReader(), { limits: { maxResults: 1 } });
  assert.equal(limitedResults.truncated, true);
  assert.ok(limitedResults.skipped.some(entry => entry.reason === 'result-limit'));
  assert.equal(limitedResults.paths.length, 1);
  assert.ok(limitedResults.unresolved.length <= 1);

  const outsideReader = fsReader();
  const scoped = await collectImpactPaths(changed, outsideReader);
  assert.ok(scoped.unresolved.some(entry => entry.kind === 'outside-scope'));
  assert.ok(outsideReader.calls.read.every(entry => !entry.startsWith('/') && !entry.includes('..')));
  assert.ok(outsideReader.calls.list.every(entry => entry === '' || (!entry.startsWith('/') && !entry.includes('..'))));

  const reads = [];
  const malicious = {
    async list(dir) {
      if (dir === '') return [
        { path: '../escape.ts', isDir: false },
        { path: '/etc/passwd', isDir: false },
        { path: 'C:/evil.ts', isDir: false },
        { path: 'src', isDir: true },
      ];
      if (dir === 'src') return [{ path: 'src/a.ts', isDir: false }];
      return [];
    },
    async read(file) {
      reads.push(file);
      if (file === 'src/a.ts') return 'export const a = 1;\n';
      throw new Error(`Unexpected read: ${file}`);
    },
  };
  const guarded = await collectImpactPaths([{ path: 'src/a.ts', index: ' ', working: 'M' }], malicious);
  assert.ok(guarded.skipped.some(entry => entry.reason === 'outside-scope'));
  assert.deepEqual(reads, ['src/a.ts']);
  const traversalChanged = await collectImpactPaths([{ path: '../outside.ts', index: ' ', working: 'M' }], malicious);
  assert.ok(traversalChanged.skipped.some(entry => entry.reason === 'outside-scope'));
  assert.ok(!reads.some(file => file.includes('..') || file.startsWith('/') || file.includes(':')));

  const orderChanged = [
    { path: 'src/legacy/new-name.ts', index: 'R', working: ' ', origPath: 'src/legacy/old-name.ts' },
    { path: SEARCH, index: ' ', working: 'M' },
  ];
  const deterministicA = await collectImpactPaths(orderChanged, fsReader());
  const deterministicB = await collectImpactPaths(orderChanged, fsReader());
  assert.deepEqual(deterministicA, deterministicB);
  const orderKeys = deterministicA.paths.map(entry => [entry.changed, entry.importer.path, entry.endpoint?.path ?? '']);
  const sortedKeys = [...orderKeys].sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : a[1] < b[1] ? -1 : a[1] > b[1] ? 1 : a[2] < b[2] ? -1 : a[2] > b[2] ? 1 : 0);
  assert.deepEqual(orderKeys, sortedKeys);
});

test('a changed file with no supported edges returns empty paths without crashing', async () => {
  const result = await collectImpactPaths([{ path: 'src/plain.ts', index: ' ', working: 'M' }], fsReader());
  assert.ok(Array.isArray(result.paths));
  assert.ok(Array.isArray(result.unresolved));
  assert.ok(Array.isArray(result.skipped));
  assert.equal(result.changed.find(entry => entry.path === 'src/plain.ts').verifiedPaths, 0);
  assert.ok(!result.paths.some(entry => entry.changed === 'src/plain.ts'));
});
