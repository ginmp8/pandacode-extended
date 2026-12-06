import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import test from 'node:test';

const source = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');

test('desktop unit selection retains every unrelated test file, not PandaOS-only files', () => {
  const suite = readdirSync(new URL('../tests/', import.meta.url)).filter(name => name.endsWith('.test.mjs'));
  const chosen = execFileSync(process.execPath, ['scripts/test-desktop.mjs', '--list'], { encoding: 'utf8' }).trim().split('\n');
  const excluded = suite.filter(name => !chosen.includes(name)).sort();
  assert.ok(chosen.includes('shell-intent-rows.test.mjs'), 'preserve the ordinary shell suite');
  assert.ok(chosen.includes('desktop-pandaos-unavailable.test.mjs'), 'always run the disabled-profile contract');
  assert.deepEqual(excluded, suite.filter(name => /^pandaos-|^preview-relay-attempt\.test\.mjs$/.test(name)).sort());
});

test('PandaOS absent from native registration and Settings routing; ordinary Connect remains registered', () => {
  const native = source('src-tauri/src/lib.rs');
  assert.doesNotMatch(native, /^\s*mod\s+pandaos\s*;/m);
  assert.doesNotMatch(native, /\bpandaos_\w+|\bremote_relay_\w+/);
  assert.match(native, /\bremote::remote_status\b/);
  assert.doesNotMatch(source('src/settings-sections.ts'), /id:\s*['"]pandaos['"]/);
  assert.doesNotMatch(source('src/preview.ts'), /from\s+['"]\.\/preview-pandaos/);
});
