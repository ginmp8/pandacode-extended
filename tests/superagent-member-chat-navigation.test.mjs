import test from 'node:test';
import assert from 'node:assert/strict';
import { navigateMemberChat } from '../src/superagent-member-chat-navigation.ts';

function deferred() {
  let resolve;
  const promise = new Promise(done => { resolve = done; });
  return {promise,resolve};
}
function fixture() {
  const operations=[];
  let team='a';
  const deps={
    loadThreads: async () => [{channelId:'superagent',sessionId:'a-session'},{channelId:'superagent',sessionId:'b-session'}],
    reloadSessions: async () => { operations.push('reload'); },
    sessionExists: id => id==='a-session'||id==='b-session',
    closeWorkspace: () => {operations.push('close');},
    selectSession: async id => {operations.push(id);},
  };
  return {deps,operations,switchTo:t=>{team=t;},current:t=>()=>team===t};
}

test('obsolete Team member navigation cannot open after asynchronous bot lookup', async()=>{
  const f=fixture(); const wait=deferred();
  f.deps.loadThreads=()=>wait.promise;
  const opening=navigateMemberChat('worker','a-session',f.current('a'),f.deps);
  f.switchTo('b'); wait.resolve([{channelId:'superagent',sessionId:'a-session'}]);
  await opening; assert.deepEqual(f.operations,[]);
});

test('member navigation rechecks selection after refreshing sessions', async()=>{
  const f=fixture(); const wait=deferred();
  f.deps.reloadSessions=()=>{f.operations.push('reload');return wait.promise;};
  const opening=navigateMemberChat('worker','a-session',f.current('a'),f.deps);
  await Promise.resolve();f.switchTo('b');wait.resolve();await opening;
  assert.deepEqual(f.operations,['reload']);
  await navigateMemberChat('worker','b-session',f.current('b'),f.deps);
  assert.deepEqual(f.operations,['reload','reload','close','b-session']);
});

test('removed member session or unrelated channel never opens another session',async()=>{
  const f=fixture();f.deps.sessionExists=()=>false;
  await assert.rejects(navigateMemberChat('worker','a-session',f.current('a'),f.deps),/no longer available/);
  assert.deepEqual(f.operations,['reload']);
  f.operations.length=0;f.deps.loadThreads=async()=>[{channelId:'other',sessionId:'a-session'}];
  await assert.rejects(navigateMemberChat('worker','a-session',f.current('a'),f.deps),/no longer available/);
  assert.deepEqual(f.operations,[]);
});
