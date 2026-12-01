import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const workflow = readFileSync(new URL('../../.github/workflows/release.yml', import.meta.url), 'utf8');

function jobCondition(job) {
  const lines = workflow.split(/\r?\n/);
  const start = lines.indexOf(`  ${job}:`);
  assert.notEqual(start, -1, `Missing release workflow job: ${job}`);
  const endOffset = lines.slice(start + 1).findIndex(line => /^  [a-zA-Z][\w-]*:$/.test(line));
  const end = endOffset === -1 ? lines.length : start + 1 + endOffset;
  const condition = lines.slice(start + 1, end).find(line => /^    if: /.test(line));
  assert.ok(condition, `Missing publication guard on ${job}`);
  return condition.trim();
}

test('publishing requires an explicit manual workflow dispatch', () => {
  assert.equal(jobCondition('publish'), "if: github.event_name == 'workflow_dispatch' && inputs.publish == true && needs.prepare.outputs.reconciliation_candidate != 'true'");
  assert.doesNotMatch(workflow, /^  npm:\s*$/m, 'Extended release workflow must not contain an npm publish job');
  assert.doesNotMatch(workflow, /\bnpm publish\b/, 'Extended release workflow must not publish packages to npm');
});


test('Extended and upstream release tag identities are resolved separately', () => {
  assert.match(workflow, /node scripts\/release\/resolve-release-identity\.mjs/);
  assert.match(workflow, /RELEASE_TAG: \$\{\{ needs\.prepare\.outputs\.release_tag \}\}/);
  assert.match(workflow, /RELEASE_NOTES: \$\{\{ needs\.prepare\.outputs\.release_notes \}\}/);
  assert.match(workflow, /gh release create "\$RELEASE_TAG"/);
  assert.match(workflow, /updater-manifest\.mjs assets "\$VERSION" "\$RELEASE_NOTES" "\$RELEASE_TAG"/);
});


test('manual publishing requires main push CI for the exact commit', () => {
  const prepare = workflow.split('  prepare:')[1].split('\n  build:')[0];
  assert.match(prepare, /actions: read/);
  assert.match(prepare, /Require a green CI run for this commit/);
  assert.match(prepare, /if: github\.event_name == 'workflow_dispatch' && inputs\.publish == true/);
  assert.match(prepare, /gh run list .*--workflow ci\.yml --commit "\$GITHUB_SHA"/);
  assert.match(prepare, /--event push --branch main\b/);
  assert.match(prepare, /status=\$\(jq -r/);
  assert.match(prepare, /conclusion=\$\(jq -r/);
  assert.match(prepare, /url=\$\(jq -r/);
  assert.match(prepare, /case "\$conclusion" in/);
  assert.match(prepare, /cancelled\)/);
  assert.match(prepare, /Re-run CI for this commit/);
  assert.match(prepare, /No CI run from a push to main/);
});

test('failed or malformed CI lookup aborts manual publication with a diagnostic', () => {
  const prepare = workflow.split('  prepare:')[1].split('\n  build:')[0];
  assert.match(prepare, /if \[ -z "\$runs" \] \|\| ! jq -e 'type == "array"'/);
  assert.match(prepare, /CI lookup for \$GITHUB_SHA failed: gh did not return a list of runs/);
  assert.match(prepare, /jq -e '\.\[0\] \| type == "object"'/, 'a non-object first run must abort');
  assert.match(prepare, /run_id=\$\(jq -r/);
  assert.match(prepare, /gh run rerun \$run_id'/, 'cancelled CI includes a precise rerun command');
  assert.match(prepare, /gh run rerun \$run_id --failed/, 'failed CI includes a precise failed-jobs command');
});

test('nonzero CI lookup exit status blocks manual publication', () => {
  const prepare = workflow.split('  prepare:')[1].split('\n  build:')[0];
  assert.match(prepare, /if ! runs=\$\(gh run list/);
  assert.match(prepare, /echo "\$lookup_failed"/);
  assert.match(prepare, /exit 1/);
});

test('active push and manual CI are preserved while only superseded PR CI may be cancelled', () => {
  const ci = readFileSync(new URL('../../.github/workflows/ci.yml', import.meta.url), 'utf8');
  assert.match(ci, /^  push:\s*$/m, 'push CI must remain enabled');
  assert.match(ci, /^  cancel-in-progress: \$\{\{ github\.event_name == 'pull_request' \}\}$/m, 'only PR CI may be cancelled; push and manual CI must remain active for exact-SHA release checks');
});


test('reconciliation builds are artifact-only and cannot use the production updater signing key', () => {
  assert.match(workflow, /RELEASE_PUBLISH_REQUESTED: \$\{\{ inputs\.publish \}\}/);
  assert.match(workflow, /TAURI_SIGNING_PRIVATE_KEY: \$\{\{ needs\.prepare\.outputs\.reconciliation_candidate != 'true' && secrets\.TAURI_SIGNING_PRIVATE_KEY \|\| '' \}\}/);
  assert.match(workflow, /TAURI_SIGNING_PRIVATE_KEY_PASSWORD: \$\{\{ needs\.prepare\.outputs\.reconciliation_candidate != 'true' && secrets\.TAURI_SIGNING_PRIVATE_KEY_PASSWORD \|\| '' \}\}/);
  assert.match(workflow, /BUILD-PROVENANCE\.md/);
  assert.match(workflow, /Reconciliation candidates must not contain production updater assets/);
  assert.match(workflow, /node scripts\/release\/verify-publish\.mjs "\$\{flags\[@\]\}" assets/);
});


test('reconciliation build artifacts retain the normal versioned distribution name', () => {
  assert.match(workflow, /name: pandacode-\$\{\{ needs\.prepare\.outputs\.version \}\}-\$\{\{ matrix\.target \}\}/);
  assert.doesNotMatch(workflow, /outputs\.artifact_label/);
});
