import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const workflow = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
const job = workflow.match(/^  pandaos-e2e:\n([\s\S]*?)(?=^  [a-z][\w-]*:|$\n?$(?![\s\S]))/m)?.[1];

function assertIndependentJobs(workflow, assert) {
  const drift = workflow.match(/^  pandaos-relay-drift:\n([\s\S]*?)(?=^  [a-z][\w-]*:|(?![\s\S]))/m)?.[1];
  const browserJob = workflow.match(/^  pandaos-e2e:\n([\s\S]*?)(?=^  [a-z][\w-]*:|(?![\s\S]))/m)?.[1];
  assert.ok(drift && browserJob, 'separate relay integrity and browser jobs exist');
  for (const block of [drift, browserJob]) {
    assert.doesNotMatch(block, /^    (?:needs|if):/m, 'jobs must run independently');
    assert.doesNotMatch(block, /^\s*continue-on-error:/m, 'validation failures must remain fatal');
    const build = block.match(/^      - name: Build the PandaOS relay bundle\n([\s\S]*?)(?=^      (?:#|- )|(?![\s\S]))/m)?.[1];
    assert.ok(build, 'each job builds the real relay bundle');
    assert.doesNotMatch(build, /^        if:/m);
    assert.match(build, /^\s+npm run build:selfhost$/m);
  }
  const guard = drift.match(/^      - name: PandaOS relay drift guard[^\n]*\n([\s\S]*?)(?=^      (?:#|- )|(?![\s\S]))/m)?.[1];
  const browser = browserJob.match(/^      - name: PandaOS specs[^\n]*\n([\s\S]*?)(?=^      (?:#|- )|(?![\s\S]))/m)?.[1];
  assert.ok(guard && browser, 'both validation steps exist');
  assert.match(guard, /^        id: pandaos_relay_drift$/m);
  assert.doesNotMatch(guard, /^        if:/m);
  assert.match(guard, /^          PANDACODE_REQUIRE_BUNDLE: '1'$/m);
  assert.ok(guard.includes('PANDACODE_CHECKOUT: ${{ github.workspace }}'));
  assert.ok(guard.includes('node --test tests/panda-relay/drift.test.mjs'));
  assert.doesNotMatch(browser, /^        if:/m, 'browser specs run after a successful local build without relying on the drift job');
  assert.match(browser, /npx playwright test/);
  assert.ok(drift.indexOf('Build the PandaOS relay bundle') < drift.indexOf('- name: PandaOS relay drift guard'));
  assert.ok(browserJob.indexOf('Build the PandaOS relay bundle') < browserJob.indexOf('- name: PandaOS specs'));
  assert.doesNotMatch(browserJob, /^      - name: PandaOS relay drift guard/m);
}

test('PandaOS browser tests and strict relay integrity run independently without forgiving failures', () => {
  assertIndependentJobs(workflow, assert);
});

test('the browser matrix selects Extended regression suites alongside every PandaOS spec', () => {
  assert.ok(job, 'PandaOS E2E job exists');
  assert.match(job, /^        browser: \[chromium, webkit\]$/m);
  const command = job.match(/^        run: PW_WORKERS=1 npx playwright test[^\n]*$/m)?.[0];
  assert.ok(command, 'browser test command exists');
  for (const spec of ['pandaos-settings', 'pandaos-wizard', 'pandaos-a11y', 'pandaos-connect-relay', 'pandaos-host-key', 'pandaos-relay-approval', 'pandaos-server-setup', 'agent-updates', 'message-queue', 'btw']) {
    assert.ok(command.split(/\s+/).includes(`tests/${spec}.spec.ts`), `${spec} must execute in CI`);
  }
});

test('WebKit selects the full BTW suite requested by the browser matrix', () => {
  const config = readFileSync(new URL('../playwright.webkit.config.ts', import.meta.url), 'utf8');
  const files = config.match(/^  testMatch: \[(.*)\],$/m)?.[1];
  const grep = config.match(/^  grep: \/(.*)\/,$/m)?.[1];
  assert.ok(files && grep, 'WebKit selection filters exist');
  assert.ok(files.includes("'**/btw.spec.ts'"), 'BTW file must be discovered by WebKit');
  // Playwright grep receives the file name as part of the full test title.
  assert.ok(new RegExp(grep).test('webkit btw.spec.ts __selection_probe__'),
    'all BTW titles must survive the WebKit grep filter');
  assert.ok(!new RegExp(grep).test('webkit unrelated.spec.ts __selection_probe__'),
    'unrelated titles must remain filtered');
});
