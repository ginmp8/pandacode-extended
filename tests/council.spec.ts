import { expect, test, type Page } from '@playwright/test';

const button = (page: Page) => page.locator('.composer-council-button');
const panel = (page: Page) => page.locator('.council-panel');
const toggle = (page: Page) => panel(page).getByRole('switch', { name: 'Council' });
/** Eligible reviewer identities, excluding the current task executor and unavailable bots. */
const eligibleReviewers = (page: Page) => panel(page).locator('.council-bots input[data-reviewer-bot]:not(:disabled)');
const option = (page: Page, field: string, name: string) => panel(page).locator(`[data-field="${field}"]`).getByRole('button', { name, exact: true });
type ReviewerFixture = { ids: string[]; bots: { id: string; name: string; role: string; provider: string; model: string; paused: boolean; skills?: string[]; available?: boolean; reason?: string; skillIssues?: { id: string; reason: string }[]; skillPreflightError?: string | null; skillPreflightFatal?: boolean }[] };

// The first paint can be slow on a busy machine; what is under test is what happens after it.
test.setTimeout(60_000);

/** Records every architect_set_council; `refuse` makes the mock refuse a command, like a native error. */
async function open(page: Page, url = '/', refuse: Record<string, string> = {}, delay = 0, delaySession = '', slow: Record<string, number> = {}, reviewers?: ReviewerFixture): Promise<void> {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const body = (await response.text()).replace(/switch\s*\(command\)\s*\{/, `
      if (command === 'architect_set_council') (window.__councilCalls ??= []).push(structuredClone(args.council));
      if (command === 'architect_start') {
        (window.__councilStarts ??= []).push(args.text);
        (window.__councilStartSessionIds ??= []).push(args.sessionId);
      }
      if (command === 'architect_council_accept') (window.__councilAccepts ??= []).push(args.sessionId);
      if (command === 'architect_set_council' && ${delay} && (!${JSON.stringify(delaySession)} || args.sessionId === ${JSON.stringify(delaySession)})) await new Promise(done => setTimeout(done, ${delay}));
      if (${JSON.stringify(slow)}[command]) await new Promise(done => setTimeout(done, ${JSON.stringify(slow)}[command]));
      if (window.__hold?.[command]) { window.__heldCommand = command; await window.__hold[command]; }
      if (${JSON.stringify(refuse)}[command]) throw new Error(${JSON.stringify(refuse)}[command]);
      if (command === 'architect_get' && ${Boolean(reviewers)}) {
        const team = architect.get(args.sessionId);
        if (team?.config.council) team.config.council.reviewerBotIds = ${JSON.stringify(reviewers?.ids ?? [])};
        return team;
      }
      if (command === 'architect_council_reviewer_options' && ${Boolean(reviewers)}) return ${JSON.stringify(reviewers?.bots ?? [])};
      switch (command) {
    `);
    await route.fulfill({ response, body });
  });
  await page.goto(url);
  await expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeVisible({ timeout: 30_000 });
}
const calls = (page: Page) => page.evaluate(() => (window as any).__councilCalls ?? []);
const strip = (page: Page) => page.locator('#composer .council-strip');
const disclosure = (page: Page) => strip(page).locator('.council-strip-toggle');
const ready = (page: Page) => expect(page.locator('html')).toHaveAttribute('data-ready', '');
/** Past the quiet window after the thread and its actual team have shown. The tray can precede the team snapshot. */
const settle = async (page: Page) => { await expect(button(page)).toBeVisible(); await expect(strip(page)).toBeVisible(); await ready(page); await page.waitForTimeout(700); };

// One describe, so the WebKit config's title grep can select every Council test.
test.describe('Council', () => {
test('schema v1 derives all seven modes and keeps each bot branch draft when modes change', async ({ page }) => {
  // Exercise all seven mode transitions without dropping coverage on slower CI hosts.
  test.setTimeout(120_000);
  const reviewers: ReviewerFixture = { ids: [], bots: [
    { id: 'reviewer-a', name: 'Reviewer A', role: 'Reviewer', provider: 'codex', model: 'gpt-6', paused: false, available: true },
    { id: 'reviewer-b', name: 'Reviewer B', role: 'Reviewer', provider: 'claude', model: 'sonnet', paused: false, available: true },
  ] };
  await open(page, '/?council=composition', {}, 0, '', {}, reviewers);
  await settle(page);
  await button(page).click();
  await expect(panel(page).getByRole('checkbox', { name: 'Use a schema v1 composition plan' })).toBeChecked();
  await expect(panel(page).locator('.council-composition-bot').first()).toBeVisible();
  const current = async (id: string) => expect(panel(page).locator(`[data-composition-mode="${id}"]`)).toHaveAttribute('aria-current', 'true');
  await expect(panel(page).locator('.council-composition-modes li')).toHaveCount(7);
  await current('M1');
  await panel(page).getByRole('checkbox', { name: 'Include selected bot reviewers' }).check();
  await panel(page).locator('[data-composition-bot="reviewer-a"]').check();
  await current('M3');
  await panel(page).getByRole('checkbox', { name: 'Include automatic Architect reviewers' }).uncheck();
  await current('M2');
  await panel(page).locator('[data-composition-reviewer-mode="reviewer-a"]').selectOption('nested');
  await current('M4');
  await panel(page).locator('[data-composition-nested="target"][data-bot-id="reviewer-a"]').fill('8.5');
  await panel(page).getByRole('checkbox', { name: 'Include automatic Architect reviewers' }).check();
  await current('M5');
  await panel(page).getByRole('checkbox', { name: 'Include selected bot reviewers' }).uncheck();
  await current('M1');
  await panel(page).getByRole('checkbox', { name: 'Include selected bot reviewers' }).check();
  await current('M5');
  await expect(panel(page).locator('[data-composition-nested="target"][data-bot-id="reviewer-a"]')).toHaveValue('8.5');
  await panel(page).locator('[data-composition-bot="reviewer-b"]').check();
  await panel(page).locator('[data-composition-reviewer-mode="reviewer-b"]').selectOption('direct');
  await current('M7');
  await panel(page).getByRole('checkbox', { name: 'Include automatic Architect reviewers' }).uncheck();
  await current('M6');
  await panel(page).locator('[data-composition-reviewer-mode="reviewer-a"]').selectOption('direct');
  await current('M2');
  await panel(page).getByRole('checkbox', { name: 'Include automatic Architect reviewers' }).check();
  await current('M3');
  await panel(page).locator('[data-composition-reviewer-mode="reviewer-a"]').selectOption('nested');
  await expect(panel(page).locator('[data-composition-nested="target"][data-bot-id="reviewer-a"]')).toHaveValue('8.5');
  await panel(page).getByRole('button', { name: 'Apply composition' }).click();
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThan(0);
  const applied = (await calls(page)).at(-1);
  expect(applied.composition.schemaVersion).toBe(1);
  expect(applied.composition.selected).toEqual(expect.arrayContaining([
    expect.objectContaining({ botId: 'reviewer-a', mode: 'nested', required: true, nested: expect.objectContaining({ target: 8.5 }) }),
    expect.objectContaining({ botId: 'reviewer-b', mode: 'direct', required: true }),
  ]));
});

test('criterion IDs keep sequential keystrokes in the applied composition', async ({ page }) => {
  await open(page, '/?council=composition');
  await settle(page);
  await button(page).click();
  const editor = panel(page).locator('.council-composition-editor');
  await editor.locator('[data-composition-criteria-source]').selectOption('user');
  await editor.getByRole('button', { name: 'Add user criterion' }).click();
  const idField = editor.locator('[data-composition-criterion="id"]').first();
  await expect(idField).toBeVisible();
  const initialId = await idField.inputValue();
  await idField.evaluate(node => {
    const input = node as HTMLInputElement;
    input.focus();
    input.setSelectionRange(input.value.length, input.value.length);
  });
  await page.keyboard.type('-typed');
  const finalId = initialId + '-typed';
  await expect(idField).toHaveValue(finalId);
  await idField.evaluate(node => node.blur());
  await expect(idField).toHaveValue(finalId);
  const apply = editor.getByRole('button', { name: 'Apply composition' });
  await expect(apply).toBeEnabled();
  await apply.click();
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThan(0);
  const applied = (await calls(page)).at(-1);
  expect(applied.composition.criteria).toEqual(expect.arrayContaining([expect.objectContaining({ id: finalId })]));
});

test('applying a composition while a criterion field is focused preserves the click', async ({ page }) => {
  await open(page, '/?council=composition');
  await settle(page);
  await button(page).click();
  const editor = panel(page).locator('.council-composition-editor');
  await editor.locator('[data-composition-criteria-source]').selectOption('user');
  await editor.getByRole('button', { name: 'Add user criterion' }).click();
  const idField = editor.locator('[data-composition-criterion="id"]').first();
  const initialId = await idField.inputValue();
  await idField.focus();
  await idField.evaluate(node => {
    const input = node as HTMLInputElement;
    input.setSelectionRange(input.value.length, input.value.length);
  });
  await page.keyboard.type('-clicked');
  const finalId = initialId + '-clicked';
  await expect(idField).toHaveValue(finalId);
  await editor.getByRole('button', { name: 'Apply composition' }).click();
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThan(0);
  const applied = (await calls(page)).at(-1);
  expect(applied.composition.criteria).toEqual(expect.arrayContaining([expect.objectContaining({ id: finalId })]));
});

test('an empty reviewer composition is unavailable and keyboard edits keep focus, selection, scroll and wrap Tab', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 760 });
  await open(page, '/?council=composition');
  await button(page).click();
  const editor = panel(page).locator('.council-composition-editor');
  const automatic = editor.locator('[data-composition-automatic]');
  await automatic.focus();
  await page.keyboard.press('Space');
  await expect(automatic).not.toBeChecked();
  await expect(automatic).toBeFocused();
  await expect(editor.locator('[data-composition-mode-state]')).toHaveAttribute('data-composition-mode-state', 'unavailable');
  await expect(editor.locator('.council-composition-mode-readout')).toHaveText('Unavailable');
  await expect(editor.locator('.council-composition-modes [aria-current="true"]')).toHaveCount(0);
  await expect(editor.getByRole('alert')).toContainText('At least 2 root reviewers are required.');
  const preview = editor.locator('.council-plan-preview');
  await expect(preview.locator('summary')).toHaveText('Plan preview · Unavailable');
  await preview.locator('summary').click();
  await expect(preview).toContainText('Unavailable: no reviewer source is enabled.');

  await automatic.focus();
  const panelScroll = await panel(page).evaluate(node => {
    node.scrollTop = Math.min(80, node.scrollHeight - node.clientHeight);
    return node.scrollTop;
  });
  expect(panelScroll).toBeGreaterThan(0);
  await page.keyboard.press('Tab');
  await expect(editor.getByRole('checkbox', { name: 'Include selected bot reviewers' })).toBeFocused();
  const strategy = editor.locator('[data-composition-strategy]');
  await strategy.focus();
  await strategy.selectOption('escalated');
  await expect(strategy).toBeFocused();
  await expect(strategy).toHaveValue('escalated');

  const source = editor.locator('[data-composition-criteria-source]');
  await source.focus();
  await source.selectOption('hybrid');
  await expect(source).toBeFocused();
  const add = editor.getByRole('button', { name: 'Add user criterion' });
  await add.focus();
  const addScroll = await panel(page).evaluate(node => node.scrollTop);
  await page.keyboard.press('Enter');
  await expect(editor.locator('.council-criterion')).toHaveCount(1);
  await expect(add).toBeFocused();
  await expect(panel(page)).toHaveJSProperty('scrollTop', addScroll);

  const criterionId = editor.locator('[data-composition-criterion="id"]');
  await criterionId.focus();
  await criterionId.press('Home');
  await criterionId.press('Shift+End');
  const selection = await criterionId.evaluate(node => [node.selectionStart, node.selectionEnd]);
  const selectionScroll = await panel(page).evaluate(node => node.scrollTop);
  await automatic.evaluate(node => {
    node.checked = true;
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(criterionId).toBeFocused();
  await expect(criterionId).toHaveJSProperty('selectionStart', selection[0]);
  await expect(criterionId).toHaveJSProperty('selectionEnd', selection[1]);
  await expect(automatic).toBeChecked();
  await expect(panel(page)).toHaveJSProperty('scrollTop', selectionScroll);

  const remove = editor.getByRole('button', { name: 'Remove criterion' });
  await remove.focus();
  const removeScroll = await panel(page).evaluate(node => node.scrollTop);
  await page.keyboard.press('Enter');
  await expect(editor.locator('.council-criterion')).toHaveCount(0);
  await expect(add).toBeFocused();
  await expect(panel(page)).toHaveJSProperty('scrollTop', removeScroll);
  await panel(page).getByRole('checkbox', { name: 'Start new threads with Council on' }).focus();
  await page.keyboard.press('Tab');
  await expect(toggle(page)).toBeFocused();
});

test('schema v1 direct editor submits all supported execution strategies', async ({ page }) => {
  await open(page, '/?council=composition');
  await button(page).click();
  const editor = panel(page).locator('.council-composition-editor');
  const strategy = editor.locator('[data-composition-strategy]');
  const strategies = ['parallel', 'escalated', 'two_phase'] as const;

  for (const [index, value] of strategies.entries()) {
    const option = strategy.locator(`option[value="${value}"]`);
    await expect(option).toBeEnabled();
    await strategy.selectOption(value);
    const apply = editor.getByRole('button', { name: 'Apply composition' });
    await expect(apply).toBeEnabled();
    await apply.click();
    await expect.poll(async () => (await calls(page)).length).toBe(index + 1);
    expect((await calls(page)).at(-1).composition.strategy).toBe(value);
  }
});

test('composition criteria, supported strategies, limits and keyboard stay usable at a narrow width', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 760 });
  await open(page, '/?council=composition');
  await button(page).click();
  const editor = panel(page).locator('.council-composition-editor');
  await expect(editor.locator('.council-composition-modes li')).toHaveCount(7);
  await expect(editor.locator('[data-composition-strategy] option[value="escalated"]')).toBeEnabled();
  await expect(editor.locator('[data-composition-strategy] option[value="two_phase"]')).toBeEnabled();
  const fits = await panel(page).evaluate(node => node.scrollWidth <= node.clientWidth + 1 && node.getBoundingClientRect().right <= innerWidth);
  expect(fits).toBe(true);

  await editor.locator('[data-focus-key="automatic-toggle"]').focus();
  await page.keyboard.press('Tab');
  await expect(editor.locator('[data-focus-key="automatic-count"]')).toBeFocused();
  await editor.locator('[data-composition-criteria-source]').selectOption('hybrid');
  await expect(editor.getByRole('alert')).toContainText('Hybrid criteria need at least one required user criterion.');
  await editor.getByRole('button', { name: 'Add user criterion' }).click();
  await editor.locator('[data-composition-criterion="id"]').fill('security');
  await editor.locator('[data-composition-criteria-source]').selectOption('user');
  await expect(editor.locator('[data-composition-criterion="id"]')).toHaveValue('security');
  await editor.locator('[data-composition-criteria-source]').selectOption('architect');
  await expect(editor.locator('[data-composition-criterion="id"]')).toHaveCount(0);
  await editor.locator('[data-composition-criteria-source]').selectOption('hybrid');
  await expect(editor.locator('[data-composition-criterion="id"]')).toHaveValue('security');

  const limit = editor.locator('[data-composition-limit="maxConcurrentLeaves"]');
  await limit.fill('0');
  await expect(editor.getByRole('alert')).toContainText('Concurrent leaves must be between 1 and 64.');
  await expect(editor.getByRole('button', { name: 'Apply composition' })).toBeDisabled();
  await limit.fill('16');
  await expect(editor.getByRole('alert')).toBeHidden();
  await expect(editor.getByRole('button', { name: 'Apply composition' })).toBeEnabled();
  await expect(editor.locator('.council-plan-preview')).toContainText('Native assigns reviewers and records run scores, evidence, and usage.');
});

