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
