import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
const native = read('src-tauri/src/superagent.rs');
const effects = read('src-tauri/src/superagent/effects.rs');
const auto = read('src-tauri/src/superagent/auto.rs');
const lib = read('src-tauri/src/lib.rs');

test('native issue-comment action is reachable only with the guarded exact consent path', () => {
  const name = 'superagent_issue_comment';
  const main = lib.split('tauri::generate_handler![')[1]?.split('tauri::generate_handler![')[0];
  assert.ok(read('src/superagent-ui.ts').includes("'" + name + "'"));
  assert.equal(main.split('superagent::' + name + ',').length-1,1);
  assert.equal(lib.split('superagent::' + name + ',').length-1,1);
  const web = read('src-tauri/src/web_server.rs');
  assert.match(web.slice(web.indexOf('fn web_blocked_command'),web.indexOf('const WEB_ALLOWED_COMMANDS')), /"superagent_"/);
  assert.ok(!web.slice(web.indexOf('const WEB_ALLOWED_COMMANDS'),web.indexOf('fn web_allowed_command')).includes(name));
  const command = native.slice(native.indexOf('pub async fn ' + name + '('),native.indexOf('fn stop_desktop_with_lock_observer'));
  assert.match(command,/require_main_window\(&window\)\?/);
  assert.ok(command.indexOf('open_epoch()') < command.indexOf('confirm_issue_comment('));
  assert.ok(command.indexOf('confirm_issue_comment(') < command.indexOf('authorize_guarded('));
  assert.ok(command.indexOf('authorize_guarded(') < command.indexOf('post_issue_comment('));
});

test('new external effects recheck Auto authority, without blocking existing receipt readback', () => {
  const worker = effects.slice(effects.indexOf('fn effect_worker_session_current_for_ticket('),effects.indexOf('/// Read-only first stage'));
  assert.match(worker,/auto::ticket_authorized\(store,\s*ticket_id\)\?/);
  const grant = effects.slice(effects.indexOf('fn authorize_guarded_with_lock_observer('),effects.indexOf('pub(crate) fn reserve('));
  assert.ok(grant.indexOf('lock_dispatch_before_wait(') < grant.indexOf('auto::ticket_authorized('));
  assert.ok(grant.indexOf('auto::ticket_authorized(') < grant.indexOf('INSERT INTO sa_effect_grants'));
  const reserve = effects.slice(effects.indexOf('pub(crate) fn reserve('),effects.indexOf('fn validate_pending_dispatch('));
  assert.match(reserve, /"uncertain" => Reservation::RequiresReconciliation/);
  assert.match(reserve, /None => \{\s*if !effect_worker_session_current\(/);
  const dispatch = effects.slice(effects.indexOf('fn post_issue_comment_guarded_with('),effects.indexOf('type EffectReceiptEvidence'));
  assert.ok(dispatch.indexOf('lock_dispatch_before_wait(') < dispatch.indexOf('validate_pending_dispatch('));
  assert.ok(dispatch.indexOf('validate_pending_dispatch(') < dispatch.indexOf('attempted = true'));
  assert.match(dispatch,/Reservation::RequiresReconciliation[\s\S]*?reconcile_unresolved/);
});

test('source revocation takes the shared effect fence before Store and reuses it for Stop', () => {
  const revoke = auto.slice(auto.indexOf('pub async fn superagent_auto_revoke('),auto.indexOf('#[cfg(test)]',auto.indexOf('pub async fn superagent_auto_revoke(')));
  assert.ok(revoke.indexOf('lock_shared_dispatch(&state.store)') >= 0);
  assert.ok(revoke.indexOf('lock_shared_dispatch(&state.store)') < revoke.indexOf('state.store.lock()'));
  assert.match(revoke,/super::stop_locked\(&store,&id,None,&fence\)/);
  assert.doesNotMatch(revoke,/super::stop\(/);
});