test('plan preview explains nested reviewer branches and invalid fields have local accessible errors', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 760 });
  const reviewers: ReviewerFixture = { ids: [], bots: [
    { id: 'reviewer-a', name: 'Review Alpha', role: 'Security reviewer', provider: 'codex', model: 'gpt-6', paused: false, available: true },
  ] };
  await open(page, '/?council=composition', {}, 0, '', {}, reviewers);
  await button(page).click();
  const editor = panel(page).locator('.council-composition-editor'), preview = editor.locator('.council-plan-preview');
  await expect(editor.locator('.council-composition-bot')).toContainText('Review Alpha');
  await preview.locator('summary').click();
  await expect(preview).toContainText('Root reviewers');
  await expect(preview).toContainText('automatic count chosen at dispatch');
  await expect(preview).toContainText('Configured hard limits');

  const automatic = editor.locator('[data-composition-automatic]'), automaticCount = editor.locator('[data-composition-automatic-count]');
  await automatic.uncheck();
  await expect(automaticCount).toBeDisabled();
  await automatic.check();
  await expect(automaticCount).toHaveValue('auto');
  await expect(editor.getByRole('button', { name: 'Apply composition' })).toBeEnabled();

  await editor.getByRole('checkbox', { name: 'Include selected bot reviewers' }).check();
  await editor.locator('[data-composition-bot="reviewer-a"]').check();
  await editor.locator('[data-composition-reviewer-mode="reviewer-a"]').selectOption('nested');
  const nestedPreview = editor.locator('.council-plan-preview');
  await nestedPreview.locator('summary').click();
  await expect(nestedPreview).toContainText('Review Alpha · Bot reviewer-a');
  await expect(nestedPreview).toContainText('Child Council · explicit task · 3 reviewers · target 9.0 · 3 rounds');

  const childTarget = editor.locator('[data-composition-nested="target"][data-bot-id="reviewer-a"]');
  await childTarget.fill('11');
  await expect(childTarget).toHaveAttribute('aria-invalid', 'true');
  const errorId = await childTarget.getAttribute('aria-describedby');
  expect(errorId).toContain('council-field-error-reviewers-0-nested-target');
  await expect(editor.locator('#council-field-error-reviewers-0-nested-target')).toContainText('Child target for "reviewer-a" must be 1–10.');
  await expect(editor.getByRole('button', { name: 'Apply composition' })).toBeDisabled();
  const fits = await panel(page).evaluate(node => node.scrollWidth <= node.clientWidth + 1 && node.getBoundingClientRect().right <= innerWidth);
  expect(fits).toBe(true);

  await childTarget.fill('8.5');
  await expect(childTarget).not.toHaveAttribute('aria-invalid', 'true');
  await expect(editor.locator('#council-field-error-reviewers-0-nested-target')).toBeHidden();
  await expect(editor.getByRole('button', { name: 'Apply composition' })).toBeEnabled();
});

test('Council inspector attributes native root and child usage by round without phantom or foreign attempts', async ({ page }) => {
  await open(page, '/?council=composition');
  const html = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    const record = (id: string, scope: 'root' | 'child', rootCycleId: string, childCycleId: string | null) => ({
      id: 'usage-' + id, rootCycleId, childCycleId, attemptId: id, reviewerId: id, seatId: id,
      roundId: (childCycleId ?? rootCycleId) + ':1', scope, phase: 'review', strategy: 'parallel',
      terminalStatus: 'passed', queueWaitMs: { status: 'measured', value: 10 },
      elapsedMs: { status: 'measured', value: 100 }, retries: { status: 'measured', value: 0 },
      escalations: { status: 'measured', value: 0 }, inputTokens: { status: 'unknown' },
      outputTokens: { status: 'unknown' }, requestCount: { status: 'unknown' },
      budgetConsumption: {
        concurrentLeaves: { status: 'measured', value: 1 },
        leafReviews: { status: 'measured', value: 1 },
        estimatedCostMicros: { status: 'unknown' },
      },
    });
    const root = record('root-reviewer', 'root', 'root:group', null);
    const leaf = record('nested-leaf', 'child', 'root:group', 'child:group');
    const foreign = record('foreign-reviewer', 'root', 'foreign:group', null);
    return councilReadOnlyPresenterHtml({
      cycleId: 'root:group', usage: [root, leaf, { ...leaf }, foreign],
    } as any);
  });
  await page.evaluate(markup => {
    const host = document.createElement('section');
    host.id = 'native-usage-groups-test'; host.innerHTML = markup; document.body.append(host);
  }, html);
  const ledger = page.locator('#native-usage-groups-test .council-ledger');
  await ledger.locator('details').filter({ hasText: 'Usage and hard-limit records' }).locator('summary').click();
  const groups = ledger.getByRole('region', { name: 'Root and child native usage by round' });
  await expect(groups.locator('li')).toHaveCount(2);
  await expect(groups.locator('li').nth(0)).toContainText('Root reviewer · Round root:group:1 · 1 unique native attempts');
  await expect(groups.locator('li').nth(1)).toContainText('Nested child · Round child:group:1 · 1 unique native attempts');
  await expect(groups).toContainText('1 duplicate attempt records ignored');
  await expect(groups).toContainText('composite parent seats are not additional reviews');
  await expect(groups).not.toContainText('foreign:group');
  await expect(ledger).toContainText('Usage summary · 2 unique reviewer attempts');
  await expect(ledger).toContainText('Estimated cost');
  await expect(ledger).toContainText('Pricing provenance: Unknown');
});

test('read-only inspector renders supplied findings, receipts, usage, stale state and accepted exceptions', async ({ page }) => {
  await open(page, '/?council=composition');
  const html = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    const value = {
      cycleId: 'root:1',
      findings: [{ id: 'finding-1', cycleId: 'root:1', roundId: 'root:1:1', seatId: 'seat-1', artifactDigest: 'digest-1', criterionId: 'security', severity: 'high', category: 'Security', summary: '<img src=x onerror=alert(1)>', title: '<script>alert(1)</script>', explanation: 'The untrusted value must be displayed inertly.', evidenceRefs: ['file:src/security.ts'], locationStatus: 'verified', location: { file: 'src/security.ts', line: 12 }, suggestedFix: 'Use a bounded parser.' }],
      findingDispositions: [{ findingId: 'finding-1', disposition: 'waived_by_authorized_human', actorId: 'user-17', rationale: 'Accepted the documented exception.', timestampMs: 1000, artifactLinks: ['artifact:revision-2'] }],
      childReceipts: [{ rootCycleId: 'root:1', parentSeatId: 'seat-2', childCycleId: 'child:3', botId: 'reviewer-a', artifactRevision: 'rev-3', policyFingerprint: 'policy-hash', status: 'passed', minScore: 9.2, leafScoreRefs: ['child-seat:1'], findingsRefs: ['finding-1'], evidenceRefs: ['file:src/security.ts'], snapshotFingerprint: 'snapshot-hash' }],
      childLeaves: [{ rootCycleId: 'root:1', parentSeatId: 'seat-2', childCycleId: 'child:3', roundId: 'child:3:1', seatId: 'child-seat', reviewerId: 'child-reviewer', attempt: 1, status: 'completed', score: 9.2 }],
      councilChildLeafScores: [{ rootCycleId: 'root:1', parentSeatId: 'seat-2', childCycleId: 'child:3', childSeatId: 'child-seat', reviewerId: 'child-reviewer', attempt: 1, round: 1, score: 9.2, criterionOutcomes: [{ criterionId: 'security', score: 9.2, verifiedEvidenceRefs: ['file:src/security.ts'] }], artifactRevision: 'rev-3', receiptRef: 'child-seat:1' }],
      criterionOutcomes: [{ schemaVersion: 1, rootCycleId: 'root:1', taskId: 'child', taskCycleId: 'child:3', childCycleId: 'child:3', round: 1, seatId: 'child-seat', parentSeatId: 'seat-2', attempt: 1, artifactRevision: 'rev-3', outcome: { criterionId: 'security', score: 9.2, verifiedEvidenceRefs: ['file:src/security.ts'] } }],
      reviewReceipts: [{ schemaVersion: 1, requestId: 'request-1', cycleId: 'root:1', taskId: 'task-1', assignmentId: 'seat-1', policyFingerprint: 'policy-hash', artifactDigest: 'digest-1', verdict: 'passed', findingsRefs: ['finding-1'], evidenceRefs: ['file:src/security.ts'], terminalRevision: 4, idempotencyKey: 'terminal-1' }],
      workers: [{ id: 'seat-1', name: 'Security reviewer', council: { round: 1, lens: 'Security' }, reviewerBinding: { reviewerBotId: 'reviewer-a' } }],
      usage: [{ id: 'usage-1', rootCycleId: 'root:1', childCycleId: null, attemptId: 'attempt-1', reviewerId: 'reviewer-a', roundId: 'root:1:1', seatId: 'seat-1', scope: 'root', phase: 'review', strategy: 'parallel', startedAtMs: 1000, finishedAtMs: 2500, queueWaitMs: { status: 'measured', value: 100 }, elapsedMs: { status: 'measured', value: 1500 }, retries: { status: 'measured', value: 0 }, escalations: { status: 'measured', value: 0 }, provider: 'codex', model: 'gpt-6', harness: 'codex', inputTokens: { status: 'unknown' }, outputTokens: { status: 'unknown' }, requestCount: { status: 'measured', value: 1 }, terminalStatus: 'passed', budgetConsumption: { concurrentLeaves: { status: 'measured', value: 1 }, leafReviews: { status: 'measured', value: 1 }, estimatedCostMicros: { status: 'unknown' } }, costEstimate: null }],
      status: { state: 'accepted', round: 1, lowest: 8.7, target: 9, stale: true }, acceptedBy: 'user-17', acceptanceReason: 'The team approved a bounded exception.',
    } as any;
    return councilReadOnlyPresenterHtml(value);
  });
  await page.evaluate(markup => {
    const host = document.createElement('section'); host.id = 'council-ledger-test'; host.innerHTML = markup; document.body.append(host);
  }, html);
  const ledger = page.locator('#council-ledger-test .council-ledger');
  await expect(ledger).toContainText('Security');
  await expect(ledger).toContainText('Review receipts · 1');
  await expect(ledger).toContainText('Verified score 9.2 / 10');
  await expect(ledger).toContainText('Criterion security · 9.2 / 10');
  await expect(ledger).toContainText('Usage and hard-limit records · 1');
  await expect(ledger).toContainText('Usage summary · 1 unique reviewer attempts');
  await expect(ledger).toContainText('Pricing provenance: Unknown');
  await expect(ledger).toContainText('Stale: native reports');
  await expect(ledger).toContainText('Accepted by user-17');
  await expect(ledger).toContainText('Authorized finding exceptions · 1');
  const attribution = ledger.locator('.council-ledger-attribution');
  await expect(attribution).toContainText('root:1');
  await expect(attribution).toContainText('Round 1 · root:1:1');
  await expect(attribution).toContainText('seat-1');
  await expect(attribution).toContainText('Security reviewer · Bot reviewer-a');
  await expect(attribution).toContainText('digest-1');
  await expect(ledger.locator('a')).toHaveCount(0, 'the presenter leaves workspace authorization to the bound file-link view');
  await expect(ledger.locator('img')).toHaveCount(0);
  await expect(ledger.locator('script')).toHaveCount(0);
  await expect(ledger).toContainText('<script>alert(1)</script>');
  await expect(ledger).toContainText('The untrusted value must be displayed inertly.');
  await expect(ledger).toContainText('<img src=x onerror=alert(1)>');
  const exception = ledger.locator('details').filter({ hasText: 'Authorized finding exceptions' });
  await exception.locator('summary').focus();
  await expect(exception.locator('summary')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(exception).toHaveAttribute('open', '');
});


test('read-only presenter isolates current root and child evidence from foreign-cycle host records', async ({ page }) => {
  await open(page, '/?council=composition');
  const markup = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    const finding = (id: string, cycleId: string) => ({
      id, cycleId, roundId: cycleId + ':1', seatId: 'reviewer', artifactDigest: 'revision',
      criterionId: 'security', severity: 'high', category: 'Security',
      summary: id + ' finding', evidenceRefs: [], locationStatus: 'unverified',
    });
    const review = (id: string, cycleId: string) => ({
      schemaVersion: 1, requestId: id, cycleId, taskId: id, assignmentId: 'reviewer',
      policyFingerprint: 'pinned', artifactDigest: 'revision', verdict: 'passed',
      findingsRefs: [], evidenceRefs: [], terminalRevision: 1, idempotencyKey: id,
    });
    return councilReadOnlyPresenterHtml({
      cycleId: 'root:current',
      childReceipts: [{
        rootCycleId: 'root:current', parentSeatId: 'reviewer', childCycleId: 'child:current',
        botId: 'nested', artifactRevision: 'revision', policyFingerprint: 'pinned',
        status: 'fixing', leafScoreRefs: [], findingsRefs: [], evidenceRefs: [],
        snapshotFingerprint: 'pinned',
      }],
      findings: [
        finding('Current root', 'root:current'),
        finding('Current child', 'child:current'),
        finding('Foreign', 'root:old'),
      ],
      findingDispositions: [
        { findingId: 'Current root', disposition: 'waived_by_authorized_human', actorId: 'user', rationale: 'Current exception', timestampMs: 1, artifactLinks: [] },
        { findingId: 'Foreign', disposition: 'waived_by_authorized_human', actorId: 'user', rationale: 'Foreign exception', timestampMs: 1, artifactLinks: [] },
      ],
      reviewReceipts: [
        review('current-root', 'root:current'),
        review('current-child', 'child:current'),
        review('foreign-review', 'root:old'),
      ],
      usage: [],
    } as any);
  });
  await page.evaluate(html => {
    const host = document.createElement('section');
    host.id = 'cycle-evidence-isolation-test';
    host.innerHTML = html;
    document.body.append(host);
  }, markup);
  const ledger = page.locator('#cycle-evidence-isolation-test .council-ledger');
  await expect(ledger).toContainText('Current root finding');
  await expect(ledger).toContainText('Current child finding');
  await expect(ledger).toContainText('Current exception');
  await expect(ledger).toContainText('current-root');
  await expect(ledger).toContainText('current-child');
  await expect(ledger).not.toContainText('Foreign finding');
  await expect(ledger).not.toContainText('Foreign exception');
  await expect(ledger).not.toContainText('foreign-review');
  await expect(ledger.getByText('Findings and dispositions · 2', { exact: true })).toBeVisible();
  await expect(ledger.getByText('Review receipts · 2', { exact: true })).toBeVisible();
  await expect(ledger.getByText('Authorized finding exceptions · 1', { exact: true })).toBeVisible();
});

test('child reviewer reported scores remain pending until the native child terminal is issued', async ({ page }) => {
  await open(page, '/?council=composition');
  const html = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    const reviewer = { id: 'parent', name: 'Nested bot reviewer', status: 'waiting', council: { round: 1, lens: 'Security', score: null }, reviewerBinding: { reviewerBotId: 'nested-bot' } };
    return councilReadOnlyPresenterHtml({
      cycleId: 'root:77', findings: [], childReceipts: [], reviewReceipts: [], usage: [],
      childLeaves: [{ rootCycleId: 'root:77', parentSeatId: 'parent', childCycleId: 'child:1', roundId: 'child:1:1', seatId: 'leaf', reviewerId: 'child-reviewer', attempt: 1, status: 'completed', score: 8.6 }],
      progress: { status: { target: 9, round: 1 }, council: { composition: { selected: [{ botId: 'nested-bot', mode: 'nested' }] } }, rounds: [{ number: 1, seats: [reviewer] }] },
      status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
    } as any);
  });
  await page.evaluate(markup => { const host = document.createElement('section'); host.id = 'child-pending-test'; host.innerHTML = markup; document.body.append(host); }, html);
  const ledger = page.locator('#child-pending-test');
  await expect(ledger).toContainText('Child Council · pending native terminal');
  await expect(ledger).toContainText('Reported score 8.6 / 10');
  await expect(ledger).toContainText('root approval is not yet available');
  await expect(ledger).not.toContainText('Child Council · passed');
});
test('read-only hierarchy excludes foreign-root child receipts and pending leaf attempts', async ({ page }) => {
  await open(page, '/?council=composition');
  const markup = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    const reviewer = { id: 'parent', name: 'Nested bot reviewer', status: 'waiting', council: { round: 1, lens: 'Security', score: null }, reviewerBinding: { reviewerBotId: 'nested-bot' } };
    const leaf = (rootCycleId: string, childCycleId: string, seatId: string, score: number) => ({
      rootCycleId, parentSeatId: 'parent', childCycleId, roundId: childCycleId + ':1',
      seatId, reviewerId: seatId, attempt: 1, status: 'completed', score,
    });
    return councilReadOnlyPresenterHtml({
      cycleId: 'root:77', findings: [], reviewReceipts: [], usage: [],
      childReceipts: [{
        rootCycleId: 'root:76', parentSeatId: 'parent', childCycleId: 'child:foreign-receipt',
        botId: 'foreign-bot', artifactRevision: 'old', policyFingerprint: 'old',
        status: 'passed', minScore: 10, leafScoreRefs: [], findingsRefs: [],
        evidenceRefs: [], snapshotFingerprint: 'old',
      }],
      childLeaves: [
        leaf('root:77', 'child:current', 'current-leaf', 8.6),
        leaf('root:76', 'child:foreign-pending', 'foreign-leaf', 9.9),
        leaf('root:76', 'child:current', 'old-leaf', 9.8),
      ],
      progress: { status: { target: 9, round: 1 }, council: { composition: { selected: [{ botId: 'nested-bot', mode: 'nested' }] } }, rounds: [{ number: 1, seats: [reviewer] }] },
      status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
    } as any);
  });
  await page.evaluate(html => { const host = document.createElement('section'); host.id = 'child-cycle-isolation-test'; host.innerHTML = html; document.body.append(host); }, markup);
  const ledger = page.locator('#child-cycle-isolation-test');
  await expect(ledger.locator('[data-level="child-council"]')).toHaveCount(1);
  await expect(ledger).toContainText('current-leaf');
  await expect(ledger).not.toContainText('foreign-leaf');
  await expect(ledger).not.toContainText('old-leaf');
  await expect(ledger).not.toContainText('foreign-receipt');
  await expect(ledger).not.toContainText('Child Council · passed');
});

