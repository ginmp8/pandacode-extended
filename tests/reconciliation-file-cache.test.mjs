import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

// Focused source regression cases for the cache port. The full upstream memory suite
// also exercises file editing and remains pending integration; no existing test is removed.
// These modules import browser UI; exercise their real cache logic with inert imports.
function load(name, globals = {}, modules = {}) {
  const source = readFileSync(new URL(`../src/${name}.ts`, import.meta.url), 'utf8');
  const { outputText } = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } });
  const exports = {};
  new Function('exports', 'require', ...Object.keys(globals), outputText)(exports, name => modules[name] ?? {}, ...Object.values(globals));
  return exports;
}

test('file cache counts UTF-16 text and binary bytes together, preserving the shown tab', () => {
  const { trimDocumentCache } = load('file-tabs');
  const extra = { keep: true };
  const shown = { content: 'shown'.repeat(100), used: 1 };
  const oldest = { content: 'abc', used: 2, extra };
  const recent = { content: new ArrayBuffer(4), used: 3 };
  const newest = { content: '😀x', used: 4 };
  trimDocumentCache([shown, oldest, recent, newest], shown, 10);
  assert.equal(shown.content.length, 500);
  assert.equal(oldest.content, undefined);
  assert.equal(oldest.extra, extra);
  assert.equal(recent.content.byteLength, 4);
  assert.equal(newest.content, '😀x');
  // Binary bytes count: 6 bytes against a 5-byte budget evicts; a zero cost would keep it.
  const binary = { content: new ArrayBuffer(6) };
  trimDocumentCache([binary], undefined, 5);
  assert.equal(binary.content, undefined, 'binary bytes count toward the budget');
});

test('file cache keeps an unsaved draft and charges an empty string nothing', () => {
  const { trimDocumentCache } = load('file-tabs');
  const dirty = { content: 'x'.repeat(100), draft: 'edited' };
  trimDocumentCache([dirty], undefined, 1);
  assert.equal(dirty.content.length, 100, 'an unsaved draft keeps its base content');
  const empty = { content: '' };
  trimDocumentCache([empty], undefined, 0);
  assert.equal(empty.content, '', 'an empty text entry costs zero bytes');
});

test('file cache evicts oversized text and tolerates empty and already evicted entries', () => {
  const { trimDocumentCache } = load('file-tabs');
  const tabs = [{ content: 'large', used: 3 }, { content: '' }, {}];
  trimDocumentCache(tabs, undefined, 4);
  assert.equal(tabs[0].content, undefined);
  assert.equal(tabs[1].content, '');
  trimDocumentCache(tabs, undefined, 4);
});

test('file cache releases an undone draft and leaves an in-flight save intact', () => {
  const { trimDocumentCache } = load('file-tabs');
  const saved = 'original text';
  const undone = { content: saved, draft: 'edited' };
  const saving = { content: saved, draft: saved, saving: true };
  undone.draft = saved;
  trimDocumentCache([undone, saving], undefined, 0);
  assert.equal(undone.content, undefined);
  assert.equal(undone.draft, undefined, 'the draft must neither retain text nor block the next read');
  assert.equal(saving.content, saved);
  assert.equal(saving.draft, saved);
});

