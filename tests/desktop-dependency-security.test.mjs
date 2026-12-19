import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const manifest = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'));
const lock = JSON.parse(readFileSync(new URL('../package-lock.json', import.meta.url), 'utf8'));

function patchedDomPurify(version) {
  const match = /^\^?(\d+)\.(\d+)\.(\d+)$/.exec(version ?? '');
  if (!match) return false;
  const [, major, minor, patch] = match.map(Number);
  return major > 3 || (major === 3 && (minor > 4 || (minor === 4 && patch >= 18)));
}

test('desktop DOMPurify retains the GHSA-qm7q-q8h9-jg8q remediation', () => {
  assert.ok(patchedDomPurify(manifest.dependencies.dompurify), 'manifest must require a patched version');
  assert.equal(lock.packages[''].dependencies.dompurify, manifest.dependencies.dompurify);
  const entries = Object.entries(lock.packages).filter(([path]) => path.endsWith('node_modules/dompurify'));
  assert.ok(entries.length > 0);
  for (const [path, entry] of entries) assert.ok(patchedDomPurify(entry.version), path);
});

// GHSA-hrxw-jjj6-2g2j (CVE-2026-144292) requires 3.5.0 or later.
function templateSafeDomPurify(version) {
  const match = /^\^?(\d+)\.(\d+)\.(\d+)$/.exec(version ?? '');
  if (!match) return false;
  const [, major, minor] = match.map(Number);
  return major > 3 || (major === 3 && minor >= 5);
}

test('desktop DOMPurify retains the GHSA-hrxw-jjj6-2g2j remediation', () => {
  assert.ok(templateSafeDomPurify(manifest.dependencies.dompurify), 'manifest must require at least 3.5.0');
  assert.equal(lock.packages[''].dependencies.dompurify, manifest.dependencies.dompurify);
  const entries = Object.entries(lock.packages).filter(([path]) => path.endsWith('node_modules/dompurify'));
  assert.ok(entries.length > 0);
  for (const [path, entry] of entries) assert.ok(templateSafeDomPurify(entry.version), path);
});

test('template safety version floor rejects prior and prerelease versions', () => {
  for (const version of ['3.4.18', '^3.4.18', '2.99.99', '3.5.0-beta.1', 'latest', undefined]) {
    assert.equal(templateSafeDomPurify(version), false, String(version));
  }
  for (const version of ['3.5.0', '^3.5.0', '3.5.1', '3.6.0', '4.0.0']) {
    assert.equal(templateSafeDomPurify(version), true, version);
  }
});
