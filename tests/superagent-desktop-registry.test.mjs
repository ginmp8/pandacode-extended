import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const read = path => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
const lib = read('src-tauri/src/lib.rs');
const ui = read('src/superagent-ui.ts');
const web = read('src-tauri/src/web_server.rs');
const webAllowed = web.slice(web.indexOf('const WEB_ALLOWED_COMMANDS'), web.indexOf('fn web_allowed_command'));
const webBlocked = web.slice(web.indexOf('fn web_blocked_command'), web.indexOf('const WEB_ALLOWED_COMMANDS'));
assert.match(webBlocked, /[\"]superagent_[\"]/ , 'native orchestration names deny-listed by prefix');
const mainRegistry = lib.split('tauri::generate_handler![')[1]?.split('tauri::generate_handler![')[0];
assert.ok(mainRegistry?.includes('superagent::scheduler::superagent_start_demand,'), 'main desktop registry');

for (const [module, name] of [
  ['roster', 'superagent_roster_update'],
  ['strategy', 'superagent_strategy_update'],
  ['children', 'superagent_observed_child_tree'],
  ['delivery', 'superagent_delivery_inspect'],
  ['events', 'superagent_source_poll_authenticated'],
  ['events', 'superagent_source_observe_check_run'],
  ['events', 'superagent_source_link_issue_pull'],
  ['events', 'superagent_source_unlink_thread'],
]) {
  test(`${name} is registered once on the guarded desktop surface`, () => {
    const definition = read(`src-tauri/src/superagent/${module}.rs`);
    assert.ok(ui.includes(`'${name}'`), 'production UI calls the command');
    assert.match(definition, new RegExp(`pub async fn ${name}\\([\\s\\S]*?\\{\\s*(?:super::)?require_main_window\\(&window\\)\\?;`));
    assert.equal(mainRegistry.split(`superagent::${module}::${name},`).length - 1, 1);
    assert.equal(lib.split(`superagent::${module}::${name},`).length - 1, 1, 'exactly one native registration');
    assert.equal(webAllowed.includes(name), false, 'no web command exposure');
  });
}

for (const name of ['superagent_archive_demand', 'superagent_restore_demand', 'superagent_member_history']) {
  test(`${name} is reachable only through the guarded main desktop registry`, () => {
    const main = lib.slice(lib.indexOf('pub(crate) fn main_invoke_handler('))
      .split('tauri::generate_handler![')[1]?.split('];')[0];
    const qualified = `superagent::${name},`;
    const definition = read('src-tauri/src/superagent.rs');
    assert.ok(ui.includes(`'${name}'`), 'production UI calls the command');
    assert.match(definition, new RegExp(`pub async fn ${name}\\([\\s\\S]*?\\{\\s*require_main_window\\(&window\\)\\?;`));
    assert.equal(main?.split(qualified).length - 1, 1, 'main desktop registration');
    assert.equal(lib.split(qualified).length - 1, 1, 'exactly one registration');
    assert.equal(webAllowed.includes(name), false, 'no web command exposure');
  });
}

test('attributed Council acceptance remains on the guarded main desktop surface', () => {
  const name = 'superagent_accept_council';
  const qualified = `superagent::${name},`;
  const definition = read('src-tauri/src/superagent.rs');
  assert.match(definition, /pub async fn superagent_accept_council\([\s\S]*?\{\s*require_main_window\(&window\)\?;/);
  assert.equal(mainRegistry.split(qualified).length - 1, 1, 'main desktop registration');
  assert.equal(lib.split(qualified).length - 1, 1, 'exactly one registration');
  assert.equal(webAllowed.includes(name), false, 'no web command exposure');
});

test('draft PR target verification stays read-only on the guarded desktop surface', () => {
  const name = 'superagent_verify_draft_pull_request_target';
  const qualified = `superagent::${name},`;
  const definition = read('src-tauri/src/superagent.rs');
  assert.ok(ui.includes(`'${name}'`), 'production UI calls the command');
  assert.match(definition, new RegExp(`pub async fn ${name}\\([\\s\\S]*?\\{\\s*require_main_window\\(&window\\)\\?;`));
  assert.equal(mainRegistry.split(qualified).length - 1, 1, 'main desktop registration');
  assert.equal(lib.split(qualified).length - 1, 1, 'exactly one registration');
  assert.equal(webAllowed.includes(name), false, 'no web command exposure');
});

test('exact linked-thread Observe fetch retains its desktop-only native contract', () => {
  const name = 'superagent_source_fetch_thread';
  const qualified = `superagent::events::${name},`;
  const definition = read('src-tauri/src/superagent/events.rs');
  assert.ok(read('src/preview-superagent.ts').includes(`case '${name}':`), 'existing preview command contract');
  assert.match(definition, /pub async fn superagent_source_fetch_thread\([\s\S]*?\{\s*require_main_window\(&window\)\?;/);
  assert.equal(mainRegistry.split(qualified).length - 1, 1, 'main desktop registration');
  assert.equal(lib.split(qualified).length - 1, 1, 'exactly one registration');
  assert.equal(webAllowed.includes(name), false, 'no web command exposure');
  const fetch = definition.slice(definition.indexOf('pub async fn superagent_source_fetch_thread(')).split('\n}\n')[0];
  assert.ok(fetch.indexOf('prepare_fetch(&store') < fetch.indexOf('crate::github::observe_event('));
  assert.ok(fetch.indexOf('crate::github::observe_event(') < fetch.indexOf('record_fetched_event(&store'));
});
