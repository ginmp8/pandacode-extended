import test from 'node:test';
import assert from 'node:assert/strict';
import { inspectChildEscalationTriggers } from '../src/council-child-triggers.ts';

const inspect = (value, strategy = 'escalated', forced = false) =>
  inspectChildEscalationTriggers(value, strategy, forced);
const absent = { triggers: [], malformed: false };
const invalid = { triggers: [], malformed: true };

test('omitted and empty native trigger lists preserve existing non-triggered paths', () => {
  for (const strategy of ['parallel', 'escalated', 'two_phase']) {
    assert.deepEqual(inspect(undefined, strategy), absent);
    assert.deepEqual(inspect([], strategy), absent);
  }
  assert.deepEqual(inspect([], 'escalated', true), absent);
});

test('all five distinct native automatic S2 triggers remain visible', () => {
  const triggers = ['below_target', 'high_severity_finding', 'conflicting_verdict',
    'required_criterion', 'required_evidence'];
  assert.deepEqual(inspect(triggers), { triggers, malformed: false });
});

test('malformed native trigger list shapes fail closed without throwing', () => {
  for (const input of [null, 'below_target', 1, {}, { length: 1 }, [null], [1], ['unknown']]) {
    assert.deepEqual(inspect(input), invalid);
  }
});

test('mixed unknown or duplicate reasons do not become authenticated triggers', () => {
  for (const input of [['below_target', 'unknown'], ['below_target', 'below_target'],
    ['below_target', null], ['below_target', , 'required_evidence']]) {
    assert.deepEqual(inspect(input), invalid);
  }
});

test('automatic triggers cannot authenticate forced S2 or another strategy', () => {
  for (const strategy of ['parallel', 'two_phase', undefined, 'unknown']) {
    if (strategy === undefined) {
      assert.deepEqual(inspectChildEscalationTriggers(['below_target'], strategy, false), invalid);
    } else {
      assert.deepEqual(inspect(['below_target'], strategy), invalid);
    }
  }
  assert.deepEqual(inspect(['below_target'], 'escalated', true), invalid);
  assert.deepEqual(inspect(['below_target'], 'escalated', 'false'), invalid);
});
