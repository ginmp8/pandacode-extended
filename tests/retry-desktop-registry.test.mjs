import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import * as errors from '../src/thread-errors.ts';

const read = path => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

test('retry action only targets the last saved failed ordinary turn', () => {
  assert.equal(typeof errors.retryErrorId, 'function');
  const rows = [{id: 1, role: 'user'}, {id: 2, role: 'error'}, {id: 3, role: 'error'}];
  assert.equal(errors.retryErrorId(rows, 'error'), 3);
  assert.equal(errors.retryErrorId(rows, 'idle'), undefined);
  assert.equal(errors.retryErrorId([...rows, {id: 4, role: 'user'}], 'error'), undefined);
  assert.equal(errors.retryErrorId([...rows, {id: 4, role: 'coordination'}], 'error'), undefined);
  assert.equal(errors.retryErrorId([{id: 1, role: 'coordination'}, {id: 2, role: 'error'}], 'error'), undefined);
  assert.equal(errors.retryErrorId([{id: 1, role: 'user'}, {id: -1, role: 'error'}], 'error'), undefined);
});

test('retry action is wired to the guarded desktop command and native regression module', () => {
  const lib = read('src-tauri/src/lib.rs');
  const main = lib.slice(lib.indexOf('pub(crate) fn main_invoke_handler(')).split('tauri::generate_handler![')[1].split('];')[0];
  assert.ok(/\bretry_last_turn,/.test(main), 'retry command must be registered');
  assert.match(lib, /#\[cfg\(test\)\]\s*mod retry_tests;/);
  assert.match(read('src/main.ts'), /call\('retry_last_turn',\s*\{/);
  const web = read('src-tauri/src/web_server.rs');
  assert.match(web.slice(web.indexOf('fn web_blocked_command'), web.indexOf('const WEB_ALLOWED_COMMANDS')), /"retry_last_turn"/);
  assert.equal(web.slice(web.indexOf('const WEB_ALLOWED_COMMANDS'), web.indexOf('fn web_allowed_command')).includes('retry_last_turn'), false);
});
