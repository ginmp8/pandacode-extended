import test from 'node:test';
import assert from 'node:assert/strict';

const memory = new Map();
globalThis.localStorage = { getItem: key => memory.get(key) ?? null, setItem: (key, value) => memory.set(key, String(value)), removeItem: key => memory.delete(key) };
const { COUNCIL_KEY, COUNCIL_COMPOSITION_MODES, acceptsCouncilSnapshot, councilCompositionMode, councilCycleId, councilLedgerForCurrentCycle, summarizeCouncilUsage, newCouncilComposition, validateCouncilComposition, withCouncilComposition, seatVerdict, formatScore, finishedBelow, outOfTen, councilAsking, councilDefaults, councilNotice, councilProgress, councilRounds, councilForNewThreads, councilStateText, firstAndFinal, provisional, saveCouncilDefaults, scoreVerdict, setCouncilForNewThreads } = await import('../src/council.ts');
const { createPreviewArchitect } = await import('../src/preview-architect.ts');

test('composition derives all seven source modes and preserves the additive schema shape', () => {
  const direct = (botId) => ({ botId, mode: 'direct', required: true });
  const nested = botId => ({ botId, mode: 'nested', required: true, nested: { template: 'explicit_task', childCriteriaSource: 'architect', childReviewerCount: 2, target: 9, maxRounds: 3, escalation: 'always' } });
  const modes = [
    ['M1', true, []], ['M2', false, [direct('a')]], ['M3', true, [direct('a')]],
    ['M4', false, [nested('a')]], ['M5', true, [nested('a')]],
    ['M6', false, [direct('a'), nested('b')]], ['M7', true, [direct('a'), nested('b')]],
  ];
  assert.equal(COUNCIL_COMPOSITION_MODES.length, 7);
  for (const [expected, automatic, selected] of modes) {
    const composition = { ...newCouncilComposition(), automatic: { enabled: automatic, count: automatic ? 'auto' : 0 }, selected };
    assert.equal(councilCompositionMode(composition), expected);
  }
  const empty = newCouncilComposition();
  assert.equal(councilCompositionMode(empty), 'M1');
  assert.deepEqual(Object.keys(empty).sort(), ['automatic', 'criteria', 'criteriaSource', 'limits', 'schemaVersion', 'selected', 'strategy']);
  assert.equal(empty.schemaVersion, 1);
  assert.equal(empty.strategy, 'parallel');
  assert.deepEqual(Object.keys(withCouncilComposition({ target: 9, maxRounds: 10, reviewers: 0 }, empty).composition), Object.keys(empty));
});

