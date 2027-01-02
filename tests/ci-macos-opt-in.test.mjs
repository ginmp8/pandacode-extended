import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');

function job(name) {
  const body = ci.split(`\n  ${name}:\n`)[1];
  assert.ok(body, `Missing workflow job: ${name}`);
  return body.split(/\n  [\w-]+:\s*(?:\n|$)/)[0];
}

test('manual dispatch opts in to macOS jobs and Darwin matrix rows', () => {
  assert.match(ci, /^  workflow_dispatch:\n    inputs:\n      macos:\n        description: .+\n        type: boolean\n        default: false$/m);
  for (const name of ['router', 'computer']) {
    const body = job(name);
    assert.match(body, /^    if: github\.event_name == 'workflow_dispatch' && inputs\.macos == true$/m);
    assert.match(body, /^    runs-on: macos-latest$/m);
  }
  const platforms = job('rust-platforms');
  assert.match(platforms, /^    needs: rust-platforms-matrix$/m);
  assert.match(platforms, /^      matrix: \$\{\{ fromJSON\(needs\.rust-platforms-matrix\.outputs\.include\) \}\}$/m);
});

test('routine runs keep Windows and Linux rows and omit both Darwin rows', () => {
  const producer = job('rust-platforms-matrix');
  assert.match(producer, /MACOS_OPT_IN: \$\{\{ github\.event_name == 'workflow_dispatch' && inputs\.macos == true \}\}/);
  assert.doesNotMatch(producer, /runs-on: macos/);
  const step = producer.split('\n      - id: matrix\n')[1]?.split(/\n      - /)[0];
  assert.ok(step, 'matrix step exists');
  const script = step.match(/\n        run: \|\n([\s\S]*)$/)?.[1];
  assert.ok(script, 'matrix step has a run script');
  const run = optIn => {
    const dir = mkdtempSync(join(tmpdir(), 'ci-macos-opt-in-'));
    try {
      const output = join(dir, 'output');
      const result = spawnSync('bash', ['-euo', 'pipefail', '-c', script.replace(/^ {10}/gm, '')], {
        env: { ...process.env, GITHUB_OUTPUT: output, MACOS_OPT_IN: optIn }, encoding: 'utf8',
      });
      assert.equal(result.status, 0, result.stderr);
      const line = readFileSync(output, 'utf8').match(/^include=(.*)$/m)?.[1];
      assert.ok(line, 'matrix output is written');
      return JSON.parse(line).include;
    } finally { rmSync(dir, { recursive: true, force: true }); }
  };
  const routine = run('false');
  assert.deepEqual(routine.map(row => row.target), ['windows-x86_64', 'windows-aarch64', 'linux-aarch64']);
  const optInRows = run('true');
  assert.deepEqual(optInRows.map(row => row.target), ['darwin-aarch64', 'darwin-x86_64', 'windows-x86_64', 'windows-aarch64', 'linux-aarch64']);
  assert.equal(optInRows[0].transcribe_cmake, '');
  assert.equal(optInRows[1].transcribe_cmake, '-DTRANSCRIBE_X86_CONSERVATIVE=ON -DGGML_SSE42=ON -DGGML_AVX=ON -DGGML_F16C=ON');
});
