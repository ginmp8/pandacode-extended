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

test('same-session explicit reopen revalidates an unchanged hint once without starting a second claim', () => {
  const state = new PythonRunnerHintState();
  const claim = state.beginClaim('task-1', 1);
  const readback = state.acceptClaim(claim, hint);
  assert.equal(state.acceptReadback(readback, hint), hint.text);

  const revalidate = state.beginRevalidation('task-1', 2);
  assert.ok(revalidate);
  assert.equal(revalidate.phase, 'readback');
  assert.equal(state.noteFor('task-1'), null, 'cached hint is hidden while native readback is pending');
  assert.equal(state.isSeen('task-1'), true, 'seen suppression is kept during revalidation');
  assert.equal(state.beginClaim('task-1', 2), null, 'reopen does not start another claim');
  assert.equal(state.noteFor('task-1'), null, 'claim attempt during revalidation keeps the hint hidden');

  assert.equal(state.acceptReadback(revalidate, hint), hint.text);
  assert.equal(state.noteFor('task-1'), hint.text, 'valid native readback restores the exact typed hint');
  assert.equal(state.isSeen('task-1'), true);
  assert.equal(state.beginClaim('task-1', 2), null, 'restored hint is not claimed again');
});

test('changed-scope readback None drops the cached hint and never claims again', () => {
  const state = new PythonRunnerHintState();
  const claim = state.beginClaim('task-1', 1);
  const readback = state.acceptClaim(claim, hint);
  assert.equal(state.acceptReadback(readback, hint), hint.text);

  const revalidate = state.beginRevalidation('task-1', 2);
  assert.ok(revalidate);
  assert.equal(state.noteFor('task-1'), null);

  assert.equal(state.acceptReadback(revalidate, null), null, 'None readback shows nothing');
  assert.equal(state.noteFor('task-1'), null, 'stale cached hint is dropped on changed scope');
  assert.equal(state.isSeen('task-1'), true, 'seen remains so the scope cannot re-claim');
  assert.equal(state.beginClaim('task-1', 2), null, 'no duplicate claim after None');
  assert.equal(state.beginRevalidation('task-1', 2), null, 'nothing cached is left to revalidate');
  assert.equal(state.noteFor('task-1'), null, 'later reopen or repaint keeps the hint hidden');
});

test('invalid readback during revalidation drops the cached hint while keeping seen', () => {
  const state = new PythonRunnerHintState();
  const claim = state.beginClaim('task-1', 1);
  const readback = state.acceptClaim(claim, hint);
  assert.equal(state.acceptReadback(readback, hint), hint.text);

  const revalidate = state.beginRevalidation('task-1', 2);
  assert.ok(revalidate);
  assert.equal(state.acceptReadback(revalidate, { preference: 'venv_python_pytest', text: '   ' }), null);
  assert.equal(state.noteFor('task-1'), null);
  assert.equal(state.isSeen('task-1'), true);
  assert.equal(state.beginClaim('task-1', 2), null);
});

test('invalidation and clearNote during pending revalidation drop the late readback', () => {
  const invalidated = new PythonRunnerHintState();
  const invalidatedClaim = invalidated.beginClaim('task-1', 1);
  const invalidatedReadback = invalidated.acceptClaim(invalidatedClaim, hint);
  assert.equal(invalidated.acceptReadback(invalidatedReadback, hint), hint.text);
  const staleRevalidation = invalidated.beginRevalidation('task-1', 2);
  assert.ok(staleRevalidation);
  assert.equal(invalidated.noteFor('task-1'), null);
  invalidated.invalidate();
  assert.equal(invalidated.acceptReadback(staleRevalidation, hint), null, 'old epoch revalidation is dropped');
  assert.equal(invalidated.noteFor('task-1'), null, 'late readback cannot restore an invalidated hint');
  assert.equal(invalidated.isSeen('task-1'), false);

  const cleared = new PythonRunnerHintState();
  const clearedClaim = cleared.beginClaim('task-2', 1);
  const clearedReadback = cleared.acceptClaim(clearedClaim, hint);
  assert.equal(cleared.acceptReadback(clearedReadback, hint), hint.text);
  const clearedRevalidation = cleared.beginRevalidation('task-2', 2);
  assert.ok(clearedRevalidation);
  assert.equal(cleared.noteFor('task-2'), null);
  assert.equal(cleared.clearNote('task-2'), true);
  assert.equal(cleared.noteFor('task-2'), null);
  assert.equal(cleared.isSeen('task-2'), true);
  assert.equal(cleared.acceptReadback(clearedRevalidation, hint), null, 'cleared pending revalidation is dropped');
  assert.equal(cleared.noteFor('task-2'), null, 'late readback cannot restore a cleared hint');
  assert.equal(cleared.beginClaim('task-2', 2), null, 'cleared-but-seen session does not claim again');
  assert.equal(cleared.beginRevalidation('task-2', 2), null, 'no cached note remains to revalidate');
});

test('cancel during pending revalidation removes the token and cached hint', () => {
  const state = new PythonRunnerHintState();
  const claim = state.beginClaim('task-1', 1);
  const readback = state.acceptClaim(claim, hint);
  assert.equal(state.acceptReadback(readback, hint), hint.text);

  const revalidate = state.beginRevalidation('task-1', 2);
  assert.ok(revalidate);
  assert.equal(state.cancel(revalidate), true);
  assert.equal(state.noteFor('task-1'), null);
  assert.equal(state.isSeen('task-1'), true);
  assert.equal(state.acceptReadback(revalidate, hint), null);
  assert.equal(state.noteFor('task-1'), null);
  assert.equal(state.beginClaim('task-1', 2), null);
});

test('replaced revalidation token makes the earlier response stale', () => {
  const state = new PythonRunnerHintState();
  const claim = state.beginClaim('task-1', 1);
  const readback = state.acceptClaim(claim, hint);
  assert.equal(state.acceptReadback(readback, hint), hint.text);

  const first = state.beginRevalidation('task-1', 2);
  const second = state.beginRevalidation('task-1', 3);
  assert.ok(first);
  assert.ok(second);
  assert.equal(state.acceptReadback(first, hint), null, 'replaced revalidation token is stale');
  assert.equal(state.noteFor('task-1'), null, 'newer pending revalidation stays hidden');
  assert.equal(state.acceptReadback(second, hint), hint.text);
  assert.equal(state.noteFor('task-1'), hint.text);
});

test('fixed typed hint validation and invalidation event name', () => {
  assert.equal(isPythonRunnerHint(hint), true);
  assert.equal(isPythonRunnerHint({ preference: 'venv_python_pytest', text: '' }), false);
  assert.equal(isPythonRunnerHint({ preference: 'system_python', text: 'x' }), false);
  assert.equal(isPythonRunnerHint(null), false);
  assert.equal(PYTHON_RUNNER_HINT_INVALIDATED_EVENT, 'pandacode-python-runner-hint-invalidated');
});
