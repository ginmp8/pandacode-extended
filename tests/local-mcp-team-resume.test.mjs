import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const read = f => readFileSync(new URL('../' + f, import.meta.url), 'utf8');
test('MCP resumes the exact existing native Team generation without submitting a new turn', () => {
  const protocol = read('src-tauri/src/local_mcp/protocol.rs');
  const service = read('src-tauri/src/local_mcp/service.rs');
  const observation = read('src-tauri/src/local_mcp/task_observation.rs');
  const architect = read('src-tauri/src/architect.rs');
  assert.ok(protocol.includes('("resume_task_team",'));
  assert.ok(protocol.includes('"resume_task_team" => (vec!["submitTurns", "teams"]'));
  assert.ok(service.includes('"resume_task_team" =>'));
  assert.ok(observation.includes('"snapshotRevision":team.revision'));
  const slice = architect.slice(architect.indexOf('fn resume_mcp_team_state('),architect.indexOf('pub async fn architect_worker_messages('));
  assert.ok(slice.indexOf('authorize_resume_team(') >= 0);
  assert.ok(slice.indexOf('authorize_resume_team(') < slice.indexOf('claim_in('));
  assert.ok(slice.includes('team.generation != generation'));
  assert.ok(slice.includes('team.revision != revision'));
  assert.ok(slice.includes('can_resume(&team.status)'));
  assert.ok(slice.indexOf('resume_team_locked(') < slice.indexOf('complete_in('));
  assert.ok(slice.indexOf('complete_in(') < slice.indexOf('transaction.commit('));
  assert.doesNotMatch(slice,/send_prompt\(|start_state\(/);
});

test('native Team recovery refuses privileged Council state before committing', () => {
  const architect = read('src-tauri/src/architect.rs');
  const body = architect.slice(architect.indexOf('fn resume_mcp_team_state('),architect.indexOf('pub(crate) fn mcp_resume_team('));
  assert.ok(body.indexOf('validate_mcp_team_snapshot_mode(&team') >= 0 && body.indexOf('validate_mcp_team_snapshot_mode(&team') < body.indexOf('resume_team_locked('));
  const validator = architect.slice(architect.indexOf('fn validate_mcp_team_snapshot_mode('),architect.indexOf('/// A setup that names no Council'));
  assert.ok(validator.includes('validate_mcp_council(&team.config)'));
  assert.ok(validator.includes('validate_mcp_council(&setup.config)'));
  assert.ok(body.lastIndexOf('validate_mcp_team_snapshot_mode(&team') > body.indexOf('resume_team_locked('));
  assert.ok(body.includes('guard_workspace_admission('));
});

test('new MCP objectives enforce Team grants and privileged Council policy before changing state', () => {
  const architect = read('src-tauri/src/architect.rs');
  const claim = read('src-tauri/src/local_mcp/turn_claim.rs');
  const start = architect.slice(architect.indexOf('pub(crate) fn start_state('),architect.indexOf('fn text_check('));
  assert.ok(start.indexOf('validate_mcp_team_snapshot_mode(&team') >= 0);
  assert.ok(start.indexOf('validate_mcp_team_snapshot_mode(&team') < start.indexOf('apply_pending_setup('));
  assert.ok(start.indexOf('validate_current(') < start.indexOf('apply_pending_setup('));
  assert.ok(claim.includes('"teams", Some(&project), mode == "full"'));
  assert.ok(claim.includes('validate_mcp_provider_mode(&provider, &mode)'));
});
