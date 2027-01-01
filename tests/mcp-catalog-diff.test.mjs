import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const {
  CATALOG_SNAPSHOT_VERSION,
  MAX_CATALOG_BYTES,
  MAX_CATALOG_TOOLS,
  catalogToolFingerprint,
  parseSnapshot,
  compareCatalogSnapshots,
} = await import('../src/mcp-catalog-diff.ts');

const envelope = (extra = {}) => ({
  version: 1,
  harness: 'claude',
  scope: 'user',
  server: 'docs',
  ...extra,
});

const withTools = (tools, extra = {}) => JSON.stringify(envelope({ tools, ...extra }));

const tool = (name, extra = {}) => ({
  name,
  description: `Description for ${name}`,
  inputSchema: { type: 'object', properties: {} },
  ...extra,
});

test('not compared when snapshots are absent or only one is supplied', () => {
  assert.equal(compareCatalogSnapshots(undefined, undefined).status, 'not-compared');
  assert.equal(compareCatalogSnapshots(null, null).status, 'not-compared');
  assert.equal(compareCatalogSnapshots('', '').status, 'not-compared');
  const onlyBaseline = compareCatalogSnapshots(withTools([tool('alpha')]), undefined);
  assert.equal(onlyBaseline.status, 'not-compared');
  assert.equal(typeof onlyBaseline.reason, 'string');
  const onlyCandidate = compareCatalogSnapshots(undefined, withTools([tool('alpha')]));
  assert.equal(onlyCandidate.status, 'not-compared');
  const blank = compareCatalogSnapshots('   ', withTools([tool('alpha')]));
  assert.equal(blank.status, 'not-compared');
});

test('tool order and nested object-key reordering are unchanged', () => {
  const baselineTool = tool('alpha', {
    inputSchema: { type: 'object', properties: { q: { type: 'string' } }, required: ['q'] },
    annotations: { readOnlyHint: true, title: 'Alpha' },
  });
  const candidateTool = {
    annotations: { title: 'Alpha', readOnlyHint: true },
    inputSchema: { required: ['q'], properties: { q: { type: 'string' } }, type: 'object' },
    description: 'Description for alpha',
    name: 'alpha',
  };
  const beta = tool('beta');
  assert.equal(catalogToolFingerprint(baselineTool), catalogToolFingerprint(candidateTool));
  const result = compareCatalogSnapshots(withTools([baselineTool, beta]), withTools([beta, candidateTool]));
  assert.equal(result.status, 'compared');
  assert.equal(result.membership, 'comparable');
  assert.deepEqual(result.added, []);
  assert.deepEqual(result.removed, []);
  assert.deepEqual(result.changed, []);
  assert.equal(result.unchangedCount, 2);
});

test('definition array order is preserved and array reordering is a schema change', () => {
  const baseline = tool('alpha', { inputSchema: { type: 'object', required: ['a', 'b'] } });
  const candidate = tool('alpha', { inputSchema: { type: 'object', required: ['b', 'a'] } });
  assert.notEqual(catalogToolFingerprint(baseline), catalogToolFingerprint(candidate));
  const result = compareCatalogSnapshots(withTools([baseline]), withTools([candidate]));
  assert.equal(result.status, 'compared');
  assert.equal(result.changed.length, 1);
  const [change] = result.changed;
  assert.equal(change.tool, 'alpha');
  assert.equal(change.path, 'inputSchema.required');
  assert.equal(change.label, 'Input schema');
  assert.equal(change.advertisedMetadata, false);
  assert.equal('before' in change, false);
  assert.equal('after' in change, false);
});

