import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, linkSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, truncateSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { CAPTURE_HEALTH_NAME, MAX_BYTES, validateCaptureHealth } from './helpers/capture-health.ts';

const script = new URL('../scripts/collect-channel-capture-health.mjs', import.meta.url);
const valid = {
  version: 1, phase: 'ready', reason: 'none', verdict: 'healthy',
  fonts: { requested: 0, loaded: 0, pending: 0, failed: 0, unknown: 0, noMatchingFace: 0 },
  stylesheets: { ok: 0, httpError: 0, requestFailed: 0, pending: 0, loaded: 0, unknown: 0 },
  images: { loaded: 0, broken: 0, pending: 0, unknown: 0 },
};
const compact = JSON.stringify(valid);

function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), 'channel-health-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const root = join(cwd, 'test-results');
  const stage = join(cwd, 'channel-capture-health');
  const output = join(cwd, 'output');
  function put(dir, data = compact, name = CAPTURE_HEALTH_NAME) {
    const path = join(root, dir);
    mkdirSync(path, { recursive: true });
    writeFileSync(join(path, name), data);
    return path;
  }
  function run(status, expected = '') {
    writeFileSync(output, '');
    const result = spawnSync(process.execPath, [fileURLToPath(script)], {
      cwd, encoding: 'utf8', env: { ...process.env, RUNNER_TEMP: cwd, GITHUB_OUTPUT: output },
    });
    assert.equal(result.status, status);
    assert.equal(result.stdout + result.stderr, '');
    assert.equal(readFileSync(output, 'utf8'), expected);
  }
  return { cwd, root, stage, put, run };
}

test('CLI stages only reserialized channel summaries with or without traces', t => {
  const { stage, put, run } = fixture(t);
  put('bots-channels-private', JSON.stringify(valid, null, 2));
  const dir = put('bots-channels-other', compact.padEnd(MAX_BYTES));
  put('bots-channels-other', '', 'trace.zip');
  truncateSync(join(dir, 'trace.zip'), 64 * 1024 * 1024);
  put('bots-channels-other', 'private', 'error-context.md');
  put('bots-channels-other', 'private', 'screenshot.png');
  run(0, 'has_summaries=true\n');
  assert.deepEqual(readdirSync(stage).sort(), ['summary-1.json', 'summary-2.json']);
  for (const name of readdirSync(stage)) {
    const data = readFileSync(join(stage, name), 'utf8');
    assert.ok(validateCaptureHealth(JSON.parse(data)));
    assert.equal(data, compact);
  }
  run(1);
  assert.equal(readFileSync(join(stage, 'summary-1.json'), 'utf8'), compact);
});

test('empty, invalid and unrelated results never signal an upload', t => {
  const { put, stage, run } = fixture(t);
  run(0);
  put('bots-channels-bad', '{private');
  put('bots-channels-extra', JSON.stringify({ ...valid, url: 'private' }));
  put('bots-channels-large', compact.padEnd(MAX_BYTES + 1));
  // A lossy UTF-8 decoder would normalize the bad byte and JSON.parse would
  // discard the first duplicate version property, producing a valid shape.
  put('bots-channels-invalid-utf8', Buffer.concat([
    Buffer.from(compact.slice(0, -1) + ',"version":"'), Buffer.from([0xff]), Buffer.from('","version":1}'),
  ]));
  put('bots-channels-wrong', compact, 'other-capture-health.json');
  put('bots-channels-nested/attachments');
  put('other/bots-channels-nested');
  put('bots-channels');
  put('other-bots-channels-test');
  put('../playwright-report/port-1420/bots-channels-test');
  put('.');
  run(0);
  assert.ok(!existsSync(stage));
});