test('read-only child hierarchy excludes foreign-root usage with a matching child cycle ID', async ({ page }) => {
  await open(page, '/?council=composition');
  const html = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    const usage = (rootCycleId: string, reviewerId: string) => ({
      id: rootCycleId + ':' + reviewerId, rootCycleId, childCycleId: 'child:6',
      attemptId: reviewerId, reviewerId, seatId: reviewerId, roundId: 'child:6:1',
      scope: 'child', phase: 'review', strategy: 'parallel', terminalStatus: 'stopped',
      queueWaitMs: { status: 'unknown' }, elapsedMs: { status: 'unknown' },
      retries: { status: 'unknown' }, escalations: { status: 'unknown' },
      inputTokens: { status: 'unknown' }, outputTokens: { status: 'unknown' },
      requestCount: { status: 'unknown' },
      budgetConsumption: {
        concurrentLeaves: { status: 'unknown' }, leafReviews: { status: 'unknown' },
        estimatedCostMicros: { status: 'unknown' },
      },
    });
    return councilReadOnlyPresenterHtml({
      cycleId: 'root:9',
      childReceipts: [{
        rootCycleId: 'root:9', parentSeatId: 'nested-seat', childCycleId: 'child:6',
        botId: 'nested-bot', artifactRevision: 'current', policyFingerprint: 'current',
        status: 'fixing', minScore: null, leafScoreRefs: [], findingsRefs: [],
        evidenceRefs: [], snapshotFingerprint: 'current',
      }],
      usage: [usage('root:9', 'current-leaf'), usage('foreign:8', 'foreign-leaf')],
    } as any);
  });
  await page.evaluate(markup => {
    const host = document.createElement('section');
    host.id = 'child-usage-root-isolation';
    host.innerHTML = markup;
    document.body.append(host);
  }, html);
  const ledger = page.locator('#child-usage-root-isolation');
  const hierarchy = ledger.locator('.council-inspector-hierarchy');
  await expect(hierarchy).toContainText('current-leaf');
  await expect(hierarchy).not.toContainText('foreign-leaf');
  await expect(ledger).toContainText('Usage and hard-limit records · 1');
  await expect(ledger).not.toContainText('foreign:8');
});

test('verified nested leaf scores require current complete child receipt references', async ({ page }) => {
  await open(page, '/?council=composition');
  const result = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    const receipt = {
      rootCycleId: 'root:2', parentSeatId: 'seat-2', childCycleId: 'child:4',
      botId: 'nested-reviewer', artifactRevision: 'rev-4', policyFingerprint: 'policy',
      status: 'passed', minScore: 9.4, leafScoreRefs: ['leaf-a:1'],
      findingsRefs: [], evidenceRefs: [], snapshotFingerprint: 'snapshot',
    };
    const validLeaf = {
      rootCycleId: 'root:2', parentSeatId: 'seat-2', childCycleId: 'child:4',
      roundId: 'child:4:1', seatId: 'leaf-a', reviewerId: 'leaf-reviewer',
      attempt: 1, status: 'completed', score: 9.4,
    };
    const outcome = {
      schemaVersion: 1, rootCycleId: 'root:2', taskId: 'child',
      taskCycleId: 'child:4', childCycleId: 'child:4', parentSeatId: 'seat-2',
      round: 1, seatId: 'leaf-a', attempt: 1, artifactRevision: 'rev-4',
      outcome: { criterionId: 'security', score: 9.4, verifiedEvidenceRefs: ['src/a.ts'] },
    };
    const fields = {
      cycleId: 'root:2', childReceipts: [receipt],
      childLeaves: [
        validLeaf,
        { ...validLeaf, rootCycleId: 'old:1', seatId: 'foreign-leaf', reviewerId: 'foreign' },
        { ...validLeaf, seatId: 'stale-leaf', reviewerId: 'stale', score: 9.9 },
      ],
      criterionOutcomes: [outcome],
      councilChildLeafScores: [{ rootCycleId: 'root:2', parentSeatId: 'seat-2', childCycleId: 'child:4', childSeatId: 'leaf-a', reviewerId: 'leaf-reviewer', attempt: 1, round: 1, score: 9.4, criterionOutcomes: [{ criterionId: 'security', score: 9.4, verifiedEvidenceRefs: ['src/a.ts'] }], artifactRevision: 'rev-4', receiptRef: 'leaf-a:1' }],
    };
    return {
      verified: councilReadOnlyPresenterHtml(fields as any),
      duplicate: councilReadOnlyPresenterHtml({
        ...fields, councilChildLeafScores: [...fields.councilChildLeafScores, { ...fields.councilChildLeafScores[0], reviewerId: 'duplicate' }],
      } as any),
      stale: councilReadOnlyPresenterHtml({
        ...fields, childReceipts: [{ ...receipt, status: 'stale' }],
      } as any),
    };
  });
  await page.evaluate(value => {
    for (const [name, markup] of Object.entries(value)) {
      const host = document.createElement('section');
      host.id = `nested-leaf-${name}`; host.innerHTML = markup; document.body.append(host);
    }
  }, result);
  const verified = page.locator('#nested-leaf-verified [data-level="child-council"]');
  await expect(verified).toHaveAttribute('data-leaf-scores', '1');
  const reviewer = verified.locator('[data-level="reviewer"][data-score-verified="true"]');
  await expect(reviewer).toHaveCount(1);
  await expect(reviewer.locator(':scope > summary')).toContainText('Verified score 9.4 / 10');
  await expect(reviewer.locator('.council-inspector-criteria')).toContainText('security');
  await expect(reviewer.locator('.council-inspector-criteria')).toContainText('9.4 / 10');
  await expect(verified).not.toContainText('foreign-leaf');
  await expect(verified.locator('[data-level="reviewer"][data-score-verified="true"]')).toHaveCount(1);
  await expect(page.locator('#nested-leaf-duplicate [data-level="child-council"]')).toHaveAttribute('data-leaf-scores', '0');
  await expect(page.locator('#nested-leaf-stale [data-level="child-council"]')).toHaveAttribute('data-leaf-scores', '0');
});

test('current-cycle projected records hide stale cycles and open evidence only through the workspace file view', async ({ page }) => {
  await open(page, '/?council=ledger');
  await page.locator('#agents-toggle').click();
  const summary = page.locator('.architect-panel .council-summary');
  const ledger = summary.locator('.council-ledger');
  await expect(ledger).toContainText('A current root-cycle issue.');
  await expect(ledger).toContainText('A finding from the correlated child Council.');
  await expect(ledger).not.toContainText('earlier-cycle finding');
  await expect(ledger).toContainText('Authorized finding exceptions · 1');
  await expect(ledger).toContainText('Unknown');
  await expect(ledger).toContainText('estimate only');
  await ledger.getByText('Findings and dispositions · 2', { exact: true }).click();
  const rootFinding = ledger.locator('.council-ledger-finding').filter({ hasText: 'A current root-cycle issue.' });
  await rootFinding.getByText('Evidence and accepted exceptions', { exact: true }).click();
  const evidence = rootFinding.getByRole('button', { name: 'src/main.ts', exact: true }).first();
  await expect(evidence).toHaveClass(/workspace-file-link/);
  await evidence.click();
  await expect(page.locator('#file-panel #file-tabs').getByRole('tab', { name: 'main.ts', exact: true })).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('#file-panel #file-view')).toBeVisible();
});

test('legacy Council and hosts without projection fields explain why no ledger appears', async ({ page }) => {
  await open(page, '/?council=composition');
  const messages = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    return [
      councilReadOnlyPresenterHtml({ cycleId: 'legacy:1', findings: [], findingDispositions: [], childReceipts: [], reviewReceipts: [], usage: [], unavailableMessage: 'This legacy Council configuration does not produce composition findings, receipts or usage.' }),
      councilReadOnlyPresenterHtml({ cycleId: 'older-host:1', unavailableMessage: 'This host snapshot does not include Council ledger records.' }),
    ];
  });
  await page.evaluate(markups => markups.forEach((markup, index) => { const host = document.createElement('section'); host.id = `council-unavailable-${index}`; host.innerHTML = markup; document.body.append(host); }), messages);
  await expect(page.locator('#council-unavailable-0')).toContainText('legacy Council configuration does not produce');
  await expect(page.locator('#council-unavailable-1')).toContainText('host snapshot does not include');
});

test('legacy Council without composition or projection shows its unavailable state in Workers', async ({ page }) => {
  await open(page, '/?council=legacy');
  await page.locator('#agents-toggle').click();
  const summary = page.locator('.architect-panel .council-summary');
  await expect(summary).toBeVisible();
  await expect(summary.locator('.council-ledger')).toBeVisible();
  await expect(summary.locator('.council-ledger-unavailable')).toHaveText('This legacy Council configuration does not produce composition findings, receipts or usage.');
});

test('selected configured bots are task-scoped, attributed by ID, and automatic reviewers remain the default', async ({ page }) => {
  await open(page, '/?bots=sample');
  await button(page).click();
  await expect(option(page, 'reviewers', 'Auto: the lead picks reviewers for the work')).toHaveAttribute('aria-pressed', 'true');
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  const roster = panel(page).locator('.council-bots');
  await expect(roster).toHaveAttribute('role', 'group');
  await expect(roster).toHaveAttribute('aria-label', 'Selected reviewer bots');
  await expect(roster.getByText('Task reviewers · 2–8 distinct bots')).toBeVisible();
  // An unavailable bot may be below the scrollable panel's fold; scrolling must expose it.
  const pausedBot = panel(page).getByRole('checkbox', { name: /Dozy/ });
  await expect(pausedBot).toBeDisabled();
  const pausedName = panel(page).getByText('Dozy');
  await pausedName.scrollIntoViewIfNeeded();
  await expect(pausedName).toBeVisible();
  await expect(panel(page).getByText('Paused')).toBeVisible();
  // The sample's current executor is timing-dependent; never select a forbidden reviewer.
  await expect.poll(async () => eligibleReviewers(page).count()).toBeGreaterThanOrEqual(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();
  expect(await calls(page)).toEqual([]);
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  const [selected] = await calls(page);
  expect(selected.reviewerBotIds).toHaveLength(2);
  expect(new Set(selected.reviewerBotIds).size).toBe(2);
  await expect(eligibleReviewers(page).nth(0)).toBeChecked();
  await option(page, 'reviewers', 'Auto: the lead picks reviewers for the work').click();
  await expect.poll(async () => (await calls(page)).length).toBe(2);
  expect((await calls(page))[1].reviewerBotIds).toBeUndefined();
  await expect(roster).toBeHidden();
  await expect(roster).toHaveAttribute('aria-label', 'Selected reviewer bots');
});

test('optional selected-bot skill remains optional after Council configuration is reloaded', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: ['risk-scan'] },
    { id: 'reviewer-beta', name: 'Beta', role: 'QA', provider: 'claude', model: 'sonnet', paused: false, skills: [] },
  ];
  // This test supplies its own reviewer fixtures. Use the stable project task,
  // since ?bots=sample creates new random desktop session IDs on every reload.
  await open(page, '/', {}, 0, '', {}, { ids: bots.map(bot => bot.id), bots });
  await expect(button(page)).toHaveAttribute('data-session-id', 'session-1');
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThanOrEqual(1);
  const optional = panel(page).getByRole('group', { name: 'Optional reviewer skills' }).getByRole('checkbox', { name: 'risk-scan' });
  // Applying the setting replaces the input node; assert the persisted value, not the old element.
  await optional.click();
  await expect.poll(async () => (await calls(page)).at(-1)?.optionalSkillIds).toEqual(['risk-scan']);

  await page.reload();
  // A browser reload restarts the preview app; wait for the same boot-ready
  // composer condition as open() before asserting persisted Council settings.
  await expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeVisible({ timeout: 30_000 });
  // A restored Council with no review rounds has no strip; its enabled button
  // is the observable persisted state, not a review-progress indicator.
  await expect(button(page)).toHaveAttribute('data-on', '', { timeout: 30_000 });
  await ready(page);
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect(panel(page).getByRole('group', { name: 'Optional reviewer skills' }).getByRole('checkbox', { name: 'risk-scan' })).toBeChecked();
  await expect(panel(page).getByRole('group', { name: 'Required native skill checks' }).getByRole('checkbox', { name: 'risk-scan' })).not.toBeChecked();
});

test('selected reviewer skill preflight warns inertly, blocks mandatory failures, and allows marking them optional', async ({ page }) => {
  const reason = 'reviewer_skill_truncated: code-review needs more than 16384 characters. <img src=x onerror=alert(1)>';
  const preflightError = 'Combined reviewer skills exceed the 65536 character budget. <script>alert(1)</script>';
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: ['code-review'], skillIssues: [{ id: 'code-review', reason }] },
    { id: 'reviewer-beta', name: 'Beta', role: 'QA', provider: 'claude', model: 'sonnet', paused: false, skills: ['deep-check'], skillPreflightError: preflightError },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: bots.map(bot => bot.id), bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  const first = eligibleReviewers(page).nth(0), second = eligibleReviewers(page).nth(1);
  // Skill preflight issues never mark a bot unavailable: the user can still select it and mark the skill optional.
  await expect(first).toBeEnabled();
  await expect(second).toBeEnabled();
  await first.check();
  await second.check();

  const alphaWarning = panel(page).locator('[data-council-skill-warnings="reviewer-alpha"]');
  const alphaIssue = alphaWarning.locator('[data-council-skill-issue="code-review"]');
  await expect(alphaWarning).toContainText('Alpha · reviewer skill preflight');
  await expect(alphaIssue).toContainText(reason);
  await expect(alphaIssue).toContainText('Required · blocks starting Council until marked optional.');
  await expect(alphaIssue).toHaveAttribute('data-skipped', 'false');
  await expect(alphaIssue.locator('img')).toHaveCount(0);
  const betaWarning = panel(page).locator('[data-council-skill-warnings="reviewer-beta"]');
  const betaError = betaWarning.locator('[data-council-preflight-error]');
  await expect(betaWarning).toContainText('Beta · reviewer skill preflight');
  await expect(betaError).toContainText(preflightError);
  await expect(betaError).toContainText('Mark a blocked skill optional to skip it, or fix/replace the skills before starting Council.');
  await expect(betaError.locator('script')).toHaveCount(0);

  // Selecting bots with mandatory invalid skills blocks architect_set_council with an actionable reason.
  await toggle(page).click();
  const error = panel(page).locator('.council-error');
  await expect(error).toBeVisible();
  await expect(error).toContainText('Council was not changed: Alpha: code-review — reviewer_skill_truncated: code-review needs more than 16384 characters.');
  await expect(error).toContainText('Mark it optional to skip it, or fix/replace the skill before starting Council.');
  await expect(error).toContainText('Beta: Combined reviewer skills exceed the 65536 character budget.');
  await expect(error).toContainText('<img src=x onerror=alert(1)>');
  await expect(error.locator('img')).toHaveCount(0);
  await expect(toggle(page)).not.toBeChecked();
  expect(await calls(page)).toEqual([]);

  // A required native check is cleared when its skill is marked optional, as before.
  const requiredChecks = panel(page).getByRole('group', { name: 'Required native skill checks' });
  await requiredChecks.getByRole('checkbox', { name: 'code-review' }).check();
  const optionalSkills = panel(page).getByRole('group', { name: 'Optional reviewer skills' });
  await optionalSkills.getByRole('checkbox', { name: 'code-review' }).click();
  await expect(alphaIssue).toHaveAttribute('data-skipped', 'true');
  await expect(alphaIssue).toContainText('Marked optional · this skill will be skipped.');
  await expect(requiredChecks.getByRole('checkbox', { name: 'code-review' })).not.toBeChecked();
  await optionalSkills.getByRole('checkbox', { name: 'deep-check' }).click();
  await expect(betaError).toHaveAttribute('data-skipped', 'true');
  await expect(betaError).toHaveAttribute('data-blocking', 'false');
  await expect(betaError).toContainText('Dispatch will re-preflight the exact mandatory set; if it is still over the limit, native fails closed with actionable reviewer_skill_truncated.');

  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  const applied = (await calls(page)).at(-1);
  expect(applied.optionalSkillIds).toEqual(expect.arrayContaining(['code-review', 'deep-check']));
  expect(applied.requiredCheckSkillIds ?? []).not.toContain('code-review');
  expect(applied.reviewerBotIds).toEqual(['reviewer-alpha', 'reviewer-beta']);
});