test('changed fields and advertised metadata are reported with safe labels and previews', () => {
  const baseline = tool('alpha', {
    title: 'Alpha one',
    description: 'old text',
    inputSchema: { type: 'object', properties: { q: { type: 'string' } } },
    outputSchema: { type: 'object', properties: { result: { type: 'string' } } },
    annotations: { readOnlyHint: false },
  });
  const candidate = tool('alpha', {
    title: 'Alpha two',
    description: 'new text',
    inputSchema: { type: 'object', properties: { q: { type: 'number' } } },
    outputSchema: { type: 'object', properties: { result: { type: 'number' } } },
    annotations: { readOnlyHint: true, destructiveHint: true },
  });
  const result = compareCatalogSnapshots(withTools([baseline]), withTools([candidate]));
  assert.equal(result.status, 'compared');
  const byPath = new Map(result.changed.map(change => [change.path, change]));
  assert.equal(byPath.get('title')?.label, 'Title');
  assert.equal(byPath.get('description')?.label, 'Description');
  assert.equal(byPath.get('inputSchema.properties.q.type')?.label, 'Input schema');
  assert.equal(byPath.get('outputSchema.properties.result.type')?.label, 'Output schema');
  const readOnly = byPath.get('annotations.readOnlyHint');
  assert.ok(readOnly);
  assert.equal(readOnly.label, 'Advertised metadata');
  assert.equal(readOnly.advertisedMetadata, true);
  assert.equal(readOnly.before, 'false');
  assert.equal(readOnly.after, 'true');
  const destructive = byPath.get('annotations.destructiveHint');
  assert.ok(destructive);
  assert.equal(destructive.label, 'Advertised metadata');
  assert.equal(destructive.advertisedMetadata, true);
  assert.equal(destructive.before, 'not set');
  assert.equal(destructive.after, 'true');
  for (const change of result.changed) {
    if (change.path.startsWith('annotations.')) continue;
    assert.equal(change.advertisedMetadata, false);
    assert.equal('before' in change, false);
    assert.equal('after' in change, false);
  }
});

test('complete snapshots report added and removed tools', () => {
  const result = compareCatalogSnapshots(
    withTools([tool('alpha'), tool('beta')]),
    withTools([tool('alpha'), tool('gamma')]),
  );
  assert.equal(result.status, 'compared');
  assert.equal(result.membership, 'comparable');
  assert.deepEqual(result.added, ['gamma']);
  assert.deepEqual(result.removed, ['beta']);
  assert.deepEqual(result.changed, []);
  assert.equal(result.unchangedCount, 1);
});

test('duplicate tool names are a review error', () => {
  const duplicate = withTools([tool('alpha'), tool('alpha')]);
  const result = compareCatalogSnapshots(withTools([tool('alpha')]), duplicate);
  assert.equal(result.status, 'error');
  assert.match(result.error, /duplicate/i);
  assert.equal('unchanged' in result, false);
});

test('mismatched harness, server, or scope is a review error', () => {
  const baseline = withTools([tool('alpha')], { harness: 'claude', scope: 'user', server: 'docs' });
  const differentHarness = withTools([tool('alpha')], { harness: 'codex', scope: 'user', server: 'docs' });
  const differentServer = withTools([tool('alpha')], { harness: 'claude', scope: 'user', server: 'other' });
  const sameServerDifferentScope = withTools([tool('alpha')], { harness: 'claude', scope: 'project', server: 'docs' });
  for (const candidate of [differentHarness, differentServer, sameServerDifferentScope]) {
    const result = compareCatalogSnapshots(baseline, candidate);
    assert.equal(result.status, 'error');
    assert.equal(result.error, 'Snapshots are for different harness, scope, or server.');
  }
  const trimmed = compareCatalogSnapshots(
    withTools([tool('alpha')], { harness: ' claude ', scope: ' user ', server: ' docs ' }),
    baseline,
  );
  assert.equal(trimmed.status, 'compared');
});

test('malformed snapshots and unsupported versions return errors', () => {
  const valid = withTools([tool('alpha')]);
  const cases = [
    ['malformed JSON', '{not json'],
    ['non-object JSON', '[]'],
    ['null JSON', 'null'],
    ['missing version', JSON.stringify({ harness: 'claude', scope: 'user', server: 'docs', tools: [] })],
    ['unsupported version', withTools([tool('alpha')], { version: 2 })],
    ['missing harness', JSON.stringify({ version: 1, scope: 'user', server: 'docs', tools: [] })],
    ['empty scope', withTools([], { scope: '   ' })],
    ['missing server', JSON.stringify({ version: 1, harness: 'claude', scope: 'user', tools: [] })],
    ['missing pages and tools', JSON.stringify(envelope())],
    ['empty pages', withTools([], { pages: [] })],
    ['malformed tool', withTools([{ name: 42 }])],
    ['empty tool name', withTools([{ name: ' ' }])],
    ['wrong title type', withTools([{ name: 'alpha', title: 7 }])],
    ['wrong schema type', withTools([{ name: 'alpha', inputSchema: [] }])],
    ['oversized input', 'x'.repeat(MAX_CATALOG_BYTES + 1)],
    ['too many tools', withTools(Array.from({ length: MAX_CATALOG_TOOLS + 1 }, (_, index) => tool(`tool-${index}`)))],
  ];
  assert.equal(CATALOG_SNAPSHOT_VERSION, 1);
  assert.equal(MAX_CATALOG_BYTES, 262144);
  assert.equal(MAX_CATALOG_TOOLS, 500);
  for (const [label, candidate] of cases) {
    const result = compareCatalogSnapshots(valid, candidate);
    assert.equal(result.status, 'error', label);
    assert.equal(typeof result.error, 'string', label);
    assert.ok(result.error.length > 0 && result.error.length < 200, label);
    assert.notEqual(result.status, 'unchanged', label);
    assert.notEqual(result.status, 'compared', label);
  }
  assert.equal(parseSnapshot('{not json').status, 'error');
});

