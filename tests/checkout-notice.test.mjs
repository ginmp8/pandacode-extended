import { readFileSync } from 'node:fs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { checkoutNotice } from '../src/checkout-notice.ts';

test('dismiss is local to one open and late replies cannot follow a switch', async () => {
  let key = 'task/A', calls = 0;
  const notice = checkoutNotice(() => key);
  const read = async () => { calls++; return { commit: true, tracked: true }; };
  await notice.open(read);
  assert.match(notice.text(), /Commit changed.*Tracked files changed/);
  notice.dismiss();
  assert.equal(notice.text(), '');
  await notice.open(read);
  assert.equal(calls, 2);
  assert.match(notice.text(), /Checkout changed since last turn/);
  key = 'task/B';
  assert.equal(notice.text(), '');
  const late = notice.open(read);
  key = 'other/B';
  await notice.open(async () => null);
  await late;
  assert.equal(notice.text(), '');
  await notice.open(async () => { throw Error('/private/path'); });
  assert.equal(notice.text(), 'Checkout comparison unavailable');
});

test('an earlier open cannot overwrite a newer reply for the same checkout', async () => {
  const notice = checkoutNotice(() => 'same');
  let resolve;
  const earlier = notice.open(() => new Promise(done => { resolve = done; }));
  await notice.open(async () => ({ commit: true, tracked: false }));
  resolve({ commit: false, tracked: true });
  await earlier;
  assert.match(notice.text(), /Commit changed$/);
  notice.dismiss();
  assert.equal(notice.text(), '');
});

const native = name => readFileSync(`src-tauri/src/${name}.rs`, 'utf8');

test('checkout settlement follows final persistence and returns the revalidated guard before removal', () => {
  const lib = native('lib');
  const run = lib.slice(lib.indexOf('async fn start_prepared_run('), lib.indexOf('let (ended_stopped, done) = run_end('));
  const settle = run.indexOf('binding.settle(');
  for (const stage of ['db.finish_turn(', 'db.finish_task_operation(', 'context_recovery::acknowledge(', 'let limited = newly_limited']) {
    assert.ok(run.indexOf(stage) >= 0 && run.indexOf(stage) < settle, stage);
  }
  assert.ok(settle < run.lastIndexOf('registry.remove(&session_id)'));
  const settlement = run.slice(run.indexOf('let current_run = registry'), settle);
  assert.match(settlement, /run\.run_id == settle_id/);
  assert.doesNotMatch(settlement, /\.await|drop\(registry\)/);
  assert.match(run, /registry = Some\(binding\.settle\(\s*&store,\s*checkout_delta::Settlement \{\s*task: &session_id,\s*token: &token,\s*run_id: &settle_id,\s*successful,\s*was_stopped,\s*limited,\s*is_bot,\s*\},\s*&agents,\s*registry\.take\(\)\?,\s*\)\?\)/);
  const delta = native('checkout_delta');
  const gate = delta.slice(delta.indexOf('fn settle<'), delta.indexOf('fn publish('));
  assert.match(gate, /if !self\.current\(store, task, token\)[\s\S]*settle_reserved\([\s\S]*snapshot\(root, &expected, None\)[\s\S]*if self\.current\(store, task, token\) \{\s*self\.publish\(value\)/);
  assert.match(run, /!unattended && !cloud\s*&& native_desktop\.is_none\(\) && team\.is_none\(\)/);
  assert.doesNotMatch(native('storage/messages'), /checkout_delta/);
});

test('final outcome permits only successful ordinary runs', () => {
  const names = ['successful', 'was_stopped', 'limited', 'is_bot', 'current_run'];
  const condition = native('checkout_delta').match(/if (successful && [^{}\n]+) \{/);
  assert.ok(condition);
  const terms = condition[1].split(' && ');
  for (let mask = 0; mask < 32; mask++) {
    const flags = Object.fromEntries(names.map((name, i) => [name, Boolean(mask & (1 << i))]));
    const allowed = terms.every(term => {
      const key = term.replace(/^!/, '');
      assert.ok(Object.hasOwn(flags, key));
      return flags[key] !== term.startsWith('!');
    });
    assert.equal(allowed, mask === 17, JSON.stringify(flags));
  }
});

test('checkout comparison is desktop only and uses read-only Git and bounded file reads', () => {
  const web = native('web_server');
  assert.match(web.slice(web.indexOf('fn web_blocked_command'), web.indexOf('DESKTOP_ONLY.contains(&command)')), /"checkout_delta"/);
  const delta = native('checkout_delta').split('#[cfg(test)]')[0];
  assert.doesNotMatch(delta, /providers::|git_change|run_git|symlink_metadata/);
  assert.match(delta, /workspace::git_inspect/);
  assert.match(delta, /\.take\(len \+ 1\)/);
  assert.match(native('workspace'), /"GIT_OPTIONAL_LOCKS", "0"/);
});
