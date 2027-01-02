import assert from 'node:assert/strict';
import test from 'node:test';
import { groupSchedules } from '../src/schedule-groups.ts';

const schedule = (id, projectId, projectName, workflowId = null) => ({ id, projectId, projectName, workflowId });
const view = groups => groups.map(group => [group.name, group.schedules.map(row => row.id)]);

test('projects with identical names retain separate schedule groups', () => {
  const rows = [schedule('a', 'p1', 'Workbench'), schedule('b', 'p2', 'Workbench'), schedule('c', 'p1', 'Workbench')];
  assert.deepEqual(view(groupSchedules(rows, [])), [['Workbench', ['a', 'c']], ['Workbench', ['b']]]);
});

test('a project keeps one group across historical name changes and uses its current name', () => {
  const rows = [schedule('a', 'p1', 'Old name'), schedule('b', 'p1', 'New name')];
  assert.deepEqual(view(groupSchedules(rows, [{ id: 'p1', name: 'Current name' }])), [['Current name', ['a', 'b']]]);
});

test('unlisted projects retain the first known name or the Threads fallback', () => {
  const rows = [schedule('a', 'p1', 'Historical'), schedule('b', 'p1', 'Later'), schedule('c', 'p2', ''), schedule('d', 'p3', '')];
  assert.deepEqual(view(groupSchedules(rows, [])), [['Historical', ['a', 'b']], ['Threads', ['c']], ['Threads', ['d']]]);
});

test('workflow representatives appear once and preserve first occurrence order', () => {
  const rows = [schedule('a', 'p1', 'One', 'w1'), schedule('b', 'p2', 'Two'), schedule('c', 'p1', 'One', 'w1'), schedule('d', 'p1', 'One'), schedule('e', 'p1', 'One', 'w2')];
  assert.deepEqual(view(groupSchedules(rows, [])), [['One', ['a', 'd', 'e']], ['Two', ['b']]]);
  assert.deepEqual(groupSchedules([], []), []);
});