test('pagination completeness gates membership and cursors never leak', () => {
  const baseline = withTools([tool('alpha'), tool('beta')]);
  const firstPage = JSON.stringify(envelope({
    pages: [{ request: 0, tools: [tool('alpha')], nextCursor: 'CURSOR_SENTINEL_FIRST_PAGE' }],
  }));
  const detached = JSON.stringify(envelope({
    pages: [{ request: 1, tools: [tool('beta')] }],
  }));
  const complete = withTools([tool('alpha')]);

  const firstPageResult = compareCatalogSnapshots(baseline, firstPage);
  assert.equal(firstPageResult.status, 'compared');
  assert.equal(firstPageResult.membership, 'not comparable');
  assert.deepEqual(firstPageResult.added, []);
  assert.deepEqual(firstPageResult.removed, []);
  assert.equal(firstPageResult.baseline.complete, true);
  assert.equal(firstPageResult.candidate.complete, false);
  assert.equal(JSON.stringify(firstPageResult).includes('CURSOR_SENTINEL_FIRST_PAGE'), false);

  const detachedResult = compareCatalogSnapshots(baseline, detached);
  assert.equal(detachedResult.status, 'compared');
  assert.equal(detachedResult.membership, 'not comparable');
  assert.deepEqual(detachedResult.added, []);
  assert.deepEqual(detachedResult.removed, []);
  assert.equal(detachedResult.candidate.complete, false);

  const completeResult = compareCatalogSnapshots(baseline, complete);
  assert.equal(completeResult.status, 'compared');
  assert.equal(completeResult.membership, 'comparable');
  assert.deepEqual(completeResult.removed, ['beta']);

  const linkedPages = JSON.stringify(envelope({
    pages: [
      { request: 0, tools: [tool('alpha')], nextCursor: 'CURSOR_SENTINEL_LINK_ONE' },
      { request: 1, cursor: 'CURSOR_SENTINEL_LINK_ONE', tools: [tool('beta')], nextCursor: 'CURSOR_SENTINEL_LINK_TWO' },
      { request: 2, cursor: 'CURSOR_SENTINEL_LINK_TWO', tools: [tool('gamma')] },
    ],
  }));
  const linkedResult = compareCatalogSnapshots(baseline, linkedPages);
  assert.equal(linkedResult.status, 'compared');
  assert.equal(linkedResult.membership, 'comparable');
  assert.deepEqual(linkedResult.added, ['gamma']);
  const linkedJson = JSON.stringify(linkedResult);
  assert.equal(linkedJson.includes('CURSOR_SENTINEL_LINK_ONE'), false);
  assert.equal(linkedJson.includes('CURSOR_SENTINEL_LINK_TWO'), false);

  const brokenLink = JSON.stringify(envelope({
    pages: [
      { request: 0, tools: [tool('alpha')], nextCursor: 'CURSOR_SENTINEL_EXPECTED' },
      { request: 1, cursor: 'CURSOR_SENTINEL_OTHER', tools: [tool('beta')] },
    ],
  }));
  const brokenResult = compareCatalogSnapshots(baseline, brokenLink);
  assert.equal(brokenResult.status, 'compared');
  assert.equal(brokenResult.membership, 'not comparable');
  assert.deepEqual(brokenResult.removed, []);
  assert.equal(JSON.stringify(brokenResult).includes('CURSOR_SENTINEL'), false);
});

