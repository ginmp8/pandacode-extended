import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
const read = f => readFileSync(new URL('../' + f, import.meta.url), 'utf8');
const lib = read('src-tauri/src/lib.rs');
const providers = read('src-tauri/src/providers.rs');
const write = read('src-tauri/src/superagent/write_grants.rs');
const children = read('src-tauri/src/superagent/subagents.rs');

test('native read-only SuperAgent assignment selects only its app-owned scoped host, not Council', () => {
  const host = lib.slice(lib.indexOf('let (host, team_tools_missing, reviewer_host_error, native_host_kind)'),lib.indexOf('config.native_reviewer_host = native_host_kind'));
  assert.match(host,/if native_desktop\.is_some_and\(\|run\| run\.assignment\) && native_read_only/);
  assert.ok(host.indexOf('superagent::write_grants::host(') < host.indexOf('architect::native_reviewer_host('));
  assert.ok(host.includes('superagent::subagents::extend_host('));
  assert.match(host,/NativeReviewerHostKind::SuperAgentScoped/);
  assert.match(host,/NativeReviewerHostKind::ChildCoordinator/);
  assert.match(host,/NativeReviewerHostKind::Evidence/);
});

test('the provider verifies the exact bounded catalog and Codex-only authority at every native launch boundary', () => {
  const validation = providers.slice(providers.indexOf('fn enforce_superagent_host('),providers.indexOf('#[derive(Clone, Debug, Serialize)]',providers.indexOf('fn enforce_superagent_host(')));
  assert.match(validation,/NativeReviewerHostKind::SuperAgentScoped/);
  assert.match(validation,/config\.provider != "codex"/);
  assert.match(validation,/host_tools::is_superagent_write_only/);
  assert.match(validation,/desktop_provider_run\(\)/);
  assert.equal(providers.split('enforce_superagent_host(&config, host.as_ref())').length-1,3);
});

test('scoped host handlers retain original desktop epoch instead of borrowing a reopened desktop', () => {
  assert.match(write,/fn host\([\s\S]*?epoch:\s*crate::tray::OpenEpoch/);
  assert.match(write,/open_epoch\(\) == Some\(epoch\)/);
  assert.match(write,/fn apply_write\([\s\S]*?still_current:[\s\S]*?\|\| !still_current\(\)/);
  assert.match(children,/fn stage_spawn\([\s\S]*?epoch:\s*crate::tray::OpenEpoch/);
  assert.match(children,/commit_desktop_if_current\(\|\|\s*crate::tray::open_epoch\(\)==Some\(epoch\)/);
});

test('bounded child policy requires exact local consent, current Team and atomic native commit', () => {
  const command = children.slice(children.indexOf('pub async fn superagent_enable_subagents('),children.indexOf('#[cfg(test)]',children.indexOf('pub async fn superagent_enable_subagents(')));
  assert.equal(lib.split('superagent::subagents::superagent_enable_subagents,').length-1,1);
  assert.match(command,/require_main_window\(&window\)\?/);
  assert.ok(command.indexOf('open_epoch()') < command.indexOf('recv.await'));
  assert.ok(command.indexOf('recv.await') < command.indexOf('lock_shared_dispatch('));
  assert.equal(command.split('subagent_policy_preflight(').length-1,2);
  assert.ok(command.indexOf('recv.await') < command.indexOf('INSERT INTO sa_subagent_policies'));
  assert.match(command,/commit_desktop_if_current/);
});
