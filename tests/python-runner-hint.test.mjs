import test from 'node:test';
import assert from 'node:assert/strict';

const { PythonRunnerHintState, PYTHON_RUNNER_HINT_INVALIDATED_EVENT, isPythonRunnerHint } = await import('../src/python-runner-hint.ts');

const hint = { preference: 'venv_python_pytest', text: 'This worktree uses .venv/bin/python -m pytest.' };

test('claim then readback shows one hint and marks the session seen; duplicate claims are suppressed', () => {
  const state = new PythonRunnerHintState();
  const claim = state.beginClaim('task-1', 1);
  assert.ok(claim);
  assert.equal(claim.phase, 'claim');
  assert.equal(state.beginClaim('task-1', 1), null, 'pending claim is not duplicated');

  const readback = state.acceptClaim(claim, hint);
  assert.ok(readback);
  assert.equal(readback.phase, 'readback');
  assert.equal(state.beginClaim('task-1', 1), null, 'pending readback is not duplicated');
  assert.equal(state.noteFor('task-1'), null, 'claim alone shows nothing');

  assert.equal(state.acceptReadback(readback, hint), hint.text);
  assert.equal(state.noteFor('task-1'), hint.text);
  assert.equal(state.isSeen('task-1'), true);
  assert.equal(state.beginClaim('task-1', 1), null, 'shown session is not claimed again');
  assert.equal(state.beginClaim('task-1', 2), null, 'seen holds across generations until invalidated');
});

test('readback None or an invalid value shows nothing and does not mark the session seen', () => {
  const state = new PythonRunnerHintState();
  const claim = state.beginClaim('task-none', 1);
  const readback = state.acceptClaim(claim, hint);
  assert.equal(state.acceptReadback(readback, null), null);
  assert.equal(state.noteFor('task-none'), null);
  assert.equal(state.isSeen('task-none'), false);

  const retry = state.beginClaim('task-none', 1);
  assert.ok(retry, 'a None readback can be retried later');
  const badReadback = state.acceptClaim(retry, hint);
  assert.equal(state.acceptReadback(badReadback, { preference: 'other', text: 'x' }), null);
  assert.equal(state.noteFor('task-none'), null);
  assert.equal(state.isSeen('task-none'), false);

  const empty = state.beginClaim('task-none', 1);
  assert.equal(state.acceptClaim(empty, { preference: 'venv_python_pytest', text: '   ' }), null);
  assert.equal(state.acceptClaim(empty, hint), null, 'a consumed claim token cannot be replayed');
});

test('delayed claim and readback after navigation are dropped and do not clobber the new task', () => {
  const state = new PythonRunnerHintState();
  const staleClaim = state.beginClaim('task-a', 1);
  const claimB = state.beginClaim('task-b', 2);
  assert.ok(claimB);
  assert.equal(state.acceptClaim(staleClaim, hint), null, 'old task claim is stale after navigation');
  assert.equal(state.noteFor('task-b'), null);
  assert.equal(state.isSeen('task-a'), false);

  const staleReadbackB = state.acceptClaim(claimB, hint);
  assert.ok(staleReadbackB);
  const claimC = state.beginClaim('task-c', 3);
  assert.ok(claimC);
  assert.equal(state.acceptReadback(staleReadbackB, hint), null, 'old task readback is stale after navigation');
  assert.equal(state.noteFor('task-b'), null);
  assert.equal(state.isSeen('task-b'), false);

  // Re-open task-b in a newer generation and complete its flow; an old task-c response cannot clobber it.
  const readbackC = state.acceptClaim(claimC, hint);
  const newClaimB = state.beginClaim('task-b', 4);
  assert.ok(newClaimB, 'new generation can claim again');
  const newReadbackB = state.acceptClaim(newClaimB, hint);
  assert.equal(state.acceptReadback(readbackC, { preference: 'venv_python_pytest', text: 'stale c' }), null);
  assert.equal(state.acceptReadback(newReadbackB, hint), hint.text);
  assert.equal(state.noteFor('task-b'), hint.text, 'new note survives the late old response');
  assert.equal(state.noteFor('task-c'), null);
});

test('invalidation drops late claim and readback, clears notes and seen, and lets a reopen claim again', () => {
  const state = new PythonRunnerHintState();
  const shownClaim = state.beginClaim('task-1', 1);
  const shownReadback = state.acceptClaim(shownClaim, hint);
  assert.equal(state.acceptReadback(shownReadback, hint), hint.text);

  const staleClaim = state.beginClaim('task-2', 1);
  const staleReadback = state.acceptClaim(staleClaim, hint);
  state.invalidate();

  assert.equal(state.noteFor('task-1'), null, 'visible note removed');
  assert.equal(state.isSeen('task-1'), false, 'seen reset');
  assert.equal(state.acceptClaim(staleClaim, hint), null, 'old claim dropped');
  assert.equal(state.acceptReadback(staleReadback, hint), null, 'old readback dropped');
  assert.equal(state.noteFor('task-2'), null, 'late response shows nothing');
  assert.equal(state.isSeen('task-2'), false, 'late response does not mark seen');

  const reopenedClaim = state.beginClaim('task-1', 2);
  assert.ok(reopenedClaim, 'invalidation allows a fresh claim on reopen');
  const reopenedReadback = state.acceptClaim(reopenedClaim, hint);
  assert.equal(state.acceptReadback(reopenedReadback, hint), hint.text);
  assert.equal(state.noteFor('task-1'), hint.text);
});