test('ignored fields, annotation values, and source labels are redacted', () => {
  const ignoredEnvelope = {
    headers: { Authorization: 'Bearer ENV_HEADER_SECRET_MARKER' },
    credentials: { token: 'ENV_CREDENTIAL_SECRET_MARKER' },
    env: { API_KEY: 'ENV_ENV_SECRET_MARKER' },
    command: 'node --token ENV_COMMAND_SECRET_MARKER',
    args: ['--secret', 'ENV_ARGS_SECRET_MARKER'],
    url: 'https://user:ENV_URL_SECRET_MARKER@example.test/docs',
    output: 'ENV_OUTPUT_SECRET_MARKER',
  };
  const ignoredTool = {
    headers: { authorization: 'Bearer TOOL_HEADER_SECRET_MARKER' },
    credentials: { password: 'TOOL_CREDENTIAL_SECRET_MARKER' },
    env: { TOKEN: 'TOOL_ENV_SECRET_MARKER' },
    command: 'node --token TOOL_COMMAND_SECRET_MARKER',
    args: ['--secret', 'TOOL_ARGS_SECRET_MARKER'],
    url: 'https://user:TOOL_URL_SECRET_MARKER@example.test/docs',
    output: 'TOOL_OUTPUT_SECRET_MARKER',
  };
  const baseline = withTools([
    tool('alpha', {
      description: 'old description token=DESCRIPTION_SECRET_MARKER',
      inputSchema: { type: 'object', properties: { q: { type: 'string', description: 'SCHEMA_SECRET_MARKER' } } },
      annotations: { readOnlyHint: false, token: 'ANNOTATION_BASELINE_SECRET_MARKER' },
      ...ignoredTool,
    }),
  ], {
    source: `docs\n token=SOURCE_SECRET_MARKER \u0000${'x'.repeat(200)}`,
    reviewedAt: `yesterday token=REVIEW_SECRET_MARKER ${'y'.repeat(200)}`,
    ...ignoredEnvelope,
  });
  const candidate = withTools([
    tool('alpha', {
      description: 'new description token=DESCRIPTION_SECRET_MARKER',
      inputSchema: { type: 'object', properties: { q: { type: 'number', description: 'SCHEMA_SECRET_MARKER' } } },
      annotations: {
        readOnlyHint: true,
        token: 'ANNOTATION_CANDIDATE_SECRET_MARKER',
        endpoint: 'https://user:ANNOTATION_URL_SECRET_MARKER@example.test/docs',
        note: 'Authorization: Bearer BEARER_ANNOTATION_SECRET_MARKER',
        plain: 'PLAIN_ANNOTATION_SECRET_MARKER',
      },
      ...ignoredTool,
    }),
  ], {
    ...ignoredEnvelope,
  });
  const result = compareCatalogSnapshots(baseline, candidate, {
    baselineSource: 'OPTION_SOURCE_SHOULD_NOT_WIN',
    baselineReviewedAt: 'OPTION_REVIEW_SHOULD_NOT_WIN',
    candidateSource: 'candidate token=CANDIDATE_SOURCE_SECRET_MARKER',
    candidateReviewedAt: '2027-01-01T12:00:00Z',
  });
  assert.equal(result.status, 'compared');
  assert.ok(result.baseline.source.startsWith('docs'));
  assert.ok(result.baseline.source.length <= 120);
  assert.ok(result.baseline.reviewedAt.length <= 80);
  assert.equal(result.candidate.source.includes('CANDIDATE_SOURCE_SECRET_MARKER'), false);
  assert.ok(result.candidate.source.length <= 120);
  assert.equal(result.candidate.reviewedAt, '2027-01-01T12:00:00Z');
  assert.equal(/[\u0000-\u001f\u007f-\u009f]/.test(result.baseline.source), false);
  const serialized = JSON.stringify(result);
  for (const marker of [
    'ENV_HEADER_SECRET_MARKER',
    'ENV_CREDENTIAL_SECRET_MARKER',
    'ENV_ENV_SECRET_MARKER',
    'ENV_COMMAND_SECRET_MARKER',
    'ENV_ARGS_SECRET_MARKER',
    'ENV_URL_SECRET_MARKER',
    'ENV_OUTPUT_SECRET_MARKER',
    'TOOL_HEADER_SECRET_MARKER',
    'TOOL_CREDENTIAL_SECRET_MARKER',
    'TOOL_ENV_SECRET_MARKER',
    'TOOL_COMMAND_SECRET_MARKER',
    'TOOL_ARGS_SECRET_MARKER',
    'TOOL_URL_SECRET_MARKER',
    'TOOL_OUTPUT_SECRET_MARKER',
    'SOURCE_SECRET_MARKER',
    'REVIEW_SECRET_MARKER',
    'CANDIDATE_SOURCE_SECRET_MARKER',
    'DESCRIPTION_SECRET_MARKER',
    'SCHEMA_SECRET_MARKER',
    'ANNOTATION_BASELINE_SECRET_MARKER',
    'ANNOTATION_CANDIDATE_SECRET_MARKER',
    'ANNOTATION_URL_SECRET_MARKER',
    'BEARER_ANNOTATION_SECRET_MARKER',
    'PLAIN_ANNOTATION_SECRET_MARKER',
    'OPTION_SOURCE_SHOULD_NOT_WIN',
    'OPTION_REVIEW_SHOULD_NOT_WIN',
  ]) {
    assert.equal(serialized.includes(marker), false, marker);
  }
  const annotationChanges = result.changed.filter(change => change.advertisedMetadata);
  assert.ok(annotationChanges.some(change => change.path === 'annotations.token'));
  for (const change of annotationChanges) {
    if (change.before !== undefined) assert.ok(change.before.length <= 80);
    if (change.after !== undefined) assert.ok(change.after.length <= 80);
  }
});