test('rejects symlinks at root, directory and file, and hardlinked summaries', { skip: process.platform === 'win32' }, t => {
  const { cwd, root, stage, run } = fixture(t);
  const outside = join(cwd, 'outside');
  const dir = join(outside, 'bots-channels-secret');
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, CAPTURE_HEALTH_NAME), compact);
  symlinkSync(outside, root);
  run(0);
  rmSync(root);
  mkdirSync(join(root, 'bots-channels-file'), { recursive: true });
  symlinkSync(dir, join(root, 'bots-channels-dir'));
  symlinkSync(join(dir, CAPTURE_HEALTH_NAME), join(root, 'bots-channels-file', CAPTURE_HEALTH_NAME));
  mkdirSync(join(root, 'bots-channels-hardlink'));
  linkSync(join(dir, CAPTURE_HEALTH_NAME), join(root, 'bots-channels-hardlink', CAPTURE_HEALTH_NAME));
  run(0);
  assert.ok(!existsSync(stage));
  symlinkSync(outside, stage);
  run(1);
  assert.deepEqual(readdirSync(outside), ['bots-channels-secret']);
});

test('budget counts serialized bytes, skips nonfits and cannot exceed 32 MiB', async t => {
  const { collect, MAX_TOTAL_BYTES } = await import(script);
  const { root, stage, put } = fixture(t);
  assert.equal(MAX_TOTAL_BYTES, 32 * 1024 * 1024);
  put('bots-channels-0');
  put('bots-channels-a', JSON.stringify({ ...valid, images: { ...valid.images, loaded: 500 } }));
  put('bots-channels-b', compact.padEnd(MAX_BYTES));
  put('bots-channels-c');
  for (const budget of [-1, 1.5, NaN, Infinity, '100', MAX_TOTAL_BYTES + 1]) {
    assert.throws(() => collect(root, stage, budget), RangeError);
    assert.ok(!existsSync(stage));
  }
  assert.equal(collect(root, stage, 2 * Buffer.byteLength(compact)), 2);
  assert.deepEqual(readdirSync(stage).sort(), ['summary-1.json', 'summary-2.json']);
  for (const name of readdirSync(stage)) {
    assert.equal(readFileSync(join(stage, name), 'utf8'), compact);
  }
});

test('bot browser gate stays blocking and only its failure can stage and upload summaries', () => {
  const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const job = ci.split('\n  bot-workflow-browser:\n')[1].split(/\n  [\w-]+:/)[0];
  assert.match(job, /^    timeout-minutes: 20$/m);
  assert.match(job, /^          node-version: '22'$/m);
  assert.equal(job.match(/continue-on-error:/g)?.length, 2);
  assert.equal(ci.match(/collect-channel-capture-health\.mjs/g)?.length, 1);
  const steps = job.split(/(?=^      - )/m);
  const first = steps.findIndex(step => step.includes('npx playwright test'));
  assert.equal(steps.slice(first, first + 3).join(''), `      - name: Exercise Extended bot manifest, collaboration and history UI
        id: bot_ui
        run: |
          PANDACODE_TEST_CHROME="$(node -e 'process.stdout.write(require("@playwright/test").chromium.executablePath())')" \\
            npx playwright test tests/bot-manifests.spec.ts tests/bot-collaboration.spec.ts tests/bots.spec.ts tests/bots-channels.spec.ts \\
            --grep "bot manifests|bot collaboration|bot actions menu aligns|switches directly from a shared channel to a bot conversation|resized bot settings textareas" --workers=1
      - name: Collect channel capture health
        id: channel_health
        if: failure() && !cancelled() && steps.bot_ui.outcome == 'failure'
        continue-on-error: true
        run: node scripts/collect-channel-capture-health.mjs
      - name: Upload channel capture health
        if: failure() && !cancelled() && steps.bot_ui.outcome == 'failure' && steps.channel_health.outcome == 'success' && steps.channel_health.outputs.has_summaries == 'true'
        continue-on-error: true
        uses: actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02 # v4.6.2
        with:
          name: channel-capture-health
          path: \${{ runner.temp }}/channel-capture-health
          if-no-files-found: ignore
          retention-days: 3
`);
  assert.match(steps[first + 3], /Preserve GitHub Actions PR-head evidence/);
});
