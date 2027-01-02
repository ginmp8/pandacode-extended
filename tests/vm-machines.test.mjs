import test from 'node:test';
import assert from 'node:assert/strict';
import { createOptions, machines } from '../src/vm-machines.ts';

const connection = (provider, connected) => ({ provider, connected, detail: null });

test('Colab creation is offered only when the native backend reports a connected provider', () => {
  const ids = connections => createOptions(undefined, connections).map(option => option.id);
  assert.deepEqual(ids([]), []);
  assert.deepEqual(ids([connection('daytona', true)]), ['cloud:daytona']);
  assert.deepEqual(ids([connection('colab', false)]), []);
  assert.deepEqual(ids([connection('colab', true)]), ['cloud:colab']);
});

test('released Colab and AgentCore runtimes cannot be restarted', () => {
  const runtime = provider => ({ id: `${provider}:one`, provider, name: provider, state: 'stopped', os: 'linux', desktop: false, detail: 'Runtime' });
  assert.deepEqual(machines(undefined, ['colab', 'agentcore', 'daytona'].map(runtime)).map(machine => machine.canStart), [false, false, true]);
});
