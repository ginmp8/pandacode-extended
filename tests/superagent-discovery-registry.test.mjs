import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { test } from 'node:test';

const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
const lib = read('src-tauri/src/lib.rs');
const ui = read('src/superagent-ui.ts');
const handler = lib.slice(lib.indexOf('pub(crate) fn main_invoke_handler('));
const [boundary, registry] = handler.split('tauri::generate_handler![');
const main = registry.split('];')[0];

for (const [module, name, guard] of [
  ['superagent::auto', 'superagent_auto_status', 'require_main_window(&window)?;'],
  ['bots::discovery', 'superagent_capability_candidates', 'super::guard_main(&window)?;'],
]) {
  test(name + ' is reachable only from the guarded main desktop registry', () => {
    const qualified = module + '::' + name + ',';
    assert.ok(boundary.includes('invoke.message.webview_ref().label() != "main"'));
    assert.ok(boundary.includes('return true;'));
    assert.equal(main.split(qualified).length - 1, 1);
    assert.equal(lib.split(qualified).length - 1, 1);
    assert.ok(ui.includes("'" + name + "'"));
    const source = read('src-tauri/src/' + module.replaceAll('::', '/') + '.rs');
    const declaration = source.indexOf('pub async fn ' + name + '(');
    assert.ok(declaration >= 0);
    assert.ok(source.slice(declaration, declaration + 500).includes(guard));
  });
}
