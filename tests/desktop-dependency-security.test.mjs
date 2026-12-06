import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const manifest = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
const lock = JSON.parse(readFileSync(new URL('../package-lock.json', import.meta.url), 'utf8'));

function patchedDomPurify(version, minimumMinor = 4, minimumPatch = 18) {
  const match = /^\^?(\d+)\.(\d+)\.(\d+)$/.exec(version ?? '');
  if (!match) return false;
  const [, major, minor, patch] = match.map(Number);
  return major > 3 || (major === 3 && (minor > minimumMinor || (minor === minimumMinor && patch >= minimumPatch)));
}

test('desktop DOMPurify retains the GHSA-qm7q-q8h9-jg8q remediation', () => {
  assert.ok(patchedDomPurify(manifest.dependencies.dompurify), 'manifest must require a patched version');
  assert.equal(lock.packages[''].dependencies.dompurify, manifest.dependencies.dompurify);
  const entries = Object.entries(lock.packages).filter(([path]) => path.endsWith('node_modules/dompurify'));
  assert.ok(entries.length > 0);
  for (const [path, entry] of entries) assert.ok(patchedDomPurify(entry.version), path);
});

test('desktop DOMPurify retains the GHSA-hrxw-jjj6-2g2j remediation', () => {
  assert.ok(patchedDomPurify(manifest.dependencies.dompurify, 5, 0), 'manifest must require DOMPurify 3.5.0 or newer');
  assert.equal(lock.packages[''].dependencies.dompurify, manifest.dependencies.dompurify);
  const entries = Object.entries(lock.packages).filter(([path]) => path.endsWith('node_modules/dompurify'));
  assert.ok(entries.length > 0);
  for (const [path, entry] of entries) assert.ok(patchedDomPurify(entry.version, 5, 0), path);
});
