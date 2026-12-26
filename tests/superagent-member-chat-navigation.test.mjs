import test from 'node:test';
import assert from 'node:assert/strict';
import { createMemberChatEpoch, navigateMemberChat } from '../src/superagent-member-chat-navigation.ts';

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

test('leaving and returning to the same context cannot revive an obsolete native lookup', async()=>{
  const f=fixture(), wait=deferred(), epoch=createMemberChatEpoch();
  let key='team-a:overview';
  f.deps.loadThreads=()=>wait.promise;
  const token=epoch.begin(key);
  const opening=navigateMemberChat('worker','a-session',()=>epoch.isCurrent(token,key),f.deps);
  key='team-b:overview'; epoch.observe(key);
  key='team-a:overview'; epoch.observe(key);
  wait.resolve([{channelId:'superagent',sessionId:'a-session'}]);
  await opening; assert.deepEqual(f.operations,[]);
});

test('ordinary rerenders preserve a request but a newer open supersedes it',async()=>{
  const epoch=createMemberChatEpoch(), key='team-a:overview';
  const first=epoch.begin(key);
  epoch.observe(key);
  assert.equal(epoch.isCurrent(first,key),true);
  const second=epoch.begin(key);
  assert.equal(epoch.isCurrent(first,key),false);
  assert.equal(epoch.isCurrent(second,key),true);
  const f=fixture();
  await navigateMemberChat('worker','a-session',()=>epoch.isCurrent(second,key),f.deps);
  assert.deepEqual(f.operations,['reload','close','a-session']);
});

test('obsolete native read failures do not surface in the current context',async()=>{
  const f=fixture(), epoch=createMemberChatEpoch(), wait=deferred();
  let reject;
  f.deps.loadThreads=()=>new Promise((_,fail)=>{reject=fail;});
  const token=epoch.begin('a');
  const opening=navigateMemberChat('worker','a-session',()=>epoch.isCurrent(token,'b'),f.deps);
  // This callback starts stale, so exercise a live read separately below.
  await opening;
  let key='a';
  const live=epoch.begin(key);
  const read=navigateMemberChat('worker','a-session',()=>epoch.isCurrent(live,key),f.deps);
  key='b';epoch.observe(key);
  reject(new Error('stale native read'));
  await read; assert.deepEqual(f.operations,[]);
  f.deps.loadThreads=async()=>{throw new Error('current native read');};
  const current=epoch.begin(key);
  await assert.rejects(navigateMemberChat('worker','a-session',()=>epoch.isCurrent(current,key),f.deps),/current native read/);
  f.deps.loadThreads=async()=>[{channelId:'superagent',sessionId:'a-session'}];
  f.deps.reloadSessions=()=>{f.operations.push('reload');return wait.promise.then(()=>{throw new Error('stale refresh');});};
  const refresh=epoch.begin(key);
  const pending=navigateMemberChat('worker','a-session',()=>epoch.isCurrent(refresh,key),f.deps);
  await Promise.resolve();
  key='c';epoch.observe(key);wait.resolve();await pending;
  assert.deepEqual(f.operations,['reload']);
});
