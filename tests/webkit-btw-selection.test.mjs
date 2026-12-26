import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

// The WebKit configuration has both a file allowlist and a title filter. Keep
// the entire side-thread suite eligible, including titles without “history”.
test('WebKit includes all side-thread regression scenarios', () => {
  const config = readFileSync(new URL('../playwright.webkit.config.ts', import.meta.url), 'utf8');
  const matches = config.match(/testMatch: \[([^\n]+)\]/)?.[1];
  const literal = config.match(/^\s*grep: \/(.*)\/,?$/m)?.[1];
  const array = config.match(/grep: new RegExp\(\[([\s\S]*?)\]\.map\(/)?.[1];
  const sources = array ? [...array.matchAll(/^\s*\/(.*)\/,\s*$/gm)].map(match => match[1]) : [];
  const grep = literal ?? (sources.length ? sources.join('|') : undefined);
  assert.ok(matches?.includes("'**/btw.spec.ts'"));
  assert.ok(grep);
  const filter = new RegExp(grep);
  const spec = readFileSync(new URL('./btw.spec.ts', import.meta.url), 'utf8');
  const titles = [...spec.matchAll(/\btest\(['"]([^'"\n]+)['"]/g)].map(match => match[1]);
  assert.ok(titles.length > 0);
  for (const title of titles) assert.ok(filter.test('btw.spec.ts ' + title), title);
  assert.ok(filter.test('btw.spec.ts a new scenario without matching keywords'));
});