test('composition validation accepts all strategy and source-mode combinations and rejects unknown strategies', () => {
  const composition = newCouncilComposition();
  assert.deepEqual(validateCouncilComposition(composition, 9), []);
  assert.match(validateCouncilComposition({ ...composition, limits: { ...composition.limits, maxEstimatedCostMicros: 0 } }, 9)[0], /positive whole number/);
  const direct = (botId) => ({ botId, mode: 'direct', required: true });
  const nested = botId => ({ botId, mode: 'nested', required: true, nested: { template: 'explicit_task', childCriteriaSource: 'architect', childReviewerCount: 2, target: 9, maxRounds: 3, escalation: 'always' } });
  const modes = [
    { automatic: { enabled: true, count: 'auto' }, selected: [] },
    { automatic: { enabled: false, count: 0 }, selected: [direct('a'), direct('b')] },
    { automatic: { enabled: true, count: 'auto' }, selected: [direct('a')] },
    { automatic: { enabled: false, count: 0 }, selected: [nested('a'), nested('b')] },
    { automatic: { enabled: true, count: 'auto' }, selected: [nested('a')] },
    { automatic: { enabled: false, count: 0 }, selected: [direct('a'), nested('b')] },
    { automatic: { enabled: true, count: 'auto' }, selected: [direct('a'), nested('b')] },
  ];
  for (const strategy of ['parallel', 'escalated', 'two_phase']) {
    for (const mode of modes) {
      assert.deepEqual(validateCouncilComposition({ ...composition, ...mode, strategy }, 9), [], `${strategy} with ${mode.selected.length} selected reviewers`);
    }
  }
  assert.match(validateCouncilComposition({ ...composition, strategy: 'unknown' }, 9).join(' '), /supported Council execution strategy/);
  // Nested Councils inherit S3, so a single child round cannot satisfy a
  // distinct independent second-phase challenge.
  const invalidNested = { botId: 'nested-single-round', mode: 'nested', required: true, nested: {
    template: 'explicit_task', childCriteriaSource: 'architect', childReviewerCount: 2,
    target: 9, maxRounds: 1, escalation: 'always',
  } };
  const invalidTwoPhase = { ...composition, strategy: 'two_phase',
    automatic: { enabled: true, count: 1 }, selected: [invalidNested] };
  assert.match(validateCouncilComposition(invalidTwoPhase, 9).join(' '), /at least 2 for the two-phase/);
  assert.deepEqual(validateCouncilComposition({ ...invalidTwoPhase,
    selected: [{ ...invalidNested, nested: { ...invalidNested.nested, maxRounds: 2 } }] }, 9), []);
  const selectedOnly = { ...composition, automatic: { enabled: false, count: 0 }, selected: [
    { botId: 'bot-a', mode: 'nested', required: true, nested: { template: 'explicit_task', childCriteriaSource: 'user', childReviewerCount: 2, target: 9, maxRounds: 3, escalation: 'on_trigger' } },
    { botId: 'bot-b', mode: 'direct', required: true },
  ], criteriaSource: 'user', criteria: [
    { id: 'security', lens: 'Security', description: 'Check the security boundary.', required: true, target: 9, evidenceRequired: true, source: 'user' },
  ] };
  assert.deepEqual(validateCouncilComposition(selectedOnly, 9), []);
  assert.match(validateCouncilComposition({ ...selectedOnly, selected: selectedOnly.selected.slice(0, 1) }, 9).join(' '), /At least 2 root reviewers/);
  const mandatory = { ...composition, automatic: { enabled: false, count: 0 },
    selected: [nested('native-a'), nested('native-b')], strategy: 'two_phase',
    limits: { ...composition.limits, maxLeafReviewsPerRound: 7 } };
  assert.match(validateCouncilComposition(mandatory, 9).join(' '), /At least 8 leaf reviews/);
  assert.deepEqual(validateCouncilComposition({ ...mandatory, limits: { ...mandatory.limits, maxLeafReviewsPerRound: 8 } }, 9), []);
  const optional = { ...mandatory, selected: mandatory.selected.map(reviewer => ({
    ...reviewer, nested: { ...reviewer.nested, escalation: 'on_trigger' },
  })) };
  assert.deepEqual(validateCouncilComposition({ ...optional, limits: { ...optional.limits, maxLeafReviewsPerRound: 1 } }, 9), []);
});

let nextId = 0;
const seat = (round, score, over = {}) => ({ id: `w${++nextId}`, status: score === undefined ? 'running' : 'completed', readOnly: true, createdAt: 100 * round, updatedAt: 100 * round + 50, council: { round, lens: `lens ${nextId}`, score: score ?? null, startedAt: 100 * round }, ...over });
const writer = (over = {}) => ({ id: `w${++nextId}`, status: 'completed', readOnly: false, createdAt: 10, updatedAt: 20, ...over });
const team = (workers, council = { target: 9, maxRounds: 3, reviewers: 0 }, extra = {}) => ({ workers, config: { council }, ...extra });
/** A snapshot carrying the status native sends: the webview reads it, never derives it. */
const native = (status, workers = [], council = { target: 9.5, maxRounds: 10, reviewers: 0 }) =>
  councilProgress(team(workers, council, { councilStatus: { round: 1, lowest: null, target: council.target, stale: false, notice: null, ...status } }));

test('rounds group the current cycle, oldest first, and drop unscored abandoned or older reviewers', () => {
  const rounds = councilRounds(team([
    seat(2, 9), seat(1, 8), seat(2, 7.5), seat(1, undefined, { abandoned: true, status: 'stopped' }), seat(1, 3, { createdAt: 5 }), writer({ createdAt: 500 }),
  ], undefined, { councilSince: 50 }));
  assert.deepEqual(rounds.map(round => round.number), [1, 2]);
  assert.equal(rounds[0].seats.length, 1);
  assert.equal(rounds[1].lowest, 7.5);
  assert.deepEqual(councilRounds({ workers: [writer()], config: {} }), []);
});