test('selected reviewer skill preflight keeps a valid sibling skill mandatory and ignores combined errors when per-skill issues exist', async ({ page }) => {
  const reason = 'reviewer_skill_truncated: code-review needs more than 16384 characters.';
  const combined = 'Combined reviewer skills exceed the 65536 character budget.';
  const bots = [
    { id: 'reviewer-gamma', name: 'Gamma', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: ['code-review', 'valid-scan'], skillIssues: [{ id: 'code-review', reason }], skillPreflightError: combined },
    { id: 'reviewer-delta', name: 'Delta', role: 'QA', provider: 'claude', model: 'sonnet', paused: false, skills: [] },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: bots.map(bot => bot.id), bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();

  const gammaWarning = panel(page).locator('[data-council-skill-warnings="reviewer-gamma"]');
  const gammaIssue = gammaWarning.locator('[data-council-skill-issue="code-review"]');
  const gammaCombined = gammaWarning.locator('[data-council-preflight-error]');
  await expect(gammaIssue).toContainText(reason);
  await expect(gammaIssue).toHaveAttribute('data-skipped', 'false');
  // A combined error is kept as a warning but does not independently block while per-skill issues exist.
  await expect(gammaCombined).toContainText(combined);
  await expect(gammaCombined).toHaveAttribute('data-blocking', 'false');
  await expect(gammaCombined).toContainText('Informational only · per-skill issues above control whether Council can start.');
  await expect(gammaWarning).toHaveAttribute('data-blocking', 'true');

  await toggle(page).click();
  const error = panel(page).locator('.council-error');
  await expect(error).toBeVisible();
  await expect(error).toContainText('Council was not changed: Gamma: code-review — reviewer_skill_truncated: code-review needs more than 16384 characters.');
  await expect(error).not.toContainText(combined);
  await expect(toggle(page)).not.toBeChecked();
  expect(await calls(page)).toEqual([]);

  const optionalSkills = panel(page).getByRole('group', { name: 'Optional reviewer skills' });
  await optionalSkills.getByRole('checkbox', { name: 'code-review' }).click();
  await expect(optionalSkills.getByRole('checkbox', { name: 'code-review' })).toBeChecked();
  await expect(optionalSkills.getByRole('checkbox', { name: 'valid-scan' })).not.toBeChecked();
  await expect(gammaIssue).toHaveAttribute('data-skipped', 'true');
  await expect(gammaWarning).toHaveAttribute('data-blocking', 'false');
  await expect(gammaCombined).toHaveAttribute('data-blocking', 'false');

  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  const applied = (await calls(page)).at(-1);
  expect(applied.optionalSkillIds).toEqual(['code-review']);
  expect(applied.optionalSkillIds).not.toContain('valid-scan');
  expect(applied.reviewerBotIds).toEqual(['reviewer-gamma', 'reviewer-delta']);
});

test('selected reviewer skill preflight combined error clears when one assigned skill is marked optional', async ({ page }) => {
  const combined = 'Combined reviewer skills exceed the 65536 character budget.';
  const bots = [
    { id: 'reviewer-epsilon', name: 'Epsilon', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: ['alpha-scan', 'beta-scan'], skillPreflightError: combined },
    { id: 'reviewer-zeta', name: 'Zeta', role: 'QA', provider: 'claude', model: 'sonnet', paused: false, skills: [] },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: bots.map(bot => bot.id), bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();

  const epsilonWarning = panel(page).locator('[data-council-skill-warnings="reviewer-epsilon"]');
  const epsilonError = epsilonWarning.locator('[data-council-preflight-error]');
  await expect(epsilonError).toContainText(combined);
  await expect(epsilonError).toHaveAttribute('data-blocking', 'true');
  await expect(epsilonError).toContainText('Mark a blocked skill optional to skip it, or fix/replace the skills before starting Council.');
  await expect(epsilonWarning).toHaveAttribute('data-blocking', 'true');

  await toggle(page).click();
  const error = panel(page).locator('.council-error');
  await expect(error).toBeVisible();
  await expect(error).toContainText('Council was not changed: Epsilon: Combined reviewer skills exceed the 65536 character budget.');
  await expect(toggle(page)).not.toBeChecked();
  expect(await calls(page)).toEqual([]);

  const optionalSkills = panel(page).getByRole('group', { name: 'Optional reviewer skills' });
  await optionalSkills.getByRole('checkbox', { name: 'alpha-scan' }).click();
  await expect(optionalSkills.getByRole('checkbox', { name: 'alpha-scan' })).toBeChecked();
  await expect(optionalSkills.getByRole('checkbox', { name: 'beta-scan' })).not.toBeChecked();
  await expect(epsilonWarning).toBeVisible();
  await expect(epsilonWarning).toHaveAttribute('data-blocking', 'false');
  await expect(epsilonError).toHaveAttribute('data-blocking', 'false');
  await expect(epsilonError).toContainText('Dispatch will re-preflight the exact mandatory set; if it is still over the limit, native fails closed with actionable reviewer_skill_truncated.');

  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  const applied = (await calls(page)).at(-1);
  expect(applied.optionalSkillIds).toEqual(['alpha-scan']);
  expect(applied.optionalSkillIds).not.toContain('beta-scan');
  expect(applied.reviewerBotIds).toEqual(['reviewer-epsilon', 'reviewer-zeta']);
  await expect(epsilonWarning).toBeVisible();
  await expect(epsilonError).toHaveAttribute('data-blocking', 'false');
});

test('composed roster uses its selected bots for skill preflight, warnings and optional skill filtering', async ({ page }) => {
  const reason = 'reviewer_skill_truncated: code-review needs more than 16384 characters.';
  const combined = 'Combined reviewer skills exceed the 65536 character budget.';
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: ['code-review'], skillIssues: [{ id: 'code-review', reason }] },
    { id: 'reviewer-beta', name: 'Beta', role: 'QA', provider: 'claude', model: 'sonnet', paused: false, skills: ['deep-check'], skillPreflightError: combined },
  ];
  await open(page, '/?council=composition', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('checkbox', { name: 'Include selected bot reviewers' }).check();
  await panel(page).locator('[data-composition-bot="reviewer-alpha"]').check();
  await panel(page).locator('[data-composition-bot="reviewer-beta"]').check();
  // Legacy Selected bots mode stays off, but composed reviewers still expose warnings and skill controls.
  const roster = panel(page).locator('.council-bots');
  await expect(roster).toBeVisible();
  await expect(roster).toHaveAttribute('role', 'group');
  await expect(roster).toHaveAttribute('aria-label', 'Composition reviewer skill controls');
  await expect(roster.getByText('Composition reviewers · skill controls')).toBeVisible();
  await expect(roster.locator('[data-reviewer-bot]')).toHaveCount(0);
  await expect(roster.getByText(/reviewers selected/)).toHaveCount(0);
  const alphaWarning = roster.locator('[data-council-skill-warnings="reviewer-alpha"]');
  const betaWarning = roster.locator('[data-council-skill-warnings="reviewer-beta"]');
  await expect(alphaWarning).toContainText('Alpha · reviewer skill preflight');
  await expect(alphaWarning).toContainText(reason);
  await expect(betaWarning).toContainText('Beta · reviewer skill preflight');
  await expect(betaWarning).toContainText(combined);
  const optionalSkills = roster.getByRole('group', { name: 'Optional reviewer skills' });
  const requiredChecks = roster.getByRole('group', { name: 'Required native skill checks' });
  await expect(optionalSkills.getByRole('checkbox', { name: 'code-review' })).toBeVisible();
  await expect(optionalSkills.getByRole('checkbox', { name: 'deep-check' })).toBeVisible();

  await panel(page).getByRole('button', { name: 'Apply composition' }).click();
  const error = panel(page).locator('.council-error');
  await expect(error).toBeVisible();
  await expect(error).toContainText('Alpha: code-review — reviewer_skill_truncated: code-review needs more than 16384 characters.');
  await expect(error).toContainText('Beta: Combined reviewer skills exceed the 65536 character budget.');
  expect(await calls(page)).toEqual([]);

  await requiredChecks.getByRole('checkbox', { name: 'code-review' }).check();
  await optionalSkills.getByRole('checkbox', { name: 'code-review' }).click();
  await expect(requiredChecks.getByRole('checkbox', { name: 'code-review' })).not.toBeChecked();
  await expect(alphaWarning.locator('[data-council-skill-issue="code-review"]')).toHaveAttribute('data-skipped', 'true');
  await expect(error).toContainText('Beta: Combined reviewer skills exceed the 65536 character budget.');
  expect(await calls(page)).toEqual([]);

  await optionalSkills.getByRole('checkbox', { name: 'deep-check' }).click();
  await expect(betaWarning.locator('[data-council-preflight-error]')).toHaveAttribute('data-skipped', 'true');
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThanOrEqual(1);
  const autoApplied = (await calls(page)).at(-1);
  expect(autoApplied.optionalSkillIds).toEqual(['code-review', 'deep-check']);
  expect(autoApplied.requiredCheckSkillIds ?? []).not.toContain('code-review');
  expect(autoApplied.reviewerBotIds).toEqual(['reviewer-alpha', 'reviewer-beta']);
  await expect(panel(page).locator('.council-error')).toBeHidden();

  await panel(page).getByRole('button', { name: 'Apply composition' }).click();
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThanOrEqual(2);
  const applied = (await calls(page)).at(-1);
  expect(applied.optionalSkillIds).toEqual(['code-review', 'deep-check']);
  expect(applied.requiredCheckSkillIds ?? []).not.toContain('code-review');
  expect(applied.reviewerBotIds).toEqual(['reviewer-alpha', 'reviewer-beta']);
  expect(applied.composition.selected.map((reviewer: { botId: string }) => reviewer.botId)).toEqual(['reviewer-alpha', 'reviewer-beta']);
});

test('composed roster ignores stale legacy draft ids and validates only the composed bots', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: ['alpha-scan'] },
    { id: 'reviewer-beta', name: 'Beta', role: 'QA', provider: 'claude', model: 'sonnet', paused: false, skills: ['beta-scan'] },
  ];
  await open(page, '/?council=composition', {}, 0, '', {}, { ids: ['stale-legacy-bot'], bots });
  await button(page).click();
  await panel(page).getByRole('checkbox', { name: 'Include selected bot reviewers' }).check();
  await panel(page).locator('[data-composition-bot="reviewer-alpha"]').check();
  await panel(page).locator('[data-composition-bot="reviewer-beta"]').check();
  // Legacy Selected bots stays selected from the persisted reviewerBotIds, but the composed roster owns the panel.
  const roster = panel(page).locator('.council-bots');
  await expect(roster).toBeVisible();
  await expect(roster).toHaveAttribute('role', 'group');
  await expect(roster).toHaveAttribute('aria-label', 'Composition reviewer skill controls');
  await expect(roster.getByText('Composition reviewers · skill controls')).toBeVisible();
  await expect(roster.getByText('Task reviewers · 2–8 distinct bots')).toHaveCount(0);
  await expect(roster).not.toContainText('stale-legacy-bot');
  await expect(roster.locator('[data-reviewer-bot]')).toHaveCount(0);
  await expect(roster.locator('[data-reviewer-bot="stale-legacy-bot"]')).toHaveCount(0);
  await expect(roster.getByText('Missing bot', { exact: true })).toHaveCount(0);
  await expect(roster.getByText(/reviewers selected/)).toHaveCount(0);
  await expect(roster.getByText(/model diversity is reduced/)).toHaveCount(0);
  const optionalSkills = roster.getByRole('group', { name: 'Optional reviewer skills' });
  await expect(optionalSkills.getByRole('checkbox', { name: 'alpha-scan' })).toBeVisible();
  await expect(optionalSkills.getByRole('checkbox', { name: 'beta-scan' })).toBeVisible();
  await expect(optionalSkills.getByRole('checkbox', { name: 'stale-legacy-bot' })).toHaveCount(0);
  await panel(page).getByRole('button', { name: 'Apply composition' }).click();
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThanOrEqual(1);
  const applied = (await calls(page)).at(-1);
  expect(applied.reviewerBotIds).toEqual(['reviewer-alpha', 'reviewer-beta']);
  expect(applied.composition.selected.map((reviewer: { botId: string }) => reviewer.botId)).toEqual(['reviewer-alpha', 'reviewer-beta']);
  await expect(panel(page).locator('.council-error')).toBeHidden();
});

test('composed roster exposes, applies and revokes scoped reviewer permissions', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false },
    { id: 'reviewer-beta', name: 'Beta', role: 'QA', provider: 'claude', model: 'sonnet', paused: false },
  ];
  await open(page, '/?council=composition', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('checkbox', { name: 'Include selected bot reviewers' }).check();
  await panel(page).locator('[data-composition-bot="reviewer-alpha"]').check();
  await panel(page).locator('[data-composition-bot="reviewer-beta"]').check();
  const roster = panel(page).locator('.council-bots');
  await expect(roster).toBeVisible();
  await expect(roster).toHaveAttribute('aria-label', 'Composition reviewer skill controls');
  const scoped = roster.getByRole('checkbox', { name: /Allow one exact native host action/ });
  await expect(scoped).toBeVisible();
  await expect(scoped).not.toBeChecked();
  await scoped.check();
  const path = roster.getByRole('textbox', { name: 'Allowed reviewer file path' });
  await expect(path).toBeVisible();
  // An enabled scoped permission requires one valid relative path before it can be applied.
  await expect(panel(page).locator('.council-error')).toContainText('Choose a relative file path to authorize one exact native host action.');
  expect(await calls(page)).toEqual([]);
  await path.fill('src/example.ts');
  await path.press('Tab');
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThanOrEqual(1);
  const applied = (await calls(page)).at(-1);
  expect(applied.reviewPermissions?.authorizationId).toMatch(/^[a-f0-9-]{36}$/);
  expect(applied.reviewPermissions.grants).toEqual([{ tool: 'pandacode_open_file', action: 'call', resourceArgument: 'path', resource: 'src/example.ts' }]);
  expect(applied.composition.selected.map((reviewer: { botId: string }) => reviewer.botId)).toEqual(['reviewer-alpha', 'reviewer-beta']);
  await expect(scoped).toBeChecked();
  await expect(roster.getByRole('textbox', { name: 'Allowed reviewer file path' })).toHaveValue('src/example.ts');
  // Revoking the permission clears the outgoing grant and hides the path control.
  const beforeRevoke = (await calls(page)).length;
  await scoped.uncheck();
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThan(beforeRevoke);
  expect((await calls(page)).at(-1).reviewPermissions).toBeUndefined();
  await expect(roster.getByRole('textbox', { name: 'Allowed reviewer file path' })).toHaveCount(0);
});

