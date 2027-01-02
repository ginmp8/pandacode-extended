import test from 'node:test';
import assert from 'node:assert/strict';
import { approvalMode, approvalModes } from '../src/approval-modes.ts';

test('Alibaba exposes native Claude-family approval modes', () => {
  assert.deepEqual(approvalModes('alibaba').map(mode => mode.id), ['ask', 'auto', 'review', 'plan', 'full']);
  assert.match(approvalMode('alibaba', 'auto').description, /Allow file edits automatically/);
  assert.match(approvalMode('alibaba', 'review').description, /safety reviewer/);
  assert.match(approvalMode('alibaba', 'plan').description, /edits wait for implementation/);
});

test('Cursor exposes its distinct native modes, not redundant Accept edits', () => {
  assert.deepEqual(approvalModes('cursor').map(mode => mode.id), ['ask', 'plan', 'full']);
  assert.match(approvalMode('cursor', 'ask').description, /outside your Cursor allowlist ask you/);
  assert.match(approvalMode('cursor', 'plan').description, /state are declined/);
  assert.match(approvalMode('cursor', 'full').description, /every permission request approved/);
  assert.equal(approvalMode('cursor', 'auto').id, 'ask');
});

test('Cursor keeps an unsupported saved review mode visibly disabled', () => {
  const review = approvalModes('cursor', 'review').find(mode => mode.id === 'review');
  assert.equal(review?.disabled, true);
  assert.equal(approvalMode('cursor', 'review').disabled, true);
});
