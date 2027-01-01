import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const script = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../scripts/packaged-web-smoke.mjs');
const source = readFileSync(script, 'utf8');
const linux = process.platform === 'linux';

function run(args, env = {}) {
  return spawnSync(process.execPath, [script, ...args], {
    encoding: 'utf8',
    env: { ...process.env, ...env },
    timeout: 30_000,
  });
}
function tempDir() {
  return mkdtempSync(path.join(tmpdir(), 'pandacode-smoke-test-'));
}
function executable(file, body) {
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(file, body);
  chmodSync(file, 0o755);
}

test('packaged smoke help exits 0 with the safe invocation', () => {
  const result = run(['--help']);
  assert.equal(result.status, 0);
  assert.match(result.stdout, /xvfb-run -a node scripts\/packaged-web-smoke\.mjs --binary/);
  assert.match(result.stdout, /--check/);
});

test('packaged smoke source keeps isolation and cleanup guards', () => {
  assert.match(source, /process\.platform !== 'linux'/);
  assert.match(source, /spawn\('dbus-daemon', \['--session', '--fork', '--print-address=1', '--print-pid=1'\]/);
  assert.doesNotMatch(source, /if\s*\(\s*process\.env\.DBUS_SESSION_BUS_ADDRESS/);
  assert.match(source, /if \(port === 8787\) fail\('refusing reserved production port 8787'\)/);
  const busStart = source.indexOf('const bus = await startPrivateBus();');
  const tempRoot = source.indexOf('smokeRoot = mkdtempSync');
  assert.ok(busStart > 0 && tempRoot > busStart, 'private bus starts before creating the temp root');
  assert.match(source, /function fail\(message\) \{\s*cleanupSmoke\(\);/);
});

test('packaged smoke refuses a symlink that canonicalizes into a pandacode-rook path before launch', () => {
  const dir = tempDir();
  try {
    const rookDir = path.join(dir, 'pandacode-rook');
    const target = path.join(rookDir, 'pandacode');
    executable(target, '#!/bin/sh\nexit 0\n');
    const link = path.join(dir, 'innocent-name');
    symlinkSync(target, link);
    const result = run(['--binary', link, '--check']);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /refusing the production Rook\/pandacode-rook binary path/);
    assert.match(result.stderr, /canonicalized|pandacode-rook/);
    assert.equal(result.stdout, '', 'nothing was launched');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('packaged smoke refuses reserved production port 8787 before launching', { skip: !linux }, () => {
  const result = run(['--binary', '/bin/true', '--check'], { PANDACODE_SMOKE_PORT: '8787' });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /refusing reserved production port 8787/);
  assert.equal(result.stdout, '');
});

test('packaged smoke private-bus failure does not leak its temp root', { skip: !linux }, () => {
  const dir = tempDir();
  const isolatedTmp = path.join(dir, 'tmp');
  const bin = path.join(dir, 'bin');
  mkdirSync(isolatedTmp, { recursive: true });
  executable(path.join(bin, 'dbus-daemon'), '#!/bin/sh\necho "no private bus" >&2\nexit 1\n');
  try {
    const result = run(['--binary', '/bin/true', '--check'], {
      TMPDIR: isolatedTmp,
      PATH: `${bin}:${process.env.PATH}`,
      PANDACODE_TEST_CHROME: '/bin/true',
    });
    assert.equal(result.status, 1);
    assert.match(result.stderr, /could not start a private session D-Bus/);
    assert.deepEqual(readdirSync(isolatedTmp), [], 'no pandacode-web-smoke-* temp root leaked');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('packaged smoke always spawns its own private session bus and ignores an existing DBUS address', { skip: !linux }, () => {
  const dir = tempDir();
  const isolatedTmp = path.join(dir, 'tmp');
  const bin = path.join(dir, 'bin');
  const log = path.join(dir, 'dbus-calls.log');
  const socket = path.join(dir, 'private-bus');
  mkdirSync(isolatedTmp, { recursive: true });
  executable(path.join(bin, 'dbus-daemon'), '#!/bin/sh\nprintf "%s\\n" "$*" >> "$FAKE_DBUS_LOG"\nsleep 30 >/dev/null 2>&1 &\nprintf "unix:path=%s\\n" "$FAKE_DBUS_SOCKET"\nprintf "%s\\n" "$!"\nexit 0\n');
  try {
    const result = run(['--binary', '/bin/true', '--check'], {
      TMPDIR: isolatedTmp,
      PATH: `${bin}:${process.env.PATH}`,
      PANDACODE_TEST_CHROME: '/bin/true',
      DBUS_SESSION_BUS_ADDRESS: 'unix:path=/should/not/be/reused',
      FAKE_DBUS_LOG: log,
      FAKE_DBUS_SOCKET: socket,
    });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /check passed/);
    assert.match(result.stdout, new RegExp(`private session bus unix:path=${socket.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`));
    assert.doesNotMatch(result.stdout, /should\/not\/be\/reused/);
    assert.match(readFileSync(log, 'utf8'), /--session --fork --print-address=1 --print-pid=1/);
    assert.deepEqual(readdirSync(isolatedTmp), [], 'check cleans up the temp root');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