test('fatal Skills Library preflight is never skipped by optional skill checkboxes', async ({ page }) => {
  const reason = 'reviewer_skill_unavailable: skills library cannot be opened. <img src=x onerror=alert(1)>';
  const combined = 'reviewer_skill_unavailable: central Skills Library could not be opened. <script>alert(1)</script>';
  const bots = [
    { id: 'reviewer-fatal', name: 'Fatal', role: 'QA', provider: 'opencode', model: 'gpt-5', paused: false, skills: ['secure-check'], skillIssues: [{ id: 'secure-check', reason }], skillPreflightFatal: true },
    { id: 'reviewer-fatal-combined', name: 'Fatal Combined', role: 'Security', provider: 'codex', model: 'gpt-5', paused: false, skills: ['bundle-a', 'bundle-b'], skillPreflightError: combined, skillPreflightFatal: true },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: bots.map(bot => bot.id), bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();

  const fatalWarning = panel(page).locator('[data-council-skill-warnings="reviewer-fatal"]');
  const fatalIssue = fatalWarning.locator('[data-council-skill-issue="secure-check"]');
  await expect(fatalIssue).toContainText(reason);
  await expect(fatalIssue).toContainText('Skills Library unavailable · cannot be skipped.');
  await expect(fatalIssue).toHaveAttribute('data-skipped', 'false');
  await expect(fatalIssue.locator('img')).toHaveCount(0);
  const combinedWarning = panel(page).locator('[data-council-skill-warnings="reviewer-fatal-combined"]');
  const combinedError = combinedWarning.locator('[data-council-preflight-error]');
  await expect(combinedError).toContainText(combined);
  await expect(combinedError).toHaveAttribute('data-blocking', 'true');
  await expect(combinedError).toContainText('Skills Library unavailable · cannot be skipped.');
  await expect(combinedError.locator('script')).toHaveCount(0);

  const optionalSkills = panel(page).getByRole('group', { name: 'Optional reviewer skills' });
  await optionalSkills.getByRole('checkbox', { name: 'secure-check' }).click();
  await optionalSkills.getByRole('checkbox', { name: 'bundle-a' }).click();
  await expect(fatalIssue).toHaveAttribute('data-skipped', 'false');
  await expect(fatalIssue).toContainText('Skills Library unavailable · cannot be skipped.');
  await expect(fatalIssue).not.toContainText('Marked optional · this skill will be skipped.');
  await expect(combinedError).toHaveAttribute('data-blocking', 'true');
  await expect(combinedError).toHaveAttribute('data-skipped', 'false');

  await toggle(page).click();
  const error = panel(page).locator('.council-error');
  await expect(error).toBeVisible();
  await expect(error).toContainText('Fatal: secure-check — reviewer_skill_unavailable: skills library cannot be opened.');
  await expect(error).toContainText('Skills Library unavailable · cannot be skipped.');
  await expect(error).toContainText('Fatal Combined: reviewer_skill_unavailable: central Skills Library could not be opened.');
  await expect(error).not.toContainText('Mark it optional to skip it');
  await expect(error).not.toContainText('Mark a blocked skill optional');
  await expect(error.locator('script')).toHaveCount(0);
  await expect(toggle(page)).not.toBeChecked();
  expect(await calls(page)).toEqual([]);
});

test('OpenCode valid primary skill over 16KiB with no skillIssues stays selectable and unwarned', async ({ page }) => {
  // The fixture models a valid OpenCode primary skill larger than 16KiB: no per-skill issue or combined error.
  const bots = [
    { id: 'reviewer-opencode-large', name: 'OpenCode Large', role: 'Security', provider: 'opencode', model: 'gpt-5', paused: false, skills: ['large-primary'], available: true, skillIssues: [] },
    { id: 'reviewer-plain', name: 'Plain', role: 'QA', provider: 'claude', model: 'sonnet', paused: false, skills: [], available: true },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  const large = eligibleReviewers(page).nth(0), plain = eligibleReviewers(page).nth(1);
  await expect(large).toBeEnabled();
  await expect(large).not.toBeChecked();
  await large.check();
  await plain.check();
  await expect(panel(page).locator('[data-council-skill-warnings="reviewer-opencode-large"]')).toHaveCount(0);
  const optionalSkills = panel(page).getByRole('group', { name: 'Optional reviewer skills' });
  await expect(optionalSkills.getByRole('checkbox', { name: 'large-primary' })).toBeVisible();
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBeGreaterThanOrEqual(1);
  const applied = (await calls(page)).at(-1);
  expect(applied.reviewerBotIds).toEqual(['reviewer-opencode-large', 'reviewer-plain']);
  expect(applied.optionalSkillIds).toBeUndefined();
  await expect(toggle(page)).toBeChecked();
  await expect(panel(page).locator('.council-error')).toBeHidden();
});

test('selected reviewer skill receipts show native supply and optional failures without claiming execution', async ({ page }) => {
  await open(page, '/?council=fixing');
  const status = await page.evaluate(async () => {
    const { councilSummaryHtml } = await import('/src/council-panel.ts');
    const team: any = {
      sessionId: 'skills-seat', status: 'completed', councilSince: 1,
      config: { council: { target: 9, maxRounds: 10, reviewers: 2 } },
      councilStatus: { state: 'passed', round: 1, lowest: 9.2, target: 9, stale: false },
      workers: [{
        id: 'seat-1', name: 'Configured reviewer', status: 'completed', createdAt: 2,
        council: { round: 1, lens: 'Security', score: 9.2 },
        reviewerBinding: {
          reviewerBotId: 'reviewer-1',
          snapshot: { skills: {
            pins: [{
              id: 'required-scan', contentSha256: 'a'.repeat(64),
              supplied: true, invoked: false, checkExecuted: false, evidenceVerified: false, checkRequired: true,
            }],
            skipped: [{ id: 'optional-scan', reason: 'reviewer_skill_unavailable: missing package <untrusted>' }],
          } },
        },
      }],
    };
    const document = new DOMParser().parseFromString(councilSummaryHtml(team), 'text/html');
    const row = document.querySelector('.council-row');
    const detail = row?.querySelector('.council-row-skills');
    return {
      text: detail?.textContent ?? '',
      title: detail?.getAttribute('title') ?? '',
      label: row?.getAttribute('aria-label') ?? '',
      injectedElementCount: document.querySelectorAll('untrusted').length,
    };
  });
  expect(status.text).toContain('1 supplied, 1 skipped');
  expect(status.text).toContain('optional-scan');
  expect(status.text).toContain('reviewer_skill_unavailable');
  expect(status.title).toContain('required-scan: supplied; native retrieval not verified; pinned input integrity required; not verified');
  expect(status.title).toContain('optional-scan: skipped');
  expect(status.label).toContain('optional-scan');
  expect(status.injectedElementCount).toBe(0);
});

test('native reviewer evidence requires matching content and artifact revision', async ({ page }) => {
  await open(page, '/?council=fixing');
  const observed = await page.evaluate(async () => {
    const { councilSummaryHtml } = await import('/src/council-panel.ts');
    const team: any = {
      sessionId: 'native-observed', status: 'completed', councilSince: 1,
      config: { council: { target: 9, maxRounds: 10, reviewers: 2 } },
      councilStatus: { state: 'passed', round: 1, lowest: 9.5, target: 9, stale: false },
      workers: [{
        id: 'observed', name: 'Reviewer', status: 'completed', createdAt: 2,
        council: { round: 1, lens: 'Integrity', score: 9.5 },
        reviewerBinding: {
          reviewerBotId: 'reviewer-bot', artifactRevision: 'cycle:1:2:observed',
          skillEvidence: { 'skill-a': {
            contentSha256: 'c'.repeat(64), artifactRevision: 'cycle:1:2:observed',
            invoked: true, checkExecuted: true, evidenceVerified: true,
            checkKind: 'pinned_input_integrity',
          } },
          snapshot: { skills: { pins: [{
            id: 'skill-a', contentSha256: 'c'.repeat(64), supplied: true, checkRequired: true,
            invoked: false, checkExecuted: false, evidenceVerified: false,
          }], skipped: [] } },
        },
      }],
    };
    const receipt = () => new DOMParser().parseFromString(councilSummaryHtml(team), 'text/html')
      .querySelector('.council-row-skills')?.getAttribute('title') ?? '';
    const valid = receipt();
    team.workers[0].reviewerBinding.skillEvidence['skill-a'].artifactRevision = 'unrelated';
    return { valid, stale: receipt() };
  });
  expect(observed.valid).toContain('native retrieval recorded; pinned input integrity verified');
  expect(observed.stale).toContain('native retrieval not verified; pinned input integrity required; not verified');
});

test('scoped reviewer action is explicitly granted only to one relative file', async ({ page }) => {
  await open(page, '/?bots=sample');
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBeGreaterThanOrEqual(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();
  await panel(page).getByRole('checkbox', { name: /Allow one exact native host action/ }).check();
  await expect(panel(page).getByRole('textbox', { name: 'Allowed reviewer file path' })).toBeVisible();
  await panel(page).getByRole('textbox', { name: 'Allowed reviewer file path' }).fill('src/example.ts');
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  const config = (await calls(page))[0];
  expect(config.reviewPermissions?.authorizationId).toMatch(/^[a-f0-9-]{36}$/);
  expect(config.reviewPermissions.grants).toEqual([{tool:'pandacode_open_file', action:'call', resourceArgument:'path', resource:'src/example.ts'}]);
  await panel(page).getByRole('button', { name: 'Auto: the lead picks reviewers for the work' }).click();
  await expect.poll(async () => (await calls(page)).length).toBe(2);
  expect((await calls(page))[1].reviewPermissions).toBeUndefined();
});

test('selected reviewers can be chosen using keyboard controls', async ({ page }) => {
  await open(page, '/?bots=sample');
  await button(page).click();
  await option(page, 'reviewers', 'Auto: the lead picks reviewers for the work').focus();
  await page.keyboard.press('End');
  await expect(panel(page).getByRole('button', { name: 'Selected bots' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(panel(page).getByRole('button', { name: 'Selected bots' })).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(async () => eligibleReviewers(page).count()).toBeGreaterThanOrEqual(2);
  const first = eligibleReviewers(page).nth(0);
  await first.focus();
  await page.keyboard.press('Space');
  await expect(first).toBeChecked();
  const second = eligibleReviewers(page).nth(1);
  await second.focus();
  await page.keyboard.press('Space');
  await expect(second).toBeChecked();
  await expect(panel(page).getByText('2 of 2–8 reviewers selected')).toBeVisible();
});

test('selected reviewer mode refuses to launch with fewer than two bots', async ({ page }) => {
  await open(page, '/?bots=sample');
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBeGreaterThanOrEqual(2);
  await eligibleReviewers(page).first().check();
  await toggle(page).click();
  await expect(panel(page).getByRole('alert')).toContainText('Select 2 to 8 distinct reviewer bots');
  await expect(toggle(page)).not.toBeChecked();
  expect(await calls(page)).toEqual([]);
});

for (const state of ['paused', 'unavailable', 'missing'] as const) test(`a selected ${state} bot stays removable and cannot bypass reviewer validation`, async ({ page }) => {
  const staleId = 'old<reviewer>', valid = ['ready-one', 'ready-two'].map(id => ({ id, name: id, role: 'Reviewer', provider: 'codex', model: 'gpt-5', paused: false }));
  const stale = { id: staleId, name: 'Old reviewer', role: 'Reviewer', provider: 'codex', model: 'gpt-5', paused: state === 'paused', available: state !== 'unavailable' };
  await open(page, '/?council=fixing', {}, 0, '', {}, { ids: [staleId, ...valid.map(bot => bot.id)], bots: state === 'missing' ? valid : [stale, ...valid] });
  await button(page).click();
  const old = panel(page).getByRole('checkbox', { name: state === 'missing' ? /old<reviewer>/ : /Old reviewer/ });
  await expect(old).toBeChecked();
  await expect(old).toBeEnabled();
  if (state === 'missing') await expect(panel(page).getByText('Missing bot', { exact: true })).toBeVisible();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect(panel(page).getByRole('alert')).toContainText('A selected reviewer bot is unavailable');
  expect(await calls(page)).toEqual([]);
  await old.focus();
  await page.keyboard.press('Space');
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0].reviewerBotIds).toEqual(valid.map(bot => bot.id));
  if (state === 'missing') await expect(old).toHaveCount(0);
  else { await expect(old).not.toBeChecked(); await expect(old).toBeDisabled(); }
  await expect(panel(page).getByRole('checkbox', { name: /ready-one/ })).toBeFocused();
  await expect(panel(page).getByText('2 of 2–8 reviewers selected', { exact: true })).toBeVisible();
});

test('while off, a choice only sets what council starts with', async ({ page }) => {
  await open(page);
  await button(page).click();
  await option(page, 'target', '8.5').click();
  await expect(option(page, 'target', '8.5')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('#team-trigger')).toHaveAccessibleName('Team: off');
  expect(await calls(page)).toEqual([]);
  await toggle(page).click();
  await expect.poll(() => calls(page)).toEqual([{ target: 8.5, maxRounds: 10, reviewers: 0 }]);
});

test('a native error shows in the panel and the control returns to the true state', async ({ page }) => {
  await open(page, '/?council', { architect_set_council: 'Council refused by native.' });
  await button(page).click();
  await expect(option(page, 'target', '9.5')).toHaveAttribute('aria-pressed', 'true');
  await option(page, 'target', '8.0').click();
  await expect(panel(page).getByRole('alert')).toHaveText('Council was not changed: Council refused by native.');
  await expect(option(page, 'target', '9.5')).toHaveAttribute('aria-pressed', 'true');
  await expect(option(page, 'target', '8.0')).toHaveAttribute('aria-pressed', 'false');
  await toggle(page).click();
  await expect(toggle(page)).toBeChecked();
});

test('a refused team leaves the switch off and says why', async ({ page }) => {
  await open(page, '/', { architect_configure: 'Pause the task goal first.' });
  await button(page).click();
  await toggle(page).click();
  await expect(panel(page).getByRole('alert')).toHaveText('Council was not changed: Pause the task goal first.');
  await expect(toggle(page)).not.toBeChecked();
  expect(await calls(page)).toEqual([]);
});

test('Escape closes the panel and returns focus to the button', async ({ page }) => {
  await open(page);
  await button(page).focus();
  await page.keyboard.press('Enter');
  await expect(toggle(page)).toBeFocused();
  await expect(button(page)).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);
  await expect(button(page)).toBeFocused();
  await expect(button(page)).toHaveAttribute('aria-expanded', 'false');
});

test('the open panel follows the thread, and a pending change stays with its own thread', async ({ page }) => {
  await open(page, '/', {}, 1500);
  await button(page).click();
  await toggle(page).click();
  await expect(toggle(page)).toBeChecked();
  await page.locator('.sidebar').getByText('Refine the navigation').click();
  await expect(panel(page)).toHaveCount(0);
  await expect(button(page)).toHaveAccessibleName('Council: off');
  await button(page).click();
  await expect(toggle(page)).not.toBeChecked();
  await page.keyboard.press('Escape');
  await page.locator('.sidebar').getByText('Make search feel instant').click();
  await expect(button(page)).toHaveAccessibleName('Council: on, target 9.0', { timeout: 15_000 });
});

test('Tab wraps inside the panel', async ({ page }) => {
  await open(page);
  await button(page).click();
  await expect(toggle(page)).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  // The last control is the remembered "Turn on for new threads".
  await expect(panel(page).getByLabel('Start new threads with Council on')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(toggle(page)).toBeFocused();
});

test('the panel follows its button when the window resizes', async ({ page }) => {
  await open(page);
  await button(page).click();
  await expect(panel(page)).toBeVisible();
  await page.setViewportSize({ width: 900, height: 800 });
  await expect.poll(async () => {
    const [b, p] = await Promise.all([button(page).boundingBox(), panel(page).boundingBox()]);
    return Math.abs((b!.x + b!.width / 2) - Math.min(900 - 12 - p!.width / 2, Math.max(12 + p!.width / 2, p!.x + p!.width / 2))) < 2 && p!.x + p!.width <= 900 - 11 && p!.y + p!.height <= b!.y;
  }).toBe(true);
});

test('a refusal that lands after the panel closed is read aloud and shown on the next open', async ({ page }) => {
  await open(page, '/?council', { architect_set_council: 'Council refused by native.' });
  // Hold the native reply until the panel is actually closed. A fixed mock delay
  // can expire before Playwright presses Escape on a busy CI runner.
  await page.evaluate(() => {
    const w = window as any;
    w.__hold = w.__hold ?? {};
    w.__hold.architect_set_council = new Promise<void>(resolve => { w.__releaseCouncilSet = resolve; });
  });
  await button(page).click();
  await option(page, 'target', '8.0').click();
  await expect.poll(() => calls(page)).toHaveLength(1);
  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);
  await page.evaluate(() => (window as any).__releaseCouncilSet());
  await expect(page.locator('#composer-live')).toHaveText('Council was not changed: Council refused by native.');
  await button(page).click();
  await expect(panel(page).getByRole('alert')).toHaveText('Council was not changed: Council refused by native.');
  await expect(option(page, 'target', '9.5')).toHaveAttribute('aria-pressed', 'true');
  await page.keyboard.press('Escape');
  await button(page).click();
  await expect(panel(page).getByRole('alert')).toBeHidden();
});

test('an IME cancelling its composition keeps its Escape', async ({ page }) => {
  await open(page);
  await button(page).click();
  await expect(panel(page)).toBeVisible();
  const kept = await page.evaluate(() => {
    const event = new KeyboardEvent('keydown', { key: 'Escape', isComposing: true, bubbles: true, cancelable: true });
    document.activeElement!.dispatchEvent(event);
    return !event.defaultPrevented;
  });
  expect(kept).toBe(true);
  await expect(panel(page)).toBeVisible();
});

test("one thread's slow change does not hold up another's, and the copy says when a team turns on", async ({ page }) => {
  await open(page, '/?council', {}, 4000, 'session-1');
  await button(page).click();
  await expect(panel(page).locator('#council-about')).not.toContainText('Starts a team');
  await option(page, 'target', '9.0').click();
  await page.keyboard.press('Escape');
  await page.locator('.sidebar').getByText('Refine the navigation').click();
  await button(page).click();
  await expect(panel(page).locator('#council-about')).toHaveText('Reviewers score the work until all reach your target. Starts a team; these become your defaults.');
  await toggle(page).click();
  // Session 1's call is still waiting out its 4 s; this one does not queue behind it.
  await expect(button(page)).toHaveAccessibleName('Council: on, target 9.0', { timeout: 3000 });
});

test('turning Council on with no team updates the composer without losing its draft', async ({ page }) => {
  await open(page);
  const prompt = page.locator('#composer textarea').first();
  await prompt.fill('Council draft survives the team change');
  await button(page).click();
  await toggle(page).click();
  await expect(page.locator('#team-trigger')).toHaveAccessibleName(/: on$/);
  await expect(button(page)).toHaveAccessibleName(/Council: on/);
  await expect(prompt).toHaveValue('Council draft survives the team change');
  await expect(page.locator('#composer')).toHaveCount(1);
});

test('the note says what the settings do while Council is off', async ({ page }) => {
  await open(page);
  await button(page).click();
  // The header's description says it, after what Council does.
  await expect(panel(page).locator('#council-about')).toContainText('these become your defaults');
  await expect(panel(page).locator('[data-field="maxRounds"] button')).toHaveText(['3', '5', '10', '25']);
  await toggle(page).click();
  await expect(panel(page).locator('#council-about')).toContainText('Uses more of your plan');
});

test('a native value outside the segment shows as a selected extra option', async ({ page }) => {
  await open(page, '/?council=limit');
  await button(page).click();
  await expect(panel(page).getByText('Max rounds', { exact: true })).toBeVisible();
  const extra = panel(page).locator('[data-field="maxRounds"] [data-extra]');
  await expect(extra).toHaveText('2');
  await expect(extra).toHaveAttribute('aria-pressed', 'true');
  await expect(panel(page).locator('[data-field="maxRounds"] [aria-pressed="true"]')).toHaveCount(1);
  await option(page, 'maxRounds', '5').click();
  await expect(extra).toHaveCount(0);
});

test('targets run from 7 to 10', async ({ page }) => {
  await open(page);
  await button(page).click();
  await expect(panel(page).locator('[data-field="target"] button')).toHaveText(['7.0', '8.0', '8.5', '9.0', '9.5', '10.0']);
});

test('switching threads while the team starts says nothing went wrong', async ({ page }) => {
  await open(page, '/', {}, 0, '', { architect_profiles: 1500 });
  await button(page).click();
  await toggle(page).click();
  await page.locator('.sidebar').getByText('Refine the navigation').click();
  await page.waitForTimeout(2500);
  await expect(page.locator('#composer-live')).not.toContainText('could not start');
  await page.locator('.sidebar').getByText('Make search feel instant').click();
  await button(page).click();
  await expect(panel(page).getByRole('alert')).toBeHidden();
});

test('a canceled no-team enable clears busy and optimistic state and allows retry', async ({ page }) => {
  await open(page);
  // Hold setup before it can create a team, then cancel it by leaving the thread.
  await page.evaluate(() => {
    (window as any).__hold = { architect_profiles: new Promise<void>(resolve => { (window as any).__releaseProfiles = resolve; }) };
  });
  await button(page).click();
  await toggle(page).click();
  await expect(button(page)).toHaveAttribute('aria-busy', 'true');
  await expect(toggle(page)).toBeChecked();
  await page.locator('.sidebar').getByText('Refine the navigation').click();
  await expect(panel(page)).toHaveCount(0);
  await page.evaluate(async () => {
    (window as any).__releaseProfiles();
    await new Promise(resolve => setTimeout(resolve, 100));
  });
  await page.locator('.sidebar').getByText('Make search feel instant').click();
  await expect(button(page)).toHaveAttribute('aria-busy', 'false');
  await expect(button(page)).toHaveAccessibleName('Council: off');
  await button(page).click();
  await expect(toggle(page)).not.toBeChecked();
  await expect(panel(page).getByRole('alert')).toBeHidden();
  expect(await calls(page)).toEqual([]);
  await toggle(page).click();
  await expect(button(page)).toHaveAccessibleName('Council: on, target 9.0');
  await expect(button(page)).toHaveAttribute('aria-busy', 'false');
  await expect(toggle(page)).toBeChecked();
  expect(await calls(page)).toEqual([{ target: 9.0, maxRounds: 10, reviewers: 0 }]);
});

test('copy: Auto is the lead picking reviewers, and an open round says so far', async ({ page }) => {
  await open(page, '/?council');
  await button(page).click();
  await expect(panel(page).locator('#council-about')).toContainText('Uses more of your plan.');
  await expect(option(page, 'reviewers', 'Auto: the lead picks reviewers for the work')).toHaveAttribute('data-tip', 'Auto: the lead picks reviewers for the work');
  await expect(panel(page).locator('.council-lowest')).toHaveText(' · lowest so far 9.2');
});

test('"Turn on for new threads" starts Council with the first send of a new thread', async ({ page }) => {
  await open(page);
  await button(page).click();
  await panel(page).getByLabel('Start new threads with Council on').check();
  expect(JSON.parse(await page.evaluate(() => localStorage.getItem('pandacode.council') ?? '{}')).newThreads).toBe(true);
  await page.keyboard.press('Escape');
  const prompt = page.getByRole('textbox', { name: 'Message your coding agent' });
  const previousSession = await prompt.getAttribute('data-session-id');
  await page.locator('.new-task-button').click();
  await expect.poll(() => prompt.getAttribute('data-session-id')).not.toBe(previousSession);
  await composerReady(page);
  await expect(page.locator('.conversation-pane')).toHaveClass(/new-task-page/);
  const newSessionId = await prompt.getAttribute('data-session-id');
  expect(newSessionId).toBeTruthy();
  await prompt.fill('Add a search box');
  await prompt.press('Enter');
  await expect.poll(() => calls(page)).toEqual([{ target: 9, maxRounds: 10, reviewers: 0 }]);
  await expect.poll(() => page.evaluate(() => (window as any).__councilStarts ?? [])).toEqual(['Add a search box']);
  await expect.poll(() => page.evaluate(() => (window as any).__councilStartSessionIds ?? [])).toEqual([newSessionId]);
});

test('with Classic team setup, enabling Council on a thread with no team opens that setup', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('pandacode.teamClassic', 'true'));
  await open(page);
  await button(page).click();
  await toggle(page).click();
  await expect(page.locator('.architect-setup-popover')).toBeVisible();
  await expect(panel(page)).toHaveCount(0);
  expect(await calls(page)).toEqual([]);
});

test('panel hierarchy: one description, labels in text ink, a footer checkbox for new threads, and it fits 1280x820', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  await open(page, '/?council');
  await button(page).click();
  const intro = await panel(page).locator('#council-about').textContent();
  // What Council does, then what it costs: two sentences, one paragraph.
  expect(intro!.trim().split(/[.!?](\s|$)/).filter(part => part && part.trim()).length).toBe(2);
  // Composition has its own explanatory paragraph; the base panel still has exactly one description.
  await expect(panel(page).locator('#council-about')).toHaveCount(1);
  await expect(toggle(page)).toHaveAttribute('aria-describedby', 'council-about');
  expect(await panel(page).locator(':scope > p:not(.council-error):not([hidden])').count()).toBe(1);
  const [label, ink, weight] = await panel(page).locator('#council-target').evaluate(node => [getComputedStyle(node).color, getComputedStyle(document.querySelector('.council-panel-head label')!).color, Number(getComputedStyle(node).fontWeight)]);
  expect(label).toBe(ink); expect(weight).toBeGreaterThanOrEqual(500);
  // Saver's footer pattern: a small checkbox row.
  await expect(panel(page).locator('div.council-foot').getByRole('checkbox', { name: 'Start new threads with Council on' })).toBeVisible();
  // Saver's width (its layout width; the opening scale is presentation).
  expect(await panel(page).evaluate(node => node.offsetWidth)).toBe(300);
  // The description is at most two lines, and "10.0" keeps clear of its segment's edges.
  expect(await panel(page).locator('#council-about').evaluate(node => Math.round(node.getBoundingClientRect().height / parseFloat(getComputedStyle(node).lineHeight)))).toBeLessThanOrEqual(2);
  expect(await option(page, 'target', '10.0').evaluate(node => { const range = document.createRange(); range.selectNodeContents(node); const text = range.getBoundingClientRect(), box = node.getBoundingClientRect(); return Math.min(text.left - box.left, box.right - text.right); })).toBeGreaterThanOrEqual(6);
  expect(await panel(page).evaluate(node => node.scrollHeight <= node.clientHeight)).toBe(true);
});

