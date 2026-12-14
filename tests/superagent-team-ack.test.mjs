import test from 'node:test';
import assert from 'node:assert/strict';
import { requireNewTeamAck } from '../src/superagent-team-ack.ts';

const expected = {
  name:'New Team', coordinatorBotId:'lead', workerBotId:'worker',
};
const valid = {...expected, id:'new-team', enabled:false, policyRevision:1};
const existingIds = new Set(['old-team','source']);

test('a new disabled Team ACK must match the exact requested identity', () => {
  assert.doesNotThrow(() => requireNewTeamAck(valid, expected, existingIds));
  // The native Worker determines the current project; the directory
  // recheck, not the previous Team's project, verifies that ACK field.
  assert.doesNotThrow(() => requireNewTeamAck({...valid,projectId:'current-project'}, expected, existingIds));
});

for (const [scenario, ack] of [
  ['existing Team identity', {...valid,id:'old-team'}],
  ['duplicate source identity', {...valid,id:'source'}],
  ['different name', {...valid,name:'Other Team'}],
  ['different Coordinator', {...valid,coordinatorBotId:'other'}],
  ['different Worker', {...valid,workerBotId:'other'}],
  ['enabled Team', {...valid,enabled:true}],
  ['missing enabled state', {...valid,enabled:undefined}],
  ['zero revision', {...valid,policyRevision:0}],
  ['noninitial revision', {...valid,policyRevision:2}],
  ['fractional revision', {...valid,policyRevision:1.5}],
  ['unsafe revision', {...valid,policyRevision:Number.MAX_SAFE_INTEGER+1}],
  ['missing revision', {...valid,policyRevision:undefined}],
  ['malformed ID', {...valid,id:'../new'}],
  ['missing ACK', null],
]) {
  test(`reject a Team creation ACK with ${scenario}`, () => {
    assert.throws(() => requireNewTeamAck(ack, expected, existingIds),
      /does not match the requested new disabled Team.*Refresh before retrying/);
  });
}
