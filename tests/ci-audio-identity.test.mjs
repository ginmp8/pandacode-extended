import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync, readFileSync, existsSync, rmSync, chmodSync, copyFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const identity = fileURLToPath(new URL('../scripts/release/audio-smoke-identity.mjs', import.meta.url));
const runner = fileURLToPath(new URL('../scripts/release/audio-smoke-runner.sh', import.meta.url));
const artifact = executable => ({reason: 'compiler-artifact', target: {name: 'pandacode_lib', kind: ['lib']}, profile: {test: true}, executable});
const node = (...args) => spawnSync(process.execPath, [identity, ...args], {encoding: 'utf8'});

function fixture(t) {
  const dir = mkdtempSync(join(tmpdir(), 'audio-identity-'));
  t.after(() => rmSync(dir, {recursive: true, force: true}));
  const executable = join(dir, 'test-binary');
  const log = join(dir, 'build.jsonl');
  const receipt = join(dir, 'receipt.json');
  const marker = join(dir, 'executed');
  writeFileSync(executable, '#!/bin/sh\nprintf "%s" "$*" > "$MARKER"\n');
  if (process.platform !== 'win32') chmodSync(executable, 0o700);
  const record = (rows = [artifact(executable)]) => {
    writeFileSync(log, rows.map(row => JSON.stringify(row)).join('\n') + '\n');
    return node('record', log, receipt);
  };
  return {dir, executable, receipt, marker, record};
}

test('identity selects only the exact library test artifact and rejects zero or multiple matches', t => {
  const f = fixture(t);
  const unrelated = {...artifact(f.executable), target: {name: 'another', kind: ['lib']}};
  assert.notEqual(f.record([unrelated]).status, 0);
  assert.equal(existsSync(f.receipt), false);
  assert.notEqual(f.record([artifact(f.executable), artifact(f.executable)]).status, 0);
  assert.equal(existsSync(f.receipt), false);
  assert.equal(f.record([unrelated, artifact(f.executable)]).status, 0);
  assert.equal(node('verify', f.receipt, f.executable).status, 0);
});

test('identity rejects different bytes or a different path with identical bytes', t => {
  const f = fixture(t);
  assert.equal(f.record().status, 0);
  const other = join(f.dir, 'other-binary');
  copyFileSync(f.executable, other);
  assert.notEqual(node('verify', f.receipt, other).status, 0);
  writeFileSync(f.executable, 'changed');
  assert.notEqual(node('verify', f.receipt, f.executable).status, 0);
});

test('Cargo runner forwards arguments only after identity verification', {skip: process.platform === 'win32'}, t => {
  const f = fixture(t);
  assert.equal(f.record().status, 0);
  const launch = () => spawnSync('bash', [runner, f.executable, '--exact', '--ignored'], {encoding: 'utf8', env: {...process.env, PANDACODE_AUDIO_RECEIPT: f.receipt, MARKER: f.marker}});
  const ok = launch();
  assert.equal(ok.status, 0, ok.stderr);
  assert.match(ok.stdout, /verified executable/);
  assert.equal(readFileSync(f.marker, 'utf8'), '--exact --ignored');
  rmSync(f.marker);
  writeFileSync(f.executable, '#!/bin/sh\necho wrong > "$MARKER"\n');
  const denied = launch();
  assert.notEqual(denied.status, 0);
  assert.equal(existsSync(f.marker), false);
});