test('native ledger projection is pinned to the current root cycle and its correlated child cycles', () => {
  const root = 'session:200', child = 'child-session:9', old = 'session:100';
  const finding = (id, cycleId) => ({ id, cycleId, roundId: `${cycleId}:1`, seatId: `seat-${id}`, artifactDigest: `artifact-${id}`, criterionId: 'security', severity: 'high', category: 'Security', summary: id, evidenceRefs: [], locationStatus: 'missing' });
  const team = {
    sessionId: 'session', councilSince: 200,
    councilFindings: [finding('root', root), finding('child', child), finding('old', old)],
    councilFindingDispositions: [
      { findingId: 'root', disposition: 'addressed' }, { findingId: 'child', disposition: 'waived_by_authorized_human' }, { findingId: 'old', disposition: 'disputed' }, { findingId: 'orphan', disposition: 'addressed' },
    ],
    councilChildReceipts: [
      { rootCycleId: root, childCycleId: child }, { rootCycleId: old, childCycleId: 'old-child:1' },
    ],
    councilChildLeaves: [
      { rootCycleId: root, childCycleId: child, seatId: 'leaf', score: 9.4 },
      { rootCycleId: old, childCycleId: 'old-child:1', seatId: 'stale', score: 10 },
    ],
    councilCriterionOutcomes: [
      { rootCycleId: root, taskCycleId: root, outcome: { criterionId: 'root' } },
      { rootCycleId: root, taskCycleId: child, childCycleId: child, outcome: { criterionId: 'child' } },
      { rootCycleId: old, taskCycleId: old, outcome: { criterionId: 'old' } },
    ],
    councilReviewReceipts: [
      { cycleId: root, requestId: 'root' }, { cycleId: child, requestId: 'child' }, { cycleId: old, requestId: 'old' },
    ],
    councilUsage: [
      { rootCycleId: root, childCycleId: null, id: 'root' }, { rootCycleId: root, childCycleId: child, id: 'child' }, { rootCycleId: old, childCycleId: 'old-child:1', id: 'old' },
    ],
  };
  const projection = councilLedgerForCurrentCycle(team);
  assert.equal(projection.cycleId, root);
  assert.deepEqual(projection.findings.map(item => item.id), ['root', 'child']);
  assert.deepEqual(projection.findingDispositions.map(item => item.findingId), ['root', 'child']);
  assert.deepEqual(projection.childReceipts.map(item => item.childCycleId), [child]);
  assert.deepEqual(projection.childLeaves.map(item => item.seatId), ['leaf']);
  assert.deepEqual(projection.criterionOutcomes.map(item => item.outcome.criterionId), ['root', 'child']);
  assert.deepEqual(projection.reviewReceipts.map(item => item.requestId), ['root', 'child']);
  assert.deepEqual(projection.usage.map(item => item.id), ['root', 'child']);
});


test('usage rollup deduplicates native attempts and preserves unknown values and cost provenance', () => {
  const known = value => ({ status: 'measured', value });
  const row = (id, scope, inputTokens, costEstimate) => ({
    id, rootCycleId: 'root:1', childCycleId: scope === 'child' ? 'child:1' : null,
    attemptId: id, scope, elapsedMs: known(100), inputTokens, outputTokens: known(50),
    requestCount: known(1), costEstimate,
  });
  const priced = (amountMicros, currency = 'USD') => ({
    amountMicros, currency, pricingSource: 'Pinned pricing', pricingVersion: 'v1', calculatedAtMs: 300,
  });
  const root = row('root-attempt', 'root', known(1000), priced(120000));
  const child = row('child-attempt', 'child', known(2000), priced(80000));
  const totals = summarizeCouncilUsage([root, child, { ...child }]);
  assert.equal(totals.attempts, 2, 'duplicate native child usage must not create a third attempt');
  assert.equal(totals.duplicateAttempts, 1);
  assert.equal(totals.rootAttempts, 1);
  assert.equal(totals.childAttempts, 1);
  assert.deepEqual(totals.inputTokens, known(3000));
  assert.deepEqual(totals.reviewerElapsedMs, known(200));
  assert.deepEqual(totals.estimatedCostMicros, { status: 'calculated_estimated', value: 200000 });
  assert.equal(totals.currency, 'USD');
  assert.deepEqual(totals.pricingProvenance, ['Pinned pricing v1 @ 300']);
  const partial = summarizeCouncilUsage([root, row('missing', 'child', { status: 'unknown' }, null)]);
  assert.equal(partial.inputTokens.status, 'unknown');
  assert.equal(partial.estimatedCostMicros.status, 'unknown');
  assert.equal(partial.reviewerElapsedMs.value, 200, 'other independent measured fields remain usable');
  const crossCurrency = summarizeCouncilUsage([root, row('eur-child', 'child', known(0), priced(100000, 'EUR'))]);
  assert.equal(crossCurrency.estimatedCostMicros.status, 'unknown', 'never sum unmatched currencies');
  const conflicting = summarizeCouncilUsage([root, { ...root, inputTokens: known(99999) }]);
  assert.equal(conflicting.conflictingAttempts, 1);
  assert.equal(conflicting.inputTokens.status, 'unknown', 'conflicting duplicate data must not be arbitrarily chosen');
});