test('diff module and panel stay local with no new backend command', async () => {
  assert.equal(typeof fs.readFileSync, 'function');
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const diffSource = fs.readFileSync(path.join(root, 'src/mcp-catalog-diff.ts'), 'utf8');
  const panelSource = fs.readFileSync(path.join(root, 'src/capabilities-panel.ts'), 'utf8');

  assert.doesNotMatch(diffSource, /^\s*import\b/m);
  assert.doesNotMatch(diffSource, /\bimport\s*\(/);
  assert.doesNotMatch(diffSource, /\brequire\s*\(/);
  for (const token of ['fetch', 'XMLHttpRequest', 'WebSocket', 'EventSource', 'child_process', 'spawn', 'exec', 'invoke', 'Tauri']) {
    assert.equal(diffSource.includes(token), false, `diff module contains ${token}`);
  }
  for (const token of ['fetch', 'XMLHttpRequest', 'WebSocket', 'EventSource', 'child_process', 'spawn']) {
    assert.equal(panelSource.includes(token), false, `panel contains ${token}`);
  }
  const commands = Array.from(panelSource.matchAll(/call<[^>]+>\(\s*['"]([^'"]+)['"]/g), match => match[1]);
  assert.deepEqual([...new Set(commands)].sort(), ['cache_alignment', 'capabilities_inventory']);
  assert.ok(panelSource.includes("from './mcp-catalog-diff'"));

  const previous = new Map();
  for (const key of ['fetch', 'XMLHttpRequest', 'WebSocket', 'EventSource']) {
    previous.set(key, { had: key in globalThis, value: globalThis[key] });
    globalThis[key] = () => {
      throw new Error(`Unexpected network access through ${key}`);
    };
  }
  try {
    const result = compareCatalogSnapshots(
      withTools([tool('alpha')]),
      withTools([tool('alpha'), tool('beta')]),
    );
    assert.equal(result.status, 'compared');
    assert.deepEqual(result.added, ['beta']);
  } finally {
    for (const [key, state] of previous) {
      if (state.had) globalThis[key] = state.value;
      else delete globalThis[key];
    }
  }

  const tauriRoot = path.join(root, 'src-tauri');
  const scan = (directory) => {
    for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
      if (entry.name === 'target' || entry.name === 'node_modules') continue;
      const full = path.join(directory, entry.name);
      if (entry.isDirectory()) {
        scan(full);
      } else if (entry.isFile()) {
        const text = fs.readFileSync(full, 'utf8');
        assert.equal(text.includes('mcp_catalog_diff'), false, full);
        assert.equal(text.includes('compareCatalogSnapshots'), false, full);
      }
    }
  };
  scan(tauriRoot);
});