/** A new thread draws its composer twice (at once, then when its page loads); a draft typed in between is lost. Waits
 *  until the prompt stays the same element across two polls. */
const composerSettled = (page: Page) => page.waitForFunction(() => {
  const seen = window as any, now = document.querySelector('#prompt'), same = Boolean(now) && seen.__prompt === now;
  seen.__prompt = now; return same;
}, undefined, { polling: 300 });

/** The next thread owns the prompt only once its session identity changed and input is enabled. */
const composerReady = (page: Page) => expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeEnabled();

async function newThreadsOn(page: Page): Promise<void> {
  await button(page).click();
  await panel(page).getByLabel('Start new threads with Council on').check();
  await page.keyboard.press('Escape');
  const prompt = page.getByRole('textbox', { name: 'Message your coding agent' });
  const previousSession = await prompt.getAttribute('data-session-id');
  await page.locator('.new-task-button').click();
  await expect.poll(() => prompt.getAttribute('data-session-id')).not.toBe(previousSession);
  await composerReady(page);
}

test('with Classic team setup, a first send starts no automatic team for Council', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('pandacode.teamClassic', 'true'));
  await open(page);
  await newThreadsOn(page);
  await page.getByRole('textbox', { name: 'Message your coding agent' }).fill('Add a search box');
  await page.getByRole('textbox', { name: 'Message your coding agent' }).press('Enter');
  await page.waitForTimeout(800);
  expect(await calls(page)).toEqual([]);
  expect(await page.evaluate(() => (window as any).__councilStarts ?? [])).toEqual([]);
});

test('a second Enter while Council turns on for the first send sends nothing more', async ({ page }) => {
  await open(page);
  const prompt = page.getByRole('textbox', { name: 'Message your coding agent' });
  // New task creates its thread asynchronously. Typing before it opens would send to the previous thread.
  const previous = await prompt.getAttribute('data-session-id');
  await newThreadsOn(page);
  expect(await prompt.getAttribute('data-session-id')).not.toBe(previous);
  // The team's start waits on a request the test holds, then releases: no timers.
  await page.evaluate(() => { (window as any).__hold = { architect_profiles: new Promise(done => { (window as any).__release = done; }) }; });
  await prompt.fill('Add a search box');
  await prompt.press('Enter');
  await prompt.press('Enter');
  // Release only once the app is actually held in the request, so the first send waits on the hold.
  await expect.poll(() => page.evaluate(() => (window as any).__heldCommand)).toBe('architect_profiles');
  await page.evaluate(() => (window as any).__release());
  await expect.poll(() => page.evaluate(() => (window as any).__councilStarts ?? [])).toEqual(['Add a search box']);
  expect(await calls(page)).toHaveLength(1);
});

test('a failed first-send enable is shown, and the message still goes', async ({ page }) => {
  // Every toast shown is recorded, so a toast that auto-hides or is replaced still counts: no timing.
  await page.addInitScript(() => {
    (window as any).__toasts = [];
    new MutationObserver(records => { for (const record of records) for (const node of record.addedNodes) if (node instanceof HTMLElement && node.matches('.toast, .toast *')) (window as any).__toasts.push(node.textContent); })
      .observe(document, { subtree: true, childList: true, characterData: true });
    // A reused toast changes its text in place: read it on any change too.
    new MutationObserver(() => { const text = document.querySelector('.toast')?.textContent; if (text) (window as any).__toasts.push(text); }).observe(document, { subtree: true, childList: true, characterData: true });
  });
  await open(page, '/', { architect_set_council: 'Council is unavailable.' });
  await newThreadsOn(page);
  await page.getByRole('textbox', { name: 'Message your coding agent' }).fill('Add a search box');
  await page.getByRole('textbox', { name: 'Message your coding agent' }).press('Enter');
  await expect.poll(() => page.evaluate(() => (window as any).__toasts.join('\n'))).toContain('Council did not turn on: Council is unavailable.');
  await expect.poll(() => page.evaluate(() => (window as any).__councilStarts ?? [])).toEqual(['Add a search box']);
});

const ready = (page: Page) => expect(page.locator('html')).toHaveAttribute('data-ready', '');

test('each segmented row is one Tab stop: arrows, Home and End move focus only, Enter or Space picks', async ({ page }) => {
  await open(page, '/?council');
  await button(page).click();
  for (const field of ['target', 'maxRounds', 'reviewers']) expect(await panel(page).locator(`[data-field="${field}"] button[tabindex="0"]`).count()).toBe(1);
  await option(page, 'target', '9.5').focus();
  await page.keyboard.press('ArrowRight');
  await expect(option(page, 'target', '10.0')).toBeFocused();
  await expect(option(page, 'target', '10.0')).toHaveAttribute('tabindex', '0');
  await page.keyboard.press('Home');
  await expect(option(page, 'target', '7.0')).toBeFocused();
  await page.keyboard.press('End');
  await expect(option(page, 'target', '10.0')).toBeFocused();
  expect(await calls(page)).toEqual([]);
  await expect(option(page, 'target', '9.5')).toHaveAttribute('aria-pressed', 'true');
  await page.keyboard.press('Enter');
  await expect.poll(() => calls(page).then(list => list.at(-1)?.target)).toBe(10);
});

test('the panel places itself again when its content changes', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 640 });
  await open(page);
  await button(page).click();
  await toggle(page).click();
  await expect(toggle(page)).toBeChecked();
  // Turning on a team redraws the composer asynchronously. Verify placement
  // after the native request and its replacement tray button have settled.
  await expect.poll(() => calls(page).then(list => list.length)).toBe(1);
  await expect(button(page)).toHaveAttribute('aria-busy', 'false');
  await expect.poll(async () => {
    const [p, b] = await Promise.all([panel(page).boundingBox(), button(page).boundingBox()]);
    return Boolean(p && b && p.y >= 0 && p.y + p.height <= b.y);
  }).toBe(true);
});

test('an open tooltip follows the composer button when its name changes', async ({ page }) => {
  await open(page, '/?council');
  await button(page).hover();
  await expect(page.locator('.tip-bubble.tip-visible')).toHaveText('Council: Round 2 of 10 · reviewing');
  await page.evaluate(() => (window as any).__councilSeat({ round: 2, lens: 'User experience', score: 8.6 }));
  // Every seat of round 2 is scored now, so the round is complete (the mock moves on like native).
  await expect(page.locator('.tip-bubble.tip-visible')).toHaveText('Council: Round 2 of 10 · fixing');
});

test('in forced colours a switch shows on and off', async ({ page }) => {
  await page.emulateMedia({ forcedColors: 'active' });
  await open(page, '/?council');
  await button(page).click();
  await expect(toggle(page)).toBeChecked();
  const on = await toggle(page).evaluate(node => getComputedStyle(node).backgroundColor);
  await toggle(page).click(); await expect(toggle(page)).not.toBeChecked();
  // WebKit can still paint the checked color while the background transition starts.
  await expect.poll(() => toggle(page).evaluate(node => getComputedStyle(node).backgroundColor)).not.toBe(on);
  if (process.env.COUNCIL_SHOTS) { await page.waitForTimeout(250); await panel(page).screenshot({ path: '/tmp/pandacode-council/forced-switches.png' }); }
});

/** Every Web Animation a Council element starts: its class, whether it was on screen in a visible window, and the
 *  animation itself, so its start time tells one play (a rebuilt node joining it) from a replay. */
const plays = (page: Page): Promise<{ starts: Record<string, number>; hidden: string[] }> => page.evaluate(async () => {
  await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
  const log = (window as any).__log.splice(0) as { name: string; visible: boolean; animation: Animation }[], starts: Record<string, number[]> = {};
  for (const { name, animation } of log) (starts[name] ??= []).push(Number(animation.startTime ?? 0));
  // A node that joins a running animation starts within a frame or two of it; a replay starts later.
  const separate = (times: number[]) => times.sort((a, b) => a - b).filter((time, index) => index === 0 || time - times[index - 1] > 50).length;
  return { starts: Object.fromEntries(Object.entries(starts).map(([name, times]) => [name, separate(times)])), hidden: log.filter(entry => !entry.visible).map(entry => entry.name) };
});

test('Auto is explained, the off note is plain, and the button is busy while a switch is on its way', async ({ page }) => {
  await open(page, '/?council', {}, 1500);
  await button(page).click();
  await expect(option(page, 'reviewers', 'Auto: the lead picks reviewers for the work')).toHaveAttribute('aria-pressed', 'true');
  await expect(option(page, 'reviewers', 'Auto: the lead picks reviewers for the work')).toHaveAttribute('data-tip', 'Auto: the lead picks reviewers for the work');
  await option(page, 'reviewers', '3').click();
  await expect(button(page)).toHaveAttribute('aria-busy', 'true');
  await expect(button(page)).toHaveAttribute('aria-busy', 'false', { timeout: 5000 });
});

test('Tab and Shift+Tab stay inside the panel through every control, from any of them (WebKit too)', async ({ page }) => {
  // Two focus round trips per stop over the whole editor; WebKit in CI is slow enough to hit the suite's 60 s
  // ceiling mid-walk, so budget extra headroom instead of dropping any edge assertion.
  test.setTimeout(180_000);
  await open(page, '/?council=composition');
  await button(page).click();
  await expect(toggle(page)).toBeFocused();
  // Exercise textareas as well as the selects, inputs, buttons and plan disclosure in the full editor.
  await panel(page).getByRole('button', { name: 'Add Architect criterion', exact: true }).click();
  await expect(panel(page).locator('.council-criterion textarea')).toBeVisible();
  const controls = panel(page).locator('input, select, textarea, button, summary, a[href], [tabindex]');
  const stops = await controls.evaluateAll(nodes => nodes.flatMap((node, index) => !node.matches(':disabled') && (node as HTMLElement).tabIndex >= 0 && (node as HTMLElement).offsetParent !== null ? [index] : []));
  const count = stops.length;
  expect(count).toBeGreaterThan(5); // base controls plus the schema v1 composition editor
  const stop = (index: number) => controls.nth(stops[(index + count) % count]);
  const preview = panel(page).locator('.council-plan-preview');
  expect(stops).toContain(await controls.evaluateAll(nodes => nodes.findIndex(node => node.matches('.council-plan-preview > summary'))));
  // The disclosure is reachable and operable without a pointer.
  await preview.locator('summary').focus();
  await page.keyboard.press('Enter');
  await expect(preview).toHaveAttribute('open', '');
  await page.keyboard.press('Enter');
  await expect(preview).not.toHaveAttribute('open');
  // Both boundaries wrap, including the composition controls between the standard rows and footer.
  await toggle(page).focus();
  await page.keyboard.press('Shift+Tab');
  await expect(panel(page).locator('.council-new-threads')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(toggle(page)).toBeFocused();
  // Check each directed edge independently from every stop, including both wraps. Repeating two full cycles
  // from every stop was quadratic in the editor's size and timed out in CI without testing new transitions.
  for (let start = 0; start < count; start++) {
    for (const [key, direction] of [['Tab', 1], ['Shift+Tab', -1]] as const) {
      await stop(start).focus();
      await expect(stop(start)).toBeFocused();
      await page.keyboard.press(key);
      await expect(stop(start + direction), `${key} from stop ${start}`).toBeFocused();
    }
  }
  // Also walk uninterrupted cycles in each direction: no control may be skipped or absorb Tab.
  for (const [key, direction] of [['Tab', 1], ['Shift+Tab', -1]] as const) {
    await stop(0).focus();
    for (let step = 1; step <= count; step++) {
      await page.keyboard.press(key);
      await expect(stop((direction * step + count) % count), `${key} cycle step ${step}`).toBeFocused();
    }
  }
  expect(await panel(page).locator('.council-new-threads').getAttribute('tabindex')).toBe('0');
  expect(await toggle(page).getAttribute('tabindex')).toBe('0');
});

test('at 900×420 the composer panel stays in the viewport and scrolls its full settings', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 420 });
  await open(page, '/?council');
  await composerSettled(page);
  await button(page).click();
  await expect(panel(page)).toBeVisible();
  const bounds = await panel(page).evaluate(node => ({
    top: node.getBoundingClientRect().top,
    bottom: node.getBoundingClientRect().bottom,
    scrollHeight: node.scrollHeight,
    clientHeight: node.clientHeight,
    overflowY: getComputedStyle(node).overflowY,
  }));
  expect(bounds.top).toBeGreaterThanOrEqual(0);
  expect(bounds.bottom).toBeLessThanOrEqual(420);
  expect(bounds.overflowY).toBe('auto');
  expect(bounds.scrollHeight).toBeGreaterThan(bounds.clientHeight);
  // Keyboard focus can reach the footer without leaving the panel's visible scrollport.
  await panel(page).locator('.council-new-threads').focus();
  expect(await panel(page).locator('.council-new-threads').evaluate(node => {
    const field = node.getBoundingClientRect(), viewport = node.closest('.council-panel')!.getBoundingClientRect();
    return field.top >= viewport.top && field.bottom <= viewport.bottom;
  })).toBe(true);
});

