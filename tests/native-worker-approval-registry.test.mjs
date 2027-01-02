import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
test('gateway keeps a live Worker approval in its native request UI, not bot-wide rules', () => {
  const source = read('src-tauri/src/bots/gateway.rs');
  const gate = source.slice(source.indexOf('pub(crate) fn native_approval_gate('), source.indexOf('pub(crate) async fn approval_requested('));
  assert.match(gate, /has_task_assignment_history\(store, session_id\)\?/);
  assert.match(gate, /native_worker_chat_context\(store, session_id\)\?/);
  assert.match(gate, /internal_approval_requires_denial/);
  assert.match(gate, /NativeApprovalGate::Deny/);
  const route = source.slice(source.indexOf('pub(crate) async fn approval_requested('), source.indexOf('fn rule_decision('));
  assert.match(route, /Ok\(NativeApprovalGate::Pending\) => return/);
  assert.ok(route.indexOf('native_approval_gate(') < route.indexOf('route_approval('));
  assert.ok(route.indexOf('NativeApprovalGate::Deny') < route.indexOf('route_approval('));
});
test('native positive approval must recheck current Worker admission and desktop epoch before provider dispatch', () => {
  const source = read('src-tauri/src/lib.rs');
  const route = source.slice(source.indexOf('    fn respond_approval('), source.indexOf('    fn send('));
  assert.match(route, /if approved/);
  assert.match(route, /native_approval_gate\(&store, session_id\)/);
  assert.match(route, /let gate = gate\?/);
  assert.match(route, /NativeApprovalGate::Pending/);
  assert.match(route, /run\.assignment && local_native/);
  assert.match(route, /with_open_epoch\(\|epoch\|/);
  assert.match(route, /epoch != Some\(run\.epoch\)/);
  assert.ok(route.indexOf('native_approval_gate') < route.indexOf('self.send(input)'));
  assert.ok(route.indexOf('if !update_status { return Ok(()); }') < route.indexOf('store.status('));
});

test('nonlocal bot, browser and remote peer approval paths never borrow the native webview', () => {
  const lib = read('src-tauri/src/lib.rs');
  const gateway = read('src-tauri/src/bots/gateway.rs');
  const remote = read('src-tauri/src/remote/host.rs');
  const web = read('src-tauri/src/web_server.rs');
  assert.match(gateway, /crate::respond_nonlocal_approval\(/);
  assert.match(remote, /crate::respond_nonlocal_approval\(/);
  assert.match(web, /if command ===? "respond_approval" \{[\s\S]*?crate::respond_nonlocal_approval\(/);
  const nonlocal = lib.slice(lib.indexOf('pub(crate) async fn respond_nonlocal_approval('), lib.indexOf('async fn approval_reply('));
  assert.match(nonlocal, /approval_reply\(app, state, session_id, request_id, approved, true, false\)/);
  assert.match(web, /"superagent_"/);
  assert.match(lib, /approval_reply\(app, state, session_id, request_id, approved, unattended\(attended\), window.label\(\) == "main" && attended == Some\(true\)\)/);
});
