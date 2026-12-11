import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';

const script = fileURLToPath(new URL('../scripts/release/audio-smoke-identity.mjs', import.meta.url));
const invoke = (...args) => spawnSync(process.execPath, [script, ...args], { encoding: 'utf8' });
function fixture(t) {
  const dir = mkdtempSync(join(tmpdir(), 'audio-smoke-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const executable = join(dir, 'test executable');
  const events = join(dir, 'cargo.jsonl');
  const receipt = join(dir, 'receipt.json');
  writeFileSync(executable, 'compiled test bytes');
  const artifact = { reason: 'compiler-artifact', target: { name: 'pandacode_lib', kind: ['lib'] }, profile: { test: true }, executable };
  const record = (entries = [artifact]) => {
    writeFileSync(events, entries.map(e => JSON.stringify(e)).join('\n') + '\n');
    return invoke('record', events, receipt);
  };
  const verify = (path = executable) => invoke('verify', receipt, path);
  return { dir, executable, artifact, record, verify };
}

test('accepts only the unchanged compiled library test executable', t => {
  const f = fixture(t);
  const recorded = f.record([{ ...f.artifact, target: { name: 'dependency', kind: ['lib'] } }, f.artifact]);
  assert.equal(recorded.status, 0, recorded.stderr);
  const verified = f.verify();
  assert.equal(verified.status, 0, verified.stderr);
  assert.match(verified.stdout, /release audio: verified executable/);
});

test('rejects missing and ambiguous Cargo artifacts', t => {
  const f = fixture(t);
  for (const entries of [[], [{ ...f.artifact, profile: { test: false } }], [f.artifact, { ...f.artifact, executable: f.executable + '.other' }]]) {
    const result = f.record(entries);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /expected exactly one/);
  }
});

test('rejects changed bytes and another path even with identical bytes', t => {
  const f = fixture(t);
  assert.equal(f.record().status, 0);
  const other = join(f.dir, 'other');
  writeFileSync(other, 'compiled test bytes');
  for (const path of [other, f.executable]) {
    if (path === f.executable) writeFileSync(path, 'changed bytes');
    const result = f.verify(path);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /release audio: executable changed/);
  }
});