test('with Council on and nothing reviewed yet, the panel says so quietly', async ({ page }) => {
  await open(page, '/');
  await button(page).click();
  await toggle(page).click();
  await expect(toggle(page)).toBeChecked();
  await expect(panel(page).locator('.council-idle')).toHaveText('No changes to review yet');
  await toggle(page).click();
  await expect(panel(page).locator('.council-idle')).toBeHidden();
});

test('panel readability: the footer is meta size, and the panel is near-opaque over the card', async ({ page }) => {
  await open(page, '/?council=asking');
  await button(page).click();
  const [foot, meta] = await panel(page).locator('.council-new').evaluate(node => { const probe = document.createElement('span'); probe.style.fontSize = 'var(--type-meta)'; node.append(probe); const sizes = [getComputedStyle(node).fontSize, getComputedStyle(probe).fontSize]; probe.remove(); return sizes; });
  expect(foot).toBe(meta);
  const alpha = await panel(page).evaluate(node => { const n = getComputedStyle(node).backgroundColor.match(/[\d.]+/g)!.map(Number); return n.length > 3 ? n[3] : 1; });
  expect(alpha).toBeGreaterThanOrEqual(0.9);
});

test('turning Council on and a refusal are read aloud, even with the panel open', async ({ page }) => {
  await open(page);
  await button(page).click(); await toggle(page).click();
  await expect(page.locator('#composer-live')).toContainText('Council is on. Target 9.0.');
  await open(page, '/?council', { architect_set_council: 'Council refused by native.' });
  await button(page).click();
  await option(page, 'target', '8.0').click();
  await expect(panel(page).locator('.council-error')).toBeVisible();
  await expect(page.locator('#composer-live')).toContainText('Council was not changed: Council refused by native.');
});

for (const [kind, state, score, extra] of [
  ['', 'Round 2 of 10 · reviewing', '9.2 / 9.5 so far', ''],
  ['fixing', 'Round 1 of 10 · fixing', '8.3 / 9.5', ''],
  ['asking', 'Needs you', '8.3 / 9.5', 'actions'],
  ['passed', 'Passed at 9.5', '9.5 / 9.5', 'dismiss'],
  ['accepted', 'Accepted at 8.3', '8.3 / 9.5', 'dismiss'],
  ['limit', 'Stopped at round limit (2 of 2)', '8.7 / 9.5', 'raise'],
  ['finished', 'Finished below target', '8.3 / 9.5', 'hint'],
] as const) {
  test(`the strip in the prompt box reads ${kind || 'reviewing'}`, async ({ page }) => {
    await open(page, `/?council=${kind}`);
    await expect(strip(page)).toHaveAccessibleName('Council');
    await expect(strip(page).locator('.council-strip-state')).toHaveText(state);
    await expect(strip(page).locator('.council-strip-score')).toHaveText(score);
    // Inside the prompt box, above the input.
    expect(await strip(page).evaluate(node => Boolean(node.closest('#composer')) && Boolean(node.compareDocumentPosition(document.querySelector('#prompt')!) & Node.DOCUMENT_POSITION_FOLLOWING))).toBe(true);
    await expect(strip(page).getByRole('button', { name: 'Keep fixing' })).toHaveCount(extra === 'actions' ? 1 : 0);
    await expect(strip(page).getByRole('button', { name: 'Raise max rounds' })).toHaveCount(extra === 'raise' ? 1 : 0);
    await expect(strip(page).getByRole('button', { name: 'Dismiss Council result' })).toHaveCount(extra === 'dismiss' || extra === 'raise' || extra === 'hint' ? 1 : 0);
    if (extra === 'hint') await expect(strip(page).locator('.council-strip-hint')).toHaveText('Send a message to continue, or lower the target.');
    // Collapsed by default; never a card in the thread.
    await expect(disclosure(page)).toHaveAttribute('aria-expanded', 'false');
    await expect(page.locator('.council-card')).toHaveCount(0);
  });
}

test('no strip while Council is off, or on with no round yet', async ({ page }) => {
  await open(page, '/');
  await expect(strip(page)).toHaveCount(0);
  await button(page).click(); await toggle(page).click();
  await expect(button(page)).toHaveAttribute('data-on', '');
  await expect(strip(page)).toHaveCount(0);
});

test('a stopped team: the strip says how to continue', async ({ page }) => {
  await open(page, '/?council');
  await page.locator('#agents-toggle').click();
  await page.locator('.architect-panel').getByRole('button', { name: 'Stop team' }).click();
  await page.keyboard.press('Escape');
  await expect(strip(page).locator('.council-strip-state')).toHaveText(/^Stopped · round 2 of 10/);
  await expect(strip(page).locator('.council-strip-hint')).toHaveText('Send a message to continue.');
});

test('expand and collapse: the reviewers of the latest scored round, remembered per thread', async ({ page }) => {
  await open(page, '/?council=fixing');
  const rows = strip(page).locator('.council-row');
  await expect(rows).toHaveCount(0);
  await disclosure(page).click();
  await expect(disclosure(page)).toHaveAttribute('aria-expanded', 'true');
  await expect(rows).toHaveCount(3);
  await expect(rows.first()).toHaveAccessibleName('Correctness: 8.3, below target. Open reviewer');
  await expect(rows.locator('.council-row-score')).toHaveText(['8.3', '9.1', '8.8']);
  await page.locator('.sidebar').getByText('Refine the navigation').click();
  await expect(strip(page)).toHaveCount(0);
  await page.locator('.sidebar').getByText('Make search feel instant').click();
  await expect(rows).toHaveCount(3);
  await disclosure(page).click();
  await expect(rows).toHaveCount(0);
});

test('a running round shows a pulse; a settled cycle reads first → final', async ({ page }) => {
  await open(page, '/?council');
  await disclosure(page).click();
  await expect(strip(page).locator('.council-row').nth(2).locator('.council-pulse')).toHaveCount(1);
  await open(page, '/?council=passed');
  await disclosure(page).click();
  await expect(strip(page).locator('.council-row').first().locator('.council-first')).toHaveText('8.3 → ');
});

test('clicking a reviewer row opens that reviewer, like a worker row', async ({ page }) => {
  await open(page, '/?council=fixing');
  await disclosure(page).click();
  await strip(page).locator('.council-row').filter({ hasText: 'Security' }).click();
  await expect(page.locator('.architect-worker-meta strong')).toHaveText('Security');
  await expect(page.locator('.architect-panel').getByRole('button', { name: 'Back to workers', exact: true })).toBeFocused();
});

test('asking: Keep fixing sends once, the strip reads fixing at once, and focus lands on the strip', async ({ page }) => {
  await open(page, '/?council=asking');
  await strip(page).getByRole('button', { name: 'Keep fixing' }).click();
  await expect(strip(page).locator('.council-strip-state')).toHaveText('Round 1 of 10 · fixing');
  await expect(strip(page).getByRole('button', { name: 'Keep fixing' })).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => (window as any).__councilStarts ?? [])).toEqual(['Keep fixing until every reviewer reaches the target.']);
  await expect(disclosure(page)).toBeFocused();
});

test('asking: Accept and finish, then the settled strip can be dismissed until the next cycle', async ({ page }) => {
  await open(page, '/?council=asking');
  await strip(page).getByRole('button', { name: 'Accept and finish' }).click();
  await expect(strip(page).locator('.council-strip-state')).toHaveText('Accepted at 8.3');
  await expect(page.locator('#composer-live')).toContainText('Council: Accepted at 8.3');
  await strip(page).getByRole('button', { name: 'Dismiss Council result' }).click();
  await expect(strip(page)).toHaveCount(0);
  await expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeFocused();
  // Still dismissed after the composer draws again (another thread and back).
  await page.locator('.sidebar').getByText('Refine the navigation').click();
  await page.locator('.sidebar').getByText('Make search feel instant').click();
  await expect(button(page)).toBeVisible();
  await expect(strip(page)).toHaveCount(0);
});

test('an action that fails: all three busy while it runs, then its failure in the strip and focus back on it', async ({ page }) => {
  await open(page, '/?council=asking', { architect_council_accept: 'Native refused.' });
  // Hold the native answer until the intermediate busy state is asserted.
  // A fixed 800ms mock delay raced against slow CI browser instrumentation.
  await page.evaluate(() => {
    const w = window as any;
    w.__hold = w.__hold ?? {};
    w.__hold.architect_council_accept = new Promise<void>(resolve => { w.__releaseCouncilAccept = resolve; });
  });
  const accept = strip(page).getByRole('button', { name: 'Accept and finish' });
  await accept.focus(); await page.keyboard.press('Enter');
  for (const name of ['Keep fixing', 'Lower target', 'Accept and finish']) await expect(strip(page).getByRole('button', { name })).toHaveAttribute('aria-disabled', 'true');
  await page.evaluate(() => (window as any).__releaseCouncilAccept());
  await expect(strip(page).getByRole('alert')).toHaveText('Accept and finish did not go through: Native refused.');
  await expect(accept).toBeFocused();
  await expect(strip(page).getByRole('button', { name: 'Keep fixing' })).not.toHaveAttribute('aria-disabled', 'true');
});

test('Lower target and Raise max rounds open the compact panel from the strip', async ({ page }) => {
  await open(page, '/?council=asking');
  const lower = strip(page).getByRole('button', { name: 'Lower target' });
  await lower.click();
  await expect(panel(page)).toHaveAccessibleName('Lower target');
  await expect(lower).toHaveAttribute('aria-expanded', 'true');
  await expect(panel(page).locator('[data-field="target"] > button:visible')).toHaveText(['7.0', '8.0', '8.5', '9.0']);
  // Lowering to a value still above the lowest keeps focus in the panel.
  await expect(option(page, 'target', '9.0')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect.poll(() => calls(page).then(list => list.at(-1)?.target)).toBe(9);
  await expect(option(page, 'target', '8.5')).toBeFocused();
  // Lowering to the lowest passes: the control goes, the panel closes and focus goes to the prompt.
  await page.keyboard.press('ArrowLeft'); await page.keyboard.press('ArrowLeft'); await page.keyboard.press('Enter');
  await expect(strip(page).locator('.council-strip-state')).toHaveText(/^Passed at 8.3/);
  await expect(panel(page)).toHaveCount(0);
  await expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeFocused();
  await open(page, '/?council=limit');
  await strip(page).getByRole('button', { name: 'Raise max rounds' }).click();
  await expect(panel(page)).toHaveAccessibleName('Raise max rounds');
  await expect(panel(page).locator('#council-maxRounds')).toHaveText('2 of 2 rounds used');
  await expect(option(page, 'maxRounds', '10')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(strip(page).locator('.council-strip-state')).toHaveText('Round 2 of 10 · fixing');
});

test('at the minimum target there is no empty Lower target picker and acceptance keeps focus', async ({ page }) => {
  await page.route('**/src/preview-architect.ts*', async route => {
    const response = await route.fetch();
    await route.fulfill({ response, body: (await response.text()).replace('target: 9.5, maxRounds:', 'target: 7, maxRounds:') });
  });
  await open(page, '/?council=asking');
  await composerSettled(page);
  await expect(strip(page).getByRole('button', { name: 'Lower target' })).toHaveCount(0);
  await expect(strip(page).getByRole('button', { name: 'Keep fixing' })).toBeEnabled();
  await strip(page).getByRole('button', { name: 'Accept and finish' }).click();
  await expect(disclosure(page)).toBeFocused();
  await expect(panel(page)).toHaveCount(0);
});

for (const used of [25, 30]) test(`at ${used} used rounds there is no empty Raise max rounds picker`, async ({ page }) => {
  await open(page, '/?council=limit');
  await composerSettled(page);
  await page.evaluate(used => (window as any).__councilSeat({ round: 2, lens: 'Correctness', score: 8.7, council: { state: 'limit', round: used } }), used);
  await expect(strip(page).getByRole('button', { name: 'Raise max rounds' })).toHaveCount(0);
  await disclosure(page).focus();
  await page.keyboard.press('Enter');
  await expect(disclosure(page)).toBeFocused();
  await expect(panel(page)).toHaveCount(0);
});

// Each case exercises a cold preview boot. Four independent navigations in a
// single 60-second test can exhaust the deadline on loaded CI runners before
// the final assertion even runs. Keep every state and the rendered cue oracle.
for (const scenario of [
  { state: 'reviewing', url: '/?council', name: 'Council: Round 2 of 10 · reviewing', cue: false },
  { state: 'asking', url: '/?council=asking', name: 'Council needs you', cue: true },
  { state: 'passed', url: '/?council=passed', name: /^Council: Passed/, cue: true },
  { state: 'accepted', url: '/?council=accepted', name: /^Council: Accepted/, cue: false },
]) {
  test(`the tray button is settings only: no score badge, cue dot in ${scenario.state}`, async ({ page }) => {
    await open(page, scenario.url);
    await expect(button(page).locator('b')).toHaveCount(0);
    await expect(button(page)).toHaveAccessibleName(scenario.name);
    const glyph = button(page).locator('.council-glyph');
    if (!scenario.cue) await expect(glyph).toHaveAttribute('data-cue','');
    await expect.poll(() => glyph.evaluate(node => {
      const marker = getComputedStyle(node, '::after');
      // "normal" and "none" are both unrendered CSS content values.
      // Require the six-pixel cue itself, not merely a non-"none" style.
      return marker.content === '""' && marker.width === '6px' && marker.height === '6px';
    })).toBe(scenario.cue);
  });
}

test('in the thread, reviewers are ordinary worker rows with their verdict as status', async ({ page }) => {
  await open(page, '/?council=fixing');
  await page.locator('.team-progress-toggle').first().click();
  const row = page.locator('.team-progress-worker').filter({ hasText: 'Correctness' });
  await expect(row.locator('.team-progress-status')).toHaveText('Scored 8.3 · below 9.5');
  await expect(row).toHaveAttribute('data-status', 'score-below');
});

test('the Agents flyout shows the state line and reviewer rows, no actions', async ({ page }) => {
  await open(page, '/?council=asking');
  await page.locator('#agents-toggle').click();
  const summary = page.locator('.architect-panel .council-summary');
  await expect(summary.locator('.council-summary-state')).toContainText('Needs you');
  await expect(summary.locator('.council-row')).toHaveCount(3);
  await expect(summary.getByRole('button', { name: /Keep fixing|Accept|Lower target/ })).toHaveCount(0);
  await summary.locator('.council-row').first().click();
  await expect(page.locator('.architect-worker-meta strong')).toHaveText('Correctness');
});

/** Every Web Animation on a Council element (the strip, the tray button), by class. */
async function recordMotion(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const animate = Element.prototype.animate;
    (window as any).__motion = [];
    Element.prototype.animate = function (this: Element, ...args: Parameters<Element['animate']>) {
      if (this.closest('.council-strip, .composer-council-button')) (window as any).__motion.push({ name: this.getAttribute('class') ?? this.tagName, frames: JSON.stringify(args[0]) });
      return animate.apply(this, args);
    };
  });
}
const motion = (page: Page): Promise<{ name: string; frames: string }[]> => page.evaluate(() => (window as any).__motion.splice(0));

