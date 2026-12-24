import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const read = name => readFileSync(new URL('../src-tauri/src/local_mcp/' + name + '.rs', import.meta.url), 'utf8');

test('saved Team discovery is a closed, bounded, project-scoped read', () => {
  const protocol = read('protocol');
  const service = read('service');
  const settings = read('task_settings');
  assert.match(protocol, /\("list_team_profiles",[\s\S]*?"required":\["project_id"\],"additionalProperties":false/);
  assert.match(protocol, /"list_team_profiles" => \(vec!\["read", "teams"\], "granted_project"/);
  assert.match(service, /"list_team_profiles" => \{[\s\S]*?task_settings::profile_page\(/);
  const page = settings.slice(settings.indexOf('pub(crate) fn profile_page('), settings.indexOf('fn get_task_settings('));
  assert.ok(page.indexOf('authorize(') < page.indexOf('profiles::read('));
  assert.match(page, /store\.project\(project_id\)\?/);
  assert.match(page, /skip\(offset\)\.take\(limit\)/);
  assert.doesNotMatch(page, /"leadGuidance"|"catalog"|"objective"|"prompt"/);
});

test('settings distinguish queued coordinator selection from native session configuration', () => {
  const source = read('task_settings');
  assert.match(source, /requested\["coordinator"\]/);
  assert.match(source, /effective\["coordinator"\]/);
  assert.match(source, /pendingSetup[\s\S]*?architect/);
  assert.match(source, /saved_configuration/);
  assert.match(source, /get_task_executions/);
});
