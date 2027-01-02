import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
const read = f => readFileSync(new URL('../' + f, import.meta.url), 'utf8');
const lib = read('src-tauri/src/lib.rs');
const superagent = read('src-tauri/src/superagent.rs');
const scheduler = read('src-tauri/src/superagent/scheduler.rs');

test('the official native scope and plan commands are registered only on the guarded main surface', () => {
  for (const [module,name] of [
    ['scheduler::','superagent_plan_demand'],['scheduler::','superagent_authorize_work_item_write'],
    ['scheduler::','superagent_authorize_demand_work_item_writes'],['','superagent_dispatch_worker_with_write_grant'],
    ['','superagent_revoke_worker_write_grant'],
  ]) {
    assert.equal(lib.split('superagent::'+module+name+',').length-1,1,name);
    const source = module ? scheduler : superagent;
    assert.match(source,new RegExp('pub async fn '+name+'\\([\\s\\S]*?\\{\\s*(?:super::)?require_main_window\\(&window\\)\\?;'));
    const web = read('src-tauri/src/web_server.rs');
    assert.ok(!web.slice(web.indexOf('const WEB_ALLOWED_COMMANDS'),web.indexOf('fn web_allowed_command')).includes(name));
  }
});

test('manual and automatic plan writes bind the original native desktop and never wait on the dispatch fence while holding Store', () => {
  const command = scheduler.slice(scheduler.indexOf('pub async fn superagent_plan_demand('),scheduler.indexOf('pub async fn superagent_demand_plan('));
  assert.ok(command.indexOf('open_epoch()')>=0);
  assert.ok(command.indexOf('lock_shared_dispatch(')<command.indexOf('state.store.lock()'));
  assert.match(command,/AdmissionCommit::Desktop\(epoch\)/);
  const write = scheduler.slice(scheduler.indexOf('fn create_plan('),scheduler.indexOf('pub async fn superagent_plan_demand('));
  assert.match(write,/boundary.finish\(tx\)/);
  const loop = scheduler.slice(scheduler.indexOf('pub(crate) fn start_native('),scheduler.indexOf('/// Trusted one-shot'));
  assert.match(loop,/open_epoch\(\)/);
  assert.ok(loop.indexOf('lock_shared_dispatch(')<loop.indexOf('state.store.lock()'));
});

test('WorkItem scope consent is checked after the dialog against the original epoch and commits atomically', () => {
  const one = scheduler.slice(scheduler.indexOf('pub async fn superagent_authorize_work_item_write('),scheduler.indexOf('pub async fn superagent_authorize_demand_work_item_writes('));
  const batch = scheduler.slice(scheduler.indexOf('pub async fn superagent_authorize_demand_work_item_writes('),scheduler.indexOf('struct CoordinatorProposal'));
  for (const command of [one,batch]) {
    assert.ok(command.indexOf('open_epoch()')>=0);
    assert.ok(command.indexOf('receive.await')<command.indexOf('lock_shared_dispatch('));
    assert.match(command,/AdmissionCommit::Desktop\(epoch\)/);
  }
  const scope = scheduler.slice(scheduler.indexOf('fn commit_work_item_write_scopes('),scheduler.indexOf('fn preflight_work_item_write('));
  assert.match(scope,/boundary.finish\(tx\)/);
});

test('explicit legacy file consent cannot silently turn into native Full Access or approval mode', () => {
  const preflight = scheduler.slice(scheduler.indexOf('fn preflight_work_item_write('),scheduler.indexOf('pub async fn superagent_authorize_work_item_write('));
  assert.match(preflight,/require_legacy_file_scope/);
  const coordinated = superagent.slice(superagent.indexOf('fn prepare_coordinated_worker_inner('),superagent.indexOf('pub async fn superagent_submit_coordinated('));
  assert.match(coordinated,/allowed_paths.is_some\(\)[\s\S]*?require_legacy_file_scope/);
  const admit = superagent.slice(superagent.indexOf('fn admit_role_with_grant_inner('),superagent.indexOf('fn assignment_thread_current('));
  assert.match(admit,/authorized_paths.is_some\(\)[\s\S]*?require_legacy_file_scope/);
  const rootConsent = scheduler.slice(scheduler.indexOf('fn stage_initial_demand_write_scope('),scheduler.indexOf('fn inherit_initial_demand_paths('));
  assert.match(rootConsent,/require_legacy_file_scope/);
});
