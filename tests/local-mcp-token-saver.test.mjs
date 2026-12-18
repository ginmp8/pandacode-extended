import test from 'node:test';
import assert from 'node:assert/strict';
import * as bridge from '../src/local-mcp-token-saver.ts';
import { guidance } from '../src/token-saver.ts';

function fixture(rtk = false) {
  const defaults = { packs: ['quiet-tools'], level: 'full' };
  const threads = new Map();
  const read = id => threads.get(id) ?? { ...defaults, packs: [...defaults.packs] };
  const host = {
    packIds: ['caveman', 'lean-code', 'quiet-tools', 'rtk'],
    levels: ['lite', 'full', 'ultra'],
    read,
    update: (id, patch) => { threads.set(id, { ...read(id), ...patch }); },
    guidance,
    available: () => ({ rtk }),
  };
  return { host, defaults, read };
}

test('MCP Ultra activates Caveman and only changes the requested thread', () => {
  const { host, defaults, read } = fixture();
  assert.equal(typeof bridge.handleMcpTokenSaverRequest, 'function');
  const result = bridge.handleMcpTokenSaverRequest(host, 'token_saver.set', 'task', { level: 'ultra' });
  assert.deepEqual(result, { packs: ['caveman', 'quiet-tools'], level: 'ultra', activePacks: ['caveman', 'quiet-tools'], rtkAvailable: false });
  assert.deepEqual(read('other'), defaults);
  assert.deepEqual(defaults, { packs: ['quiet-tools'], level: 'full' });
});

test('each native launch receives complete effective guidance without consuming reminder state', () => {
  const { host, read } = fixture();
  bridge.handleMcpTokenSaverRequest(host, 'token_saver.set', 'task', { packs: ['caveman', 'rtk'], level: 'ultra' });
  const before = structuredClone(read('task'));
  const contexts = [];
  for (let i = 0; i < 3; i++) {
    contexts.push(bridge.handleMcpTokenSaverRequest(host, 'token_saver.context', 'task', null));
  }
  assert.equal(contexts[0], contexts[1]);
  assert.equal(contexts[1], contexts[2]);
  assert.match(contexts[0], /Telegraphic\. Answer first, then reason, then next step\./);
  assert.match(contexts[0], /PandaCode Caveman level: ultra$/);
  assert.deepEqual(read('task'), before);
  assert.deepEqual(bridge.handleMcpTokenSaverRequest(host, 'token_saver.get', 'task', null).activePacks, ['caveman']);
});

test('invalid or contradictory settings are rejected without mutation', () => {
  const { host, read } = fixture();
  const before = structuredClone(read('task'));
  for (const bad of [{ level: 'max' }, { packs: ['unknown'] }, { packs: ['rtk'], level: 'ultra' }, { packs: ['caveman', 'caveman'] }, { unknown: true }, {}]) {
    assert.throws(() => bridge.handleMcpTokenSaverRequest(host, 'token_saver.set', 'task', bad), /Invalid|requires|Unknown/);
  }
  assert.throws(() => bridge.handleMcpTokenSaverRequest(host, 'install', 'task', null), /Unknown/);
  assert.deepEqual(read('task'), before);
});

test('a failed persistence cannot be reported as applied', () => {
  const { host } = fixture();
  host.update = () => {};
  assert.throws(() => bridge.handleMcpTokenSaverRequest(host, 'token_saver.set', 'task', { level: 'ultra' }), /persist/i);
});
