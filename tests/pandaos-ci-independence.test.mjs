import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const workflow = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
const job = workflow.match(/^  pandaos-e2e:\n([\s\S]*?)(?=^  [a-z][\w-]*:|$\n?$(?![\s\S]))/m)?.[1];

test('PandaOS browser tests still run after a failed drift guard without forgiving the failure', () => {
  assert.ok(job, 'PandaOS E2E job exists');
  const guard = job.match(/^      - name: PandaOS relay drift guard[^\n]*\n([\s\S]*?)(?=^      (?:#|- name:)|(?![\s\S]))/m)?.[1];
  const browser = job.match(/^      - name: PandaOS specs[^\n]*\n([\s\S]*?)(?=^      (?:#|- name:)|(?![\s\S]))/m)?.[1];
  assert.ok(guard && browser, 'both validation steps exist');
  assert.match(guard, /^        id: pandaos_relay_drift$/m);
  assert.doesNotMatch(job, /^\s*continue-on-error:/m);
  assert.doesNotMatch(guard, /^        if:/m);
  assert.ok(guard.includes('node --test tests/panda-relay/drift.test.mjs'));
  assert.ok(browser.includes("if: ${{ !cancelled() && (success() || steps.pandaos_relay_drift.outcome == 'failure') }}"));
  assert.match(browser, /npx playwright test/);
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

test('both browsers discover all PandaOS and Connect suites requested by CI', () => {
  const paths = ['playwright.config.ts', 'playwright.webkit.config.ts'];
  const specs = ['pandaos-settings', 'pandaos-wizard', 'pandaos-a11y', 'pandaos-connect-relay',
    'pandaos-host-key', 'pandaos-relay-approval', 'pandaos-server-setup', 'unreadable-fields', 'remote'];
  for (const path of paths) {
    const config = readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
    const files = config.match(/^  testMatch: \[(.*)\],$/m)?.[1];
    assert.ok(files, `${path} discovers tests`);
    const grep = config.match(/^  grep: \/(.*)\/,$/m)?.[1];
    for (const spec of specs) {
      assert.ok(files.includes(`'**/${spec}.spec.ts'`), `${path} discovers ${spec}`);
      if (grep) assert.ok(new RegExp(grep).test(`webkit ${spec}.spec.ts __selection_probe__`),
        `${path} does not silently exclude ${spec}`);
    }
  }
});