test('usage rollup preserves the least certain synthetic estimate provenance', () => {
  const measured = value => ({ status: 'measured', value });
  const row = (id, inputTokens) => ({
    id, rootCycleId: 'fixture-cycle', childCycleId: null, attemptId: id, scope: 'root',
    elapsedMs: measured(1), inputTokens, outputTokens: measured(0), requestCount: measured(1), costEstimate: null,
  });
  const first = row('fixture-measured', measured(2));
  const provider = row('fixture-provider', { status: 'provider_estimated', value: 3 });
  const calculated = row('fixture-calculated', { status: 'calculated_estimated', value: 4 });
  assert.deepEqual(summarizeCouncilUsage([first, provider]).inputTokens, { status: 'provider_estimated', value: 5 });
  const total = summarizeCouncilUsage([first, provider, calculated]);
  assert.deepEqual(total.inputTokens, { status: 'calculated_estimated', value: 9 });
  assert.deepEqual(total.outputTokens, measured(0));
  assert.deepEqual(total.requestCount, measured(3));
});

test('usage rollup rejects unsafe aggregate arithmetic without poisoning independent measured fields', () => {
  const measured = value => ({ status: 'measured', value });
  const row = (id, tokens) => ({
    id, rootCycleId: 'fixture-cycle', childCycleId: null, attemptId: id, scope: 'root',
    elapsedMs: measured(7), inputTokens: measured(tokens), outputTokens: measured(3),
    requestCount: measured(1), costEstimate: null,
  });
  const totals = summarizeCouncilUsage([row('fixture-max', Number.MAX_SAFE_INTEGER), row('fixture-one', 1)]);
  assert.deepEqual(totals.inputTokens, { status: 'unknown' });
  assert.deepEqual(totals.reviewerElapsedMs, measured(14));
  assert.deepEqual(totals.outputTokens, measured(6));
  assert.deepEqual(totals.requestCount, measured(2));
});

