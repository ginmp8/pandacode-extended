import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const read = f => readFileSync(new URL('../' + f, import.meta.url), 'utf8');
const settings = read('src-tauri/src/local_mcp/task_settings.rs');
const service = read('src-tauri/src/local_mcp/service.rs');

test('core model selection discovers metadata without holding Store and rechecks the prepared settings before applying', () => {
  const start = service.indexOf('async fn task_settings(');
  const end = service.indexOf('async fn configure_team(', start);
  const path = service.slice(start,end);
  assert.match(path,/prepare_core_selection\(/);
  assert.ok(path.indexOf('prepare_core_selection(') < path.indexOf('list_models('));
  assert.ok(path.indexOf('list_models(') < path.indexOf('apply_core_selection('));
  const apply = settings.slice(settings.indexOf('fn configure_task('),settings.indexOf('fn unsupported_changes('));
  assert.match(apply,/prepare_core_selection\(/);
  assert.match(apply,/configuration_changed:/);
});
test('catalog-only harnesses follow native picker policy, and custom model evidence never implies launch', () => {
  const ui = read('src/model-catalog.ts');
  assert.match(ui,/provider === 'github-copilot' \|\| provider === 'devin'/);
  const check = settings.slice(settings.indexOf('fn validate_catalog_selection('),settings.indexOf('fn configure_task('));
  assert.match(check,/"github-copilot" \| "devin"/);
  assert.match(check,/reasoning_efforts/);
  assert.match(check,/"custom_unverified"/);
  assert.match(check,/"catalog_unavailable"/);
  assert.match(check,/"saved_configuration_only"/);
});
test('a core reasoning change cannot silently diverge from a saved Team coordinator', () => {
  const preflight = settings.slice(settings.indexOf('fn prepare_core_selection('),settings.indexOf('fn validate_catalog_selection('));
  assert.match(preflight,/reasoning_effort != current\.reasoning_effort/);
  assert.match(preflight,/has_team_snapshot\(db, task_id\)/);
});

test('task creation checks authorized receipts before strict discovery, then rechecks before atomic creation', () => {
  const path = service.slice(service.indexOf('async fn create_task('), service.indexOf('async fn submit_turn('));
  assert.match(service,/"create_task" => self\.create_task\(client, args\)\.await/);
  assert.match(path,/requires_advertised_model\(provider, model\)/);
  const discovery = path.indexOf('list_models(provider).await');
  assert.ok(discovery > 0);
  assert.ok(path.indexOf('receipts::authorize(') < path.indexOf('inspect_create_task('));
  assert.ok(path.indexOf('inspect_create_task(') < discovery);
  assert.ok(path.lastIndexOf('receipts::authorize(') > discovery);
  assert.ok(path.lastIndexOf('inspect_create_task(') > discovery);
  assert.ok(path.lastIndexOf('inspect_create_task(') < path.indexOf('catalog_check?'));
  assert.ok(path.indexOf('catalog_check?') < path.indexOf('let result = create_local_mcp_task('));
  const receipt = read('src-tauri/src/local_mcp/receipt_store.rs');
  const inspect = receipt.slice(receipt.indexOf('fn inspect_in('),receipt.indexOf('pub fn claim_in('));
  assert.match(inspect,/decide_receipt\(/);
  assert.doesNotMatch(inspect,/INSERT INTO|UPDATE |DELETE FROM/);
});