test('matrix shell requires the recorded runner on Apple silicon, without changing Intel or Linux', {skip: process.platform === 'win32'}, t => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const step = ci.split('\n  rust-platforms:\n')[1]?.split('\n      - name: Real audio smoke (release profile)\n')[1]?.split(/\n      - /)[0];
  assert.ok(step);
  const body = step.split('\n        run: |\n')[1]?.trimEnd().split('\n').map(line => line.slice(10)).join('\n');
  assert.ok(body);
  const workspace = fileURLToPath(new URL('..', import.meta.url));
  const f = fixture(t);
  const cargo = join(f.dir, 'cargo');
  const events = join(f.dir, 'cargo-events');
  writeFileSync(cargo, `#!/usr/bin/env bash
set -euo pipefail
if [[ " $* " == *" --no-run "* ]]; then
  echo compile >> "$EVENTS"
  printf '%s\\n' "$ARTIFACT"
else
  echo test >> "$EVENTS"
  if [[ "\${MUTATE:-0}" == 1 ]]; then printf '\\n# changed\\n' >> "$EXECUTABLE"; fi
  if [[ -n "\${CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER:-}" && "\${BYPASS:-0}" != 1 ]]; then
    $CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER "$EXECUTABLE" --exact --ignored
  else
    "$EXECUTABLE" --exact --ignored
  fi
  echo 'test result: ok. 1 passed'
  echo 'fell back to the default input'
fi
`);
  chmodSync(cargo, 0o700);
  const npm = join(f.dir, 'npm');
  writeFileSync(npm, '#!/bin/sh\n[ "$*" = "run engines:build -- release" ] || exit 1\necho engines >> "$EVENTS"\n');
  chmodSync(npm, 0o700);
  const run = (os, arch, extra = {}) => {
    rmSync(events, {force: true});
    rmSync(f.marker, {force: true});
    return spawnSync('bash', ['-eo', 'pipefail', '-c', body], {encoding: 'utf8', cwd: workspace, env: {
      ...process.env, PATH: `${f.dir}:${process.env.PATH}`, RUNNER_OS: os, RUNNER_ARCH: arch,
      RUNNER_TEMP: f.dir, GITHUB_WORKSPACE: workspace, ARTIFACT: JSON.stringify(artifact(f.executable)),
      EVENTS: events, EXECUTABLE: f.executable, MARKER: f.marker,
      CGU_OVERRIDE: arch === 'ARM64' ? '--config profile.release.package.pandacode.codegen-units=16' : '',
      CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER: '', BYPASS: '0', MUTATE: '0', ...extra,
    }});
  };
  const apple = run('macOS', 'ARM64');
  assert.equal(apple.status, 0, apple.stderr);
  assert.equal(readFileSync(events, 'utf8'), 'engines\ncompile\ntest\n');
  assert.match(apple.stdout, /verified executable/);
  for (const [os, arch] of [['macOS', 'X64'], ['Linux', 'ARM64']]) {
    const other = run(os, arch);
    assert.equal(other.status, 0, other.stderr);
    assert.equal(readFileSync(events, 'utf8'), 'engines\ntest\n');
  }
  assert.notEqual(run('macOS', 'ARM64', {BYPASS: '1'}).status, 0, 'missing runner verification must fail even when Cargo reports one passing test');
  assert.notEqual(run('macOS', 'ARM64', {MUTATE: '1'}).status, 0);
  assert.equal(existsSync(f.marker), false, 'changed executable must not run');
});

test('identity accepts the rlib test executable emitted for the desktop library', t => {
  const f = fixture(t);
  const rlib = {...artifact(f.executable), target: {name: 'pandacode_lib', kind: ['rlib'], crate_types: ['rlib']}};
  const recorded = f.record([rlib]);
  assert.equal(recorded.status, 0, recorded.stderr);
  assert.equal(node('verify', f.receipt, f.executable).status, 0);
});

test('identity rejects unrelated rlib targets and mixed lib/rlib ambiguity', t => {
  const f = fixture(t);
  const rlib = {...artifact(f.executable), target: {name: 'pandacode_lib', kind: ['rlib'], crate_types: ['rlib']}};
  for (const rows of [
    [{...rlib, target: {...rlib.target, name: 'other_lib'}}],
    [{...rlib, target: {...rlib.target, kind: ['bin']}}],
    [{...rlib, profile: {test: false}}],
    [{...rlib, executable: null}],
  ]) {
    const result = f.record(rows);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /expected exactly one library test executable.*found 0/);
    assert.equal(existsSync(f.receipt), false);
  }
  const ambiguous = f.record([artifact(f.executable), rlib]);
  assert.notEqual(ambiguous.status, 0);
  assert.match(ambiguous.stderr, /expected exactly one library test executable.*found 2/);
  assert.equal(existsSync(f.receipt), false);
});