test('clearing a note keeps seen, while invalidation resets both', () => {
  const state = new PythonRunnerHintState();
  const claim = state.beginClaim('task-1', 1);
  const readback = state.acceptClaim(claim, hint);
  assert.equal(state.acceptReadback(readback, hint), hint.text);

  assert.equal(state.clearNote('task-1'), true);
  assert.equal(state.noteFor('task-1'), null);
  assert.equal(state.isSeen('task-1'), true, 'send/clear keeps seen');
  assert.equal(state.beginClaim('task-1', 1), null, 'cleared-but-seen session does not re-claim');

  state.invalidate();
  assert.equal(state.isSeen('task-1'), false);
  assert.ok(state.beginClaim('task-1', 1), 'invalidation re-enables claiming');
});

test('late response after invalidation does not clobber a new note', () => {
  const state = new PythonRunnerHintState();
  const oldClaim = state.beginClaim('task-1', 1);
  const oldReadback = state.acceptClaim(oldClaim, hint);
  state.invalidate();

  const newClaim = state.beginClaim('task-2', 2);
  const newReadback = state.acceptClaim(newClaim, { preference: 'venv_python_pytest', text: 'fresh hint' });
  assert.equal(state.acceptClaim(oldClaim, hint), null);
  assert.equal(state.acceptReadback(oldReadback, { preference: 'venv_python_pytest', text: 'old hint' }), null);
  assert.equal(state.acceptReadback(newReadback, { preference: 'venv_python_pytest', text: 'fresh hint' }), 'fresh hint');
  assert.equal(state.noteFor('task-2'), 'fresh hint');
  assert.equal(state.noteFor('task-1'), null);
});

test('cancel clears rejected pending tokens and cannot cancel stale or newer tokens', () => {
  const state = new PythonRunnerHintState();
  const shownClaim = state.beginClaim('shown', 1);
  const shownReadback = state.acceptClaim(shownClaim, hint);
  assert.equal(state.acceptReadback(shownReadback, hint), hint.text);

  const rejectedClaim = state.beginClaim('task-1', 1);
  assert.equal(state.cancel(rejectedClaim), true);
  const retryClaim = state.beginClaim('task-1', 1);
  assert.ok(retryClaim, 'retry after rejected claim');

  const rejectedReadback = state.acceptClaim(retryClaim, hint);
  assert.equal(state.cancel(rejectedReadback), true);
  const retryClaim2 = state.beginClaim('task-1', 1);
  assert.ok(retryClaim2, 'retry after rejected readback');
  assert.equal(state.cancel(shownReadback), false, 'stale token cannot cancel a new pending token');
  assert.equal(state.noteFor('shown'), hint.text, 'cancel keeps notes');
  assert.equal(state.isSeen('shown'), true, 'cancel keeps seen');

  const readback2 = state.acceptClaim(retryClaim2, hint);
  const newerClaim = state.beginClaim('task-1', 2);
  assert.ok(newerClaim);
  assert.equal(state.cancel(readback2), false, 'old generation token cannot cancel newer pending token');
  assert.equal(state.cancel(newerClaim), true, 'matching newer token can be cancelled');
  const reopened = state.beginClaim('task-1', 2);
  assert.ok(reopened, 'retry after cancelling newer token');
  const finalReadback = state.acceptClaim(reopened, hint);
  assert.equal(state.acceptReadback(finalReadback, hint), hint.text);

  state.invalidate();
  const afterInvalidate = state.beginClaim('task-2', 3);
  assert.ok(afterInvalidate);
  assert.equal(state.cancel(shownReadback), false, 'old epoch token cannot cancel a new pending token');
  assert.equal(state.cancel(afterInvalidate), true);
});

test('fixed typed hint validation and invalidation event name', () => {
  assert.equal(isPythonRunnerHint(hint), true);
  assert.equal(isPythonRunnerHint({ preference: 'venv_python_pytest', text: '' }), false);
  assert.equal(isPythonRunnerHint({ preference: 'system_python', text: 'x' }), false);
  assert.equal(isPythonRunnerHint(null), false);
  assert.equal(PYTHON_RUNNER_HINT_INVALIDATED_EVENT, 'pandacode-python-runner-hint-invalidated');
});