test('usage rollup treats invalid individual numeric fields as unknown and preserves measured zero', () => {
  const measured = value => ({ status: 'measured', value });
  const row = {
    id: 'fixture-zero', rootCycleId: 'fixture-cycle', childCycleId: null, attemptId: 'fixture-zero', scope: 'root',
    elapsedMs: measured(0), inputTokens: measured(0), outputTokens: measured(0), requestCount: measured(0), costEstimate: null,
  };
  const metrics = [
    ['elapsedMs', 'reviewerElapsedMs'], ['inputTokens', 'inputTokens'],
    ['outputTokens', 'outputTokens'], ['requestCount', 'requestCount'],
  ];
  for (const [, result] of metrics) assert.deepEqual(summarizeCouncilUsage([row])[result], measured(0));
  for (const invalid of [-1, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
    for (const [field, result] of metrics) {
      const totals = summarizeCouncilUsage([{ ...row, [field]: measured(invalid) }]);
      assert.deepEqual(totals[result], { status: 'unknown' }, `${field}: ${invalid}`);
      for (const [, independent] of metrics) {
        if (independent !== result) assert.deepEqual(totals[independent], measured(0));
      }
    }
  }
});

test('usage rollup rejects overflowing same-currency synthetic cost but retains valid provenance', () => {
  const measured = value => ({ status: 'measured', value });
  const row = (id, amountMicros, pricingVersion, calculatedAtMs) => ({
    id, rootCycleId: 'fixture-cycle', childCycleId: null, attemptId: id, scope: 'root',
    elapsedMs: measured(1), inputTokens: measured(2), outputTokens: measured(0), requestCount: measured(1),
    costEstimate: { amountMicros, currency: 'USD', pricingSource: 'Fixture estimate', pricingVersion, calculatedAtMs },
  });
  const totals = summarizeCouncilUsage([
    row('fixture-cost-max', Number.MAX_SAFE_INTEGER, 'v1', 300),
    row('fixture-cost-one', 1, 'v2', 301),
  ]);
  assert.deepEqual(totals.estimatedCostMicros, { status: 'unknown' });
  assert.equal(totals.currency, 'USD');
  assert.deepEqual(totals.pricingProvenance, ['Fixture estimate v1 @ 300', 'Fixture estimate v2 @ 301']);
  assert.deepEqual(totals.inputTokens, measured(4));
});

test('snapshot updates require the active session, non-older cycle, and non-older revision', () => {
  const current = { sessionId: 'session', revision: 8, councilSince: 200 };
  assert.equal(councilCycleId(current), 'session:200');
  assert.equal(acceptsCouncilSnapshot({ ...current, revision: 9 }, current, 'session'), true, 'newer revision in the same cycle');
  assert.equal(acceptsCouncilSnapshot({ ...current, councilFindings: [] }, current, 'session'), true, 'same revision may carry a refreshed projection');
  assert.equal(acceptsCouncilSnapshot({ ...current, revision: 12, councilSince: 100 }, current, 'session'), false, 'a larger revision cannot revive an earlier cycle');
  assert.equal(acceptsCouncilSnapshot({ ...current, revision: 7 }, current, 'session'), false, 'older revision');
  assert.equal(acceptsCouncilSnapshot({ ...current, sessionId: 'other' }, current, 'session'), false, 'wrong task');
  assert.equal(acceptsCouncilSnapshot({ ...current, revision: 9, councilSince: 300 }, current, 'session'), true, 'newer cycle and revision');
});

test('a scored seat stays in its round even if abandoned', () => {
  const [round] = councilRounds(team([seat(1, 8.4, { abandoned: true }), seat(1, 9)]));
  assert.equal(round.seats.length, 2);
  assert.equal(round.lowest, 8.4);
});

test("native's councilStatus is the only state; the rounds still come from the workers", () => {
  assert.equal(councilProgress({ workers: [], config: {} }), null, 'no council, no progress');
  const progress = native({ state: 'fixing', lowest: 9, target: 9, stale: true }, [seat(1, 9), seat(1, 9.5)], { target: 9, maxRounds: 3, reviewers: 0 });
  assert.equal(progress.state, 'fixing', 'native saw an edit the webview cannot, like the lead\'s own');
  assert.equal(progress.rounds.length, 1);
  const unsent = councilProgress(team([seat(1, 8), seat(1, 9)]));
  assert.equal(unsent.state, 'waiting', 'the app never derives a state native did not send');
  assert.equal(unsent.rounds.length, 1, 'its rounds still show');
});

test('state text reads as the design says', () => {
  const text = (status, council) => councilStateText(native(status, [], council));
  assert.equal(text({ state: 'waiting', round: 0 }), 'Waiting for reviewers');
  assert.equal(text({ state: 'reviewing', round: 2 }), 'Round 2 of 10 · reviewing');
  assert.equal(text({ state: 'reviewing', round: 2 }, { target: 9.5, maxRounds: 25, reviewers: 0 }), 'Round 2 of 25 · reviewing');
  assert.equal(text({ state: 'dispatch', round: 2 }), 'Round 2 of 10 · waiting for the lead');
  assert.equal(text({ state: 'fixing', lowest: 8 }), 'Round 1 of 10 · fixing');
  assert.equal(text({ state: 'fixing', round: 3, lowest: 8.3, stale: true }), 'Round 3 of 10 · fixing', 'a stale round below target is the normal fixing loop');
  assert.equal(text({ state: 'fixing', lowest: 9.5, stale: true }), 'Changed after passing at 9.5: fixing');
  assert.equal(text({ state: 'passed', lowest: 9.5 }), 'Passed at 9.5');
  assert.equal(text({ state: 'blocked', round: 0, lowest: null }), 'Council blocked · review required');
  assert.equal(text({ state: 'blocked', round: 2, lowest: 9.5 }), 'Blocked · round 2 of 10');
  assert.equal(text({ state: 'failed', round: 2 }), 'Review failed · round 2 of 10');
  assert.equal(text({ state: 'inconclusive', round: 2 }), 'Review inconclusive · round 2 of 10');
  assert.equal(text({ state: 'stale', round: 2 }), 'Review stale · a fresh verified round is required');
  assert.doesNotMatch(text({ state: 'blocked', round: 2, lowest: 9.5 }), /Passed/);
  assert.equal(text({ state: 'limit', lowest: 8.7, round: 3 }), 'Stopped at round limit (3 of 10)', 'used of the limit');
  const edited = text({ state: 'limit', lowest: 9.5, round: 3, stale: true });
  assert.equal(edited, 'Stopped at round limit: changed after passing at 9.5 (3 of 10)');
  assert.doesNotMatch(edited, /9\.5 of 9\.5/);
});

test('a team that is not running never reads as reviewing or fixing', () => {
  const text = (status, run) => councilStateText(native(status), run);
  const open = { state: 'dispatch', round: 2, lowest: 8.3 };
  assert.equal(text(open, { status: 'paused' }), 'Paused · round 2 of 10 · lowest so far 8.3 · target 9.5');
  assert.equal(text(open, { status: 'paused', error: 'Team stopped. Resume explicitly to retry unfinished work.' }), 'Stopped · round 2 of 10 · lowest so far 8.3 · target 9.5');
  assert.equal(text(open, { status: 'interrupted' }), 'Interrupted · round 2 of 10 · lowest so far 8.3 · target 9.5');
  assert.equal(text(open, { status: 'failed' }), 'Failed · round 2 of 10 · lowest so far 8.3 · target 9.5');
  assert.equal(text({ state: 'fixing', lowest: 8.8 }, { status: 'completed' }), 'Finished below target', 'the footer carries the numbers');
  assert.equal(text({ state: 'reviewing' }, { status: 'completed' }), 'Finished before any score');
  assert.equal(text({ state: 'passed', lowest: 9.5 }, { status: 'completed' }), 'Passed at 9.5', 'a settled state stays as it is');
  assert.equal(text({ state: 'waiting', round: 0 }, { status: 'running' }), 'Waiting for reviewers');
  assert.equal(text({ state: 'waiting', round: 0 }, { status: 'completed' }), 'No changes to review yet');
  assert.equal(text({ state: 'waiting', round: 0 }, { status: 'paused' }), 'Paused before the first round');
});

test("a round's lowest is so far only while native is still on that round", () => {
  const workers = [seat(1, 8.3), seat(1, 9), seat(2, 9.2), seat(2, undefined)];
  const progress = native({ state: 'reviewing', round: 2, lowest: 9.2 }, workers);
  assert.equal(provisional(progress, progress.rounds[1]), true);
  assert.equal(provisional(progress, progress.rounds[0]), false, 'round 1 is a result');
  assert.equal(provisional(native({ state: 'fixing', round: 2, lowest: 9.2 }, workers), progress.rounds[1]), false);
});

test("asking is exactly native's state 'asking'; its score lives in native's notice", () => {
  const refusal = 'Council round 3: lowest 8.3, target 9.5. Fix the blockers with workers, then dispatch a new round with councilLens.';
  const notice = 'The lead is asking how to continue: lowest score 8.3, target 9.5, after round 3.';
  const asking = native({ state: 'asking', round: 3, lowest: 8.3, notice });
  assert.equal(councilAsking(asking.status), true);
  assert.equal(councilStateText(asking, { status: 'ready', error: refusal }), 'Needs you', 'the score is not said twice');
  assert.equal(councilNotice({ councilStatus: asking.status }), notice);
  assert.equal(councilNotice({ councilStatus: { ...asking.status, notice: null } }), 'The lead is asking how to continue.', 'a fallback, never the refusal');
  const fixing = native({ state: 'fixing', round: 3, lowest: 8.3 });
  assert.equal(councilAsking(fixing.status), false, 'a refusal-shaped error alone asks nothing');
  assert.equal(councilNotice({ councilStatus: fixing.status }), null);
  const paused = native({ state: 'fixing', round: 3, lowest: 8.3, notice: 'Council has not passed yet: 8.3 of 9.5.' });
  assert.equal(councilNotice({ councilStatus: paused.status }), 'Council has not passed yet: 8.3 of 9.5.', 'a refusal outside asking is shown as its notice too');
  assert.equal(councilStateText(native({ state: 'accepted', round: 3, lowest: 8.3 })), 'Accepted at 8.3');
});

test('a score reads against the target in words and tone, never success below it', () => {
  assert.deepEqual(scoreVerdict(8.25, 9.5), { text: 'Scored 8.3 · below 9.5', tone: 'below' });
  assert.deepEqual(scoreVerdict(9.5, 9.5), { text: 'Scored 9.5 · at target', tone: 'at' });
  assert.deepEqual(scoreVerdict(8.3, undefined), { text: 'Scored 8.3', tone: '' }, 'no target known (Council off): neutral');
});

test('defaults are remembered and validated on read, field by field', () => {
  memory.clear();
  assert.deepEqual(councilDefaults(), { target: 9, maxRounds: 10, reviewers: 0 });
  saveCouncilDefaults({ target: 9.5, maxRounds: 25, reviewers: 3 });
  assert.deepEqual(councilDefaults(), { target: 9.5, maxRounds: 25, reviewers: 3 });
  memory.set(COUNCIL_KEY, JSON.stringify({ target: 9.5, maxRounds: 0, reviewers: 3 }));
  assert.deepEqual(councilDefaults(), { target: 9.5, maxRounds: 10, reviewers: 3 }, 'a value not offered falls back to the default');
  memory.set(COUNCIL_KEY, JSON.stringify({ target: 42, maxRounds: 5, reviewers: 'many' }));
  assert.deepEqual(councilDefaults(), { target: 9, maxRounds: 5, reviewers: 0 });
  memory.set(COUNCIL_KEY, '{broken');
  assert.deepEqual(councilDefaults(), { target: 9, maxRounds: 10, reviewers: 0 });
  memory.set(COUNCIL_KEY, 'null');
  assert.deepEqual(councilDefaults(), { target: 9, maxRounds: 10, reviewers: 0 });
  saveCouncilDefaults({ target: 7, maxRounds: 10, reviewers: 0 });
  assert.equal(councilDefaults().target, 7, 'a target of 7 is offered');
});

test('"Turn on for new threads" is remembered with the defaults, and saving defaults keeps it', () => {
  memory.clear();
  assert.equal(councilForNewThreads(), false, 'off unless chosen');
  setCouncilForNewThreads(true);
  saveCouncilDefaults({ target: 8.5, maxRounds: 5, reviewers: 2 });
  assert.equal(councilForNewThreads(), true);
  assert.deepEqual(councilDefaults(), { target: 8.5, maxRounds: 5, reviewers: 2 });
  setCouncilForNewThreads(false);
  assert.equal(councilForNewThreads(), false);
  assert.equal(councilDefaults().target, 8.5, 'turning it off keeps the defaults');
});

test("the preview's pending setup keeps the thread's newest council, like native with_council", t => {
  memory.clear();
  const previous = { window: globalThis.window };
  globalThis.window = { setTimeout: () => 0, clearTimeout() {} };
  t.after(() => { globalThis.window = previous.window; });
  const parent = { id: 'parent', title: 'New conversation', status: 'idle', taskStage: 'pending', archived: false, provider: 'codex', model: 'sample-model', reasoningEffort: null, updatedAt: 0 };
  const api = createPreviewArchitect({
    parent(id) { if (id !== 'parent') throw Error('Task not found'); return parent; },
    assertIdle() {}, append: (sessionId, role, content) => ({ id: 1, sessionId, role, content, createdAt: 0 }),
    finishTiming() {}, finishChanges() {}, nextMessageId: () => 1, models: () => [{ id: 'sample-model' }], emit() {}, agent() {},
  });
  const setup = { auto: true, workers: [], maxParallel: 0, maxRounds: 8, maxAssignments: 24, workspace: 'shared', summaryLimit: 3072 };
  api.configure('parent', setup);
  api.setCouncil('parent', { target: 9, maxRounds: 3, reviewers: 0 });
  api.start('parent', 'Build it');
  api.configure('parent', { ...setup, maxParallel: 2 });
  api.setCouncil('parent', { target: 8, maxRounds: 3, reviewers: 0 });
  const paused = api.control('parent', 'pause');
  assert.equal(paused.config.maxParallel, 2, 'the pending setup applied');
  assert.deepEqual(paused.config.council, { target: 8, maxRounds: 3, reviewers: 0 }, 'and the council set during the run survived it');
});

test("first-vs-final reads each lens's first score this cycle and its latest", () => {
  const lens = (round, name, score) => seat(round, score, { council: { round, lens: name, score, startedAt: 100 * round } });
  const rounds = councilRounds(team([lens(1, 'Correctness', 8.3), lens(1, 'Security', 9.1), lens(2, 'Correctness', 9.5), lens(2, 'Speed', 9.7), lens(2, 'Security', undefined)]));
  assert.deepEqual(firstAndFinal(rounds), [
    { lens: 'Correctness', first: 8.3, final: 9.5 },
    { lens: 'Security', first: 9.1, final: 9.1 },
    { lens: 'Speed', first: 9.7, final: 9.7 },
  ]);
});

test('every score and target reads with one decimal, in columns and in words', () => {
  assert.equal(formatScore(9), '9.0');
  assert.equal(formatScore(8.25), '8.3');
  assert.equal(formatScore(10), '10.0');
  assert.equal(outOfTen(9.6, 9.5), '9.6 out of 10 (target 9.5)');
  assert.equal(outOfTen(9, 9), '9.0 out of 10 (target 9.0)');
});

test('finished below target: a team done with the work under target and nothing running or asked', () => {
  const below = native({ state: 'fixing', lowest: 8.8 });
  assert.equal(finishedBelow(below, { status: 'completed' }), true);
  assert.equal(finishedBelow(below, { status: 'running' }), false, 'still running');
  assert.equal(finishedBelow(native({ state: 'passed', lowest: 9.5 }), { status: 'completed' }), false, 'passed');
  assert.equal(finishedBelow(native({ state: 'asking', lowest: 8.8 }), { status: 'completed' }), false, 'asking is not finished');
  assert.equal(finishedBelow(native({ state: 'fixing', lowest: 9.6, stale: true }), { status: 'completed' }), false, 'changed after passing is its own end');
});

test('seat verdicts: at target everywhere, and only a complete round\'s lowest warns', () => {
  const low = seat(1, 8.3), mid = seat(1, 8.8), high = seat(1, 9.6), open = seat(2, 8.1), pending = seat(2);
  const status = (state, round) => ({ state, round, lowest: 8.1, target: 9.5, stale: false, notice: null });
  const snapshot = (state, round) => team([low, mid, high, open, pending], { target: 9.5, maxRounds: 10, reviewers: 0 }, { councilSince: 0, councilStatus: status(state, round) });
  const done = snapshot('fixing', 2);
  assert.equal(seatVerdict(done, high).tone, 'at');
  assert.equal(seatVerdict(done, low).tone, 'below', "round 1's lowest");
  assert.equal(seatVerdict(done, mid).tone, '', 'below target, not the lowest: neutral');
  assert.match(seatVerdict(done, mid).text, /below 9.5/, 'still says below in words');
  assert.equal(seatVerdict(done, open).tone, 'below', 'round 2, complete');
  assert.equal(seatVerdict(snapshot('reviewing', 2), open).tone, '', 'an open round\'s lowest waits');
  assert.equal(seatVerdict(done, pending), null, 'no score yet');
  // The target is native's when it has one.
  assert.equal(seatVerdict(team([mid], { target: 9.5, maxRounds: 10, reviewers: 0 }, { councilStatus: { ...status('fixing', 1), target: 8.5 } }), mid).tone, 'at');
});
test('historical reviewer claims keep authenticated prior same-task cycles without leaking cross-task or forged history', () => {
  const unverified = { evidenceVerified: false, locationVerified: false, verifiedEvidenceRefs: [] };
  const team = {
    sessionId: 'review-root', councilSince: 47,
    councilHistoricalReportedFindings: [
      { cycleId: 'review-root:47', id: 'same-cycle', title: '<img src=x>' },
      { cycleId: 'review-root:46', id: 'prior-cycle', title: 'Unverified', ...unverified },
      { cycleId: 'foreign-root:46', id: 'foreign-claim', title: 'Foreign', ...unverified },
      { cycleId: 'review-root:48', id: 'future-claim', title: 'Future', ...unverified },
      { cycleId: 'review-root:045', id: 'malformed-claim', title: 'Noncanonical', ...unverified },
      { cycleId: 'review-root:45', id: 'fake-verified', title: 'Forged evidence', ...unverified, evidenceVerified: true },
      { cycleId: 'review-root:44', id: 'fake-ref', title: 'Forged ref', ...unverified, verifiedEvidenceRefs: ['untrusted'] },
    ],
  };
  assert.deepEqual(councilLedgerForCurrentCycle(team).historicalReportedFindings?.map(item => item.id),
    ['same-cycle', 'prior-cycle']);
});
test('current unverified reviewer reports do not leak across task cycles', () => {
  const team = {
    sessionId: 'task-A', councilSince: 75,
    councilReportedFindings: [
      { cycleId: 'task-A:75', id: 'current-claim', title: 'Claim' },
      { cycleId: 'task-B:75', id: 'other-task', title: 'Foreign' },
      { cycleId: 'task-A:74', id: 'old-cycle', title: 'Stale' },
    ],
  };
  assert.deepEqual(councilLedgerForCurrentCycle(team).reportedFindings?.map(claim => claim.id), ['current-claim']);
});
