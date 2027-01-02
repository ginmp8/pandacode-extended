// resolve_worktree_pull_request authorizes a pull request against the session's own project
// origin before asking gh, so a URL cannot make gh look in another repository or the command
// mutate the checkout.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

function handler(source, name) {
  const start = source.indexOf(`async fn ${name}(`);
  assert.ok(start >= 0, `${name} is defined in lib.rs`);
  const open = source.indexOf('{', start);
  let depth = 0;
  for (let i = open; i < source.length; i++) {
    if (source[i] === '{') depth++;
    else if (source[i] === '}' && --depth === 0) return source.slice(start, i + 1);
  }
  assert.fail(`${name} body is closed`);
}

const lib = readFileSync('src-tauri/src/lib.rs', 'utf8');
const body = handler(lib, 'resolve_worktree_pull_request');

test('resolve_worktree_pull_request derives the root from its session and pins the origin repository', () => {
  const lock = body.search(/state\.store\.lock\(\)/);
  const session = body.search(/store\.session\(&session_id\)\?/);
  const workspace = body.search(/store\.workspace_root\(&task\.project_id,\s*Some\(&session_id\)\)\?/);
  const scoped = body.search(/tab_scoped\(attended,\s*async move \{/);
  const blocking = body.search(/blocking\(move \|\| \{/);
  const helper = body.search(/workspace::worktree_pull_request_target\(&root,\s*&reference\)\?/);
  assert.ok(lock >= 0 && session > lock && workspace > session, 'reads the session under the store lock and resolves its project root');
  assert.ok(scoped >= 0 && blocking > scoped && helper > blocking, 'resolves the pull request target inside tab_scoped/blocking');
  assert.match(body, /github::view_in_as\(\s*&root,\s*Some\(&repo\),/);
  assert.doesNotMatch(body, /\bNone\b/, 'never lets gh pick another repository');
  assert.doesNotMatch(body, /Some\(&named\)/, 'never forwards the URL repository to gh');
});

test('resolve_worktree_pull_request is read-only', () => {
  for (const call of ['fetch_pull_request_head', 'create_worktree', 'run_git', 'run_process', 'write']) {
    assert.doesNotMatch(body, new RegExp(`\\b${call}\\w*\\s*\\(`), `${call} is not called`);
  }
});
