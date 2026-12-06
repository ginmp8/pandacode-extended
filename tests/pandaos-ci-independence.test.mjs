import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const workflow = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
const job = workflow.match(/^  pandaos-e2e:\n([\s\S]*?)(?=^  [a-z][\w-]*:|$\n?$(?![\s\S]))/m)?.[1];

test('PandaOS drift and browser validation are independent and mandatory', () => {
  assert.ok(job, 'PandaOS E2E job exists');
  const drift = workflow.match(/^  pandaos-relay-drift:\n([\s\S]*?)(?=^  [a-z][\w-]*:|$\n?$(?![\s\S]))/m)?.[1];
  assert.ok(drift, 'independent PandaOS relay drift job exists');
  assert.doesNotMatch(drift, /^\s*(?:continue-on-error|if|needs):/m);
  assert.doesNotMatch(job, /^\s*(?:continue-on-error|needs):/m);
  assert.ok(drift.includes('npm run build:selfhost'));
  assert.ok(drift.includes('node --test tests/panda-relay/drift.test.mjs'));
  assert.doesNotMatch(job, /pandaos_relay_drift|drift\.test\.mjs/);
  assert.ok(job.includes('npm run build:selfhost'), 'approval specs use the real bundle');
  assert.match(job, /^      fail-fast: false$/m);
  assert.match(job, /^        shard: \[1, 2, 3, 4\]$/m);
  assert.ok(job.includes('--shard=${{ matrix.shard }}/4'));
  assert.ok(job.includes('--trace=off --retries=1'));
});

test('Customize Skills, desktop settings and workspace tests run in independent lanes', () => {
  const custom = workflow.match(/^  customize-skills-browser:\n([\s\S]*?)(?=^  [a-z][\w-]*:|$\n?$(?![\s\S]))/m)?.[1];
  assert.ok(custom);
  assert.match(custom, /^        suite: \[skills, desktop, workspace\]$/m);
  assert.match(custom, /^      fail-fast: false$/m);
  assert.doesNotMatch(custom, /^\s*continue-on-error:/m);
  for (const [suite, specs] of Object.entries({
    skills: ['customize-skills', 'skills-library'],
    desktop: ['notifications', 'file-editor', 'update-pill', 'settings'],
    workspace: ['file-explorer'],
  })) {
    const step = custom.split('      - name: ').find(block => block.includes("matrix.suite == '" + suite + "'") && block.includes('npx playwright test'));
    assert.ok(step, suite + ' runs independently');
    for (const spec of specs) assert.ok(step.includes('tests/' + spec + '.spec.ts'), spec + ' remains covered');
  }
  assert.ok(custom.includes("if: ${{ always() && matrix.suite == 'skills' }}"));
  assert.ok(custom.includes("tests/settings.spec.ts --grep 'settings organization' --workers=1"));
});

test('the browser matrix selects Extended regression suites alongside every PandaOS spec', () => {
  assert.ok(job, 'PandaOS E2E job exists');
  assert.match(job, /^        browser: \[chromium, webkit\]$/m);
  const command = job.match(/^        run: PW_WORKERS=1 npx playwright test[^\n]*$/m)?.[0];
  assert.ok(command, 'browser test command exists');
  for (const spec of ['pandaos-settings', 'pandaos-wizard', 'pandaos-a11y', 'pandaos-connect-relay', 'pandaos-host-key', 'pandaos-relay-approval', 'pandaos-server-setup', 'agent-updates', 'message-queue', 'btw', 'unreadable-fields']) {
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
