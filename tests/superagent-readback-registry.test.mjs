import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { test } from 'node:test';

const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
const lib = read('src-tauri/src/lib.rs');
const ui = read('src/superagent-ui.ts');
const main = lib.slice(lib.indexOf('pub(crate) fn main_invoke_handler('))
  .split('tauri::generate_handler![')[1].split('];')[0];

for (const [module, name] of [
  ['events', 'superagent_source_integrity'],
  ['events', 'superagent_source_thread_activity'],
  ['subagents', 'superagent_subagents'],
]) {
  test(name + ' is routed only through the guarded main desktop registry', () => {
    const qualified = 'superagent::' + module + '::' + name + ',';
    assert.equal(main.split(qualified).length - 1, 1);
    assert.equal(lib.split(qualified).length - 1, 1);
    assert.ok(ui.includes("'" + name + "'"));
    const source = read('src-tauri/src/superagent/' + module + '.rs');
    const declaration = source.indexOf('pub async fn ' + name + '(');
    assert.ok(declaration >= 0);
    assert.match(source.slice(declaration, declaration + 500), /require_main_window\(&window\)\?;/);
  });
}
