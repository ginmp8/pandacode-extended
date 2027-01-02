import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');

test('Auto authorize and revoke are guarded desktop commands with consent bound to the current Team', () => {
  const lib = read('src-tauri/src/lib.rs');
  const ui = read('src/superagent-ui.ts');
  const auto = read('src-tauri/src/superagent/auto.rs');
  for (const command of ['superagent_auto_authorize','superagent_auto_revoke']) {
    assert.ok(ui.includes("'" + command + "'"));
    assert.equal(lib.split('superagent::auto::' + command + ',').length-1, 1);
    assert.match(auto, new RegExp('pub async fn ' + command + '\\([\\s\\S]*?\\{\\s*require_main_window\\(&window\\)\\?;'));
  }
  const authorize = auto.slice(auto.indexOf('pub async fn superagent_auto_authorize('),auto.indexOf('pub async fn superagent_auto_revoke('));
  assert.match(authorize, /consent_fingerprint\(/);
  assert.ok(authorize.indexOf('recv.await') < authorize.lastIndexOf('consent_fingerprint('));
  assert.ok(authorize.indexOf('recv.await') < authorize.lastIndexOf('authenticated_login'));
  assert.ok(authorize.lastIndexOf('consent_fingerprint(') < authorize.indexOf('INSERT INTO sa_auto_source_grants'));
  assert.match(authorize,/team_consent_sha256/);
  assert.match(authorize,/commit_desktop_if_current/);
});

test('legacy or changed Auto grant cannot poll, admit, or authorize a child execution', () => {
  const auto = read('src-tauri/src/superagent/auto.rs');
  const intake = read('src-tauri/src/superagent/auto/intake.rs');
  const scope = read('src-tauri/src/superagent/auto/scope.rs');
  const authority = auto.slice(auto.indexOf('pub(crate) fn ticket_authorized('),auto.indexOf('fn status('));
  assert.match(authority,/team_consent_current/);
  assert.match(scope,/fn ready[\s\S]*?team_consent_current/);
  const reserve = intake.slice(intake.indexOf('fn reserve_source_poll('),intake.indexOf('async fn poll_source('));
  assert.match(reserve,/scope::ready/);
  const admit = intake.slice(intake.indexOf('async fn admit('), intake.indexOf('pub(crate) async fn tick('));
  assert.ok(admit.indexOf('fetch_issue(') < admit.lastIndexOf('scope::ready('));
});

test('version 72 explicitly migrates only the new consent binding and leaves old grants unbound', async () => {
  const { DatabaseSync } = await import('node:sqlite');
  const migration = read('src-tauri/src/storage/superagent_schema.rs');
  const sql = migration.match(/"(ALTER TABLE sa_auto_source_grants ADD COLUMN team_consent_sha256 TEXT[\s\S]*?;)"/)?.[1];
  assert.ok(sql);
  const db = new DatabaseSync(':memory:');
  db.exec("CREATE TABLE sa_auto_source_grants(source_id TEXT PRIMARY KEY, revoked_at INTEGER); INSERT INTO sa_auto_source_grants VALUES('legacy',NULL)");
  db.exec(sql);
  assert.equal(db.prepare("SELECT team_consent_sha256 FROM sa_auto_source_grants").get().team_consent_sha256,null);
  assert.throws(() => db.exec("UPDATE sa_auto_source_grants SET team_consent_sha256='short'"),/CHECK/);
  db.exec("UPDATE sa_auto_source_grants SET revoked_at=15");
  assert.equal(db.prepare("SELECT revoked_at FROM sa_auto_source_grants").get().revoked_at,15);
  db.close();
  assert.match(read('src-tauri/src/storage.rs'),/PRAGMA user_version=72;/);
  assert.match(read('src-tauri/src/storage.rs'),/SCHEMA_VERSION: i64 = 73/);
  assert.match(migration,/version==71 \{PREVIOUS_FAMILY\}/);
  assert.match(read('src/superagent-ui.ts'),/!autoStatus\?\.grantActive \|\| autoStatus\.sourceId !== sourceId/);
});