for (const known of [false, true]) test(`motion: ${known ? 'a known empty Council enters' : 'an unknown Council hydrates quietly'} after a delayed first strip paint`, async ({ page }) => {
  await recordMotion(page);
  // Isolate the model/paint gap: a slow initial load and a real later round must have different baselines.
  await page.route('**/__council-motion', route => route.fulfill({ contentType: 'text/html', body: '<html data-ready><body><div id="composer"></div></body></html>' }));
  await page.goto('/__council-motion');
  await page.evaluate(async known => {
    const { createCouncil } = await import('/src/council-panel.ts');
    let team: any = null, loaded = known;
    const council = createCouncil({
      team: () => team, loaded: () => loaded, call: async () => null as any,
      startTeam: async () => false, updated: () => {}, keepFixing: async () => {},
      classicSetup: () => false, openClassicSetup: () => {}, announce: () => {},
    });
    document.querySelector('#composer')!.innerHTML = council.button('delayed') + council.strip('delayed');
    council.sync('delayed');
    (window as any).__hydrateCouncil = () => {
      loaded = true;
      team = {
        sessionId: 'delayed', status: 'running', config: { council: { target: 9.5, maxRounds: 10, reviewers: 0 } },
        councilStatus: { state: 'reviewing', round: 1, lowest: null, target: 9.5, stale: false },
        workers: [{ id: 'seat', name: 'Correctness', status: 'running', createdAt: 1, council: { round: 1, lens: 'Correctness', score: null } }],
      };
      council.button('delayed'); // The snapshot is known before the strip's deferred paint.
    };
    (window as any).__paintCouncil = () => council.sync('delayed');
    (window as any).__changeCouncil = () => { team.councilStatus.state = 'fixing'; council.sync('delayed'); };
  }, known);
  await page.waitForTimeout(700);
  await page.evaluate(() => (window as any).__hydrateCouncil());
  await page.waitForTimeout(700);
  await page.evaluate(() => (window as any).__paintCouncil());
  await expect(strip(page)).toBeVisible();
  const initial = await motion(page);
  if (known) expect(initial.filter(entry => entry.name === 'council-strip')).toHaveLength(1);
  else expect(initial).toEqual([]);
  await page.waitForTimeout(250);
  await page.evaluate(() => (window as any).__changeCouncil());
  await expect(strip(page).locator('.council-strip-state')).toHaveText('Round 1 of 10 · fixing');
  expect((await motion(page)).some(entry => entry.name === 'council-strip-state')).toBe(true);
});

test('motion: nothing on load or thread switch; the strip enters with a short fade and rise; the state cross-fades; a score lands; the glyph pops for asking', async ({ page }) => {
  await recordMotion(page);
  await open(page, '/?council=fixing');
  await settle(page);
  expect(await motion(page)).toEqual([]);
  await page.locator('.sidebar').getByText('Refine the navigation').click();
  await page.locator('.sidebar').getByText('Make search feel instant').click();
  await expect(strip(page)).toBeVisible(); await page.waitForTimeout(700);
  expect(await motion(page)).toEqual([]);
  await disclosure(page).click();
  await page.evaluate(() => (window as any).__councilSeat({ round: 2, lens: 'Correctness', score: null }));
  await expect(strip(page).locator('.council-strip-state')).toHaveText('Round 2 of 10 · reviewing');
  let played = await motion(page);
  expect(played.map(entry => entry.name)).toContain('council-strip-state');
  expect(JSON.parse(played.find(entry => entry.name === 'council-strip-state')!.frames)[0].opacity).toBe(0.4);
  await page.evaluate(() => (window as any).__councilSeat({ round: 2, lens: 'Correctness', score: 9.0, council: { state: 'fixing', round: 2, lowest: 9.0 } }));
  await expect(strip(page).locator('.council-row-score').first()).toHaveText('9.0');
  played = await motion(page);
  expect(played.some(entry => entry.name === 'council-row-score' && entry.frames.includes('scale'))).toBe(true);
  await page.evaluate(() => (window as any).__councilAsk());
  await expect(strip(page).locator('.council-strip-state')).toHaveText('Needs you');
  await expect.poll(async () => (await page.evaluate(() => (window as any).__motion as { name: string; frames: string }[])).some(entry => entry.name === 'council-glyph' && entry.frames.includes('scale'))).toBe(true);
});

test('motion: the strip enters when the first round starts, and never animates the composer\'s height', async ({ page }) => {
  await recordMotion(page);
  // A settled, dismissed strip comes back when the next round starts: it enters then.
  await open(page, '/?council=fixing');
  await settle(page);
  await page.evaluate(() => (window as any).__councilAsk());
  await strip(page).getByRole('button', { name: 'Accept and finish' }).click();
  await strip(page).getByRole('button', { name: 'Dismiss Council result' }).click();
  await expect(strip(page)).toHaveCount(0);
  await motion(page);
  await page.evaluate(() => (window as any).__councilSeat({ round: 2, lens: 'Correctness', score: null, council: { state: 'reviewing', round: 2, lowest: null } }));
  await expect(strip(page)).toBeVisible();
  await expect.poll(async () => (await page.evaluate(() => (window as any).__motion as { name: string; frames: string }[])).filter(entry => entry.name === 'council-strip')).toHaveLength(1);
  const [enter] = (await motion(page)).filter(entry => entry.name === 'council-strip');
  const frames = JSON.parse(enter.frames);
  expect(frames[0].opacity).toBe(0); expect(frames[0].transform).toBe('translateY(4px)');
  expect(enter.frames).not.toMatch(/height/);
});

test('reduced motion: nothing animates, and every state still lands', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await recordMotion(page);
  await open(page, '/?council=fixing');
  await settle(page);
  await disclosure(page).click();
  await page.evaluate(() => (window as any).__councilSeat({ round: 2, lens: 'Correctness', score: 9.0, council: { state: 'fixing', round: 2, lowest: 9.0 } }));
  await page.evaluate(() => (window as any).__councilAsk());
  await expect(strip(page).locator('.council-strip-state')).toHaveText('Needs you');
  expect(await motion(page)).toEqual([]);
});

test('keyboard: the strip comes before the input, and its controls in reading order', async ({ page, browserName }) => {
  await open(page, '/?council=asking');
  await expect(strip(page).getByRole('button', { name: 'Keep fixing' })).toBeVisible();
  // In document order: the disclosure, the three actions, then the input.
  expect(await page.evaluate(() => [...document.querySelectorAll('#composer .council-strip button, #prompt')].map(node => node.id === 'prompt' ? 'prompt' : node.classList.contains('council-strip-toggle') ? 'toggle' : node.textContent!.trim()))).toEqual(['toggle', 'Keep fixing', 'Lower target', 'Accept and finish', 'prompt']);
  // WebKit's Tab skips buttons unless Full Keyboard Access is on; the order above is what it follows when it is.
  if (browserName === 'webkit') return;
  await disclosure(page).focus();
  const order: string[] = [];
  for (let step = 0; step < 4; step++) { order.push(await page.evaluate(() => (document.activeElement as HTMLElement).textContent?.trim() || document.activeElement!.getAttribute('aria-label') || '')); await page.keyboard.press('Tab'); }
  expect(order.slice(1)).toEqual(['Keep fixing', 'Lower target', 'Accept and finish']);
  await expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeFocused();
});

test('asking is read aloud once, through the composer live region', async ({ page }) => {
  await open(page, '/?council=fixing');
  await settle(page);
  await page.evaluate(() => (window as any).__councilAsk());
  await expect(page.locator('#composer-live')).toHaveText(/^Council: Needs you\. /);
});

for (const width of [1280, 560]) {
  test(`the strip fits the composer at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 860 });
    await open(page, '/?council=asking');
    await expect(strip(page)).toBeVisible();
    const fits = await page.evaluate(() => {
      const box = document.querySelector('#composer')!.getBoundingClientRect();
      return [...document.querySelectorAll('#composer .council-strip *')].every(node => { const rect = node.getBoundingClientRect(); return !rect.width || (rect.left >= box.left - 0.5 && rect.right <= box.right + 0.5); });
    });
    expect(fits).toBe(true);
    if (!process.env.COUNCIL_SHOTS) return;
    for (const theme of ['dark', 'light'] as const) for (const kind of ['', 'asking', 'passed', 'accepted', 'limit', 'finished']) {
      await page.addInitScript(mode => localStorage.setItem('pandacode.theme', mode), theme);
      await open(page, `/?council=${kind}`);
      await page.waitForTimeout(400);
      await page.locator('#composer-area').screenshot({ path: `/tmp/pandacode-council/strip-${theme}-${width}-${kind || 'reviewing'}.png` });
      if (kind === 'passed') { await disclosure(page).click(); await page.waitForTimeout(200); await page.locator('#composer-area').screenshot({ path: `/tmp/pandacode-council/strip-${theme}-${width}-expanded.png` }); }
    }
  });
}
});
test('historical claims render inertly and never claim verified native approval', async ({ page }) => {
  await open(page, '/?council=composition');
  const html = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    return councilReadOnlyPresenterHtml({
      cycleId: 'root:7',
      historicalReportedFindings: [{
        schemaVersion: 1, id: 'root:7:worker:7:0', cycleId: 'root:7', round: 1,
        workerId: 'reviewer-a', reportMessageId: 7, lens: 'Security',
        severity: 'high', category: 'Authorization',
        title: '<img src=x onerror=alert(1)>',
        explanation: 'Earlier unresolved claim', artifactRevision: 'revision:1',
        verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false,
      }, {
        schemaVersion: 1, id: 'root:6:worker:6:0', cycleId: 'root:6', round: 1,
        workerId: 'reviewer-b', reportMessageId: 6, lens: 'Security',
        severity: 'medium', category: 'Regression',
        title: '<script>alert(2)</script>', explanation: 'Same-task historical report',
        artifactRevision: 'revision:0', verifiedEvidenceRefs: [],
        evidenceVerified: false, locationVerified: false,
      }, {
        schemaVersion: 1, id: 'foreign:6:worker:6:0', cycleId: 'foreign:6', round: 1,
        workerId: 'foreign', reportMessageId: 6, lens: 'Private',
        severity: 'high', category: 'Foreign', title: 'Foreign private claim',
        explanation: 'Never render', artifactRevision: 'foreign', verifiedEvidenceRefs: [],
        evidenceVerified: false, locationVerified: false,
      }],
    });
  });
  await page.evaluate(html => {
    const host = document.createElement('div');
    host.id = 'council-historical-proof';
    host.innerHTML = html;
    document.body.append(host);
  }, html);
  const history = page.locator('#council-historical-proof').getByRole('region', { name: 'Earlier reviewer-reported findings' });
  await expect(history).toContainText('<img src=x onerror=alert(1)>');
  await expect(history).toContainText('not proof of fixes');
  await expect(history).toContainText('Finding ID root:7:worker:7:0');
  await expect(history).toContainText('Same-task historical report');
  await expect(history).toContainText('Cycle root:6');
  await expect(history).toContainText('<script>alert(2)</script>');
  await expect(history).not.toContainText('Foreign private claim');
  await expect(history.locator('img')).toHaveCount(0);
  await expect(history.locator('script')).toHaveCount(0);
  await expect(page.locator('#council-historical-proof')).not.toContainText('Verified native pass');
});
test('current scored reviewer claims stay unverified and HTML inert', async ({ page }) => {
  await open(page, '/?council=composition');
  const html = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    return councilReadOnlyPresenterHtml({
      cycleId: 'task:9',
      reportedFindings: [{
        schemaVersion: 1, id: 'task:9:seat:99:0', cycleId: 'task:9', round: 2,
        workerId: 'seat-1', reportMessageId: 99, lens: 'Authorization',
        severity: 'critical', category: 'security',
        title: '<img src=x onerror=alert(1)>',
        explanation: 'Reported but not independently verified',
        artifactRevision: 'revision:2',
        verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false,
      }],
    });
  });
  await page.evaluate(html => {
    const host = document.createElement('div');
    host.id = 'council-claims-proof';
    host.innerHTML = html;
    document.body.append(host);
  }, html);
  const section = page.locator('#council-claims-proof').getByRole('region', { name: 'Current reviewer-reported findings' });
  await expect(section).toContainText('<img src=x onerror=alert(1)>');
  await expect(section).toContainText('not independently verified');
  await expect(section.locator('img')).toHaveCount(0);
  await expect(page.locator('#council-claims-proof')).not.toContainText('Verified native pass');
});

test('nested child leaf scores render verified numbers and criterion outcomes, withholding stale and foreign rows', async ({ page }) => {
  await open(page, '/?council=composition');
  const markup = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    return councilReadOnlyPresenterHtml({
      cycleId: 'root:2',
      childReceipts: [{ rootCycleId: 'root:2', parentSeatId: 'seat-2', childCycleId: 'child:4', botId: 'reviewer-a', artifactRevision: 'rev-4', policyFingerprint: 'policy-hash', status: 'passed', minScore: 9.4, leafScoreRefs: ['leaf-a:1'], findingsRefs: [], evidenceRefs: [], snapshotFingerprint: 'snapshot-hash' }],
      councilChildLeafScores: [
        { rootCycleId: 'root:2', parentSeatId: 'seat-2', childCycleId: 'child:4', childSeatId: 'leaf-a', reviewerId: 'reviewer-leaf', attempt: 1, round: 1, score: 9.4, criterionOutcomes: [{ criterionId: 'security', score: 9.4, verifiedEvidenceRefs: ['src/a.ts'] }], artifactRevision: 'rev-4', receiptRef: 'leaf-a:1' },
        { rootCycleId: 'root:2', parentSeatId: 'seat-2', childCycleId: 'child:4', childSeatId: 'stale-leaf', reviewerId: 'stale-reviewer', attempt: 1, round: 1, score: 9.9, criterionOutcomes: [], artifactRevision: 'rev-3', receiptRef: 'stale-leaf:1' },
        { rootCycleId: 'older:1', parentSeatId: 'seat-2', childCycleId: 'child:4', childSeatId: 'older-leaf', reviewerId: 'older-reviewer', attempt: 1, round: 1, score: 9.8, criterionOutcomes: [], artifactRevision: 'rev-4', receiptRef: 'leaf-a:1' },
      ],
    } as any);
  });
  await page.evaluate(markup => {
    const host = document.createElement('section'); host.id = 'council-nested-leaf-test'; host.innerHTML = markup; document.body.append(host);
  }, markup);
  const child = page.locator('#council-nested-leaf-test [data-level="child-council"]');
  await expect(child).toHaveAttribute('data-leaf-scores', '1');
  const reviewer = child.locator('[data-level="reviewer"][data-score-verified="true"]');
  await expect(reviewer).toHaveCount(1);
  await expect(reviewer.locator(':scope > summary')).toContainText('Verified score 9.4 / 10');
  await expect(reviewer.locator('.council-inspector-criteria')).toContainText('security');
  await expect(reviewer.locator('.council-inspector-criteria')).toContainText('9.4 / 10');
  await expect(child).not.toContainText('Score Unknown');
  await expect(child).not.toContainText('stale-leaf');
  await expect(child).not.toContainText('older-leaf');
});

test('S2 and S3 ledger decision references remain non-approving and cycle-scoped', async ({ page }) => {
  await open(page, '/?council=composition');
  const html = await page.evaluate(async () => {
    const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
    const item = (phase: string, strategy: string, rootCycleId: string, id: string) => ({
      id: 'usage-' + id, rootCycleId, childCycleId: null,
      attemptId: 'reviewer:1', reviewerId: 'reviewer', roundId: rootCycleId + ':2',
      seatId: 'reviewer', scope: 'root', phase, strategy,
      terminalStatus: 'passed', decisionIds: [id],
      queueWaitMs: { status: 'unknown' }, elapsedMs: { status: 'unknown' },
      retries: { status: 'measured', value: 0 }, escalations: { status: 'measured', value: 0 },
      inputTokens: { status: 'unknown' }, outputTokens: { status: 'unknown' },
      requestCount: { status: 'unknown' },
      budgetConsumption: {
        concurrentLeaves: { status: 'unknown' },
        leafReviews: { status: 'unknown' },
        estimatedCostMicros: { status: 'unknown' },
      },
    });
    return councilReadOnlyPresenterHtml({
      cycleId: 'root:1',
      status: { state: 'reviewing', round: 2, lowest: null, target: 9, stale: false },
      usage: [
        item('escalation', 'escalated', 'root:1', 'native-s2-decision'),
        item('challenge', 'two_phase', 'root:1', 'native-s3-decision'),
        item('challenge', 'two_phase', 'foreign:1', 'foreign-decision'),
        item('review', 'parallel', 'root:1', 'not-a-decision'),
      ],
    } as any);
  });
  await page.evaluate(markup => {
    const holder = document.createElement('section');
    holder.id = 'native-strategy-decisions-test';
    holder.innerHTML = markup;
    document.body.append(holder);
  }, html);
  const inspector = page.locator('#native-strategy-decisions-test .council-ledger');
  const decisions = inspector.locator('.council-ledger-strategy-decisions');
  await expect(decisions).toContainText('S2/S3 native decision references · 2');
  await expect(decisions).toContainText('native-s2-decision');
  await expect(decisions).toContainText('native-s3-decision');
  await expect(decisions).toContainText('not proof that the Council');
  await expect(decisions).not.toContainText('foreign-decision');
  await expect(decisions).not.toContainText('not-a-decision');
  await expect(inspector).not.toContainText('Council · passed');
});
