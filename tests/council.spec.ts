import { expect, test, type Page } from '@playwright/test';
import { capturePreviewBoot } from './preview-boot-diagnostics.mjs';

const button = (page: Page) => page.locator('.composer-council-button');
const panel = (page: Page) => page.locator('.council-panel');
const toggle = (page: Page) => panel(page).getByRole('switch', { name: 'Council' });
/** Eligible reviewer identities, excluding the current task executor and unavailable bots. */
const eligibleReviewers = (page: Page) => panel(page).locator('.council-bots input[data-reviewer-bot]:not(:disabled)');
const option = (page: Page, field: string, name: string) => panel(page).locator(`[data-field="${field}"]`).getByRole('button', { name, exact: true });
type ReviewerFixture = { ids: string[]; bots: { id: string; name: string; role: string; provider: string; model: string; paused: boolean; skills?: string[]; available?: boolean; reason?: string }[] };

// The first paint can be slow on a busy machine; what is under test is what happens after it.
test.setTimeout(60_000);

/** Records every architect_set_council; `refuse` makes the mock refuse a command, like a native error. */
async function open(page: Page, url = '/', refuse: Record<string, string> = {}, delay = 0, delaySession = '', slow: Record<string, number> = {}, reviewers?: ReviewerFixture, inspection?: object | null, recovery?: 'eligible' | 'denied', criteriaPreset?: object): Promise<void> {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    // Vite serves transpiled JavaScript here: injected mocks must not contain TypeScript syntax.
    const source = await response.text();
    const body = source.replace(/switch\s*\(command\)\s*\{/, `
      if (window.__firstSendTrace && ['architect_profiles', 'architect_configure', 'architect_set_council', 'architect_start', 'send_message'].includes(command)) window.__firstSendTrace('native-ingress', command, args.sessionId);
      if (command === 'architect_set_council') (window.__councilCalls ??= []).push(structuredClone(args.council));
      if (command === 'architect_start') (window.__councilStarts ??= []).push(args.text);
      if (command === 'architect_council_accept') {
        (window.__councilAccepts ??= []).push(args.sessionId);
        (window.__councilAcceptRequests ??= []).push(structuredClone(args));
      }
      if (command === 'architect_set_council' && ${delay} && (!${JSON.stringify(delaySession)} || args.sessionId === ${JSON.stringify(delaySession)})) await new Promise(done => setTimeout(done, ${delay}));
      if (${JSON.stringify(slow)}[command]) await new Promise(done => setTimeout(done, ${JSON.stringify(slow)}[command]));
      if (command === 'architect_profiles' && window.__firstSendProfileGate) {
        const pending = window.__firstSendProfileGate(args);
        if (pending) await pending;
      }
      if (window.__hold?.[command]) await window.__hold[command];
      if (${JSON.stringify(refuse)}[command]) {
        if (window.__firstSendTrace) window.__firstSendTrace('fixture-refusal', command, args.sessionId);
        throw new Error(${JSON.stringify(refuse)}[command]);
      }
      if (command === 'architect_get' && ${Boolean(reviewers)}) {
        const team = architect.get(args.sessionId);
        if (team?.config.council) team.config.council.reviewerBotIds = ${JSON.stringify(reviewers?.ids ?? [])};
        return team;
      }
      if (command === 'architect_council_reviewer_options' && ${Boolean(reviewers)}) return ${JSON.stringify(reviewers?.bots ?? [])};
      if (command === 'architect_council_inspect' && window.__councilInspectionError) throw new Error(window.__councilInspectionError);
      if (command === 'architect_council_inspect' && ${inspection !== undefined}) return (window.__councilInspectorOverride ?? ${JSON.stringify(inspection ?? null)});
      if (command === 'architect_get' && ${Boolean(criteriaPreset)}) {
        const team = architect.get(args.sessionId);
        if (team?.config.council) return { ...team, config: { ...team.config, council: { ...team.config.council, ...${JSON.stringify(criteriaPreset ?? {})} } } };
      }
      if (command === 'architect_get' && ${Boolean(recovery)}) {
        const current = architect.get(args.sessionId);
        if (current?.config.council) return {
          ...current, status: 'paused', config: { ...current.config, council: {
            ...current.config.council, nestedBotReviewers: [
              { botId: 'child-reviewer', childReviewers: 2, childTarget: 9, childMaxRounds: 2 },
            ],
          } },
        };
      }
      if (command === 'architect_control' && args.action === 'recover' && ${Boolean(recovery)}) {
        (window.__councilRecoverCalls ??= []).push(structuredClone(args));
        if (${recovery === 'denied'}) throw new Error(window.__councilRecoveryError ?? 'child_council_recovery_denied: interrupted child has existing work.');
        return architect.get(args.sessionId);
      }
      switch (command) {
    `);
    if (body === source) throw new Error('Council preview command interceptor was not installed.');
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
test('a removed Council cannot reappear when the Architect view finishes loading', async ({ page }) => {
  capturePreviewBoot(page);
  await page.goto('/');
  await expect(page.locator('html')).toHaveAttribute('data-preview-boot-complete', 'true');
  await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-1');
  const host = page.locator('.architect-host');
  await expect(host).toHaveCount(0);

  let release!: () => void;
  let entered!: () => void;
  const held = new Promise<void>(resolve => { release = resolve; });
  const requested = new Promise<void>(resolve => { entered = resolve; });
  await page.route('**/src/architect.ts*', async route => {
    entered();
    await held;
    await route.continue();
  });
  const configure = (enabled: boolean) => page.evaluate(async ({ enabled, path }) => {
    const { invoke } = await import(path);
    const sessionId = 'session-1';
    if (!enabled) return invoke('architect_configure', { sessionId, config: null });
    await invoke('architect_configure', { sessionId, config: {
      workers: [{ id: 'reviewer', name: 'Reviewer', provider: 'claude', model: 'sonnet', reasoningEffort: null }],
      maxParallel: 2, maxRounds: 4, maxAssignments: 8, workspace: 'shared', summaryLimit: 1800,
    } });
    return invoke('architect_set_council', { sessionId, council: { target: 9, maxRounds: 2, reviewers: 0 } });
  }, { enabled, path: '/src/preview.ts' });
  try {
    expect(await configure(true)).toMatchObject({ config: { council: { target: 9 } } });
    await requested;
    expect(await configure(false)).toBeNull();
    expect(await page.evaluate(async path => (await import(path)).invoke('architect_get', { sessionId: 'session-1' }), '/src/preview.ts')).toBeNull();
    await expect(host).toHaveCount(0);
  } finally { release(); }

  await expect(host).toHaveCount(1);
  // Let the lazy view's scheduled paint settle before observing its state.
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  await expect(host).toHaveJSProperty('hidden', true);
  // A fresh native configuration still reaches the mounted view.
  expect(await configure(true)).toMatchObject({ config: { council: { target: 9 } } });
  await expect(host).toHaveJSProperty('hidden', false);
  expect(await configure(false)).toBeNull();
  await expect(host).toHaveJSProperty('hidden', true);
});

test('a late reviewer-options failure cannot replace a fresh lookup after reopening Council', async ({ page }) => {
  await open(page, '/', {}, 0, '', {}, { ids: [], bots: [
    { id: 'qa-reviewer', name: 'QA Reviewer', role: 'QA', provider: 'codex', model: 'gpt', paused: false },
    { id: 'security-reviewer', name: 'Security Reviewer', role: 'Security', provider: 'codex', model: 'gpt', paused: false },
  ] });
  await page.evaluate(() => {
    const state = window as any;
    state.__hold = state.__hold ?? {};
    state.__hold.architect_council_reviewer_options = new Promise<void>((_resolve, reject) => {
      state.__rejectStaleReviewerLookup = reject;
    });
  });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect(panel(page).getByText('Loading available bots…')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);
  await page.evaluate(() => { delete (window as any).__hold.architect_council_reviewer_options; });

  await button(page).click();
  await expect(eligibleReviewers(page)).toHaveCount(2);
  await page.evaluate(async () => {
    (window as any).__rejectStaleReviewerLookup(new Error('outdated lookup failed'));
    // Allow the earlier native rejection and its UI continuation to settle.
    await new Promise(resolve => setTimeout(resolve, 0));
  });
  await expect(panel(page).getByText('Cannot load bots:', { exact: false })).toHaveCount(0);
  await expect(eligibleReviewers(page)).toHaveCount(2);
  await eligibleReviewers(page).first().check();
  await expect(eligibleReviewers(page).first()).toBeChecked();
});

test('native Council inspector displays unknown usage and never trusts a display-only pass', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 5,
    status: { state: 'passed', round: 1, lowest: 9.8, target: 9, stale: false },
    verifiedPass: false,
    usage: { uniqueAttempts: 1, queueMeasuredAttempts: 1, spanMeasuredAttempts: 1,
      cumulativeQueueWaitMs: 1000, cumulativeObservedSpanMs: 8000, settledReviewWindowMs: 6400,
      tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
    localLogObservations: [
      { workerId: 'a', provider: 'codex', tokenCount: 123, source: 'local_harness_log', estimatedApiCostUsd: 0.0123, priceSource: 'bundled_litellm' },
      { workerId: 'foreign-worker', provider: 'codex', tokenCount: 99999, source: 'local_harness_log', estimatedApiCostUsd: 98765, priceSource: 'bundled_litellm' },
    ],
    criteria: [{ id: 'security', lens: 'Security', target: 9, required: true }],
    attempts: [{ workerId: 'a', name: '<img src=x onerror=alert(1)>', lens: 'Security',
      round: 1, reviewerSource: 'direct_bot', status: 'completed', score: 9.8,
      abandoned: false, provider: 'codex', model: 'gpt-model', attempt: 1,
      createdAt: 1001, startedAt: 1002, lastUpdatedAt: 1010,
      queueWaitMs: 1000, observedSpanMs: 8000,
      tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' }],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  const localUsage = panel(page).getByRole('region', { name: 'Local reviewer usage logs' });
  await expect(localUsage).toContainText('123 observed tokens');
  await expect(localUsage).not.toContainText('99999');
  await expect(localUsage).not.toContainText('98,765');
  await expect(localUsage).toContainText('Estimated API cost USD 0.0123');
  await expect(localUsage).toContainText('Root · Round 1: Estimated API cost for priced observations: USD 0.0123 (1/1 observed reviewers priced)');
  await expect(localUsage).toContainText('bundled LiteLLM standard rates');
  await expect(localUsage).toContainText('not provider billing or approval');
  await expect(panel(page).locator('.council-usage-totals')).toContainText('Provider tokens unknown');
  await expect(panel(page).locator('.council-usage-totals')).toContainText('Cost unknown');
  await expect(panel(page).getByText('Native attempts: 1', { exact: false })).toBeVisible();
  await expect(panel(page).getByText('Cumulative queue 1.0 s', { exact: false })).toBeVisible();
  await expect(panel(page).getByText('Cumulative observed span 8.0 s', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-usage-totals')).toContainText('Settled review window 6.4 s');
  await expect(panel(page).locator('.council-usage-totals')).toContainText('overlap counted once; not provider time');
  await expect(panel(page).getByText('Provider tokens unknown', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-inspection section[aria-label="Review round 1"] small').getByText('Queue 1.0 s', { exact: false })).toBeVisible();
  await expect(panel(page).getByText('Observed span (last update) 8.0 s', { exact: false })).toBeVisible();
  // Both the native attempt and the local log projection display the escaped name.
  await expect(localUsage.getByText('<img src=x onerror=alert(1)>', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-inspection section[aria-label="Review round 1"]')
    .getByText('<img src=x onerror=alert(1)>', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-inspection img')).toHaveCount(0);
});

test('Council inspector omits malformed native round data without interpreting it as HTML', async ({ page }) => {
  const injectedRound = '1"><img src=x onerror="window.__councilInjected = true">';
  const attempt = {
    workerId: 'native-safe', name: 'Native valid reviewer', lens: 'Security',
    round: 1, reviewerSource: 'direct_bot', status: 'completed', score: 9.1,
    abandoned: false, provider: 'codex', model: 'default', attempt: 1,
    createdAt: 1000, startedAt: 1001, lastUpdatedAt: 1002,
    tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown',
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, {
    sessionId: 'session-1', mode: 'm2', cycleStartedAt: 1000, teamRevision: 2,
    status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [],
    attempts: [attempt, { ...attempt, workerId: 'native-bad', name: 'Injected reviewer', round: injectedRound }],
  });
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const inspector = panel(page).locator('.council-inspection');
  await expect(inspector.getByRole('region', { name: 'Review round 1' })).toContainText('Native valid reviewer');
  await expect(inspector).toContainText('1 malformed native reviewer attempt(s) omitted');
  await expect(inspector).not.toContainText('Injected reviewer');
  await expect(inspector.locator('img')).toHaveCount(0);
  expect(await page.evaluate(() => Boolean((window as any).__councilInjected))).toBe(false);
  await expect(inspector).toContainText('Native pass not verified');
});

test('a malformed root attempt cannot retain the verified native completion badge', async ({ page }) => {
  await page.goto('/?council');
  const result = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const attempt = {
      workerId: 'qa', name: 'QA', lens: 'Quality', round: 1,
      reviewerSource: 'direct_bot', status: 'completed', score: 9.1,
      abandoned: false, provider: 'codex', model: 'default', attempt: 1,
      createdAt: 1000, startedAt: 1001, lastUpdatedAt: 1002, usageProvenance: 'unknown',
    };
    const base = {
      sessionId: 'session-1', mode: 'm2', strategy: 'parallel', cycleStartedAt: 1000, teamRevision: 2,
      status: { state: 'passed', round: 1, lowest: 9.1, target: 9, stale: false },
      verifiedPass: true, verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 2, round: 1, lowest: 9.1 },
      criteria: [], attempts: [attempt, { ...attempt, workerId: 'security', name: 'Security', lens: 'Security' }],
    };
    const render = (attempts: unknown, omittedCount = 1) => {
      const container = document.createElement('div');
      container.innerHTML = councilInspectionHtml({ ...base, attempts } as any);
      return {
        verified: container.textContent?.includes('Verified native pass'),
        completed: Boolean(container.querySelector('.council-verified-completion')),
        omitted: container.textContent?.includes(`${omittedCount} malformed native reviewer attempt(s) omitted`),
        unverified: container.textContent?.includes('Native pass not verified'),
        malformedList: container.textContent?.includes('Native reviewer attempt list is malformed'),
      };
    };
    return {
      clean: render(base.attempts),
      malformed: render([...base.attempts, { ...attempt, workerId: 'bad', round: '1' }]),
      nullEntry: render([...base.attempts, null]),
      nullSource: render([...base.attempts, { ...attempt, workerId: 'bad', reviewerSource: null }]),
      unknownSource: render([...base.attempts, { ...attempt, workerId: 'bad', reviewerSource: 'nested_child' }]),
      missingIdentity: render([...base.attempts, { ...attempt, workerId: undefined }]),
      duplicateRoot: render([...base.attempts, attempt], 2),
      duplicateSourceConflict: render([...base.attempts, { ...attempt, reviewerSource: 'automatic' }], 2),
      nullList: render(null),
      objectList: render({}),
    };
  });
  const malformedEntry = { verified: false, completed: false, omitted: true, unverified: true, malformedList: false };
  const malformedList = { verified: false, completed: false, omitted: false, unverified: true, malformedList: true };
  expect(result).toEqual({
    clean: { verified: true, completed: true, omitted: false, unverified: false, malformedList: false },
    malformed: malformedEntry,
    nullEntry: malformedEntry,
    nullSource: malformedEntry,
    unknownSource: malformedEntry,
    missingIdentity: malformedEntry,
    duplicateRoot: malformedEntry,
    duplicateSourceConflict: malformedEntry,
    nullList: malformedList,
    objectList: malformedList,
  });
});

test('direct Council inspector invalidates an open approved result when a native team event starts another round', async ({ page }) => {
  const approved = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'passed', round: 1, lowest: 9.5, target: 9, stale: false },
    verifiedPass: true,
    verifiedCompletion: {
      sessionId: 'session-1', cycleId: 'session-1:1000',
      teamRevision: 7, round: 1, lowest: 9.5,
    },
    criteria: [], attempts: [],
  };
  await open(page, '/?council=passed', {}, 0, '', {}, undefined, approved);
  await button(page).click();
  const inspector = panel(page).locator('.council-inspection');
  await inspector.locator('summary').first().click();
  await expect(inspector).toContainText('Verified native pass');

  await page.evaluate(snapshot => {
    (window as any).__councilInspectorOverride = snapshot;
    (window as any).__councilSeat({
      round: 2, lens: 'Correctness', score: null,
      council: { state: 'reviewing', round: 2, lowest: null },
    });
  }, {
    ...approved, teamRevision: 8, verifiedPass: false, verifiedCompletion: null,
    status: { ...approved.status, state: 'reviewing', round: 2, lowest: null },
  });
  // No manual refresh, close/reopen or fabricated approval.
  await expect(inspector).toHaveAttribute('open', '');
  await expect(inspector).toContainText('Native pass not verified');
  await expect(inspector.locator('.council-verified-completion')).toHaveCount(0);
});

test('Council inspector refreshes an approved native snapshot without promoting stale approval', async ({ page }) => {
  const current = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'passed', round: 1, lowest: 9.5, target: 9, stale: false },
    verifiedPass: true,
    verifiedCompletion: {
      sessionId: 'session-1', cycleId: 'session-1:1000',
      teamRevision: 7, round: 1, lowest: 9.5,
    },
    attempts: [],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, current);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const inspector = panel(page).locator('.council-inspection');
  await expect(inspector.getByText('Verified native pass', { exact: false })).toBeVisible();
  await page.evaluate(snapshot => {
    (window as any).__councilInspectorOverride = snapshot;
  }, { ...current, status: { ...current.status, stale: true } });
  const refresh = inspector.getByRole('button', { name: 'Refresh native evidence' });
  await refresh.focus();
  await page.keyboard.press('Enter');
  await expect(inspector.getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(inspector.getByText('Stale revision', { exact: false })).toBeVisible();
  await expect(inspector.getByText('Verified native pass', { exact: false })).toHaveCount(0);
  await expect(inspector).toContainText('The recorded passed status has no current verified native proof.');
  await expect(refresh).toBeEnabled();
});

test('direct Council inspector follows acknowledged enable and disable without reopening the panel', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'passed', round: 1, lowest: 9.5, target: 9, stale: false },
    verifiedPass: true, verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 7, round: 1, lowest: 9.5 },
    criteria: [], attempts: [],
  };
  await open(page, '/', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  const inspector = panel(page).locator('.council-inspection');
  await expect(inspector).toHaveCount(0);
  await page.evaluate(() => {
    const state = window as any;
    state.__hold ??= {};
    state.__hold.architect_set_council = new Promise<void>(resolve => { state.__releaseInspectorEnable = resolve; });
  });
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  await expect(inspector).toHaveCount(0);
  await page.evaluate(() => {
    const state = window as any;
    state.__releaseInspectorEnable();
    delete state.__hold.architect_set_council;
  });
  await expect(inspector).toHaveCount(1);
  await inspector.locator('summary').first().click();
  await expect(inspector).toContainText('Verified native pass');
  await page.evaluate(() => {
    const state = window as any;
    state.__removedCouncilInspection = document.querySelector('.council-inspection');
    state.__hold.architect_council_inspect = new Promise<void>(resolve => { state.__releaseInspectorRead = resolve; });
  });
  await inspector.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(inspector.locator('.council-inspection-body')).toHaveText('Loading native Council result…');
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(2);
  await expect(inspector).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => (window as any).__removedCouncilInspection.querySelector('.council-inspection-body').textContent)).toBe('');
  await page.evaluate(() => {
    const state = window as any;
    state.__releaseInspectorRead();
    delete state.__hold.architect_council_inspect;
  });
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(3);
  await expect(inspector).toHaveCount(1);
  await expect(inspector).not.toHaveAttribute('open', '');
  await page.evaluate(next => { (window as any).__councilInspectorOverride = next; }, {
    ...inspection, teamRevision: 8, status: { ...inspection.status, stale: true }, verifiedPass: false, verifiedCompletion: null,
  });
  await inspector.locator('summary').first().click();
  await expect(inspector).toContainText('Stale revision');
  await expect(inspector).not.toContainText('Verified native pass');
  await expect.poll(() => page.evaluate(() => (window as any).__removedCouncilInspection.querySelector('.council-inspection-body').textContent)).toBe('');
});

test('direct-chat native Council updates invalidate displayed approval without affecting unrelated tasks', async ({ page }) => {
  const current = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'passed', round: 1, lowest: 9.5, target: 9, stale: false },
    verifiedPass: true,
    verifiedCompletion: {
      sessionId: 'session-1', cycleId: 'session-1:1000',
      teamRevision: 7, round: 1, lowest: 9.5,
    },
    criteria: [], attempts: [],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, current);
  await button(page).click();
  const inspector = panel(page).locator('.council-inspection');
  await inspector.locator('summary').click();
  await expect(inspector).toContainText('Verified native pass');

  await page.evaluate(next => {
    (window as any).__councilInspectorOverride = next;
    (window as any).__previewEmit('architect-event', { sessionId: 'unrelated-task', removed: true });
  }, { ...current, teamRevision: 8, status: { ...current.status, state: 'reviewing', stale: true } });
  await expect(inspector).toContainText('Verified native pass');

  // A native update for this same task must hide the old approval before the
  // asynchronous authoritative inspector read resolves, even on direct chat.
  await page.evaluate(() => {
    const state = window as any;
    state.__hold ??= {};
    state.__hold.architect_council_inspect = new Promise<void>(resolve => {
      state.__releaseDirectCouncilInspection = resolve;
    });
    state.__councilSeat({ round: 2, lens: 'Security', score: 7.5 });
  });
  await expect(inspector.locator('.council-inspection-body'))
    .toHaveText('Loading native Council result…');
  await expect(inspector).not.toContainText('Verified native pass');
  await page.evaluate(() => {
    const state = window as any;
    state.__releaseDirectCouncilInspection();
    delete state.__hold.architect_council_inspect;
  });
  await expect(inspector).toContainText('Native pass not verified');
  await expect(inspector).toContainText('Stale revision');
  await expect(inspector).not.toContainText('Verified native pass');
});

test('keyboard refresh retains focus during a pending native Council read', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 3,
    status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  const inspector = panel(page).locator('.council-inspection');
  await inspector.locator('summary').click();
  const refresh = inspector.getByRole('button', { name: 'Refresh native evidence' });
  await expect(refresh).toBeEnabled();

  await page.evaluate(() => {
    const state = window as any;
    state.__hold ??= {};
    state.__hold.architect_council_inspect = new Promise<void>(resolve => {
      state.__releaseCouncilInspection = resolve;
    });
  });
  await refresh.focus();
  await page.keyboard.press('Enter');
  await expect(inspector.locator('.council-inspection-body')).toHaveText('Loading native Council result…');
  await expect(refresh).toBeFocused();
  await expect(refresh).toHaveAttribute('aria-disabled', 'true');
  await expect(refresh).toHaveAttribute('aria-busy', 'true');
  // A second keypress while pending cannot launch another native request.
  await page.keyboard.press('Enter');
  await expect(inspector.locator('.council-inspection-body')).toHaveText('Loading native Council result…');
  await page.evaluate(() => (window as any).__releaseCouncilInspection());
  await expect(inspector.getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(refresh).toBeFocused();
  await expect(refresh).toBeEnabled();
  await expect(refresh).not.toHaveAttribute('aria-busy', 'true');
  await inspector.locator('summary').click();
  await expect(inspector).not.toHaveAttribute('open');
  // An HTML <details> disclosure hides its children from the accessibility
  // tree; inspect the DOM control directly to verify the actual disabled state.
  const collapsedRefresh = inspector.locator('.council-inspection-refresh');
  await expect(collapsedRefresh).toBeDisabled();
  await expect(collapsedRefresh).not.toHaveAttribute('aria-busy', 'true');
  await inspector.locator('summary').click();
  await expect(inspector.getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(collapsedRefresh).toBeEnabled();
});

test('Council inspector does not present stale human acceptance as current approval', async ({ page }) => {
  const accepted = {
    sessionId: 'session-1', mode: 'm1', cycleStartedAt: 1000, teamRevision: 8,
    status: { state: 'accepted', round: 1, lowest: 8.8, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, accepted);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const inspector = panel(page).locator('.council-inspection');
  await expect(inspector).toContainText('Accepted by user (not a native pass)');
  await expect(inspector).not.toContainText('Verified native pass');
  await page.evaluate(snapshot => {
    (window as any).__councilInspectorOverride = snapshot;
  }, { ...accepted, status: { ...accepted.status, stale: true } });
  await inspector.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(inspector).toContainText('Native pass not verified');
  await expect(inspector).toContainText('Stale revision');
  await expect(inspector).not.toContainText('Accepted by user (not a native pass)');
  await expect(inspector).not.toContainText('Verified native pass');
});


test('the native Council inspector rejects foreign task responses before exposing evidence in direct or embedded views', async ({ page }) => {
  const own = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [], reservedChildren: [],
  };
  const foreign = {
    ...own, sessionId: 'foreign-task', cycleStartedAt: 2000, teamRevision: 9,
    status: { state: 'passed', round: 1, lowest: 9.9, target: 9, stale: false },
    verifiedPass: true,
    verifiedCompletion: { sessionId: 'foreign-task', cycleId: 'foreign-task:2000',
      teamRevision: 9, round: 1, lowest: 9.9 },
    reportedFindings: [{ schemaVersion: 1, id: 'private:1', cycleId: 'foreign-task:2000',
      round: 1, workerId: 'private-worker', reportMessageId: 11, lens: 'Security',
      severity: 'high', category: 'privacy', title: 'Foreign private finding',
      explanation: 'Another task must never render this finding', artifactRevision: 'other-revision',
      verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false }],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, own);
  await button(page).click();
  const inspector = panel(page).locator('.council-inspection');
  await inspector.locator(':scope > summary').click();
  await expect(inspector).toContainText('Native pass not verified');
  const refresh = inspector.getByRole('button', { name: 'Refresh native evidence' });
  await page.evaluate(snapshot => { (window as any).__councilInspectorOverride = snapshot; }, foreign);
  await refresh.click();
  await expect(inspector.getByRole('alert')).toContainText('Council evidence does not match this task');
  await expect(inspector).not.toContainText('Foreign private finding');
  await expect(inspector).not.toContainText('Verified native pass');
  await page.evaluate(snapshot => { (window as any).__councilInspectorOverride = snapshot; }, own);
  await refresh.click();
  await expect(inspector).toContainText('Native pass not verified');
  await expect(inspector.getByRole('alert')).toHaveCount(0);

  // The embedded consumer pins its task before the first response, just as
  // the direct and Channel consumers do. A self-consistent foreign first
  // response must never establish the identity of the inspector.
  await page.evaluate(async snapshot => {
    const { createCouncilInspector } = await import('/src/council-inspector.ts');
    (window as any).__embeddedCouncil = snapshot;
    const host = document.createElement('div');
    host.id = 'embedded-native-council';
    document.body.append(host);
    const detail = createCouncilInspector(async () => (window as any).__embeddedCouncil, 'session-1');
    host.append(detail);
    detail.open = true;
  }, foreign);
  const embedded = page.locator('#embedded-native-council .council-inspection');
  await expect(embedded.getByRole('alert')).toContainText('Council evidence does not match this task');
  await expect(embedded).not.toContainText('Foreign private finding');
  await expect(embedded).not.toContainText('Verified native pass');
  await page.evaluate(snapshot => { (window as any).__embeddedCouncil = snapshot; }, own);
  await embedded.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(embedded).toContainText('Native pass not verified');
  await page.evaluate(snapshot => { (window as any).__embeddedCouncil = snapshot; }, foreign);
  await embedded.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(embedded.getByRole('alert')).toContainText('Council evidence does not match this task');
  await expect(embedded).not.toContainText('Foreign private finding');
  await expect(embedded).not.toContainText('Verified native pass');
  await page.evaluate(snapshot => { (window as any).__embeddedCouncil = snapshot; }, own);
  await embedded.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(embedded).toContainText('Native pass not verified');

  // A missing caller-side task identity is an invalid inspection request.
  // Even a valid foreign response must not be fetched or rendered.
  await page.evaluate(async snapshot => {
    const { createCouncilInspector } = await import('/src/council-inspector.ts');
    (window as any).__unboundCouncil = snapshot;
    const host = document.createElement('div');
    host.id = 'unbound-native-council';
    document.body.append(host);
    (window as any).__unboundCouncilReads = 0;
    const detail = createCouncilInspector(async () => {
      (window as any).__unboundCouncilReads++;
      return (window as any).__unboundCouncil;
    }, '');
    host.append(detail);
    detail.open = true;
  }, foreign);
  const unbound = page.locator('#unbound-native-council .council-inspection');
  await expect(unbound.getByRole('alert')).toContainText('Council evidence does not match this task');
  await expect(unbound).not.toContainText('Foreign private finding');
  await expect(unbound).not.toContainText('Verified native pass');
  await page.evaluate(snapshot => { (window as any).__unboundCouncil = snapshot; }, own);
  await unbound.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(unbound.getByRole('alert')).toContainText('Council evidence does not match this task');
  await expect(unbound).not.toContainText('Foreign private finding');
  expect(await page.evaluate(() => (window as any).__unboundCouncilReads)).toBe(0);
});

for (const target of ['direct', 'embedded'] as const) {
test(`Council inspector rejects cross-task and malformed finding claims without hiding valid history (${target})`, async ({ page }) => {
  const finding = (cycleId: string, title: string) => ({
    schemaVersion: 1, id: title, cycleId, round: 1, workerId: 'security',
    reportMessageId: 11, lens: 'Security', severity: 'high', category: 'privacy',
    title, explanation: 'Reviewer claim', artifactRevision: 'revision-7',
    verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false,
  });
  const own = { ...finding('session-1:1000', 'Own current finding'),
    suggestedFix: 'Add a guard <img src=x onerror=alert(1)>' };
  const history = { ...finding('session-1:800', 'Own earlier-cycle finding'),
    suggestedFix: 'Earlier suggested guard' };
  const foreign = { ...finding('another-task:2000', 'Private foreign task finding'),
    suggestedFix: 'Private foreign remediation' };
  const foreignHistory = finding('another-task:800', 'Foreign historical claim');
  const malformed = { ...own, id: 'bad-severity', title: 'Malformed claim', severity: null };
  const duplicate = { ...finding('session-1:1000', 'Conflicting root claim'), id: 'duplicate-root-claim' };
  const duplicateHistory = { ...finding('session-1:800', 'Conflicting earlier claim'), id: duplicate.id };
  const forgedLocation = { ...finding('session-1:1000', 'Forged location claim'), locationVerified: true };
  const inspection = {
    sessionId: 'session-1', mode: 'm2', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'passed', round: 1, lowest: 9.8, target: 9, stale: false },
    verifiedPass: true,
    verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000',
      teamRevision: 7, round: 1, lowest: 9.8 },
    criteria: [], attempts: [], reservedChildren: [],
    reportedFindings: [own, foreign, malformed, duplicate, forgedLocation],
    historicalReportedFindings: [history, foreignHistory, duplicateHistory],
    findingTriage: { reported: 5, highPriorityClaims: 5, unverifiedClaims: 5 },
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  // The Council modal closes on an outside pointer interaction. Exercise
  // each consumer in its own page so that no assertion relies on two open surfaces.
  const view = target === 'direct'
    ? panel(page).locator('.council-inspection')
    : page.locator('#embedded-scope-council .council-inspection');
  if (target === 'direct') {
    await button(page).click();
    await panel(page).getByText('Review evidence and usage').click();
  } else {
    await page.evaluate(async snapshot => {
      const { createCouncilInspector } = await import('/src/council-inspector.ts');
      (window as any).__embeddedScopeInspection = snapshot;
      const host = document.createElement('div');
      host.id = 'embedded-scope-council';
      document.body.append(host);
      const detail = createCouncilInspector(async () => (window as any).__embeddedScopeInspection, 'session-1');
      host.append(detail);
      detail.open = true;
    }, inspection);
  }
  await expect(view).toContainText('Own current finding');
  await expect(view).toContainText('Own earlier-cycle finding');
  await expect(view).toContainText('Reviewer suggestion (unverified advice): Add a guard <img src=x onerror=alert(1)>');
  await expect(view).toContainText('Reviewer suggestion (unverified advice): Earlier suggested guard');
  await expect(view.locator('img[src="x"]')).toHaveCount(0);
  await expect(view).not.toContainText('Private foreign remediation');
  await expect(view.getByRole('alert')).toContainText('6 malformed or foreign-cycle reviewer finding(s) omitted');
  await expect(view).not.toContainText(/Conflicting root claim|Conflicting earlier claim|Forged location claim/);
  await expect(view).not.toContainText('Private foreign task finding');
  await expect(view).not.toContainText('Foreign historical claim');
  await expect(view).not.toContainText('Malformed claim');
  await expect(view).not.toContainText('Verified native pass');
  await expect(view.locator('.council-finding-triage')).toHaveCount(0);
  const setSnapshot = async (snapshot: object) => {
    await page.evaluate(({ snapshot, target }) => {
      if (target === 'direct') (window as any).__councilInspectorOverride = snapshot;
      else (window as any).__embeddedScopeInspection = snapshot;
    }, { snapshot, target });
  };

  const clean = { ...inspection, reportedFindings: [own],
    historicalReportedFindings: [history],
    findingTriage: { reported: 1, highPriorityClaims: 1, unverifiedClaims: 1 } };
  await setSnapshot(clean);
  await view.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(view).toContainText('Verified native pass');
  await expect(view).toContainText('Own earlier-cycle finding');
  await expect(view.getByRole('alert')).toHaveCount(0);

  // This case isolates child ownership, so use a mode that actually permits children.
  const foreignChild = { ...clean, mode: 'm4', reservedChildren: [{ botId: 'Private child bot',
    rootCycleId: 'another-task:1000', childSessionId: 'foreign-child',
    requiredLeafReviewers: 2, status: 'reviewing' }, { botId: 'Own child bot',
    rootCycleId: 'session-1:1000', childSessionId: 'own-child',
    requiredLeafReviewers: 2, status: 'reviewing' }] };
  await setSnapshot(foreignChild);
  await view.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(view.getByRole('alert')).toContainText('1 foreign-cycle or malformed child Council reservation(s) omitted');
  await expect(view).not.toContainText('Private child bot');
  await expect(view).toContainText('Own child bot');
  await expect(view).not.toContainText('Verified native pass');
  await view.locator(':scope > summary').click();
  await expect(view.locator('.council-inspection-body')).toBeEmpty();
  const revoked = { ...clean, verifiedPass: false, verifiedCompletion: undefined,
    status: { ...clean.status, state: 'blocked', stale: true }, reportedFindings: [] };
  await setSnapshot(revoked);
  await view.evaluate(node => node.dispatchEvent(new Event('council-evidence-invalidated')));
  await expect(view.locator('.council-inspection-body')).toBeEmpty();
  await view.locator(':scope > summary').click();
  await expect(view).toContainText('Native pass not verified');
  await expect(view).not.toContainText('Own current finding');
  await expect(view).not.toContainText('Verified native pass');
});
}


test('Council inspector rejects ambiguous child identities and self-referencing root reservations', async ({ page }) => {
  const child = (botId: string, childSessionId: string, leafPrefix: string) => ({
    botId, childSessionId, rootCycleId: 'session-1:1000',
    requiredLeafReviewers: 2, status: 'child_evidence_ready_root_pending',
    authenticatedParentSeat: {
      rootSessionId: 'session-1', rootCycleId: 'session-1:1000', botId, childSessionId,
      parentWorkerId: 'parent-' + childSessionId, objectiveSha256: 'frozen-objective',
      policySha256: 'frozen-policy', childReceiptSha256: 'a'.repeat(64), lowestScore: 9.6,
    },
    verifiedChildReceipt: {
      botId, childSessionId, rootCycleId: 'session-1:1000',
      objectiveSha256: 'frozen-objective', policySha256: 'frozen-policy',
      childConfigSha256: 'frozen-child', lowestScore: 9.6,
      leafWorkerIds: [leafPrefix + '-one', leafPrefix + '-two'],
    },
  });
  const a = child('security-child', 'child-a', 'security-leaf');
  const b = child('quality-child', 'child-b', 'quality-leaf');
  const snapshot = {
    sessionId: 'session-1', mode: 'm4', strategy: 'parallel',
    cycleStartedAt: 1000, teamRevision: 22,
    status: { state: 'passed', round: 1, lowest: 9.6, target: 9, stale: false },
    verifiedPass: true, verifiedCompletion: { sessionId: 'session-1',
      cycleId: 'session-1:1000', teamRevision: 22, round: 1, lowest: 9.6 },
    criteria: [], attempts: [], reservedChildren: [a, b],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, snapshot);
  await button(page).click();
  const view = panel(page).locator('.council-inspection');
  await view.getByText('Review evidence and usage').click();
  await expect(view).toContainText('Verified native pass');
  const cases = [
    { children: [a, a, b], omitted: 2 },
    { children: [a, child(a.botId, 'other-child', 'other-leaf'), b], omitted: 2 },
    { children: [a, child('other-bot', a.childSessionId, 'other-leaf'), b], omitted: 2 },
    { children: [b, child('root-as-child', 'session-1', 'root-leaf')], omitted: 1 },
  ];
  for (const { children, omitted } of cases) {
    await page.evaluate(next => { (window as any).__councilInspectorOverride = next; },
      { ...snapshot, reservedChildren: children });
    await view.getByRole('button', { name: 'Refresh native evidence' }).click();
    await expect(view.getByRole('alert')).toContainText(omitted + ' foreign-cycle or malformed child Council reservation(s) omitted');
    await expect(view).toContainText('Native pass not verified');
    await expect(view).not.toContainText('Verified native pass');
    await expect(view.locator('.council-verified-completion')).toHaveCount(0);
    await expect(view).toContainText('Task-owned child Council reservations: 1');
    await expect(view).toContainText('quality-child');
    await expect(view).not.toContainText('security-child');
    await expect(view).not.toContainText('root-as-child');
  }
  await page.evaluate(next => { (window as any).__councilInspectorOverride = next; }, snapshot);
  await view.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(view).toContainText('Verified native pass');
  await expect(view.getByRole('alert')).toHaveCount(0);
});

test('Council inspector preserves expanded child drill-down only for the same native task on refresh', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', mode: 'm4', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'blocked', round: 0, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [],
    reservedChildren: [
      { botId: 'security-child', childSessionId: 'child-a', rootCycleId: 'session-1:1000',
        requiredLeafReviewers: 2, status: 'reviewing' },
      { botId: 'quality-child', childSessionId: 'child-b', rootCycleId: 'session-1:1000',
        requiredLeafReviewers: 2, status: 'reviewing' },
    ],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  const inspector = panel(page).locator('.council-inspection');
  await inspector.locator('summary').first().click();
  const children = inspector.getByRole('region', { name: 'Task-owned child Councils' });
  const first = children.locator('details[data-council-child-key="session-1:1000:child-a"]');
  const second = children.locator('details[data-council-child-key="session-1:1000:child-b"]');
  await first.locator('summary').focus();
  await page.keyboard.press('Enter');
  await expect(first).toHaveAttribute('open', '');
  await expect(second).not.toHaveAttribute('open', '');
  // A Shared Channel/native event may refresh while the keyboard is on a child.
  await first.locator('summary').focus();
  await inspector.evaluate(node => node.dispatchEvent(new Event('council-evidence-invalidated')));
  await expect(first.locator('summary')).toBeFocused();
  await expect(first).toHaveAttribute('open', '');
  const refresh = inspector.getByRole('button', { name: 'Refresh native evidence' });
  await refresh.click();
  await expect(refresh).toBeEnabled();
  await expect(first).toHaveAttribute('open', '');
  await expect(second).not.toHaveAttribute('open', '');

  // The same child reservation cannot inherit disclosure across an artifact revision.
  await page.evaluate(next => { (window as any).__councilInspectorOverride = next; }, {
    ...inspection, teamRevision: 8,
  });
  await first.locator('summary').focus();
  await inspector.evaluate(node => node.dispatchEvent(new Event('council-evidence-invalidated')));
  await expect(refresh).toBeFocused();
  await expect(refresh).toBeEnabled();
  await expect(first).not.toHaveAttribute('open', '');
  await first.locator('summary').click();
  await expect(first).toHaveAttribute('open', '');

  // A new child reservation cannot inherit the prior task's expanded state.
  await page.evaluate(next => { (window as any).__councilInspectorOverride = next; }, {
    ...inspection, cycleStartedAt: 2000, teamRevision: 8,
    reservedChildren: [
      { ...inspection.reservedChildren[0], childSessionId: 'new-child-a', rootCycleId: 'session-1:2000' },
      { ...inspection.reservedChildren[1], childSessionId: 'new-child-b', rootCycleId: 'session-1:2000' },
    ],
  });
  await refresh.click();
  await expect(refresh).toBeEnabled();
  await expect(children.locator('details[data-council-child-key="session-1:2000:new-child-a"]'))
    .not.toHaveAttribute('open', '');
  await expect(children.locator('details[data-council-child-key="session-1:2000:new-child-b"]'))
    .not.toHaveAttribute('open', '');
  await expect(second).toHaveCount(0);
  await expect(inspector).toContainText('Native pass not verified');
});

test('Council inspector exposes native mandatory evidence gaps without manufacturing a passed criterion', async ({ page }) => {
  const inspection = {
    mode: 'm3', strategy: 'parallel', criteriaSource: 'user',
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 9,
    status: { state: 'fixing', round: 1, lowest: 9.9, target: 9, stale: false },
    verifiedPass: false,
    criteria: [{ id: '<svg onload=alert(1)>', lens: 'Security', required: true,
      target: 9.8, evidenceRequired: true }],
    criterionObservations: [{ id: '<svg onload=alert(1)>', round: 1,
      rootScoredSeats: 2, lowestRootScore: 9.9, state: 'native_evidence_unverified' }],
    attempts: [],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const observations = panel(page).getByRole('region', { name: 'Native criterion observations' });
  await expect(observations).toContainText('Independent native criterion evidence not verified; approval blocked');
  await expect(observations).toContainText('Scored root reports 2');
  await expect(observations).toContainText('Lowest root score 9.9/10');
  await expect(observations).toContainText('child Council receipts are inspected separately');
  await expect(observations.getByText('<svg onload=alert(1)>')).toBeVisible();
  await expect(observations.locator('svg')).toHaveCount(0);
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
});

test('Council inspector identifies malformed native criterion scores without displaying a false pass', async ({ page }) => {
  const inspection = {
    mode: 'm3', strategy: 'parallel', criteriaSource: 'hybrid',
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 9,
    status: { state: 'reviewing', round: 1, lowest: 9.9, target: 9, stale: false },
    verifiedPass: false,
    criteria: [{ id: 'security', lens: 'Security', description: '<svg onload=alert(1)>', required: true, target: 9.8, evidenceRequired: false }],
    criterionObservations: [{ id: 'security', round: 1,
      rootScoredSeats: 1, lowestRootScore: 9.9, state: 'invalid_root_score' }],
    attempts: [],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const observations = panel(page).getByRole('region', { name: 'Native criterion observations' });
  const taskCriteria = panel(page).getByRole('region', { name: 'Task criteria' });
  await expect(taskCriteria).toContainText('<svg onload=alert(1)>');
  await expect(taskCriteria.locator('svg')).toHaveCount(0);
  await expect(observations).toContainText('Invalid native reviewer score; criterion cannot pass');
  await expect(observations).toContainText('Scored root reports 1');
  await expect(observations).toContainText('Lowest root score 9.9/10');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
});

test('Council inspector shows only current task-bound direct user acceptance reasoning as plain text', async ({ page }) => {
  const inspection = {
    mode: 'm3', strategy: 'parallel', criteriaSource: 'hybrid',
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 9,
    status: { state: 'accepted', round: 1, lowest: 7, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [],
    directAcceptance: { sessionId: 'session-1', cycleStartedAt: 1000, displayedRevision: 8,
      actor: 'local_user', reason: 'Reviewed residual risk <svg onload=alert(1)>' },
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const exception = panel(page).getByRole('region', { name: 'Direct user acceptance record' });
  await expect(exception).toContainText('Reviewed residual risk <svg onload=alert(1)>');
  await expect(exception).toContainText('Accepted revision 8');
  await expect(exception.locator('svg')).toHaveCount(0);
  await expect(panel(page).getByText('Accepted by user (not a native pass)', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('Council inspector does not present a contradictory direct acceptance record as current acceptance', async ({ page }) => {
  const inspection = {
    mode: 'm3', strategy: 'parallel', criteriaSource: 'hybrid',
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 9,
    status: { state: 'accepted', round: 1, lowest: 7, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [],
    directAcceptance: { sessionId: 'other-task', cycleStartedAt: 1000, displayedRevision: 8,
      actor: 'local_user', reason: 'Foreign task acceptance reason' },
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const inspector = panel(page).locator('.council-inspection');
  await expect(inspector.getByText('Native pass not verified', { exact: true })).toBeVisible();
  await expect(inspector).toContainText('The direct user acceptance record does not match this review.');
  await expect(inspector).not.toContainText('Accepted by user (not a native pass)');
  await expect(inspector).not.toContainText('Verified native pass');
  await expect(inspector).not.toContainText('Foreign task acceptance reason');
  await expect(inspector.getByRole('region', { name: 'Direct user acceptance record' })).toHaveCount(0);
});

const criterionAttempt = (workerId: string, lens: string, score: number) => ({
  workerId, round: 1, lens, reviewerSource: 'automatic' as const, name: workerId,
  status: 'completed', score, abandoned: false, provider: 'claude', model: 'sonnet',
  attempt: 1, createdAt: 1000, startedAt: 1100, lastUpdatedAt: 1200,
  tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' as const,
});

test('Council inspector presents native TOML syntax evidence without promoting a Council pass', async ({ page }) => {
  const inspection = {
    mode: 'm3', strategy: 'parallel', criteriaSource: 'user',
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 11,
    status: { state: 'fixing', round: 1, lowest: 9.9, target: 9, stale: false },
    verifiedPass: false,
    criteria: [{ id: 'cargo-syntax', lens: 'File valid TOML: Cargo.toml',
      required: true, target: 9, evidenceRequired: true,
      nativeEvidence: { kind: 'reviewed_file_toml_valid', path: 'Cargo.toml' } }],
    criterionObservations: [{ id: 'cargo-syntax', round: 1, rootScoredSeats: 2,
      lowestRootScore: 9.9, state: 'reviewed_file_toml_verified' }],
    attempts: [
      criterionAttempt('toml-a', 'File valid TOML: Cargo.toml', 9.9),
      criterionAttempt('toml-b', 'File valid TOML: Cargo.toml', 9.9),
    ],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const observations = panel(page).getByRole('region', { name: 'Native criterion observations' });
  await expect(observations).toContainText('Native checkout TOML syntax was valid');
  await expect(observations).toContainText('does not prove Cargo checks, project tests, builds or Council approval');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('Council inspector distinguishes an exact native pinned-input check from unverified evidence and approval', async ({ page }) => {
  const inspection = {
    mode: 'm3', strategy: 'parallel', criteriaSource: 'hybrid',
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 10,
    status: { state: 'fixing', round: 1, lowest: 9.8, target: 9, stale: false },
    verifiedPass: false,
    criteria: [
      { id: '<img src=x onerror=alert(1)>', lens: 'Required skill integrity', required: true,
        target: 9, evidenceRequired: true,
        nativeEvidence: { kind: 'pinned_input_integrity', skillId: 'pinned-skill' } },
      { id: 'project-security', lens: 'Project security', required: true,
        target: 9, evidenceRequired: true },
    ],
    criterionObservations: [
      { id: '<img src=x onerror=alert(1)>', round: 1, rootScoredSeats: 2,
        lowestRootScore: 9.8, state: 'pinned_input_integrity_verified' },
      { id: 'project-security', round: 1, rootScoredSeats: 2,
        lowestRootScore: 9.8, state: 'native_evidence_unverified' },
    ],
    attempts: [
      criterionAttempt('integrity-a', 'Required skill integrity', 9.8),
      criterionAttempt('integrity-b', 'Required skill integrity', 9.8),
      criterionAttempt('security-a', 'Project security', 9.8),
      criterionAttempt('security-b', 'Project security', 9.8),
    ],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const observations = panel(page).getByRole('region', { name: 'Native criterion observations' });
  await expect(observations.locator('li')).toHaveCount(2);
  await expect(observations.locator('li').first())
    .toContainText('Native pinned-input integrity verified for this criterion');
  await expect(observations.locator('li').first())
    .toContainText('does not prove project tests, artifact correctness or Council approval');
  await expect(observations.locator('li').nth(1))
    .toContainText('Independent native criterion evidence not verified; approval blocked');
  await expect(observations).toContainText('covers only that named check');
  await expect(observations.getByText('<img src=x onerror=alert(1)>')).toBeVisible();
  await expect(observations.locator('img')).toHaveCount(0);
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('Council inspector shows disjoint root usage per round/source without claiming child billing', async ({ page }) => {
  const usage = (count: number, queue: number | null, span: number | null) => ({
    uniqueAttempts: count, queueMeasuredAttempts: queue === null ? 0 : count,
    spanMeasuredAttempts: span === null ? 0 : count,
    cumulativeQueueWaitMs: queue, cumulativeObservedSpanMs: span,
    tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown',
  });
  const inspection = {
    sessionId: 'session-1', mode: 'm7', cycleStartedAt: 1000, teamRevision: 8,
    status: { state: 'blocked', round: 2, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [],
    attempts: [
      { workerId: 'direct', name: 'Security bot', round: 1, lens: 'Security', reviewerSource: 'direct_bot',
        status: 'completed', score: 8, abandoned: false, provider: 'codex', model: 'test', attempt: 1,
        createdAt: 1000, startedAt: 1300, lastUpdatedAt: 2300, queueWaitMs: 300, observedSpanMs: 1000,
        tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
      { workerId: 'auto', name: 'Architecture', round: 2, lens: 'Architecture', reviewerSource: 'automatic',
        status: 'queued', score: null, abandoned: false, provider: 'claude', model: 'test', attempt: 1,
        createdAt: 2300, startedAt: 0, lastUpdatedAt: 2300, queueWaitMs: null, observedSpanMs: null,
        tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
    ],
    usage: usage(2, 300, 1000),
    usageByRoundSource: [
      { round: 1, reviewerSource: 'direct_bot', usage: usage(1, 300, 1000) },
      { round: 2, reviewerSource: 'automatic', usage: usage(1, null, null) },
    ],
    reservedChildren: [{ botId: 'nested-bot', childSessionId: 'child-one', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 3, status: 'blocked_until_native_child_review' }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const groups = panel(page).getByRole('region', { name: 'Root usage by round and source' });
  await expect(groups.locator('li')).toHaveCount(2);
  await expect(groups.locator('li').first()).toContainText('Round 1 · direct bot · Native attempts 1 · Queue 300 ms');
  await expect(groups.locator('li').nth(1)).toContainText('Round 2 · automatic · Native attempts 1 · Queue unknown');
  await expect(groups).toContainText('Child reservations are excluded');
  await expect(groups).toContainText('provider tokens and cost remain unknown without receipts');
  await expect(panel(page).locator('.council-usage-totals')).toContainText('Native attempts: 2');
  const sources = panel(page).locator('.council-native-mode');
  await expect(sources).toContainText('Native mode: Mixed bots + Architect');
  await expect(sources).toContainText('1 direct bot, 1 automatic');
  await expect(sources).toContainText('Task-owned child Council reservations: 1');
  await expect(sources).toContainText('reservations are not approvals');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
});

test('Council inspector does not present invalid native reviewer scores or usage as evidence', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 5,
    status: { state: 'blocked', round: 1, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [],
    attempts: [{
      workerId: 'reviewer-one', name: 'Security reviewer', round: 1, lens: 'Security',
      reviewerSource: 'direct_bot', status: 'completed', score: -1,
      provider: 'codex', model: 'native', tokenCount: -3,
      costAmount: -2, costCurrency: 'USD', usageProvenance: 'unknown',
    }, {
      workerId: 'reviewer-positive', name: 'Unverified billing reviewer', round: 1, lens: 'QA',
      reviewerSource: 'direct_bot', status: 'completed', score: 9.5,
      provider: 'codex', model: 'native', tokenCount: 321,
      costAmount: 12.5, costCurrency: 'USD', usageProvenance: 'unknown',
    }, {
      workerId: 'reviewer-zero', name: 'Unverified zero reviewer', round: 1, lens: 'Design',
      reviewerSource: 'automatic', status: 'completed', score: 9.5,
      provider: 'codex', model: 'native', tokenCount: 0,
      costAmount: 0, costCurrency: 'USD', usageProvenance: 'unknown',
    }],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page)).toContainText('No native score');
  await expect(panel(page)).toContainText('Tokens unknown');
  await expect(panel(page)).toContainText('Cost unknown');
  await expect(panel(page)).not.toContainText('-1.0/10');
  await expect(panel(page)).not.toContainText('-3 tokens');
  await expect(panel(page)).not.toContainText('-2 USD');
  await expect(panel(page)).not.toContainText('321 tokens');
  await expect(panel(page)).not.toContainText('12.5 USD');
  await expect(panel(page)).not.toContainText('0 tokens');
  await expect(panel(page)).not.toContainText('Cost 0 USD');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
});

test('native Council inspector rejects malformed usage sources and rounds without hiding valid root and child observations', async ({ page }) => {
  const usage = {
    uniqueAttempts: 1, queueMeasuredAttempts: 1, spanMeasuredAttempts: 1,
    cumulativeQueueWaitMs: 30, cumulativeObservedSpanMs: 100,
    tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown',
  };
  const malformedRound = '1"><img src=x onerror="window.__groupInjected=true">';
  const inspection = {
    sessionId: 'session-1', mode: 'm7', cycleStartedAt: 1000, teamRevision: 9,
    status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [],
    reservedChildren: [{ botId: 'security-bot', childSessionId: 'child-group',
      rootCycleId: 'session-1:1000', requiredLeafReviewers: 2, status: 'reviewing' }],
    usageByRoundSource: [
      { round: 1, reviewerSource: 'direct_bot', usage },
      { round: malformedRound, reviewerSource: 'automatic', usage },
      { round: 1, reviewerSource: 'nested_child', usage }, // A child is not a root reviewer.
      { round: 1, reviewerSource: 'automatic', usage: null },
      // Neither a valid-looking aggregate nor its malformed duplicate wins.
      { round: 2, reviewerSource: 'automatic', usage },
      { round: 2, reviewerSource: 'automatic', usage: null },
    ],
    composedUsageByRoundSource: [
      { round: 1, reviewerSource: 'nested_child', usage },
      { round: 0, reviewerSource: 'direct_bot', usage },
      { round: 1, reviewerSource: '<img src=x>', usage },
      { round: 2, reviewerSource: 'nested_child', usage },
      { round: 2, reviewerSource: 'nested_child', usage: { ...usage, uniqueAttempts: 999 } },
    ],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const inspector = panel(page).locator('.council-inspection');
  const root = inspector.getByRole('region', { name: 'Root usage by round and source' });
  const composed = inspector.getByRole('region', { name: 'Root and child usage by round and source' });
  await expect(root.locator('li')).toHaveCount(1);
  await expect(root.locator('li')).toContainText('Round 1 · direct bot · Native attempts 1');
  await expect(root).toContainText('5 malformed root usage group(s) omitted');
  await expect(composed.locator('li')).toHaveCount(1);
  await expect(composed.locator('li')).toContainText('Round 1 · nested child · Native attempts 1');
  await expect(composed).toContainText('4 malformed composed usage group(s) omitted');
  await expect(inspector).toContainText('Native pass not verified');
  await expect(inspector.locator('img')).toHaveCount(0);
  expect(await page.evaluate(() => Boolean((window as any).__groupInjected))).toBe(false);
  // The shared native renderer must preserve the same fail-closed display when
  // embedded for another authorized task consumer, not just in the modal.
  await page.evaluate(async snapshot => {
    const { createCouncilInspector } = await import('/src/council-inspector.ts');
    const host = document.createElement('div');
    host.id = 'embedded-group-inspector';
    document.body.append(host);
    const view = createCouncilInspector(async () => snapshot, 'session-1');
    host.append(view);
    view.open = true;
  }, inspection);
  const embedded = page.locator('#embedded-group-inspector .council-inspection');
  await expect(embedded).toContainText('5 malformed root usage group(s) omitted');
  await expect(embedded).toContainText('4 malformed composed usage group(s) omitted');
  await expect(embedded.locator('img')).toHaveCount(0);
});

test('Council inspector rejects invalid root, child and composed metering but preserves real zero observations', async ({ page }) => {
  const invalid = {
    uniqueAttempts: -3, queueMeasuredAttempts: -2, spanMeasuredAttempts: -1,
    cumulativeQueueWaitMs: -30, cumulativeObservedSpanMs: -10, settledReviewWindowMs: -5,
    tokenCount: -800, costAmount: -42, costCurrency: 'USD', usageProvenance: 'unknown',
  };
  const inspection = {
    sessionId: 'session-1', mode: 'm4', cycleStartedAt: 1000, teamRevision: 12,
    status: { state: 'blocked', round: 1, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [],
    usage: invalid, composedUsage: invalid, retiredChildAttempts: 2,
    usageByRoundSource: [{ round: 1, reviewerSource: 'automatic', usage: invalid }],
    composedUsageByRoundSource: [{ round: 1, reviewerSource: 'nested_child', usage: invalid }],
    reservedChildren: [{
      botId: 'security-child', childSessionId: 'child-usage', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'reviewing', observedLeafUsage: invalid,
    }],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const inspector = panel(page).locator('.council-inspection');
  const rootUsage = inspector.locator('.council-usage-totals');
  await expect(rootUsage).toContainText('Native attempts: unknown');
  await expect(rootUsage).toContainText('Provider tokens unknown · Cost unknown');
  await expect(rootUsage).toContainText('Cumulative queue unknown');
  await expect(inspector.locator('.council-composed-usage')).toContainText('Root + child native attempts: unknown');
  await expect(inspector.locator('.council-composed-usage-breakdown'))
    .toContainText('Current/retired attempt breakdown unknown');
  await expect(inspector.locator('.council-composed-usage')).toContainText('Provider tokens unknown · Cost unknown');
  await expect(inspector.getByRole('region', { name: 'Root usage by round and source' }))
    .toContainText('Native attempts unknown');
  await expect(inspector.getByRole('region', { name: 'Root and child usage by round and source' }))
    .toContainText('Native attempts unknown');
  const child = inspector.getByRole('region', { name: 'Task-owned child Councils' });
  await child.locator('summary').click();
  await expect(child).toContainText('Child-observed native leaf attempts: unknown');
  await expect(child).toContainText('Provider tokens unknown · Cost unknown');
  await expect(inspector).not.toContainText('Cost -42 USD');
  await expect(inspector).not.toContainText('Provider tokens -800');
  await expect(inspector).not.toContainText('attempts: -3');
  await expect(inspector).toContainText('Native pass not verified');
  // Zero native lifecycle observations remain valid. Zero provider billing
  // values are still unknown without a provider receipt.
  const zero = { ...invalid, uniqueAttempts: 0, queueMeasuredAttempts: 0,
    spanMeasuredAttempts: 0, cumulativeQueueWaitMs: 0,
    cumulativeObservedSpanMs: 0, settledReviewWindowMs: 0,
    tokenCount: 0, costAmount: 0 };
  await page.evaluate(next => { (window as any).__councilInspectorOverride = next; }, {
    ...inspection, usage: zero, composedUsage: zero, retiredChildAttempts: 0,
    reservedChildren: [{ ...inspection.reservedChildren[0], observedLeafUsage: zero }],
  });
  await inspector.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(rootUsage).toContainText('Native attempts: 0');
  await expect(rootUsage).toContainText('Cumulative queue 0 ms');
  await expect(rootUsage).toContainText('Provider tokens unknown · Cost unknown');
  await expect(inspector.locator('.council-composed-usage')).toContainText('Provider tokens unknown · Cost unknown');
  await expect(child).toContainText('Child-observed native leaf attempts: 0');
  await expect(inspector.locator('.council-composed-usage-breakdown'))
    .toContainText('Retired child attempts (included in total): 0');
  await expect(child).toContainText('Provider tokens unknown · Cost unknown');
  const unverified = { ...zero, uniqueAttempts: 3, tokenCount: 456, costAmount: 23.75 };
  await page.evaluate(next => { (window as any).__councilInspectorOverride = next; }, {
    ...inspection, usage: unverified, composedUsage: unverified, retiredChildAttempts: 0,
    reservedChildren: [{ ...inspection.reservedChildren[0], observedLeafUsage: unverified }],
  });
  await inspector.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(rootUsage).toContainText('Provider tokens unknown · Cost unknown');
  await expect(inspector.locator('.council-composed-usage')).toContainText('Provider tokens unknown · Cost unknown');
  await expect(child).toContainText('Provider tokens unknown · Cost unknown');
  await expect(rootUsage).toContainText('Native attempts: 3');
  await expect(inspector.locator('.council-composed-usage')).toContainText('Root + child native attempts: 3');
  await expect(child).toContainText('Child-observed native leaf attempts: 3');
  await expect(inspector).not.toContainText('456');
  await expect(inspector).not.toContainText('23.75 USD');
});

test('Council inspector displays frozen user criterion targets and evidence requirements without treating configuration as proof', async ({ page }) => {
  const inspection = {
    mode: 'm7', strategy: 'two_phase', criteriaSource: 'hybrid',
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 8,
    status: { state: 'blocked', round: 0, lowest: null, target: 9, stale: true },
    verifiedPass: false, criteria: [
      { id: 'security', lens: '<img src=x onerror=alert(1)> Security', required: true,
        target: 9.7, evidenceRequired: true },
      { id: 'style', lens: 'Maintainability', required: false, target: 7.5, evidenceRequired: false },
    ], attempts: [],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const criteria = panel(page).getByRole('region', { name: 'Task criteria' });
  await expect(criteria.locator('li')).toHaveCount(2);
  await expect(criteria.locator('li').nth(0)).toContainText('Required · Target 9.7/10 · Evidence required · User-defined criterion');
  await expect(criteria.locator('li').nth(1)).toContainText('Optional · Target 7.5/10 · Evidence not explicitly required');
  await expect(criteria).toContainText('do not establish reviewer coverage or approval');
  await expect(criteria.getByText('<img src=x onerror=alert(1)> Security')).toBeVisible();
  await expect(criteria.locator('img')).toHaveCount(0);
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('M3 native read-only inspector discloses both reviewer sources without treating stale status as approval', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', mode: 'm3', strategy: 'escalated', forceEscalation: true, criteriaSource: 'hybrid', cycleStartedAt: 1000, teamRevision: 18,
    status: { state: 'passed', round: 1, lowest: 9.5, target: 9, stale: true },
    verifiedPass: true,
    verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 18, round: 1, lowest: 9.5 },
    criteria: [], attempts: [
      { workerId: 'direct', round: 1, name: 'Security', lens: 'Security',
        reviewerSource: 'direct_bot', status: 'completed', score: 10,
        provider: 'codex', model: 'model-one', attempt: 1,
        tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
      { workerId: 'auto', round: 1, name: 'Compatibility', lens: 'Compatibility',
        reviewerSource: 'automatic', status: 'completed', score: 9.5,
        provider: 'claude', model: 'model-two', attempt: 1,
        tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
    ],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page).locator('.council-native-mode')).toContainText('Native mode: Bots + Architect');
  await expect(panel(page).locator('.council-native-mode')).toContainText('1 direct bot, 1 automatic');
  await expect(panel(page).locator('.council-native-strategy')).toContainText('Configured native strategy: Escalated / on-demand');
  await expect(panel(page).locator('.council-native-strategy')).toContainText('Explicit fresh-round escalation required');
  await expect(panel(page).locator('.council-native-strategy')).toContainText('Criteria origin: Hybrid');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
  await expect(panel(page).getByText('Stale revision', { exact: false })).toBeVisible();
});

test('Council inspector shows verified triggered S2 child evidence without a passing first wave', async ({ page }) => {
  const inspection = {
    mode: 'm4', strategy: 'escalated', forceEscalation: false,
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 12,
    status: { state: 'blocked', round: 0, lowest: null, target: 9, stale: false },
    verifiedPass: false, verifiedCompletion: null, criteria: [], attempts: [],
    reservedChildren: [{
      botId: 'security-child', childSessionId: 'child-s2', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'child_escalation_evidence_ready_root_pending',
      automaticEscalationTriggers: ['below_target'],
      verifiedChildReceipt: null,
      verifiedEscalationReceipt: {
        rootCycleId: 'session-1:1000', childSessionId: 'child-s2', botId: 'security-child',
        objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64),
        childConfigSha256: 'c'.repeat(64), lowestScore: 9.8,
        leafWorkerIds: ['fresh-a', 'fresh-b'], criterionEvidence: [],
      },
    }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const children = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await children.locator('summary').click();
  await expect(children).toContainText('Native second-wave child evidence recorded (root approval pending)');
  await expect(children).toContainText('9.8/10');
  await expect(children).toContainText('No verified child receipt is available; no parent vote');
  await expect(children).not.toContainText('correlation or reviewer identity mismatch');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('triggered S2 inspector correlates the second-wave receipt with the projected native roster', async ({ page }) => {
  await open(page, '/?council');
  const results = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const receipt = {
      rootCycleId: 'session-1:1000', childSessionId: 'child-task', botId: 'security-child',
      objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64),
      childConfigSha256: 'c'.repeat(64), lowestScore: 9.6, leafWorkerIds: ['fresh-a', 'fresh-b'],
    };
    const leafAttempts = ['first-a', 'first-b', 'fresh-a', 'fresh-b'].map((workerId, index) => ({
      workerId, round: index < 2 ? 1 : 2, name: workerId, lens: 'Security',
      reviewerSource: 'automatic', status: 'completed', score: index < 2 ? 6 : 9.6,
      provider: 'codex', model: 'native-reviewer', attempt: 1,
    }));
    const child = {
      botId: receipt.botId, childSessionId: receipt.childSessionId, rootCycleId: receipt.rootCycleId,
      requiredLeafReviewers: 2, status: 'child_escalation_evidence_ready_root_pending',
      automaticEscalationTriggers: ['below_target'], leafAttempts,
      verifiedEscalationReceipt: receipt,
      authenticatedParentSeat: {
        rootSessionId: 'session-1', rootCycleId: receipt.rootCycleId,
        botId: receipt.botId, childSessionId: receipt.childSessionId,
        parentWorkerId: 'composite-security', objectiveSha256: receipt.objectiveSha256,
        policySha256: receipt.policySha256, childReceiptSha256: 'd'.repeat(64), lowestScore: receipt.lowestScore,
      },
    };
    const base = {
      sessionId: 'session-1', mode: 'm4', strategy: 'escalated', forceEscalation: false,
      cycleStartedAt: 1000, teamRevision: 22,
      status: { state: 'passed', round: 1, lowest: 9.6, target: 9, stale: false },
      verifiedPass: true,
      verifiedCompletion: { sessionId: 'session-1', cycleId: receipt.rootCycleId,
        teamRevision: 22, round: 1, lowest: 9.6 },
      criteria: [], attempts: [],
    };
    const cases = [
      { name: 'independent roster', expected: true, child },
      { name: 'legacy receipt-only projection', expected: true, child: { ...child, leafAttempts: undefined } },
      { name: 'multiple native triggers', expected: true, child: { ...child,
        automaticEscalationTriggers: ['below_target', 'required_evidence'] } },
      { name: 'malformed trigger list: scalar', expected: false, child: { ...child,
        automaticEscalationTriggers: 'below_target' } },
      { name: 'malformed trigger list: null', expected: false, child: { ...child,
        automaticEscalationTriggers: null } },
      { name: 'malformed trigger list: object', expected: false, child: { ...child,
        automaticEscalationTriggers: { 0: 'below_target', length: 1 } } },
      { name: 'malformed trigger list: mixed unknown', expected: false, child: { ...child,
        automaticEscalationTriggers: ['below_target', 'unknown'] } },
      { name: 'malformed trigger list: duplicate', expected: false, child: { ...child,
        automaticEscalationTriggers: ['below_target', 'below_target'] } },
      { name: 'malformed trigger list: unknown only', expected: false, child: { ...child,
        automaticEscalationTriggers: ['unknown'] } },
      { name: 'receipt reuses first-wave worker', expected: false, child: { ...child,
        verifiedEscalationReceipt: { ...receipt, leafWorkerIds: ['first-a', 'fresh-b'] } } },
      { name: 'receipt claims absent worker', expected: false, child: { ...child,
        verifiedEscalationReceipt: { ...receipt, leafWorkerIds: ['foreign-worker', 'fresh-b'] } } },
      { name: 'worker reused across projected waves', expected: false, child: { ...child,
        leafAttempts: leafAttempts.map((attempt, index) => index === 0 ? { ...attempt, workerId: 'fresh-a' } : attempt) } },
      { name: 'duplicate first-wave worker', expected: false, child: { ...child,
        leafAttempts: leafAttempts.map((attempt, index) => index === 1 ? { ...attempt, workerId: 'first-a' } : attempt) } },
      { name: 'missing first-wave worker', expected: false, child: { ...child, leafAttempts: leafAttempts.slice(1) } },
      { name: 'missing second-wave worker', expected: false, child: { ...child, leafAttempts: leafAttempts.slice(0, -1) } },
    ];
    return cases.map(({ name, expected, child }) => {
      const html = councilInspectionHtml({ ...base, reservedChildren: [child] } as any);
      return { name, expected, verified: html.includes('Verified native pass'),
        completion: html.includes('council-verified-completion'),
        composite: html.includes('council-composite-parent-seat'),
        conflict: html.includes('Conflicting child receipts in this inspection'),
        malformedTriggers: html.includes('Malformed or inconsistent native child escalation triggers omitted'),
        authenticatedTrigger: html.includes('Authenticated S2 first-wave trigger:') };
    });
  });
  expect(results).toHaveLength(15);
  for (const result of results) {
    expect(result.verified, result.name).toBe(result.expected);
    expect(result.completion, result.name).toBe(result.expected);
    expect(result.composite, result.name).toBe(result.expected);
    expect(result.conflict, result.name).toBe(!result.expected);
    const malformed = result.name.startsWith('malformed trigger list:');
    expect(result.malformedTriggers, result.name).toBe(malformed);
    if (malformed) expect(result.authenticatedTrigger, result.name).toBe(false);
  }
});

test('Council inspector correlates every receipted child wave with its projected native roster', async ({ page }) => {
  await open(page, '/?council');
  const results = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const receipt = {
      rootCycleId: 'session-1:1000', childSessionId: 'child-task', botId: 'security-child',
      objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64),
      childConfigSha256: 'c'.repeat(64), lowestScore: 9.6, leafWorkerIds: ['first-a', 'first-b'],
    };
    const second = { ...receipt, leafWorkerIds: ['fresh-a', 'fresh-b'] };
    const leaf = (workerId: string, round: number) => ({
      workerId, round, name: workerId, lens: 'Security', reviewerSource: 'automatic',
      status: 'completed', score: 9.6, provider: 'codex', model: 'native-reviewer', attempt: 1,
    });
    const first = receipt.leafWorkerIds.map(id => leaf(id, 1));
    const fresh = second.leafWorkerIds.map(id => leaf(id, 2));
    const child = {
      rootCycleId: receipt.rootCycleId, childSessionId: receipt.childSessionId, botId: receipt.botId,
      requiredLeafReviewers: 2, status: 'parent_composite_ready_root_pending', verifiedChildReceipt: receipt,
      authenticatedParentSeat: {
        rootSessionId: 'session-1', rootCycleId: receipt.rootCycleId,
        childSessionId: receipt.childSessionId, botId: receipt.botId, parentWorkerId: 'composite-security',
        objectiveSha256: receipt.objectiveSha256, policySha256: receipt.policySha256,
        childReceiptSha256: 'd'.repeat(64), lowestScore: receipt.lowestScore,
      },
    };
    const s2 = { ...child, status: 'child_escalation_evidence_ready_root_pending',
      verifiedEscalationReceipt: second, leafAttempts: [...first, ...fresh] };
    const s3 = { ...child, status: 'child_challenge_evidence_ready_root_pending',
      verifiedChallengeReceipt: { rootCycleId: receipt.rootCycleId, childSessionId: receipt.childSessionId,
        botId: receipt.botId, phaseOneReceiptSha256: 'e'.repeat(64), phaseTwo: second },
      leafAttempts: [...first, ...fresh] };
    const triggered = { ...s2, verifiedChildReceipt: null, automaticEscalationTriggers: ['below_target'] };
    const cases = [
      { name: 'S1 actual first wave', strategy: 'parallel', child: { ...child, leafAttempts: first }, expected: true },
      { name: 'S1 legacy absent roster', strategy: 'parallel', child, expected: true },
      { name: 'S1 legacy empty roster', strategy: 'parallel', child: { ...child, leafAttempts: [] }, expected: true },
      { name: 'S1 receipt lists absent first reviewer', strategy: 'parallel',
        child: { ...child, leafAttempts: [first[0], leaf('foreign', 1)] }, expected: false },
      { name: 'S1 duplicate first reviewer', strategy: 'parallel',
        child: { ...child, leafAttempts: [first[0], first[0]] }, expected: false },
      { name: 'S2 matching two waves', strategy: 'escalated', child: s2, expected: true },
      { name: 'S2 first receipt contradicts roster', strategy: 'escalated',
        child: { ...s2, leafAttempts: [leaf('foreign', 1), first[1], ...fresh] }, expected: false },
      { name: 'S2 second receipt lists absent reviewer', strategy: 'escalated',
        child: { ...s2, leafAttempts: [...first, fresh[0], leaf('foreign', 2)] }, expected: false },
      { name: 'S2 duplicate second reviewer', strategy: 'escalated',
        child: { ...s2, leafAttempts: [...first, fresh[0], fresh[0]] }, expected: false },
      { name: 'S3 matching waves', strategy: 'two_phase', child: s3, expected: true },
      { name: 'S3 phase two missing reviewer', strategy: 'two_phase',
        child: { ...s3, leafAttempts: [...first, fresh[0]] }, expected: false },
      { name: 'S3 phase two foreign reviewer', strategy: 'two_phase',
        child: { ...s3, leafAttempts: [...first, fresh[0], leaf('foreign', 2)] }, expected: false },
      { name: 'S3 phase one foreign reviewer', strategy: 'two_phase',
        child: { ...s3, leafAttempts: [first[0], leaf('foreign', 1), ...fresh] }, expected: false },
      { name: 'S2 triggered valid failed first', strategy: 'escalated', child: triggered, expected: true },
      { name: 'S2 triggered missing second', strategy: 'escalated',
        child: { ...triggered, leafAttempts: [...first, fresh[0]] }, expected: false },
    ];
    return cases.map(({ name, strategy, child, expected }) => {
      const round = strategy === 'parallel' ? 1 : 2;
      const html = councilInspectionHtml({ sessionId: 'session-1', mode: 'm4', strategy,
        forceEscalation: false, cycleStartedAt: 1000, teamRevision: 22,
        status: { state: 'passed', round, lowest: 9.6, target: 9, stale: false },
        verifiedPass: true, verifiedCompletion: { sessionId: 'session-1', cycleId: receipt.rootCycleId,
          teamRevision: 22, round, lowest: 9.6 }, criteria: [], attempts: [], reservedChildren: [child],
      } as any);
      return { name, expected, verified: html.includes('Verified native pass'),
        completion: html.includes('council-verified-completion'),
        conflict: html.includes('Conflicting child receipts in this inspection') };
    });
  });
  expect(results).toHaveLength(15);
  for (const result of results) {
    expect(result.verified, result.name).toBe(result.expected);
    expect(result.completion, result.name).toBe(result.expected);
    expect(result.conflict, result.name).toBe(!result.expected);
  }
});

test('Council inspector rejects child waves outside the configured native strategy', async ({ page }) => {
  await open(page, '/?council');
  const results = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const receipt = {
      rootCycleId: 'session-1:1000', childSessionId: 'child-task', botId: 'security-child',
      objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64),
      childConfigSha256: 'c'.repeat(64), lowestScore: 9.6, leafWorkerIds: ['first-a', 'first-b'],
    };
    const second = { ...receipt, leafWorkerIds: ['fresh-a', 'fresh-b'] };
    const leaf = (workerId: string, round: number) => ({
      workerId, round, name: workerId, lens: 'Security', reviewerSource: 'automatic',
      status: 'completed', score: 9.6, provider: 'codex', model: 'native-reviewer', attempt: 1,
    });
    const first = receipt.leafWorkerIds.map(id => leaf(id, 1));
    const fresh = second.leafWorkerIds.map(id => leaf(id, 2));
    const child = {
      rootCycleId: receipt.rootCycleId, childSessionId: receipt.childSessionId, botId: receipt.botId,
      requiredLeafReviewers: 2, status: 'parent_composite_ready_root_pending', verifiedChildReceipt: receipt,
      authenticatedParentSeat: {
        rootSessionId: 'session-1', rootCycleId: receipt.rootCycleId,
        childSessionId: receipt.childSessionId, botId: receipt.botId, parentWorkerId: 'composite-security',
        objectiveSha256: receipt.objectiveSha256, policySha256: receipt.policySha256,
        childReceiptSha256: 'd'.repeat(64), lowestScore: receipt.lowestScore,
      },
    };
    const s2 = { ...child, status: 'child_escalation_evidence_ready_root_pending',
      verifiedEscalationReceipt: second, leafAttempts: [...first, ...fresh] };
    const s3 = { ...child, status: 'child_challenge_evidence_ready_root_pending',
      verifiedChallengeReceipt: { rootCycleId: receipt.rootCycleId, childSessionId: receipt.childSessionId,
        botId: receipt.botId, phaseOneReceiptSha256: 'e'.repeat(64), phaseTwo: second },
      leafAttempts: [...first, ...fresh] };
    const cases = [
      ['parallel valid', 'parallel', { ...child, leafAttempts: first }, true, false, false],
      ['parallel absent legacy roster', 'parallel', child, true, false, false],
      ['parallel empty legacy roster', 'parallel', { ...child, leafAttempts: [] }, true, false, false],
      ['parallel unexpected second wave', 'parallel', { ...child, leafAttempts: [...first, fresh[0]] }, false, true, false],
      ['parallel unsupported third round', 'parallel', { ...child, leafAttempts: [...first, leaf('extra', 3)] }, false, true, false],
      ['parallel foreign strategy receipt', 'parallel', s2, false, true, false],
      ['escalated valid fresh wave', 'escalated', s2, true, false, false],
      ['escalated clean first wave', 'escalated', { ...child, leafAttempts: first }, true, false, false],
      ['escalated actual second wave pending', 'escalated', { ...child, leafAttempts: [...first, fresh[0]] }, false, false, true],
      ['escalated unsupported third round', 'escalated', { ...s2, leafAttempts: [...first, ...fresh, leaf('extra', 3)] }, false, true, false],
      ['escalated foreign strategy receipt', 'escalated', s3, false, true, true],
      ['adversarial valid two waves', 'two_phase', s3, true, false, false],
      ['adversarial unsupported third round', 'two_phase', { ...s3, leafAttempts: [...first, ...fresh, leaf('extra', 3)] }, false, true, false],
      ['adversarial foreign escalation receipt', 'two_phase', { ...s3, verifiedEscalationReceipt: second }, false, true, false],
      ['triggered failed first wave valid', 'escalated', { ...s2, verifiedChildReceipt: null, automaticEscalationTriggers: ['below_target'] }, true, false, false],
    ] as const;
    return cases.map(([name, strategy, child, expected, expectedConflict, expectedPending]) => {
      const round = strategy === 'parallel' ? 1 : 2;
      const html = councilInspectionHtml({ sessionId: 'session-1', mode: 'm4', strategy,
        forceEscalation: false, cycleStartedAt: 1000, teamRevision: 22,
        status: { state: 'passed', round, lowest: 9.6, target: 9, stale: false },
        verifiedPass: true, verifiedCompletion: { sessionId: 'session-1', cycleId: receipt.rootCycleId,
          teamRevision: 22, round, lowest: 9.6 }, criteria: [], attempts: [], reservedChildren: [child],
      } as any);
      return { name, expected, expectedConflict, expectedPending, verified: html.includes('Verified native pass'),
        completion: html.includes('council-verified-completion'),
        conflict: html.includes('Conflicting child receipts in this inspection'),
        pending: html.includes('Required child phase receipts are pending in this inspection') };
    });
  });
  expect(results).toHaveLength(15);
  for (const result of results) {
    expect(result.verified, result.name).toBe(result.expected);
    expect(result.completion, result.name).toBe(result.expected);
    expect(result.conflict, result.name).toBe(result.expectedConflict);
    expect(result.pending, result.name).toBe(result.expectedPending);
  }
});

test('Council inspector omits child reservations outside the configured native reviewer sources', async ({ page }) => {
  await open(page, '/?council');
  const results = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const receipt = {
      rootCycleId: 'session-1:1000', childSessionId: 'child-task', botId: 'security-child',
      objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64),
      childConfigSha256: 'c'.repeat(64), lowestScore: 9.6, leafWorkerIds: ['first-a', 'first-b'],
    };
    const second = { ...receipt, leafWorkerIds: ['fresh-a', 'fresh-b'] };
    const leaf = (workerId: string, round: number) => ({
      workerId, round, name: workerId, lens: 'Security', reviewerSource: 'automatic',
      status: 'completed', score: 9.6, provider: 'codex', model: 'native-reviewer', attempt: 1,
    });
    const first = receipt.leafWorkerIds.map(id => leaf(id, 1));
    const fresh = second.leafWorkerIds.map(id => leaf(id, 2));
    const child = {
      rootCycleId: receipt.rootCycleId, childSessionId: receipt.childSessionId, botId: receipt.botId,
      requiredLeafReviewers: 2, status: 'parent_composite_ready_root_pending', verifiedChildReceipt: receipt,
      authenticatedParentSeat: {
        rootSessionId: 'session-1', rootCycleId: receipt.rootCycleId,
        childSessionId: receipt.childSessionId, botId: receipt.botId, parentWorkerId: 'composite-security',
        objectiveSha256: receipt.objectiveSha256, policySha256: receipt.policySha256,
        childReceiptSha256: 'd'.repeat(64), lowestScore: receipt.lowestScore,
      },
    };
    const s2 = { ...child, status: 'child_escalation_evidence_ready_root_pending',
      verifiedEscalationReceipt: second, leafAttempts: [...first, ...fresh] };
    const s3 = { ...child, status: 'child_challenge_evidence_ready_root_pending',
      verifiedChallengeReceipt: { rootCycleId: receipt.rootCycleId, childSessionId: receipt.childSessionId,
        botId: receipt.botId, phaseOneReceiptSha256: 'e'.repeat(64), phaseTwo: second },
      leafAttempts: [...first, ...fresh] };
    const configurations = [
      ['parallel', { ...child, leafAttempts: first }],
      ['escalated', s2],
      ['two_phase', s3],
    ] as const;
    return ['m1', 'm2', 'm3'].flatMap(mode =>
      configurations.flatMap(([strategy, reserved]) =>
        [false, true].flatMap(withChild =>
          (['passed', 'accepted'] as const).map(state => {
            const round = strategy === 'parallel' ? 1 : 2;
            const html = councilInspectionHtml({
              sessionId: 'session-1', mode, strategy, forceEscalation: false,
              cycleStartedAt: 1000, teamRevision: 22,
              status: { state, round, lowest: 9.6, target: 9, stale: false },
              verifiedPass: state === 'passed',
              verifiedCompletion: state === 'passed' ? {
                sessionId: 'session-1', cycleId: receipt.rootCycleId,
                teamRevision: 22, round, lowest: 9.6,
              } : null,
              criteria: [], attempts: [], reservedChildren: withChild ? [reserved] : [],
            } as any);
            return {
              name: mode + '/' + strategy + '/' + state + '/' + withChild,
              withChild, state,
              verified: html.includes('Verified native pass'),
              accepted: html.includes('Accepted by user (not a native pass)'),
              completion: html.includes('council-verified-completion'),
              childVisible: html.includes('security-child') || html.includes('child-task'),
              warning: html.includes('foreign-cycle or malformed child Council reservation(s) omitted'),
            };
          }))));
  });
  expect(results).toHaveLength(36);
  for (const result of results) {
    expect(result.verified, result.name).toBe(!result.withChild && result.state === 'passed');
    expect(result.accepted, result.name).toBe(!result.withChild && result.state === 'accepted');
    expect(result.completion, result.name).toBe(!result.withChild && result.state === 'passed');
    expect(result.childVisible, result.name).toBe(false);
    expect(result.warning, result.name).toBe(result.withChild);
  }
});

test('Council inspector rejects unreceipted S2 first-wave identities reused across the hierarchy', async ({ page }) => {
  await open(page, '/?council');
  const results = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const leaf = (workerId: string, round: number) => ({
      workerId, round, name: workerId, lens: 'Security', reviewerSource: 'automatic',
      status: 'completed', score: round === 1 ? 6 : 9.6, provider: 'codex', model: 'native-reviewer', attempt: 1,
    });
    const triggered = (name: string, first = [name + '-a', name + '-b'], fresh = [name + '-c', name + '-d']) => {
      const receipt = { rootCycleId: 'session-1:1000', childSessionId: 'child-' + name, botId: name,
        objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64), childConfigSha256: 'c'.repeat(64),
        lowestScore: 9.6, leafWorkerIds: fresh };
      return { rootCycleId: receipt.rootCycleId, childSessionId: receipt.childSessionId, botId: name,
        requiredLeafReviewers: 2, status: 'child_escalation_evidence_ready_root_pending',
        automaticEscalationTriggers: ['below_target'],
        leafAttempts: [...first.map(id => leaf(id, 1)), ...fresh.map(id => leaf(id, 2))],
        verifiedEscalationReceipt: receipt, authenticatedParentSeat: {
          rootSessionId: 'session-1', rootCycleId: receipt.rootCycleId, childSessionId: receipt.childSessionId,
          botId: name, parentWorkerId: 'parent-' + name, objectiveSha256: receipt.objectiveSha256,
          policySha256: receipt.policySha256, childReceiptSha256: 'd'.repeat(64), lowestScore: 9.6,
        } };
    };
    const clean = (name: string) => {
      const child = triggered(name);
      const leafAttempts = child.leafAttempts.slice(0, 2).map(attempt => ({ ...attempt, score: 9.6 }));
      return { ...child, status: 'parent_composite_ready_root_pending', automaticEscalationTriggers: [],
        leafAttempts, verifiedChildReceipt: { ...child.verifiedEscalationReceipt,
          leafWorkerIds: leafAttempts.map(attempt => attempt.workerId) }, verifiedEscalationReceipt: undefined };
    };
    const cases = [
      { name: 'distinct triggered and clean', attempts: [], children: [triggered('a'), clean('b')], expected: true },
      { name: 'distinct triggered siblings', attempts: [leaf('root', 1)], children: [triggered('a'), triggered('b')], expected: true },
      { name: 'failed first aliases root', attempts: [leaf('root', 1)], children: [triggered('a', ['root', 'a-b']), clean('b')], expected: false },
      { name: 'failed first aliases own composite', attempts: [], children: [triggered('a', ['parent-a', 'a-b']), clean('b')], expected: false },
      { name: 'failed first aliases sibling composite', attempts: [], children: [triggered('a', ['parent-b', 'a-b']), clean('b')], expected: false },
      { name: 'failed first aliases sibling clean receipt', attempts: [], children: [triggered('a', ['b-a', 'a-b']), clean('b')], expected: false },
      { name: 'failed first aliases sibling fresh receipt', attempts: [], children: [triggered('a', ['b-c', 'a-b']), triggered('b')], expected: false },
      { name: 'failed first aliases sibling failed first', attempts: [], children: [triggered('a', ['b-a', 'a-b']), triggered('b')], expected: false },
      { name: 'reversed sibling order', attempts: [], children: [triggered('b'), triggered('a', ['b-a', 'a-b'])], expected: false },
      { name: 'same-child wave collision', attempts: [], children: [triggered('a', ['a-c', 'a-b']), clean('b')], expected: false },
      { name: 'legacy absent roster', attempts: [], children: [{ ...triggered('a'), leafAttempts: undefined }, clean('b')], expected: true },
      { name: 'clean receipt alias already rejected', attempts: [], children: [clean('a'),
        { ...clean('b'), authenticatedParentSeat: { ...clean('b').authenticatedParentSeat, parentWorkerId: 'a-a' } }], expected: false },
    ];
    return cases.map(({ name, attempts, children, expected }) => {
      const html = councilInspectionHtml({ sessionId: 'session-1', mode: attempts.length ? 'm5' : 'm4',
        strategy: 'escalated', forceEscalation: false, cycleStartedAt: 1000, teamRevision: 22,
        status: { state: 'passed', round: 2, lowest: 9.6, target: 9, stale: false },
        verifiedPass: true, verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000',
          teamRevision: 22, round: 2, lowest: 9.6 }, criteria: [], attempts, reservedChildren: children,
      } as any);
      return { name, expected, verified: html.includes('Verified native pass'),
        completion: html.includes('council-verified-completion'),
        conflict: html.includes('Conflicting child receipts in this inspection') };
    });
  });
  expect(results).toHaveLength(12);
  for (const result of results) {
    expect(result.verified, result.name).toBe(result.expected);
    expect(result.completion, result.name).toBe(result.expected);
    expect(result.conflict, result.name).toBe(!result.expected);
  }
});

test('Council blocked child state remains non-passing in shared native inspector', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', mode: 'm4', cycleStartedAt: 1000, teamRevision: 5,
    status: { state: 'blocked', round: 0, lowest: null, target: 9, stale: true,
      notice: 'Nested Council requires a task-isolated native child review before any root approval.' },
    verifiedPass: false, verifiedCompletion: null, criteria: [], attempts: [],
    reservedChildren: [{ botId: '<img src=x onerror=alert(1)>', childSessionId: 'child-session-one',
      rootCycleId: 'session-1:1000', requiredLeafReviewers: 3, status: 'blocked_until_native_child_review' }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  const child = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  // Assert the actual child reservation status rather than matching unrelated
  // root status prose; Playwright strict locators must remain unambiguous.
  await expect(child.locator('summary')).toContainText('blocked');
  await expect(child).toContainText('Reservations are not executed reviews');
  await child.locator('summary').focus();
  await page.keyboard.press('Enter');
  await expect(child.getByText('Configured leaf reviewers: 3', { exact: false })).toBeVisible();
  await expect(child.getByText('child-session-one', { exact: false })).toBeVisible();
  await expect(child.getByText('<img src=x onerror=alert(1)>', { exact: false })).toBeVisible();
  await expect(child.locator('img')).toHaveCount(0);
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});


test('Council inspector exposes authenticated unforced S2 triggers without presenting review or approval as completed', async ({ page }) => {
  const inspection = {
    mode: 'm4', strategy: 'escalated', forceEscalation: false,
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 9,
    status: { state: 'blocked', round: 0, lowest: null, target: 9, stale: false },
    verifiedPass: false, verifiedCompletion: null, criteria: [], attempts: [],
    reservedChildren: [{ botId: 'security-child', childSessionId: 'child-s2', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'child_escalation_required',
      automaticEscalationTriggers: ['below_target'] }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const children = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await children.locator('summary').click();
  await expect(children.getByRole('status')).toContainText('Authenticated S2 first-wave trigger: below target');
  await expect(children).toContainText('admission and root approval remain pending');
  await expect(children).toContainText('No verified child receipt is available; no parent vote');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('unforced S2 inspector distinguishes an admitted second wave from pending native receipt', async ({ page }) => {
  const leafAttempts = ['first-a', 'first-b', 'fresh-a', 'fresh-b'].map((workerId, index) => ({
    workerId, round: index < 2 ? 1 : 2, name: workerId, lens: 'Authorization',
    reviewerSource: 'automatic', status: index < 2 ? 'completed' : 'queued',
    score: index < 2 ? 6.0 : null, provider: 'codex', model: 'native-reviewer',
    queueWaitMs: index < 2 ? 50 : null, observedSpanMs: index < 2 ? 200 : null,
  }));
  const inspection = {
    mode: 'm4', strategy: 'escalated', forceEscalation: false,
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 10,
    status: { state: 'blocked', round: 0, lowest: null, target: 9, stale: false },
    verifiedPass: false, verifiedCompletion: null, criteria: [], attempts: [],
    reservedChildren: [{
      botId: 'security-child', childSessionId: 'isolated-s2-child', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'child_escalation_reviewing',
      automaticEscalationTriggers: ['below_target'], leafAttempts,
    }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const child = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await child.locator('summary').focus();
  await page.keyboard.press('Enter');
  await expect(child).toContainText('Authenticated S2 first-wave trigger: below target');
  await expect(child).toContainText('Fresh native second-wave reviewers have been admitted');
  await expect(child).toContainText('round 2 admitted 2 of 2 reviewers');
  await expect(child).not.toContainText('admission and root approval remain pending');
  await expect(child).toContainText('No independent second-wave child receipt is available yet; no parent vote');
  await expect(panel(page)).toContainText('Native pass not verified');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('native child receipt inspector shows independent evidence without promoting root approval', async ({ page }) => {
  const receipt = {
    rootCycleId: 'session-1:1000', childSessionId: 'child-session', botId: 'security-child',
    objectiveSha256: 'sha-objective', policySha256: 'sha-policy',
    childConfigSha256: 'sha-config', lowestScore: 9.5,
    leafWorkerIds: ['leaf-one', '<img src=x onerror=alert(1)>'],
  };
  const inspection = {
    sessionId: 'session-1', mode: 'm4', cycleStartedAt: 1000, teamRevision: 11,
    status: { state: 'blocked', round: 0, lowest: null, target: 9, stale: true },
    verifiedPass: false, verifiedCompletion: null, criteria: [], attempts: [],
    reservedChildren: [
      { botId: 'security-child', childSessionId: 'child-session', rootCycleId: 'session-1:1000',
        requiredLeafReviewers: 2, status: 'child_evidence_ready_root_pending',
        observedLeafUsage: { uniqueAttempts: 2, queueMeasuredAttempts: 1, spanMeasuredAttempts: 1,
          cumulativeQueueWaitMs: 150, cumulativeObservedSpanMs: 950,
          tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
        verifiedChildReceipt: receipt },
      { botId: 'stale-child', childSessionId: 'other-child', rootCycleId: 'session-1:1000',
        requiredLeafReviewers: 2, status: 'reviewing',
        verifiedChildReceipt: { ...receipt, botId: 'wrong-owner' } },
    ],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const children = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await expect(children.locator('summary')).toHaveCount(2);
  await children.locator('summary').first().focus();
  await page.keyboard.press('Enter');
  await expect(children).toContainText('Native child evidence recorded (root approval pending)');
  await expect(children).toContainText('minimum score 9.5/10');
  await expect(children).toContainText('Child-observed native leaf attempts: 2');
  await expect(children).toContainText('Provider tokens unknown');
  await expect(children).toContainText('Cost unknown');
  await expect(children.getByRole('list', { name: 'Child reviewer evidence identifiers' }).locator('li')).toHaveCount(2);
  await expect(children.getByText('<img src=x onerror=alert(1)>', { exact: true })).toBeVisible();
  await expect(children.locator('img')).toHaveCount(0);
  await children.locator('summary').nth(1).focus();
  await page.keyboard.press('Enter');
  await expect(children.getByRole('alert')).toContainText('correlation or reviewer count mismatch');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('Council inspector rejects malformed child reviewer receipt identifiers without rendering them', async ({ page }) => {
  const first = {
    rootCycleId: 'session-1:1000', childSessionId: 'child-first', botId: 'bad-first',
    objectiveSha256: 'objective', policySha256: 'policy', childConfigSha256: 'config',
    lowestScore: 9.5, leafWorkerIds: ['first-a', null],
  };
  const valid = { ...first, childSessionId: 'child-second', botId: 'bad-second',
    leafWorkerIds: ['first-a', 'first-b'] };
  const inspection = {
    mode: 'm4', strategy: 'escalated', forceEscalation: true,
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 10,
    status: { state: 'passed', round: 2, lowest: 9.5, target: 9, stale: false },
    verifiedPass: true,
    verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 10, round: 2, lowest: 9.5 },
    criteria: [], attempts: [],
    reservedChildren: [{
      botId: 'bad-first', childSessionId: 'child-first', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'reviewing', verifiedChildReceipt: first,
    }, {
      botId: 'bad-second', childSessionId: 'child-second', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'child_escalation_evidence_ready_root_pending',
      verifiedChildReceipt: valid,
      verifiedEscalationReceipt: { ...valid, leafWorkerIds: ['fresh-a', '  '] },
    }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const children = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await children.locator('summary').first().click();
  await children.locator('summary').nth(1).click();
  await expect(children.getByRole('alert')).toHaveCount(2);
  await expect(children).toContainText('Child evidence receipt correlation or reviewer count mismatch; no approval');
  await expect(children).toContainText('Second-wave child receipt correlation or reviewer identity mismatch; no approval');
  await expect(children.getByRole('list', { name: 'Fresh child reviewer evidence identifiers' })).toHaveCount(0);
  await expect(panel(page)).toContainText('Conflicting child receipts in this inspection');
  await expect(panel(page)).toContainText('Native pass not verified');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('child Council drill-down shows actual native leaves without root votes or unsafe HTML', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', mode: 'm4', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'blocked', round: 0, lowest: null, target: 9, stale: true },
    verifiedPass: false, criteria: [], attempts: [],
    usage: { uniqueAttempts: 0, queueMeasuredAttempts: 0, spanMeasuredAttempts: 0,
      cumulativeQueueWaitMs: null, cumulativeObservedSpanMs: null,
      tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
    retiredChildAttempts: 2,
    composedUsage: { uniqueAttempts: 4, queueMeasuredAttempts: 1, spanMeasuredAttempts: 1,
      cumulativeQueueWaitMs: 250, cumulativeObservedSpanMs: 800,
      tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
    composedUsageByRoundSource: [{
      round: 1, reviewerSource: 'nested_child',
      usage: { uniqueAttempts: 4, queueMeasuredAttempts: 1, spanMeasuredAttempts: 1,
        cumulativeQueueWaitMs: 250, cumulativeObservedSpanMs: 800,
        tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
    }],
    reservedChildren: [{
      botId: 'security-child', childSessionId: 'child-session', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'reviewing',
      observedLeafUsage: { uniqueAttempts: 2, queueMeasuredAttempts: 1, spanMeasuredAttempts: 1,
        cumulativeQueueWaitMs: 250, cumulativeObservedSpanMs: 800,
        tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
      reportedFindings: [
        { schemaVersion: 1, id: 'child-note', cycleId: 'child-session:1000', round: 1,
          workerId: 'leaf-one', reportMessageId: 3, lens: 'Authorization', severity: 'low',
          category: 'tests', title: '<img src=x onerror=alert(2)>', explanation: 'Native child note',
          artifactRevision: 'child-revision', verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false },
        { schemaVersion: 1, id: 'foreign-note', cycleId: 'other-child:1000', round: 1,
          workerId: 'leaf-one', reportMessageId: 4, lens: 'Authorization', severity: 'high',
          category: 'security', title: 'Foreign private finding', explanation: 'Must not be exposed',
          artifactRevision: null, verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false },
        { schemaVersion: 1, id: 'wrong-leaf', cycleId: 'child-session:1000', round: 1,
          workerId: 'foreign-leaf', reportMessageId: 5, lens: 'Authorization', severity: 'high',
          category: 'security', title: 'Unlinked private finding', explanation: 'Must not be exposed',
          artifactRevision: null, verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false },
      ],
      historicalReportedFindings: [{ schemaVersion: 1, id: 'old-child-note', cycleId: 'child-session:1000', round: 1,
        workerId: 'leaf-one', reportMessageId: 2, lens: 'Authorization', severity: 'low',
        category: 'tests', title: 'Earlier child claim', explanation: 'Not a verified fix',
        artifactRevision: 'child-revision', verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false }],
      leafAttempts: [
        { round: 1, workerId: 'leaf-one', name: '<img src=x onerror=alert(1)>', lens: 'Authorization',
          reviewerSource: 'automatic', status: 'completed', score: 9.5, provider: 'codex',
          model: 'model-a', queueWaitMs: 250, observedSpanMs: 800 },
        { round: 1, workerId: 'leaf-two', name: 'Security leaf', lens: 'Injection',
          reviewerSource: 'automatic', status: 'running', score: null, provider: 'codex',
          model: 'model-a', queueWaitMs: null, observedSpanMs: null },
      ],
    }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const children = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await children.locator('summary').focus();
  await page.keyboard.press('Enter');
  const leaves = children.getByRole('region', { name: 'Child native reviewer attempts' });
  await expect(leaves.locator('li')).toHaveCount(2);
  await expect(leaves).toContainText('9.5/10 (reported)');
  await expect(leaves).toContainText('No native score');
  await expect(leaves).toContainText('Queue 250 ms');
  await expect(leaves).toContainText('Tokens unknown');
  await expect(leaves.getByText('<img src=x onerror=alert(1)>', { exact: false })).toBeVisible();
  await expect(leaves.locator('img')).toHaveCount(0);
  const childFindings = children.getByRole('region', { name: 'Child reviewer-reported findings' });
  await expect(childFindings).toContainText('Native child note');
  await expect(childFindings).toContainText('independent evidence unverified');
  await expect(childFindings).toContainText('<img src=x onerror=alert(2)>');
  await expect(childFindings.locator('img')).toHaveCount(0);
  await expect(children).not.toContainText('Foreign private finding');
  await expect(children).not.toContainText('Unlinked private finding');
  await expect(children).toContainText('2 malformed or unlinked child reviewer finding(s) omitted');
  await expect(children.getByRole('region', { name: 'Earlier child reviewer findings' })).toContainText('Earlier child claim');
  const combined = panel(page).locator('.council-composed-usage');
  await expect(combined).toContainText('Root + child native attempts: 4');
  const breakdown = panel(page).locator('.council-composed-usage-breakdown');
  await expect(breakdown).toContainText('Current root and child reservation attempts: 2');
  await expect(breakdown).toContainText('Retired child attempts (included in total): 2');
  await expect(breakdown).toContainText('not current evidence or approval');
  await expect(combined).toContainText('Provider tokens unknown');
  await expect(combined).toContainText('Cost unknown');
  const grouped = panel(page).getByRole('region', { name: 'Root and child usage by round and source' });
  await expect(grouped.locator('li')).toHaveCount(1);
  await expect(grouped.locator('li')).toContainText('Round 1 · nested child · Native attempts 4');
  await expect(grouped).toContainText('composite parent seats and unadmitted reservations are excluded');
  await expect(combined).toContainText('parent composite seats excluded');
  await expect(children).toContainText('No verified child receipt is available; no parent vote');
  const sources = panel(page).locator('.council-native-mode');
  await expect(sources).toContainText('Native mode: Bots with own Architect');
  await expect(sources).toContainText('0 direct bot, 0 automatic');
  await expect(sources).toContainText('Task-owned child Council reservations: 1');
  await expect(sources).toContainText('reservations are not approvals');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
  await page.evaluate(async snapshot => {
    const { createCouncilInspector } = await import('/src/council-inspector.ts');
    const host = document.createElement('div');
    host.id = 'embedded-recovered-usage';
    document.body.append(host);
    const view = createCouncilInspector(async () => snapshot, 'session-1');
    host.append(view);
    view.open = true;
  }, inspection);
  const embedded = page.locator('#embedded-recovered-usage .council-inspection');
  await expect(embedded.locator('.council-composed-usage-breakdown'))
    .toHaveText(await breakdown.textContent() ?? '');
  await expect(embedded).toContainText('Native pass not verified');
});

test('forced S2 child inspector exposes both native waves without promoting first-wave proof', async ({ page }) => {
  const leafAttempts = Array.from({ length: 16 }, (_, index) => ({
    workerId: index === 15 ? '<img src=x onerror=alert(1)>' : 'leaf-' + index,
    round: index < 8 ? 1 : 2,
    name: 'Independent child leaf ' + index,
    lens: 'Security review', reviewerSource: 'automatic',
    status: index === 15 ? 'running' : 'completed',
    score: index === 15 ? null : 9.8,
    provider: 'codex', model: 'native-reviewer',
    queueWaitMs: 120, observedSpanMs: index === 15 ? null : 450,
  }));
  const inspection = {
    mode: 'm4', strategy: 'escalated', forceEscalation: true,
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 12,
    status: { state: 'blocked', round: 2, lowest: null, target: 9, stale: false },
    verifiedPass: false, verifiedCompletion: null, criteria: [], attempts: [],
    reservedChildren: [{
      botId: 'security-child', childSessionId: 'isolated-child', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 8, status: 'child_escalation_reviewing',
      leafAttempts,
      // This is a genuine first-wave receipt, not a second-wave terminal receipt.
      verifiedChildReceipt: {
        rootCycleId: 'session-1:1000', childSessionId: 'isolated-child', botId: 'security-child',
        objectiveSha256: 'frozen-objective', policySha256: 'frozen-policy',
        childConfigSha256: 'frozen-child-policy', lowestScore: 9.8,
        leafWorkerIds: leafAttempts.slice(0, 8).map(attempt => attempt.workerId),
      },
    }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const child = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await child.locator('summary').focus();
  await page.keyboard.press('Enter');
  const leaves = child.getByRole('region', { name: 'Child native reviewer attempts' });
  await expect(leaves.locator('li')).toHaveCount(16);
  await expect(leaves).toContainText('Round 1');
  await expect(leaves).toContainText('Round 2');
  await expect(leaves).toContainText('No native score');
  await expect(leaves.getByText('<img src=x onerror=alert(1)>', { exact: false })).toBeVisible();
  await expect(leaves.locator('img')).toHaveCount(0);
  await expect(child.getByRole('status')).toContainText('round 2 admitted 8 of 8 reviewers');
  await expect(child).toContainText('First-wave receipts do not verify second-wave completion');
  await expect(child).toContainText('First-wave native child evidence recorded (second-wave approval pending)');
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('child S2 inspector distinguishes a native second-wave receipt from terminal root approval', async ({ page }) => {
  const attempts = ['first-a', 'first-b', 'fresh-a', 'fresh-b'].map((workerId, index) => ({
    workerId, round: index < 2 ? 1 : 2, name: workerId,
    lens: 'Authorization', reviewerSource: 'automatic',
    status: 'completed', score: 9.6, provider: 'codex', model: 'native-reviewer',
    queueWaitMs: 25, observedSpanMs: 160,
  }));
  const receipt = {
    rootCycleId: 'session-1:1000', childSessionId: 'child-only-task', botId: 'security-child',
    objectiveSha256: 'pinned-objective', policySha256: 'pinned-policy',
    childConfigSha256: 'pinned-criteria', lowestScore: 9.6,
    leafWorkerIds: ['first-a', 'first-b'],
  };
  const inspection = {
    mode: 'm5', strategy: 'escalated', forceEscalation: true,
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 16,
    status: { state: 'blocked', round: 2, lowest: null, target: 9.0, stale: false },
    verifiedPass: false, verifiedCompletion: null, criteria: [], attempts: [],
    reservedChildren: [{
      botId: 'security-child', childSessionId: 'child-only-task',
      rootCycleId: 'session-1:1000', requiredLeafReviewers: 2,
      status: 'child_escalation_evidence_ready_root_pending',
      leafAttempts: attempts,
      verifiedChildReceipt: receipt,
      verifiedEscalationReceipt: {
        ...receipt, leafWorkerIds: ['fresh-a', 'fresh-b'],
      },
    }],
  };
  await page.setViewportSize({ width: 360, height: 640 });
  // Keep both fresh document loads without intercepting Vite's preview module.
  await page.addInitScript(snapshot => {
    const result = structuredClone(snapshot);
    if (new URLSearchParams(location.search).has('child-s2-foreign-reviewer')) {
      result.reservedChildren[0].verifiedEscalationReceipt.leafWorkerIds[0] = 'first-a';
    }
    (window as any).__previewCouncilInspect = () => result;
  }, inspection);
  const openReceipt = async (url: string) => {
    await page.goto(url);
    await expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeVisible({ timeout: 30_000 });
  };
  await openReceipt('/?council');
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const child = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await child.locator('summary').focus();
  await page.keyboard.press('Enter');
  await expect(child).toContainText('Native second-wave child evidence recorded (root approval pending)');
  await expect(child).toContainText('2 independent fresh reviewer identifiers');
  await expect(child).toContainText('Fresh child evidence is recorded separately; root approval remains pending');
  await expect(child.getByRole('list', { name: 'Fresh child reviewer evidence identifiers' }).locator('li')).toHaveCount(2);
  await expect(panel(page)).toContainText('Native pass not verified');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);

  await openReceipt('/?council&child-s2-foreign-reviewer');
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const altered = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await altered.locator('summary').click();
  await expect(altered.getByRole('alert')).toContainText('Second-wave child receipt correlation or reviewer identity mismatch');
  await expect(panel(page)).toContainText('Native pass not verified');
});


for (const strategy of ['parallel', 'escalated'] as const) {
  test(`Council inspector denies root pass with an incomplete child receipt (${strategy})`, async ({ page }) => {
    const receipt = {
      rootCycleId: 'session-1:1000', childSessionId: 'child-task', botId: 'security-child',
      objectiveSha256: 'frozen-objective', policySha256: 'frozen-policy',
      childConfigSha256: 'frozen-child', lowestScore: 9.6, leafWorkerIds: ['leaf-a', 'leaf-b'],
    };
    const child = {
      botId: 'security-child', childSessionId: 'child-task', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'reviewing', automaticEscalationTriggers: [],
      leafAttempts: [],
    };
    const snapshot = {
      sessionId: 'session-1', mode: 'm5', strategy, forceEscalation: false,
      cycleStartedAt: 1000, teamRevision: 22,
      status: { state: 'passed', round: 1, lowest: 9.6, target: 9, stale: false },
      verifiedPass: true,
      verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000',
        teamRevision: 22, round: 1, lowest: 9.6 },
      criteria: [], attempts: [], reservedChildren: [child],
    };
    await open(page, '/?council', {}, 0, '', {}, undefined, snapshot);
    await button(page).click();
    const inspector = panel(page).locator('.council-inspection');
    await inspector.getByText('Review evidence and usage').click();
    await expect(inspector).toContainText('Required child phase receipts are pending');
    await expect(inspector).not.toContainText('Verified native pass');
    await expect(inspector.locator('.council-verified-completion')).toHaveCount(0);
    // A leaf receipt alone cannot stand in for an authenticated parent seat.
    // Both are required for display consistency, not native approval.
    await open(page, '/?council', {}, 0, '', {}, undefined, {
      ...snapshot, reservedChildren: [{ ...child, status: 'child_evidence_ready_root_pending',
        verifiedChildReceipt: receipt,
        authenticatedParentSeat: {
          rootSessionId: 'session-1', rootCycleId: receipt.rootCycleId,
          botId: receipt.botId, childSessionId: receipt.childSessionId,
          parentWorkerId: 'composite-security', objectiveSha256: receipt.objectiveSha256,
          policySha256: receipt.policySha256, childReceiptSha256: 'a'.repeat(64), lowestScore: receipt.lowestScore,
        } }],
    });
    await button(page).click();
    await inspector.getByText('Review evidence and usage').click();
    await expect(inspector).toContainText('Verified native pass');
    await expect(inspector).not.toContainText('Required child phase receipts are pending');
    await expect(inspector.locator('.council-verified-completion')).toHaveCount(1);
  });
}

test('verified M4 S2 inspector distinguishes authenticated root completion from pending child evidence', async ({ page }) => {
  const nativeReceipt = {
    rootCycleId: 'session-1:1000', childSessionId: 'child-task', botId: 'security-child',
    objectiveSha256: 'frozen-objective', policySha256: 'frozen-policy',
    childConfigSha256: 'frozen-child', lowestScore: 9.6, leafWorkerIds: ['fresh-a', 'fresh-b'],
  };
  const inspection = {
    sessionId: 'session-1', mode: 'm4', strategy: 'escalated', forceEscalation: false,
    cycleStartedAt: 1000, teamRevision: 22,
    status: { state: 'passed', round: 1, lowest: 9.6, target: 9.0, stale: false },
    verifiedPass: true,
    verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 22, round: 1, lowest: 9.6 },
    criteria: [], attempts: [],
    reservedChildren: [{
      botId: 'security-child', childSessionId: 'child-task', rootCycleId: 'session-1:1000',
      requiredLeafReviewers: 2, status: 'child_escalation_evidence_ready_root_pending',
      automaticEscalationTriggers: ['below_target'],
      verifiedEscalationReceipt: nativeReceipt,
      authenticatedParentSeat: {
        rootSessionId: 'session-1', rootCycleId: nativeReceipt.rootCycleId,
        botId: nativeReceipt.botId, childSessionId: nativeReceipt.childSessionId,
        parentWorkerId: 'composite-security', objectiveSha256: nativeReceipt.objectiveSha256,
        policySha256: nativeReceipt.policySha256, childReceiptSha256: 'a'.repeat(64), lowestScore: nativeReceipt.lowestScore,
      },
      leafAttempts: [
        { workerId: 'first-a', round: 1 },
        { workerId: 'first-b', round: 1 },
        { workerId: 'fresh-a', round: 2 },
        { workerId: 'fresh-b', round: 2 },
      ],
    }],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  let child = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await child.locator('summary').click();
  await expect(child).toContainText('root native pass verified');
  await expect(panel(page)).toContainText('Verified native pass');

  // A stale cycle cannot turn an independently correlated child receipt into
  // a successful root verdict.
  inspection.verifiedCompletion.cycleId = 'another-task:1000';
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  child = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await child.locator('summary').click();
  await expect(child).toContainText('root approval pending');
  await expect(panel(page)).toContainText('Native pass not verified');
  await expect(child).not.toContainText('root native pass verified');
});

// Each independent inspector scenario gets its own browser fixture. This avoids
// accumulating multiple full app navigations inside a single 60s test deadline.
function m4S3ChildChallengeFixture() {
  const receipt = {
    rootCycleId: 'session-1:1000', childSessionId: 'task-owned-child', botId: 'child-reviewer',
    objectiveSha256: 'frozen-objective', policySha256: 'frozen-policy',
    childConfigSha256: 'frozen-child-policy', lowestScore: 9.7,
    leafWorkerIds: ['first-a', 'first-b'],
  };
  const inspection = {
    sessionId: 'session-1', mode: 'm4', strategy: 'two_phase', cycleStartedAt: 1000, teamRevision: 20,
    status: { state: 'blocked', round: 2, lowest: null, target: 9.0, stale: false },
    verifiedPass: false, verifiedCompletion: null, criteria: [], attempts: [],
    reservedChildren: [{
      botId: 'child-reviewer', childSessionId: 'task-owned-child',
      rootCycleId: 'session-1:1000', requiredLeafReviewers: 2,
      status: 'child_challenge_evidence_ready_root_pending',
      leafAttempts: ['first-a', 'first-b', 'challenger-a', 'challenger-b'].map((workerId, i) => ({
        workerId, round: i < 2 ? 1 : 2, name: workerId,
        lens: 'Security', reviewerSource: 'automatic',
        status: 'completed', score: 9.7, provider: 'codex', model: 'native',
        queueWaitMs: 12, observedSpanMs: 120,
      })),
      verifiedChildReceipt: receipt,
      authenticatedParentSeat: {
        rootSessionId: 'session-1', rootCycleId: receipt.rootCycleId,
        botId: receipt.botId, childSessionId: receipt.childSessionId,
        parentWorkerId: 'composite-child', objectiveSha256: receipt.objectiveSha256,
        policySha256: receipt.policySha256, childReceiptSha256: 'b'.repeat(64), lowestScore: receipt.lowestScore,
      },
      verifiedChallengeReceipt: {
        rootCycleId: 'session-1:1000', childSessionId: 'task-owned-child',
        botId: 'child-reviewer', phaseOneReceiptSha256: 'a'.repeat(64),
        phaseTwo: { ...receipt, leafWorkerIds: ['challenger-a', 'challenger-b'] },
      },
    }],
  };
  const approvedInspection = {
    ...inspection,
    sessionId: 'session-1',
    status: { state: 'passed', round: 2, lowest: 9.7, target: 9.0, stale: false },
    verifiedPass: true,
    verifiedCompletion: {
      sessionId: 'session-1', cycleId: 'session-1:1000',
      teamRevision: 20, round: 2, lowest: 9.7,
    },
  };
  return { receipt, inspection, approvedInspection };
}

test('native M4 S3 child challenge inspector correlates distinct phases without approving the root', async ({ page }) => {
  const { inspection } = m4S3ChildChallengeFixture();
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const children = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await children.locator('summary').focus();
  await page.keyboard.press('Enter');
  await expect(children).toContainText('Native S3 challenge child receipt recorded (root approval pending)');
  await expect(children).toContainText('2 fresh independent reviewer identifiers');
  await expect(children.getByRole('list', { name: 'S3 child challenge reviewer evidence identifiers' }).locator('li')).toHaveCount(2);
  await expect(panel(page)).toContainText('Native pass not verified');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('native M4 S3 child challenge inspector shows correlated root completion', async ({ page }) => {
  const { approvedInspection } = m4S3ChildChallengeFixture();
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, approvedInspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const passedChild = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await passedChild.locator('summary').click();
  await expect(panel(page)).toContainText('Verified native pass');
  await expect(passedChild).toContainText('Independent S3 challenge receipt and root native pass are verified');
  await expect(passedChild).toContainText('Native S3 challenge child receipt recorded (root native pass verified)');
});

test('native M4 S3 child challenge inspector rejects conflicts and refreshes embedded evidence', async ({ page }) => {
  const { receipt, approvedInspection } = m4S3ChildChallengeFixture();
  await page.setViewportSize({ width: 360, height: 640 });
  // Even a matching root completion cannot be presented as verified when
  // an included child receipt contradicts the native task or reviewer identity.
  const conflictingInspection = structuredClone(approvedInspection);
  conflictingInspection.reservedChildren[0].verifiedChallengeReceipt.phaseTwo.leafWorkerIds[0] = 'first-a';
  await open(page, '/?council', {}, 0, '', {}, undefined, conflictingInspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page)).toContainText('Conflicting child receipts in this inspection');
  await expect(panel(page)).not.toContainText('Verified native pass');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
  await page.evaluate(async snapshot => {
    const { createCouncilInspector } = await import('/src/council-inspector.ts');
    (window as any).__conflictingCouncilSnapshot = snapshot;
    const host = document.createElement('div');
    host.id = 'embedded-conflicting-council';
    const detail = createCouncilInspector(async () => (window as any).__conflictingCouncilSnapshot, 'session-1');
    host.append(detail);
    document.body.append(host);
    detail.open = true;
  }, conflictingInspection);
  const embeddedConflict = page.locator('#embedded-conflicting-council .council-inspection');
  await expect(embeddedConflict).toContainText('Conflicting child receipts in this inspection');
  await expect(embeddedConflict).not.toContainText('Verified native pass');
  await page.evaluate(snapshot => { (window as any).__conflictingCouncilSnapshot = snapshot; }, approvedInspection);
  await embeddedConflict.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(embeddedConflict).toContainText('Verified native pass');
  await expect(embeddedConflict).not.toContainText('Conflicting child receipts in this inspection');
  const pendingSibling = {
    ...approvedInspection,
    reservedChildren: [...approvedInspection.reservedChildren, {
      ...approvedInspection.reservedChildren[0], botId: 'pending-child',
      childSessionId: 'pending-child-task', status: 'child_challenge_reviewing',
      verifiedChildReceipt: { ...receipt, botId: 'pending-child',
        childSessionId: 'pending-child-task', leafWorkerIds: ['pending-a', 'pending-b'] },
      authenticatedParentSeat: null, verifiedChallengeReceipt: null, leafAttempts: [],
    }],
  };
  await page.evaluate(snapshot => { (window as any).__conflictingCouncilSnapshot = snapshot; }, pendingSibling);
  await embeddedConflict.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(embeddedConflict).toContainText('Required child phase receipts are pending');
  await expect(embeddedConflict).not.toContainText('Conflicting child receipts in this inspection');
  await expect(embeddedConflict).not.toContainText('Verified native pass');
});

test('native M4 S3 child challenge inspector denies root pass when a sibling receipt is pending', async ({ page }) => {
  const { receipt, approvedInspection } = m4S3ChildChallengeFixture();
  await page.setViewportSize({ width: 360, height: 640 });
  const pendingSibling = {
    ...approvedInspection,
    reservedChildren: [...approvedInspection.reservedChildren, {
      ...approvedInspection.reservedChildren[0], botId: 'pending-child',
      childSessionId: 'pending-child-task', status: 'child_challenge_reviewing',
      verifiedChildReceipt: { ...receipt, botId: 'pending-child',
        childSessionId: 'pending-child-task', leafWorkerIds: ['pending-a', 'pending-b'] },
      authenticatedParentSeat: null, verifiedChallengeReceipt: null, leafAttempts: [],
    }],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, pendingSibling);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page)).toContainText('Required child phase receipts are pending');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('native M4 S3 child challenge inspector denies stale root completion', async ({ page }) => {
  const { approvedInspection } = m4S3ChildChallengeFixture();
  await page.setViewportSize({ width: 360, height: 640 });
  const staleInspection = {
    ...approvedInspection,
    verifiedCompletion: { ...approvedInspection.verifiedCompletion, teamRevision: 19 },
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, staleInspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const staleChild = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await staleChild.locator('summary').click();
  await expect(panel(page)).toContainText('Native pass not verified');
  await expect(staleChild).toContainText('The challenge receipt is authenticated; root approval remains pending');
  await expect(staleChild).not.toContainText('root native pass verified');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('native M4 S3 child challenge inspector rejects reused first-phase reviewer identities', async ({ page }) => {
  const { inspection } = m4S3ChildChallengeFixture();
  await page.setViewportSize({ width: 360, height: 640 });
  inspection.reservedChildren[0].verifiedChallengeReceipt.phaseTwo.leafWorkerIds[0] = 'first-a';
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const tampered = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await tampered.locator('summary').click();
  await expect(tampered.getByRole('alert')).toContainText('S3 challenge receipt correlation or reviewer identity mismatch');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

test('native M4 S3 child challenge inspector safely rejects malformed reviewer identities', async ({ page }) => {
  const { inspection } = m4S3ChildChallengeFixture();
  await page.setViewportSize({ width: 360, height: 640 });
  // Untrusted inspection payloads must not crash the panel or become evidence.
  const malformedInspection = structuredClone(inspection) as any;
  malformedInspection.reservedChildren[0].verifiedChallengeReceipt.phaseTwo.leafWorkerIds = 'not-an-array';
  await open(page, '/?council', {}, 0, '', {}, undefined, malformedInspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const malformed = panel(page).getByRole('region', { name: 'Task-owned child Councils' });
  await malformed.locator('summary').click();
  await expect(malformed.getByRole('alert')).toContainText('S3 challenge receipt correlation or reviewer identity mismatch');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});


test('overlapping native evidence refreshes preserve only the owning inspector disclosure', async ({ page }) => {
  const attempt = {
    workerId: 'security-worker', name: 'Security reviewer', lens: 'Security', round: 1,
    reviewerSource: 'direct_bot', status: 'completed', score: 7.5, abandoned: false,
    provider: 'codex', model: 'native', attempt: 1, createdAt: 1000,
    startedAt: 1001, lastUpdatedAt: 1010, usageProvenance: 'unknown',
  };
  const finding = {
    schemaVersion: 1, id: 'report:1', cycleId: 'session-1:1000', round: 1,
    workerId: 'security-worker', reportMessageId: 22, lens: 'Security',
    severity: 'high', category: 'authorization', title: 'Initial guard',
    explanation: 'Reviewer-reported claim only', artifactRevision: 'revision-7',
    verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false,
  };
  const snapshot = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'fixing', round: 1, lowest: 7.5, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [attempt], reportedFindings: [finding],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, snapshot);
  await page.evaluate(async initial => {
    const { createCouncilInspector } = await import('/src/council-inspector.ts');
    const w = window as any;
    w.__overlappingInspectorReads = [];
    w.__deferInspectorReads = false;
    const host = document.createElement('div');
    host.id = 'overlapping-inspectors';
    for (const id of ['first', 'second']) {
      const detail = createCouncilInspector(() => id === 'first' && w.__deferInspectorReads
        ? new Promise(resolve => w.__overlappingInspectorReads.push(resolve))
        : Promise.resolve(initial as any), 'session-1');
      detail.dataset.testInspector = id;
      host.append(detail);
      detail.open = true;
    }
    document.body.append(host);
  }, snapshot);
  const first = page.locator('[data-test-inspector="first"]');
  const second = page.locator('[data-test-inspector="second"]');
  const reviewer = first.locator('.council-reviewer-findings[data-council-reviewer-key]');
  const summary = reviewer.locator(':scope > summary');
  await expect(reviewer).toContainText('Initial guard');
  await expect(second).toContainText('Initial guard');
  await reviewer.evaluate(node => { (node as HTMLDetailsElement).open = true; });
  await summary.focus();
  // An unrelated inspector refresh must not take focus from this one.
  await second.evaluate(node => node.dispatchEvent(new Event('council-evidence-invalidated')));
  await expect(summary).toBeFocused();
  await page.evaluate(() => { (window as any).__deferInspectorReads = true; });
  const invalidateTwice = () => first.evaluate(async node => {
    node.dispatchEvent(new Event('council-evidence-invalidated'));
    // Witness the first queued read entering the host before superseding it.
    // Both reads must really be in flight for this stale-response regression.
    await Promise.resolve();
    node.dispatchEvent(new Event('council-evidence-invalidated'));
  });
  const pendingCount = () => page.evaluate(() => (window as any).__overlappingInspectorReads.length);
  await invalidateTwice();
  await expect.poll(pendingCount).toBe(2);
  const newest = { ...snapshot, reportedFindings: [{ ...finding, title: 'Newest guard' }] };
  await page.evaluate(value => { (window as any).__overlappingInspectorReads[1](value); }, newest);
  await expect(reviewer).toContainText('Newest guard');
  await expect(reviewer).toHaveAttribute('open', '');
  await expect(summary).toBeFocused();
  // A delayed response, including a valid but obsolete scope, cannot replace it.
  await page.evaluate(value => {
    const w = window as any;
    w.__overlappingInspectorReads[0](value);
    w.__overlappingInspectorReads = [];
  }, snapshot);
  await expect(reviewer).toContainText('Newest guard');
  await invalidateTwice();
  await expect.poll(pendingCount).toBe(2);
  await page.evaluate(value => { (window as any).__overlappingInspectorReads[1](value); },
    { ...newest, teamRevision: 8 });
  await expect(reviewer).not.toHaveAttribute('open', '');
  await expect(first.getByRole('button', { name: 'Refresh native evidence' })).toBeFocused();
  await page.evaluate(value => { (window as any).__overlappingInspectorReads[0](value); }, snapshot);
  await expect(reviewer).toContainText('Newest guard');
});

test('Council inspector keeps focused reviewer findings only for the same native attempt and revision', async ({ page }) => {
  const attempt = {
    workerId: 'security-worker', name: 'Security reviewer', lens: 'Security', round: 1,
    reviewerSource: 'direct_bot', status: 'completed', score: 7.5, abandoned: false,
    provider: 'codex', model: 'native', attempt: 1, createdAt: 1000,
    startedAt: 1001, lastUpdatedAt: 1010, tokenCount: null,
    costAmount: null, costCurrency: null, usageProvenance: 'unknown',
  };
  const finding = {
    schemaVersion: 1, id: 'report:1', cycleId: 'session-1:1000', round: 1,
    workerId: 'security-worker', reportMessageId: 22, lens: 'Security',
    severity: 'high', category: 'authorization', title: 'Missing guard',
    explanation: 'Reviewer-reported claim only', artifactRevision: 'revision-7',
    verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false,
  };
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 7,
    status: { state: 'fixing', round: 1, lowest: 7.5, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [attempt], reportedFindings: [finding],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  const inspector = panel(page).locator('.council-inspection');
  await inspector.locator('summary').first().click();
  const reviewer = inspector.locator('.council-reviewer-findings[data-council-reviewer-key]');
  const reviewerSummary = reviewer.locator(':scope > summary');
  await reviewerSummary.focus();
  await page.keyboard.press('Enter');
  await expect(reviewer).toHaveAttribute('open', '');
  await reviewerSummary.focus();
  await inspector.evaluate(node => node.dispatchEvent(new Event('council-evidence-invalidated')));
  await expect(reviewerSummary).toBeFocused();
  await expect(reviewer).toHaveAttribute('open', '');
  await expect(reviewer).toContainText('Missing guard');

  // A replacement native reviewer attempt cannot inherit the old disclosure.
  await page.evaluate(snapshot => { (window as any).__councilInspectorOverride = snapshot; }, {
    ...inspection, attempts: [{ ...attempt, attempt: 2 }],
  });
  await inspector.getByRole('button', { name: 'Refresh native evidence' }).click();
  await expect(inspector.locator('.council-reviewer-findings')).not.toHaveAttribute('open', '');

  // Even with a matching reviewer identity, a new artifact revision resets focus and disclosure.
  await page.evaluate(snapshot => { (window as any).__councilInspectorOverride = snapshot; }, {
    ...inspection, teamRevision: 8,
  });
  await inspector.getByRole('button', { name: 'Refresh native evidence' }).click();
  await reviewerSummary.focus();
  await page.keyboard.press('Enter');
  await reviewerSummary.focus();
  await page.evaluate(snapshot => { (window as any).__councilInspectorOverride = snapshot; }, {
    ...inspection, teamRevision: 9,
  });
  await inspector.evaluate(node => node.dispatchEvent(new Event('council-evidence-invalidated')));
  const refresh = inspector.getByRole('button', { name: 'Refresh native evidence' });
  await expect(refresh).toBeFocused();
  await expect(reviewer).not.toHaveAttribute('open', '');
  await expect(inspector).toContainText('Native pass not verified');
});

test('native Council findings remain attributed unverified and safe to render', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 9,
    status: { state: 'fixing', round: 1, lowest: 6, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [],
    findingTriage: { reported: 1, highPriorityClaims: 1, unverifiedClaims: 1 },
    reportedFindings: [
      { schemaVersion: 1, id: 'cycle:worker:22:0', cycleId: 'session-1:1000', round: 1,
        workerId: 'worker-1', reportMessageId: 22, lens: 'Security', severity: 'high',
        category: 'authorization', title: '<img src=x onerror=alert(1)>',
        explanation: 'The route is missing a guard', artifactRevision: null,
        verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false },
    ],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const findings = panel(page).getByRole('region', { name: 'Reviewer-reported findings' });
  await expect(findings.getByText('<img src=x onerror=alert(1)>', { exact: false })).toBeVisible();
  await expect(findings.getByText('independent evidence unverified', { exact: false })).toBeVisible();
  await expect(findings.getByText('Finding ID cycle:worker:22:0', { exact: false })).toBeVisible();
  await expect(findings.getByText('Artifact revision unavailable', { exact: false })).toBeVisible();
  await expect(findings.getByText('Location unverified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-finding-triage')).toContainText('Critical/high reported: 1');
  await expect(panel(page).locator('.council-finding-triage')).toContainText('Independently unverified: 1');
  await expect(findings.locator('img')).toHaveCount(0);
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
});
test('a newer reviewer turn retains unverified history without approving a fix', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 11,
    status: { state: 'fixing', round: 2, lowest: 6, target: 9, stale: true },
    verifiedPass: false, criteria: [], attempts: [], reportedFindings: [],
    findingTriage: { reported: 0, highPriorityClaims: 0, unverifiedClaims: 0 },
    historicalReportedFindings: [
      { schemaVersion: 1, id: 'old:cycle:worker:22:0', cycleId: 'session-1:800', round: 1,
        workerId: 'former-reviewer', reportMessageId: 22, lens: 'Security',
        severity: 'high', category: 'authorization',
        title: '<img src=x onerror=alert(1)>', explanation: 'Earlier report identified a missing guard',
        artifactRevision: 'frozen-revision', verifiedEvidenceRefs: [],
        evidenceVerified: false, locationVerified: false },
    ],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const inspector = panel(page).locator('.council-inspection');
  const history = inspector.getByRole('region', { name: 'Earlier reviewer-reported findings' });
  await expect(history.getByText('<img src=x onerror=alert(1)>', { exact: false })).toBeVisible();
  await expect(history).toContainText('No automatic resolution or native approval is inferred');
  await expect(history).toContainText('Finding ID old:cycle:worker:22:0');
  await expect(history.locator('img')).toHaveCount(0);
  await expect(inspector.getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(inspector.getByText('Verified native pass', { exact: false })).toHaveCount(0);
  await expect(inspector.locator('.council-finding-triage')).toContainText('Native current-cycle reviewer claims: 0');
});
test('native inspector attributes reported findings to the exact reviewer and round without promoting their claims', async ({ page }) => {
  const attempt = (workerId: string, name: string, round: number) => ({
    workerId, name, round, lens: 'Security', reviewerSource: 'direct_bot',
    status: 'completed', score: 8, abandoned: false, provider: 'codex', model: 'test-model',
    attempt: 1, createdAt: 1000, startedAt: 1001, lastUpdatedAt: 1002,
    tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown',
  });
  const finding = (workerId: string, round: number, title: string) => ({
    schemaVersion: 1, id: workerId + ':' + round, cycleId: 'session-1:1000', round,
    workerId, reportMessageId: 22, lens: 'Security', severity: 'high',
    category: 'security', title, explanation: 'Reviewer-reported claim only',
    artifactRevision: null, verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false,
  });
  const inspection = {
    sessionId: 'session-1', mode: 'm2', cycleStartedAt: 1000, teamRevision: 9,
    status: { state: 'fixing', round: 2, lowest: 8, target: 9, stale: false },
    verifiedPass: false, criteria: [],
    attempts: [attempt('alice', 'Alice', 1), attempt('bob', 'Bob', 1), attempt('alice', 'Alice', 2)],
    reportedFindings: [
      finding('alice', 1, '<img src=x onerror=alert(1)>'),
      finding('bob', 1, 'Bob claim'),
      finding('alice', 2, 'Later round claim'),
      finding('missing-worker', 1, 'Older orphan claim'),
    ],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const inspector = panel(page).locator('.council-inspection');
  const firstRound = inspector.getByRole('region', { name: 'Review round 1' });
  const seats = firstRound.locator(':scope > ul > li');
  await expect(seats).toHaveCount(2);
  await expect(inspector).not.toContainText('malformed native reviewer attempt(s) omitted');
  await seats.nth(0).locator('details > summary').click();
  await expect(seats.nth(0).getByText('<img src=x onerror=alert(1)>', { exact: false })).toBeVisible();
  await expect(seats.nth(0).getByText('Bob claim')).toHaveCount(0);
  await seats.nth(1).locator('details > summary').click();
  await expect(seats.nth(1).getByText('Bob claim')).toBeVisible();
  await expect(seats.nth(1).getByText('Later round claim')).toHaveCount(0);
  const secondRound = inspector.getByRole('region', { name: 'Review round 2' });
  await expect(secondRound.locator(':scope > ul > li')).toHaveCount(1);
  await secondRound.locator('.council-reviewer-findings > summary').click();
  await expect(secondRound.getByText('Later round claim')).toBeVisible();
  const unlinked = inspector.getByRole('region', { name: 'Reviewer-reported findings' });
  await expect(unlinked.getByText('Older orphan claim')).toBeVisible();
  await expect(unlinked.getByText('Bob claim')).toHaveCount(0);
  await expect(inspector.locator('img')).toHaveCount(0);
  await expect(inspector.getByText('Native pass not verified', { exact: false })).toBeVisible();
});

test('Council inspector discloses only a correlated native terminal completion', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 17,
    status: { state: 'passed', round: 1, lowest: 9.4, target: 9, stale: false },
    verifiedPass: true,
    verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 17, round: 1, lowest: 9.4 },
    criteria: [], attempts: [],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page).getByText('Verified native pass', { exact: false })).toBeVisible();
  await expect(panel(page).getByText('Completed native review cycle')).toBeVisible();
  await expect(panel(page).getByText('session-1:1000', { exact: false })).toBeVisible();
});

for (const [tamper, receipt] of [
  ['foreign cycle', { cycleId: '<foreign-cycle>' }],
  ['foreign session', { sessionId: 'other-task' }],
  ['foreign self-consistent task proof', { sessionId: 'other-task', cycleId: 'other-task:1000' }],
  ['foreign revision', { teamRevision: 18 }],
  ['foreign round', { round: 2 }],
  ['different minimum score', { lowest: 9.5 }],
  ['below-target proof', { lowest: 8.0 }],
] as const) {
  test(`Council inspector rejects a claimed native pass with ${tamper}`, async ({ page }) => {
    const inspection = {
      sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 17,
      status: { state: 'passed', round: 1, lowest: 9.4, target: 9, stale: false },
      verifiedPass: true,
      verifiedCompletion: {
        sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 17, round: 1, lowest: 9.4,
        ...receipt,
      },
      criteria: [], attempts: [],
    };
    await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
    await button(page).click();
    await panel(page).getByText('Review evidence and usage').click();
    await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
    await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
    await expect(panel(page).locator('img')).toHaveCount(0);
  });
}
test('Council inspector rejects self-consistent malformed native root scores and targets', async ({ page }) => {
  await open(page, '/?council');
  const results = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const base = {
      sessionId: 'session-1', mode: 'm1', cycleStartedAt: 1000, teamRevision: 17,
      status: { state: 'passed', round: 1, lowest: 9.4, target: 9, stale: false },
      verifiedPass: true,
      verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 17, round: 1, lowest: 9.4 },
      criteria: [], attempts: [],
    };
    const cases: { name: string; root?: Record<string, unknown>; status: Record<string, unknown>; proof: Record<string, unknown>; pass: boolean }[] = [
      { name: 'valid', status: {}, proof: {}, pass: true },
      { name: 'valid upper boundary', status: { lowest: 10, target: 10 }, proof: { lowest: 10 }, pass: true },
      { name: 'valid lower boundary', status: { lowest: 1, target: 1 }, proof: { lowest: 1 }, pass: true },
      { name: 'matching out-of-range score', status: { lowest: 10.1 }, proof: { lowest: 10.1 }, pass: false },
      { name: 'negative score and target', status: { lowest: -1, target: -2 }, proof: { lowest: -1 }, pass: false },
      { name: 'zero target', status: { target: 0 }, proof: {}, pass: false },
      { name: 'nonfinite target', status: { target: -Infinity }, proof: {}, pass: false },
      { name: 'string target', status: { target: '9' }, proof: {}, pass: false },
      { name: 'stale', status: { stale: true }, proof: {}, pass: false },
      { name: 'missing stale flag', status: { stale: undefined }, proof: {}, pass: false },
      { name: 'foreign round', status: {}, proof: { round: 2 }, pass: false },
      { name: 'below target matching score', status: { lowest: 8 }, proof: { lowest: 8 }, pass: false },
      { name: 'valid zero revision', root: { teamRevision: 0 }, status: {}, proof: { teamRevision: 0 }, pass: true },
      ...[undefined, -1, 1.5, '17', Number.MAX_SAFE_INTEGER + 1, Infinity].map(value => ({
        name: `matching invalid revision ${String(value)}`, root: { teamRevision: value }, status: {},
        proof: { teamRevision: value }, pass: false,
      })),
      ...[undefined, 0, -1, 1.5, '1', Number.MAX_SAFE_INTEGER + 1].map(value => ({
        name: `matching invalid round ${String(value)}`, root: {}, status: { round: value },
        proof: { round: value }, pass: false,
      })),
      ...[undefined, 0, -1, 1.5, '1000', Number.MAX_SAFE_INTEGER + 1].map(value => ({
        name: `matching invalid cycle ${String(value)}`, root: { cycleStartedAt: value }, status: {},
        proof: { cycleId: `session-1:${value}` }, pass: false,
      })),
    ];
    return cases.map(({ name, root = {}, status, proof, pass }) => {
      const html = councilInspectionHtml({
        ...base, ...root, status: { ...base.status, ...status },
        verifiedCompletion: { ...base.verifiedCompletion, ...proof },
      } as any);
      const host = document.createElement('div');
      host.innerHTML = html;
      return { name, expected: pass, verified: host.textContent?.includes('Verified native pass') ?? false,
        completion: host.querySelectorAll('.council-verified-completion').length };
    });
  });
  for (const { name, expected, verified, completion } of results) {
    expect(verified, name).toBe(expected);
    expect(completion, name).toBe(expected ? 1 : 0);
  }
});

test('hierarchical Council inspector requires child reservations in every strategy', async ({ page }) => {
  await open(page, '/?council');
  const results = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const base = {
      sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 17,
      status: { state: 'passed', round: 2, lowest: 9.4, target: 9, stale: false },
      verifiedPass: true,
      verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 17, round: 2, lowest: 9.4 },
      criteria: [], attempts: [],
    };
    return ['m1', 'm2', 'm3', 'm4', 'm5', 'm6', 'm7'].flatMap(mode =>
      ['parallel', 'escalated', 'two_phase'].flatMap(strategy =>
        [undefined, []].map(reservedChildren => {
          const host = document.createElement('div');
          host.innerHTML = councilInspectionHtml({ ...base, mode, strategy, reservedChildren } as any);
          return {
            name: mode + '/' + strategy + '/' + (reservedChildren ? 'empty' : 'absent'),
            expected: ['m1', 'm2', 'm3'].includes(mode),
            verified: host.textContent?.includes('Verified native pass') ?? false,
            completion: host.querySelectorAll('.council-verified-completion').length,
            pending: host.textContent?.includes('Required child phase receipts are pending') ?? false,
          };
        })));
  });
  expect(results).toHaveLength(42);
  for (const { name, expected, verified, completion, pending } of results) {
    expect(verified, name).toBe(expected);
    expect(completion, name).toBe(expected ? 1 : 0);
    expect(pending, name).toBe(!expected);
  }
});

test('hierarchical Council inspector requires distinct authenticated composite seats in every strategy', async ({ page }) => {
  await open(page, '/?council');
  const results = await page.evaluate(async () => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const rootCycleId = 'session-1:1000';
    const child = (n: string, strategy: string) => {
      const receipt = {
        rootCycleId, botId: 'bot-' + n, childSessionId: 'child-' + n,
        objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64),
        childConfigSha256: 'c'.repeat(64), lowestScore: 9.6,
        leafWorkerIds: [n + '-leaf-1', n + '-leaf-2'],
      };
      return {
        botId: receipt.botId, childSessionId: receipt.childSessionId, rootCycleId,
        requiredLeafReviewers: 2, status: 'parent_composite_ready_root_pending',
        verifiedChildReceipt: receipt,
        verifiedChallengeReceipt: strategy === 'two_phase' ? {
          rootCycleId, botId: receipt.botId, childSessionId: receipt.childSessionId,
          phaseOneReceiptSha256: 'd'.repeat(64),
          phaseTwo: { ...receipt, leafWorkerIds: [n + '-fresh-1', n + '-fresh-2'] },
        } : null,
        authenticatedParentSeat: {
          rootSessionId: 'session-1', rootCycleId, botId: receipt.botId,
          childSessionId: receipt.childSessionId, parentWorkerId: 'parent-' + n,
          objectiveSha256: receipt.objectiveSha256, policySha256: receipt.policySha256,
          childReceiptSha256: 'e'.repeat(64), lowestScore: receipt.lowestScore,
        },
      };
    };
    return ['m4', 'm5', 'm6', 'm7'].flatMap(mode =>
      ['parallel', 'escalated', 'two_phase'].flatMap(strategy => {
        const a = child('a', strategy), b = child('b', strategy);
        const base = {
          mode, strategy, sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 17,
          status: { state: 'passed', round: 2, lowest: 9.6, target: 9, stale: false },
          verifiedPass: true, verifiedCompletion: {
            sessionId: 'session-1', cycleId: rootCycleId, teamRevision: 17, round: 2, lowest: 9.6,
          }, criteria: [], attempts: [],
        };
        const scenarios: { name: string; children: any[]; expected: boolean;
          attempts?: any[]; forceEscalation?: boolean }[] = [
          { name: 'valid', children: [a, b], expected: true },
          { name: 'missing', children: [a, { ...b, authenticatedParentSeat: null }], expected: false },
          { name: 'duplicate', children: [a, { ...b, authenticatedParentSeat: {
            ...b.authenticatedParentSeat, parentWorkerId: a.authenticatedParentSeat.parentWorkerId,
          } }], expected: false },
          { name: 'shared leaf', children: [a, { ...b, verifiedChildReceipt: {
            ...b.verifiedChildReceipt, leafWorkerIds: [a.verifiedChildReceipt.leafWorkerIds[0], 'b-leaf-2'],
          } }], expected: false },
          { name: 'leaf reused as parent', children: [a, { ...b, authenticatedParentSeat: {
            ...b.authenticatedParentSeat, parentWorkerId: a.verifiedChildReceipt.leafWorkerIds[0],
          } }], expected: false },
          { name: 'leaf reused as root reviewer', children: [a, b], expected: false, attempts: [{
            workerId: a.verifiedChildReceipt.leafWorkerIds[0], name: 'Root reviewer', round: 1,
            lens: 'Security', reviewerSource: 'automatic', status: 'completed', score: 9.6,
            provider: 'codex', model: 'test-model', attempt: 1,
          }] },
        ];
        if (strategy === 'two_phase' && b.verifiedChallengeReceipt) {
          scenarios.push({ name: 'challenge reuses sibling leaf', expected: false, children: [a, {
            ...b, verifiedChallengeReceipt: { ...b.verifiedChallengeReceipt, phaseTwo: {
              ...b.verifiedChallengeReceipt.phaseTwo,
              leafWorkerIds: [a.verifiedChildReceipt.leafWorkerIds[0], 'b-fresh-2'],
            } },
          }] });
        }
        if (strategy === 'escalated') {
          const forced = (value: typeof a, prefix: string) => ({
            ...value, verifiedEscalationReceipt: {
              ...value.verifiedChildReceipt, leafWorkerIds: [prefix + '-fresh-1', prefix + '-fresh-2'],
            },
          });
          const first = forced(a, 'a'), second = forced(b, 'b');
          scenarios.push(
            { name: 'valid forced escalation', children: [first, second], expected: true, forceEscalation: true },
            { name: 'escalation reuses sibling leaf', expected: false, forceEscalation: true, children: [first, {
              ...second, verifiedEscalationReceipt: { ...second.verifiedEscalationReceipt,
                leafWorkerIds: [a.verifiedChildReceipt.leafWorkerIds[0], 'b-fresh-2'],
              },
            }] },
          );
        }
        return scenarios.map(({ name, children, expected, attempts = [], forceEscalation = false }) => {
          const html = councilInspectionHtml({ ...base, attempts, forceEscalation, reservedChildren: children } as any);
          return { name: mode + '/' + strategy + '/' + name, expected,
            verified: html.includes('Verified native pass'),
            completion: html.includes('council-verified-completion'),
            conflict: html.includes('Conflicting child receipts in this inspection'),
            expectedConflict: !expected && name !== 'missing' };
        });
      }));
  });
  expect(results).toHaveLength(84);
  for (const result of results) {
    expect(result.verified, result.name).toBe(result.expected);
    expect(result.completion, result.name).toBe(result.expected);
    expect(result.conflict, result.name).toBe(result.expectedConflict);
  }
});

test('Council inspector never promotes a legacy pass without a root task identity', async ({ page }) => {
  const inspection = {
    cycleStartedAt: 1000, teamRevision: 17,
    status: { state: 'passed', round: 1, lowest: 9.4, target: 9, stale: false },
    verifiedPass: true,
    verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000', teamRevision: 17, round: 1, lowest: 9.4 },
    criteria: [], attempts: [],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page).getByRole('alert')).toContainText('Council evidence does not match this task');
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});
test('Council inspector never promotes an unverified terminal hint', async ({ page }) => {
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 17,
    status: { state: 'passed', round: 1, lowest: 9.4, target: 9, stale: false },
    verifiedPass: false,
    verifiedCompletion: { sessionId: 'session-1', cycleId: 'unverified-cycle', teamRevision: 17, round: 1, lowest: 9.4 },
    criteria: [], attempts: [],
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  await expect(panel(page).getByText('Native pass not verified', { exact: false })).toBeVisible();
  await expect(panel(page).locator('.council-verified-completion')).toHaveCount(0);
});

for (const consumer of ['direct', 'embedded'] as const) {
  test(`Council inspector clears a verified result on native child evidence conflict (${consumer})`, async ({ page }) => {
    const snapshot = {
      sessionId: 'session-1', mode: 'm5', strategy: 'escalated', forceEscalation: false,
      cycleStartedAt: 1000, teamRevision: 17,
      status: { state: 'passed', round: 1, lowest: 9.4, target: 9, stale: false },
      verifiedPass: true,
      verifiedCompletion: { sessionId: 'session-1', cycleId: 'session-1:1000',
        teamRevision: 17, round: 1, lowest: 9.4 },
      criteria: [], attempts: [],
      reservedChildren: [{
        botId: 'security-child', childSessionId: 'child-s2', rootCycleId: 'session-1:1000',
        requiredLeafReviewers: 2, status: 'child_escalation_evidence_ready_root_pending',
        automaticEscalationTriggers: ['below_target'],
        verifiedChildReceipt: null,
        verifiedEscalationReceipt: {
          rootCycleId: 'session-1:1000', childSessionId: 'child-s2', botId: 'security-child',
          objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64),
          childConfigSha256: 'c'.repeat(64), lowestScore: 9.6,
          leafWorkerIds: ['fresh-a', 'fresh-b'],
        },
        authenticatedParentSeat: {
          rootSessionId: 'session-1', rootCycleId: 'session-1:1000',
          childSessionId: 'child-s2', botId: 'security-child', parentWorkerId: 'composite-security',
          objectiveSha256: 'a'.repeat(64), policySha256: 'b'.repeat(64),
          childReceiptSha256: 'd'.repeat(64), lowestScore: 9.6,
        },
      }],
    };
    await page.setViewportSize({ width: 360, height: 640 });
    await open(page, '/?council', {}, 0, '', {}, undefined, snapshot);
    const view = consumer === 'direct' ? panel(page).locator('.council-inspection')
      : page.locator('#embedded-s2-conflict .council-inspection');
    if (consumer === 'direct') {
      await button(page).click();
      await view.locator('summary').click();
    } else {
      await page.evaluate(async inspection => {
        const { createCouncilInspector } = await import('/src/council-inspector.ts');
        const host = document.createElement('div');
        host.id = 'embedded-s2-conflict';
        document.body.append(host);
        const detail = createCouncilInspector(async () => {
          const failure = (window as any).__councilInspectionError;
          if (failure) throw failure;
          return inspection as any;
        }, 'session-1');
        host.append(detail);
        detail.open = true;
      }, snapshot);
    }
    await expect(view).toContainText('Verified native pass');
    await expect(view.locator('.council-composite-parent-seat')).toContainText(
      'Authenticated composite parent seat: composite-security');
    const refresh = view.getByRole('button', { name: 'Refresh native evidence' });
    await page.evaluate(() => { (window as any).__councilInspectionError =
      'child_council_stale: unexpected triggered S2 receipt /private/child-scope'; });
    await refresh.click();
    await expect(view.getByRole('alert')).toHaveText(
      'Council child evidence is stale or conflicting. Native approval is blocked; refresh after recovery.');
    await expect(view).not.toContainText('/private/child-scope');
    await expect(view).not.toContainText('Verified native pass');
    await expect(view).not.toContainText('Required child phase receipts are pending');
    await expect(view.locator('.council-composite-parent-seat')).toHaveCount(0);
    await expect(view.locator('.council-verified-completion')).toHaveCount(0);
    await expect(refresh).toBeEnabled();
    await page.evaluate(() => { delete (window as any).__councilInspectionError; });
    await refresh.click();
    await expect(view).toContainText('Verified native pass');
    await expect(view.locator('.council-composite-parent-seat')).toHaveCount(1);
    await expect(view.getByRole('alert')).toHaveCount(0);
    const projectionChecks = await page.evaluate(async inspection => {
      const { councilInspectionHtml } = await import('/src/council-inspector.ts');
      const [child] = inspection.reservedChildren;
      const cases = [
        { rootSessionId: 'foreign-root' }, { rootCycleId: 'session-1:999' },
        { childSessionId: 'foreign-child' }, { botId: 'foreign-bot' },
        { parentWorkerId: ' ' }, { childReceiptSha256: 'invalid' },
        { policySha256: 'f'.repeat(64) }, { lowestScore: 8.5 },
      ];
      return cases.map(fields => {
        const html = councilInspectionHtml({
          ...inspection, reservedChildren: [{
            ...child, authenticatedParentSeat: { ...child.authenticatedParentSeat, ...fields },
          }],
        } as any);
        return {
          fields, pass: html.includes('Verified native pass'),
          composite: html.includes('Authenticated composite parent seat:'),
          denied: html.includes('Composite parent seat does not match the child receipt'),
        };
      });
    }, snapshot);
    for (const check of projectionChecks) {
      expect(check.pass, JSON.stringify(check.fields)).toBe(false);
      expect(check.composite).toBe(false);
      expect(check.denied).toBe(true);
    }
  });
}

test('Council inspector safely redacts private native denial details and remains accessible on narrow screens', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  const privateDetail = '/private/channels/finance/unrelated-direct-message';
  await open(page, '/?council', { architect_council_inspect: 'task scope denied: ' + privateDetail });
  await button(page).click();
  const inspector = panel(page).locator('.council-inspection');
  await inspector.locator('summary').focus();
  await page.keyboard.press('Enter');
  const alert = inspector.getByRole('alert');
  await expect(alert).toHaveText('Could not inspect this Council. Check task access and retry.');
  await expect(inspector).not.toContainText(privateDetail);
  const refresh = inspector.getByRole('button', { name: 'Refresh native evidence' });
  await expect(refresh).toBeEnabled();
  await refresh.focus();
  await page.keyboard.press('Enter');
  await expect(alert).toHaveText('Could not inspect this Council. Check task access and retry.');
  await expect(inspector).not.toContainText(privateDetail);
  await expect(refresh).toBeEnabled();
  const bounds = await panel(page).boundingBox();
  expect(bounds).not.toBeNull();
  expect(bounds!.x).toBeGreaterThanOrEqual(0);
  expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(360);
  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);
});


test('existing Council modal exposes native interrupted child recovery on resting nested tasks', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council', {}, 0, '', {}, undefined, undefined, 'eligible');
  await button(page).click();
  const recovery = panel(page).getByRole('button', { name: 'Recover interrupted child Council' });
  await expect(recovery).toBeVisible();
  await recovery.focus();
  await page.keyboard.press('Enter');
  await expect(panel(page).locator('.council-recovery-feedback')).toContainText('resume the team separately');
  expect(await page.evaluate(() => (window as any).__councilRecoverCalls)).toEqual([
    { sessionId: 'session-1', action: 'recover' },
  ]);
  await expect(recovery).toBeEnabled();
  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);

  await open(page, '/?council');
  await button(page).click();
  await expect(panel(page).getByRole('button', { name: 'Recover interrupted child Council' })).toBeHidden();
});

test('native child recovery denial is visible but cannot silently resume or approve', async ({ page }) => {
  await open(page, '/?council', {}, 0, '', {}, undefined, undefined, 'denied');
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Recover interrupted child Council' }).click();
  await expect(panel(page).locator('.council-recovery-feedback[role="alert"]'))
    .toContainText('Child Council recovery denied. Inspect the child Council state before retrying.');
  expect(await page.evaluate(() => (window as any).__councilRecoverCalls)).toEqual([
    { sessionId: 'session-1', action: 'recover' },
  ]);
  await expect(panel(page).getByRole('button', { name: 'Recover interrupted child Council' })).toBeEnabled();
});

test('native child recovery errors never disclose private backend context to the Council modal or live region', async ({ page }) => {
  await open(page, '/?council', {}, 0, '', {}, undefined, undefined, 'denied');
  const secret = '/private/channel/participants-and-secrets';
  await page.evaluate(detail => { (window as any).__councilRecoveryError = `child_council_recovery_denied: ${detail}`; }, secret);
  await button(page).click();
  const recovery = panel(page).getByRole('button', { name: 'Recover interrupted child Council' });
  await recovery.focus();
  await page.keyboard.press('Enter');
  const alert = panel(page).locator('.council-recovery-feedback[role="alert"]');
  await expect(alert).toContainText('Inspect the child Council state before retrying.');
  await expect(alert).not.toContainText(secret);
  await expect(page.locator('#composer-live')).not.toContainText(secret);
  await expect(recovery).toBeEnabled();
  expect(await page.evaluate(() => (window as any).__councilRecoverCalls)).toEqual([
    { sessionId: 'session-1', action: 'recover' },
  ]);
});


// Each independently mounted scenario records the real Council settings command.
// Preview transport proves UI serialization, not native reviewer execution.
const sourceModes = [
  { mode: 'M1', roles: [], automatic: 0 },
  { mode: 'M2', roles: ['direct', 'direct'], automatic: 0 },
  { mode: 'M3', roles: ['direct'], automatic: 1 },
  { mode: 'M4', roles: ['nested', 'nested'], automatic: 0 },
  { mode: 'M5', roles: ['nested'], automatic: 1 },
  { mode: 'M6', roles: ['direct', 'nested'], automatic: 0 },
  { mode: 'M7', roles: ['direct', 'nested'], automatic: 1 },
] as const;
for (const mode of sourceModes) for (const strategy of ['parallel', 'escalated', 'two_phase'] as const) {
  test(`direct Council matrix ${mode.mode}/${strategy} serializes only selected sources`, async ({ page }) => {
    const bots = [
      { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'model-a', paused: false },
      { id: 'reviewer-beta', name: 'Beta', role: 'Security', provider: 'claude', model: 'model-b', paused: false },
    ];
    await open(page, '/', {}, 0, '', {}, { ids: [], bots });
    await button(page).click();
    if (mode.roles.length) {
      await panel(page).getByRole('button', { name: 'Selected bots' }).click();
      await expect(eligibleReviewers(page)).toHaveCount(2);
      for (const [index, role] of mode.roles.entries()) {
        await eligibleReviewers(page).nth(index).check();
        if (role === 'nested') await panel(page).getByLabel('Review role for ' + bots[index].name).selectOption('nested');
      }
      if (mode.automatic) await panel(page).getByLabel('Additional automatic Architect reviewers').selectOption(String(mode.automatic));
    }
    await panel(page).getByLabel('Review strategy').selectOption(strategy);
    if (strategy === 'escalated') await expect(panel(page).getByRole('checkbox', { name: 'Require immediate S2 escalation' })).not.toBeChecked();
    expect(await calls(page)).toEqual([]);
    await toggle(page).click();
    await expect.poll(async () => (await calls(page)).length).toBe(1);
    const saved = (await calls(page))[0];
    expect(saved.strategy ?? 'parallel').toBe(strategy);
    expect(saved.forceEscalation ?? false).toBe(false);
    expect(saved.automaticReviewers ?? 0).toBe(mode.automatic);
    expect(saved.reviewers).toBe(0);
    expect(saved.reviewerBotIds ?? []).toEqual(mode.roles.flatMap((role, index) => role === 'direct' ? [bots[index].id] : []));
    expect(saved.nestedBotReviewers ?? []).toEqual(mode.roles.flatMap((role, index) => role === 'nested'
      ? [{ botId: bots[index].id, childReviewers: 2, childTarget: 9, childMaxRounds: 10 }] : []));
  });
}

test('existing Council modal sends only the explicit native S2 strategy and preserves S1 defaults', async ({ page }) => {
  // Start without a Council: strategy selection remains staged until the explicit enable.
  await open(page, '/');
  await button(page).click();
  const strategy = panel(page).getByLabel('Review strategy');
  await expect(strategy).toHaveValue('parallel');
  await expect(strategy.locator('option[value="two_phase"]')).toHaveCount(1);
  await strategy.selectOption('escalated');
  expect(await calls(page)).toEqual([]);
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0]).toMatchObject({
    strategy: 'escalated', forceEscalation: false, maxRounds: 10, reviewerBotIds: undefined,
  });
  await expect(strategy).toHaveValue('escalated');
  await strategy.selectOption('parallel');
  await expect.poll(async () => (await calls(page)).length).toBe(2);
  expect((await calls(page))[1]).toMatchObject({ strategy: 'parallel', forceEscalation: false });
  await expect(strategy).toHaveValue('parallel');
  await strategy.selectOption('two_phase');
  await expect.poll(async () => (await calls(page)).length).toBe(3);
  expect((await calls(page))[2]).toMatchObject({ strategy: 'two_phase', forceEscalation: false });
  await expect(strategy).toHaveValue('two_phase');
});


test('S2 on-demand trigger policy is task-scoped, keyboard accessible and does not add reviewer sources', async ({ page }) => {
  await open(page, '/');
  await button(page).click();
  const strategy = panel(page).getByLabel('Review strategy');
  const immediate = panel(page).getByRole('checkbox', { name: 'Require immediate S2 escalation' });
  await expect(immediate).toBeHidden();
  await strategy.selectOption('escalated');
  await expect(immediate).not.toBeChecked();
  await immediate.focus();
  await page.keyboard.press('Space');
  await expect(immediate).toBeChecked();
  await page.keyboard.press('Space');
  await expect(immediate).not.toBeChecked();
  expect(await calls(page)).toEqual([]);
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0]).toMatchObject({
    strategy: 'escalated', forceEscalation: false, reviewers: 0,
    reviewerBotIds: undefined, nestedBotReviewers: undefined,
  });
  await expect(immediate).not.toBeChecked();
  await strategy.selectOption('parallel');
  await expect.poll(async () => (await calls(page)).length).toBe(2);
  expect((await calls(page))[1]).toMatchObject({ strategy: 'parallel', forceEscalation: false });
  await expect(immediate).toBeHidden();
});

test('S2 persisted on-demand selection survives reopening and switches to explicit escalation', async ({ page }) => {
  await open(page, '/?council');
  await button(page).click();
  const strategy = panel(page).getByLabel('Review strategy');
  await strategy.selectOption('escalated');
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  const immediate = panel(page).getByRole('checkbox', { name: 'Require immediate S2 escalation' });
  expect((await calls(page))[0]).toMatchObject({ strategy: 'escalated', forceEscalation: false });
  await expect(immediate).not.toBeChecked();
  await immediate.check();
  await expect.poll(async () => (await calls(page)).length).toBe(2);
  expect((await calls(page))[1]).toMatchObject({ strategy: 'escalated', forceEscalation: true });
  await immediate.uncheck();
  await expect.poll(async () => (await calls(page)).length).toBe(3);
  expect((await calls(page))[2]).toMatchObject({ strategy: 'escalated', forceEscalation: false });
  await page.keyboard.press('Escape');
  await button(page).click();
  const restored = panel(page).getByRole('checkbox', { name: 'Require immediate S2 escalation' });
  await expect(restored).not.toBeChecked();
  await restored.check();
  await expect.poll(async () => (await calls(page)).length).toBe(4);
  expect((await calls(page))[3]).toMatchObject({ strategy: 'escalated', forceEscalation: true });
});

test('task-scoped S2 strategy composes with M3 bot seats on a narrow keyboard-accessible modal', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'model-a', paused: false },
    { id: 'reviewer-beta', name: 'Beta', role: 'QA', provider: 'claude', model: 'model-b', paused: false },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await panel(page).getByLabel('Additional automatic Architect reviewers').selectOption('1');
  const strategy = panel(page).getByLabel('Review strategy');
  await strategy.focus();
  await strategy.selectOption('escalated');
  await expect(strategy).toHaveValue('escalated');
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0]).toMatchObject({
    strategy: 'escalated', forceEscalation: false,
    automaticReviewers: 1, reviewerBotIds: ['reviewer-alpha'],
  });
  const bounds = await panel(page).boundingBox();
  expect(bounds).not.toBeNull();
  expect(bounds!.x).toBeGreaterThanOrEqual(0);
  expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(360);
  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);
});

test('Council criteria editor saves task-scoped user criteria without altering legacy defaults', async ({ page }) => {
  await open(page, '/?council');
  await button(page).click();
  const criteria = panel(page).getByRole('region', { name: 'Task review criteria' });
  await expect(criteria.getByLabel('Criteria source')).toBeHidden();
  expect(await calls(page)).toEqual([]);
  await criteria.getByRole('button', { name: 'Review criteria' }).click();
  await expect(criteria.getByLabel('Criteria source')).toBeFocused();
  await criteria.getByLabel('Criteria source').selectOption('user');
  await criteria.getByLabel('Criterion ID').fill('security');
  await criteria.getByLabel('Review lens').fill('Security');
  await criteria.getByLabel('Criterion description (optional)').fill('Check denied access paths.');
  await criteria.getByLabel('Minimum score').fill('9.8');
  await criteria.getByLabel('Require native evidence (blocks until verified)').check();
  expect(await calls(page)).toEqual([]);
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0].criteriaSource).toBe('user');
  expect((await calls(page))[0].criteria).toEqual([{ id: 'security', lens: 'Security', description: 'Check denied access paths.', target: 9.8, required: true, evidenceRequired: true }]);
  await expect.poll(() => panel(page).getByRole('switch', { name: 'Council' }).isChecked()).toBe(true);
  await page.keyboard.press('Escape');
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Review criteria' }).click();
  await expect(panel(page).getByLabel('Criteria source')).toHaveValue('user');
  await expect(panel(page).getByLabel('Review lens')).toHaveValue('Security');
  await expect(panel(page).getByLabel('Criterion description (optional)')).toHaveValue('Check denied access paths.');
});

test('Council criteria editor authors native file checks without granting execution or weakening evidence', async ({ page }) => {
  await open(page, '/?council');
  await button(page).click();
  const criteria = panel(page).getByRole('region', { name: 'Task review criteria' });
  await criteria.getByRole('button', { name: 'Review criteria' }).click();
  await criteria.getByLabel('Criteria source').selectOption('user');
  await expect(criteria.getByLabel('Minimum score')).toHaveValue('9.5');
  await criteria.getByLabel('Criterion ID').fill('manifest');
  await criteria.getByLabel('Review lens').fill('Manual lens');
  await criteria.getByLabel('Native file check').selectOption('reviewed_file_json_valid');
  await criteria.getByLabel('Repository-relative file').fill('../package.json');
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect(panel(page).getByRole('alert')).toContainText('repository-relative file');
  expect(await calls(page)).toEqual([]);
  await criteria.getByLabel('Native file check').selectOption('');
  await expect(criteria.getByLabel('Review lens')).toHaveValue('Manual lens');
  await criteria.getByLabel('Native file check').selectOption('reviewed_file_sha256');
  await criteria.getByLabel('Repository-relative file').fill('package.json');
  await criteria.getByLabel('Expected SHA-256').fill('invalid');
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect(panel(page).getByRole('alert')).toContainText('64-character SHA-256');
  expect(await calls(page)).toEqual([]);
  const digest = 'a'.repeat(64);
  await criteria.getByLabel('Expected SHA-256').fill(digest);
  await expect(criteria.getByLabel('Review lens')).toHaveValue('File SHA-256: package.json');
  await expect(criteria.getByLabel('Required criterion', { exact: true })).toBeChecked();
  await expect(criteria.getByLabel('Require native evidence (blocks until verified)')).toBeDisabled();
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0].criteria).toEqual([{
    id: 'manifest', lens: 'File SHA-256: package.json', target: 9.5, required: true, evidenceRequired: true,
    nativeEvidence: { kind: 'reviewed_file_sha256', path: 'package.json', expectedSha256: digest },
  }]);
});

test('Council criteria editor preserves pinned native checks and refuses silent evidence removal', async ({ page }) => {
  const nativeEvidence = { kind: 'reviewed_file_text_contains', path: 'policy.txt', expectedText: 'feature: enabled', skillId: '' };
  await open(page, '/?council', {}, 0, '', {}, undefined, undefined, undefined, {
    criteriaSource: 'user',
    criteria: [{
      id: 'policy', lens: 'File contains: policy.txt', required: true, target: 9.5,
      evidenceRequired: true, nativeEvidence,
    }],
  });
  await button(page).click();
  const criteria = panel(page).getByRole('region', { name: 'Task review criteria' });
  await criteria.getByRole('button', { name: 'Review criteria' }).click();
  await expect(criteria.getByText('Native evidence check: reviewed_file_text_contains (locked in this editor)')).toBeVisible();
  await criteria.getByLabel('Require native evidence (blocks until verified)').uncheck();
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect(panel(page).getByRole('alert')).toContainText('Native evidence checks cannot be changed or removed');
  expect(await calls(page)).toEqual([]);

  await criteria.getByLabel('Require native evidence (blocks until verified)').check();
  await criteria.getByLabel('Review lens').fill('Security');
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect(panel(page).getByRole('alert')).toContainText('Native evidence checks cannot be changed or removed');
  expect(await calls(page)).toEqual([]);

  await criteria.getByLabel('Review lens').fill('File contains: policy.txt');
  await criteria.getByLabel('Minimum score').fill('9.8');
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  const saved = (await calls(page))[0];
  expect(saved.criteriaSource).toBe('user');
  expect(saved.criteria[0]).toEqual({
    id: 'policy', lens: 'File contains: policy.txt', required: true, target: 9.8,
    evidenceRequired: true, nativeEvidence,
  });
});

test('Council criteria editor rejects duplicate lenses atomically and supports hybrid anchors', async ({ page }) => {
  await open(page, '/?council');
  await button(page).click();
  const criteria = panel(page).getByRole('region', { name: 'Task review criteria' });
  await criteria.getByRole('button', { name: 'Review criteria' }).click();
  await criteria.getByLabel('Criteria source').selectOption('hybrid');
  await criteria.getByLabel('Criterion ID').fill('security');
  await criteria.getByLabel('Review lens').fill('Security');
  await criteria.getByRole('button', { name: 'Add criterion' }).click();
  await criteria.getByLabel('Criterion ID').nth(1).fill('quality');
  await criteria.getByLabel('Review lens').nth(1).fill('Security');
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect(panel(page).getByRole('alert')).toContainText('unique criterion IDs and lenses');
  expect(await calls(page)).toEqual([]);
  await criteria.getByLabel('Review lens').nth(1).fill('Reliability');
  await criteria.getByRole('button', { name: 'Apply review criteria' }).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0].criteriaSource).toBe('hybrid');
  expect((await calls(page))[0].criteria).toHaveLength(2);
});

test('Council criterion editor remains keyboard accessible on a narrow viewport', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '/?council');
  await button(page).click();
  const criteria = panel(page).getByRole('region', { name: 'Task review criteria' });
  await criteria.getByRole('button', { name: 'Review criteria' }).focus();
  await page.keyboard.press('Enter');
  await expect(criteria.getByLabel('Criteria source')).toBeFocused();
  await criteria.getByLabel('Criteria source').selectOption('user');
  await expect(criteria.getByLabel('Criterion ID')).toBeVisible();
  const bounds = await panel(page).boundingBox();
  expect(bounds).not.toBeNull();
  expect(bounds!.x).toBeGreaterThanOrEqual(0);
  expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(360);
  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);
  await expect(button(page)).toBeFocused();
});

test('selected configured bots are task-scoped, attributed by ID, and automatic reviewers remain the default', async ({ page }) => {
  await open(page, '/?bots=sample');
  await button(page).click();
  await expect(option(page, 'reviewers', 'Auto: the lead picks reviewers for the work')).toHaveAttribute('aria-pressed', 'true');
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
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
});

test('M3 mixed Council preserves a direct bot plus one explicitly added automatic seat', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: [] },
    { id: 'reviewer-beta', name: 'Beta', role: 'QA', provider: 'claude', model: 'sonnet', paused: false, skills: [] },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await panel(page).getByLabel('Additional automatic Architect reviewers').selectOption('1');
  await expect(panel(page).getByText('Root Council: 2 of 2–8 combined seats; every source is required.')).toBeVisible();
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0]).toMatchObject({
    reviewers: 0, automaticReviewers: 1, reviewerBotIds: ['reviewer-alpha'],
  });
  // A recorded request alone cannot prove native-style preview acceptance.
  await expect.poll(() => panel(page).getByRole('switch', { name: 'Council' }).isChecked()).toBe(true);
  await expect(panel(page).getByLabel('Additional automatic Architect reviewers')).toHaveValue('1');
  await expect(panel(page).getByRole('alert')).toBeHidden();
  await option(page, 'reviewers', 'Auto: the lead picks reviewers for the work').click();
  await expect.poll(async () => (await calls(page)).length).toBe(2);
  expect((await calls(page))[1].automaticReviewers).toBeUndefined();
  expect((await calls(page))[1].reviewerBotIds).toBeUndefined();
});

test('M3 automatic reviewer count keeps keyboard focus through repeated roster previews', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false },
    { id: 'reviewer-beta', name: 'Beta', role: 'Security', provider: 'claude', model: 'sonnet', paused: false },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect(eligibleReviewers(page)).toHaveCount(2);
  await eligibleReviewers(page).first().check();
  const automatic = panel(page).getByLabel('Additional automatic Architect reviewers');
  await automatic.focus();
  await automatic.selectOption('1');
  await expect(automatic).toBeFocused();
  await expect(panel(page).getByText('Root Council: 2 of 2–8 combined seats; every source is required.')).toBeVisible();
  await automatic.selectOption('2');
  await expect(automatic).toBeFocused();
  await expect(automatic).toHaveValue('2');
  await expect(panel(page).getByText('Root Council: 3 of 2–8 combined seats; every source is required.')).toBeVisible();
  expect(await calls(page)).toEqual([]);
});

test('M3 one selected bot and one automatic seat persist native reviewer grants and skill checks', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: ['risk-scan'] },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(1);
  await eligibleReviewers(page).first().check();
  await panel(page).getByLabel('Additional automatic Architect reviewers').selectOption('1');
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);

  const grant = panel(page).getByRole('checkbox', { name: /Allow one exact native host action/ });
  await grant.focus();
  await page.keyboard.press('Space');
  await expect(grant).toBeChecked();
  await expect(grant).toBeFocused();
  await expect(panel(page).getByRole('alert')).toContainText('Choose a relative file path');
  expect(await calls(page)).toHaveLength(1);
  const path = panel(page).getByRole('textbox', { name: 'Allowed reviewer file path' });
  await path.fill('src/example.ts');
  await path.press('Tab');
  await expect.poll(async () => (await calls(page)).at(-1)?.reviewPermissions?.grants?.[0]?.resource).toBe('src/example.ts');
  expect((await calls(page)).at(-1)?.reviewPermissions?.authorizationId).toMatch(/^[a-f0-9-]{36}$/);

  // Force the native acknowledgement between Space down and up on the next
  // control. An unchanged roster repaint must not replace the focused input.
  await expect(button(page)).toHaveAttribute('aria-busy', 'false');
  await page.evaluate(() => {
    const state = window as any;
    state.__hold = state.__hold ?? {};
    state.__hold.architect_set_council = new Promise<void>(resolve => {
      state.__releaseOptionalCouncil = resolve;
    });
  });
  const optional = panel(page).getByRole('group', { name: 'Optional reviewer skills' }).getByRole('checkbox', { name: 'risk-scan' });
  await optional.focus();
  await page.keyboard.press('Space');
  await expect(optional).toBeFocused();
  await expect.poll(async () => (await calls(page)).at(-1)?.optionalSkillIds).toEqual(['risk-scan']);
  await expect(button(page)).toHaveAttribute('aria-busy', 'true');

  const required = panel(page).getByRole('group', { name: 'Required native skill checks' }).getByRole('checkbox', { name: 'risk-scan' });
  await required.focus();
  const originalRequired = await required.elementHandle();
  await page.keyboard.down('Space');
  await page.evaluate(() => {
    const state = window as any;
    delete state.__hold.architect_set_council;
    state.__releaseOptionalCouncil();
  });
  await expect(button(page)).toHaveAttribute('aria-busy', 'false');
  expect(await originalRequired!.evaluate(node => node.isConnected && document.activeElement === node)).toBe(true);
  await page.keyboard.up('Space');
  await expect(required).toBeFocused();
  await expect.poll(async () => (await calls(page)).at(-1)?.requiredCheckSkillIds).toEqual(['risk-scan']);
  const final = (await calls(page)).at(-1);
  expect(final).toMatchObject({ automaticReviewers: 1, reviewerBotIds: ['reviewer-alpha'] });
  expect(final.optionalSkillIds).toBeUndefined();
  expect(final.reviewPermissions.grants).toEqual([
    { tool: 'pandacode_open_file', action: 'call', resourceArgument: 'path', resource: 'src/example.ts' },
  ]);
});

test('M4 and M7 task child roles preserve native configuration and require authenticated leaf callbacks', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: [] },
    { id: 'reviewer-beta', name: 'Beta', role: 'Architecture', provider: 'claude', model: 'sonnet', paused: false, skills: [] },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();
  await panel(page).getByLabel('Review role for Alpha').selectOption('nested');
  await panel(page).getByLabel('Review role for Beta').selectOption('nested');
  await expect(panel(page).getByText('Child reviewers run in isolated read-only native sessions. Completion requires independently authenticated callbacks.')).toHaveCount(2);
  await panel(page).getByLabel('Child reviewers for Alpha').fill('3');
  await panel(page).getByLabel('Child reviewers for Alpha').press('Tab');
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  const [m4] = await calls(page);
  expect(m4.reviewers).toBe(0);
  expect(m4.reviewerBotIds).toBeUndefined();
  expect(m4.nestedBotReviewers).toEqual([
    { botId: 'reviewer-alpha', childReviewers: 3, childTarget: 9, childMaxRounds: 10 },
    { botId: 'reviewer-beta', childReviewers: 2, childTarget: 9, childMaxRounds: 10 },
  ]);
  await expect(panel(page).getByLabel('Review role for Alpha')).toHaveValue('nested');
  const policy = panel(page).getByLabel('Escalation policy for Alpha');
  await policy.selectOption('on_trigger');
  await expect.poll(async () => (await calls(page)).at(-1)?.nestedBotReviewers?.[0]?.escalationPolicy).toBe('on_trigger');
  await expect(policy).toHaveValue('on_trigger');
  const beforeBlocked = (await calls(page)).length;
  await panel(page).getByLabel('Review strategy').selectOption('escalated');
  await expect(panel(page).getByRole('alert')).toContainText('On-trigger preliminary review is not available in S2');
  expect((await calls(page)).length).toBe(beforeBlocked);
  await expect(panel(page).getByLabel('Review strategy')).toHaveValue('parallel');
  await policy.selectOption('always_nested');
  await expect.poll(async () => (await calls(page)).length).toBe(beforeBlocked + 1);
  expect((await calls(page)).at(-1).nestedBotReviewers[0].escalationPolicy).toBeUndefined();
  await panel(page).getByLabel('Review role for Beta').selectOption('direct');
  await expect.poll(async () => (await calls(page)).length).toBe(beforeBlocked + 2);
  await panel(page).getByLabel('Additional automatic Architect reviewers').selectOption('1');
  await expect.poll(async () => (await calls(page)).at(-1)?.automaticReviewers).toBe(1);
  const m7 = (await calls(page)).at(-1);
  expect(m7.reviewerBotIds).toEqual(['reviewer-beta']);
  expect(m7.nestedBotReviewers).toHaveLength(1);
  expect(m7.nestedBotReviewers[0].botId).toBe('reviewer-alpha');
  expect(m7.reviewers).toBe(0);
  await option(page, 'reviewers', 'Auto: the lead picks reviewers for the work').click();
  await expect.poll(async () => (await calls(page)).at(-1)?.nestedBotReviewers).toBeUndefined();
  await expect(panel(page).getByLabel('Review role for Alpha')).toHaveCount(0);
});

test('nested Council rejects the combined child review budget before saving and admits the boundary', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: [] },
    { id: 'reviewer-beta', name: 'Beta', role: 'Security', provider: 'claude', model: 'sonnet', paused: false, skills: [] },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  // Two child Councils at 8 x 16 reach the 256-child ceiling. Root must
  // use three rounds so the new composed 1,024-attempt budget is not exceeded.
  await option(page, 'maxRounds', '3').click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();
  await panel(page).getByLabel('Review role for Alpha').selectOption('nested');
  await panel(page).getByLabel('Review role for Beta').selectOption('nested');
  for (const name of ['Alpha', 'Beta']) {
    await panel(page).getByLabel(`Child reviewers for ${name}`).fill('8');
    await panel(page).getByLabel(`Child reviewers for ${name}`).press('Tab');
    await panel(page).getByLabel(`Child max rounds for ${name}`).fill('17');
    await panel(page).getByLabel(`Child max rounds for ${name}`).press('Tab');
  }
  await toggle(page).click();
  await expect(panel(page).getByRole('alert')).toContainText('exceeds 256 child reviewer attempts');
  expect(await calls(page)).toHaveLength(0);
  for (const name of ['Alpha', 'Beta']) {
    await panel(page).getByLabel(`Child max rounds for ${name}`).fill('16');
    await panel(page).getByLabel(`Child max rounds for ${name}`).press('Tab');
  }
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0].nestedBotReviewers).toEqual([
    { botId: 'reviewer-alpha', childReviewers: 8, childTarget: 9, childMaxRounds: 16 },
    { botId: 'reviewer-beta', childReviewers: 8, childTarget: 9, childMaxRounds: 16 },
  ]);
});

test('nested Council blocks root-times-child attempts before enabling and accepts a bounded revision', async ({ page }) => {
  const bots = [
    { id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false, skills: [] },
    { id: 'reviewer-beta', name: 'Beta', role: 'Security', provider: 'claude', model: 'sonnet', paused: false, skills: [] },
  ];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await expect.poll(async () => eligibleReviewers(page).count()).toBe(2);
  await eligibleReviewers(page).nth(0).check();
  await eligibleReviewers(page).nth(1).check();
  await panel(page).getByLabel('Review role for Alpha').selectOption('nested');
  await panel(page).getByLabel('Review role for Beta').selectOption('nested');
  for (const name of ['Alpha', 'Beta']) {
    await panel(page).getByLabel(`Child max rounds for ${name}`).fill('30');
    await panel(page).getByLabel(`Child max rounds for ${name}`).press('Tab');
  }
  // 10 root rounds x (2 parent seats + 120 leaf attempts) = 1,220.
  await toggle(page).click();
  await expect(panel(page).getByRole('alert')).toContainText('exceeds 1024 planned reviewer attempts');
  expect(await calls(page)).toHaveLength(0);
  for (const name of ['Alpha', 'Beta']) {
    await panel(page).getByLabel(`Child max rounds for ${name}`).fill('20');
    await panel(page).getByLabel(`Child max rounds for ${name}`).press('Tab');
  }
  // 10 x (2 + 80) = 820; no phantom reviewers or approvals are emitted.
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0].nestedBotReviewers).toEqual([
    { botId: 'reviewer-alpha', childReviewers: 2, childTarget: 9, childMaxRounds: 20 },
    { botId: 'reviewer-beta', childReviewers: 2, childTarget: 9, childMaxRounds: 20 },
  ]);
});

test('M3 never saves a bot-only zero-quorum configuration as the user changes sources', async ({ page }) => {
  const bots = [{ id: 'reviewer-alpha', name: 'Alpha', role: 'QA', provider: 'codex', model: 'gpt-5', paused: false }];
  await open(page, '/', {}, 0, '', {}, { ids: [], bots });
  await button(page).click();
  await panel(page).getByRole('button', { name: 'Selected bots' }).click();
  await eligibleReviewers(page).first().check();
  await toggle(page).click();
  await expect(panel(page).getByRole('alert')).toContainText('Select 2 to 8 distinct reviewer bots');
  expect(await calls(page)).toHaveLength(0);
  await panel(page).getByLabel('Additional automatic Architect reviewers').selectOption('1');
  await toggle(page).click();
  await expect.poll(async () => (await calls(page)).length).toBe(1);
  expect((await calls(page))[0].automaticReviewers).toBe(1);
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

test('Council summary never displays an invalid reviewer score as a result', async ({ page }) => {
  await open(page, '/?council=fixing');
  const rows = await page.evaluate(async () => {
    const { councilSummaryHtml } = await import('/src/council-panel.ts');
    const team: any = {
      sessionId: 'score-integrity', status: 'completed', councilSince: 1,
      config: { council: { target: 9, maxRounds: 10, reviewers: 3 } },
      councilStatus: { state: 'fixing', round: 1, lowest: 9.5, target: 9, stale: false },
      workers: [10.1, -1, 9.5].map((score, index) => ({
        id: `seat-${index}`, name: `Reviewer ${index}`, status: 'completed', createdAt: 2,
        council: { round: 1, lens: `Lens ${index}`, score },
      })),
    };
    const doc = new DOMParser().parseFromString(councilSummaryHtml(team), 'text/html');
    return [...doc.querySelectorAll('.council-row')].map(row => ({
      label: row.getAttribute('aria-label'),
      score: row.querySelector('.council-row-score')?.getAttribute('data-scored'),
      tone: row.querySelector('.council-row-mark')?.getAttribute('data-state-tone'),
    }));
  });
  expect(rows).toHaveLength(3);
  for (const row of rows.slice(0, 2)) {
    expect(row.label).toContain('no score');
    expect(row.score).toBeNull();
    expect(row.tone).toBeNull();
  }
  expect(rows[2].label).toContain('at target');
  expect(rows[2].score).toBe('9.5');
  expect(rows[2].tone).toBe('success');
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

test('turning Council on with no team redraws the composer once the team starts', async ({ page }) => {
  await open(page);
  // A redraw replaces the composer form (the prompt node itself is kept, for typing focus).
  await page.locator('#composer').evaluate(form => { form.dataset.before = 'yes'; });
  await button(page).click();
  await toggle(page).click();
  await expect(page.locator('#team-trigger')).toHaveAccessibleName(/: on$/);
  await expect(page.locator('#composer')).not.toHaveAttribute('data-before', 'yes');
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
  await page.locator('.new-task-button').click();
  await composerSettled(page);
  await page.getByRole('textbox', { name: 'Message your coding agent' }).fill('Add a search box');
  await page.getByRole('textbox', { name: 'Message your coding agent' }).press('Enter');
  await expect.poll(() => calls(page)).toEqual([{ target: 9, maxRounds: 10, reviewers: 0 }]);
  await expect.poll(() => page.evaluate(() => (window as any).__councilStarts ?? [])).toEqual(['Add a search box']);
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
  expect(await panel(page).locator('p:not(.council-error):not([hidden])').count()).toBe(1);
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
  const seen = window as any, now = document.querySelector<HTMLTextAreaElement>('#prompt');
  const send = document.querySelector<HTMLButtonElement>('#composer button[type="submit"]');
  const same = Boolean(now) && seen.__prompt === now;
  seen.__prompt = now;
  // A stable textarea is not enough: thread history can still be loading.
  return same && !now?.disabled && Boolean(send && !send.disabled);
}, undefined, { polling: 300 });

async function newThreadsOn(page: Page): Promise<void> {
  await button(page).click();
  await panel(page).getByLabel('Start new threads with Council on').check();
  await page.keyboard.press('Escape');
  await page.locator('.new-task-button').click();
  await composerSettled(page);
}

test('new Council threads keep Send disabled until native history has loaded', async ({ page }) => {
  await open(page);
  await expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeEnabled();
  await page.evaluate(() => {
    (window as any).__hold = {
      get_messages: new Promise<void>(resolve => { (window as any).__releaseMessages = resolve; }),
    };
  });
  await page.locator('.new-task-button').click();
  const prompt = page.getByRole('textbox', { name: 'Message your coding agent' });
  const send = page.getByRole('button', { name: 'Send message' });
  await expect(prompt).toBeDisabled();
  await expect(send).toBeDisabled();
  await page.evaluate(() => (window as any).__releaseMessages());
  await expect(prompt).toBeEnabled();
  await expect(send).toBeEnabled();
});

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

/** Tag the actual automatic-team caller, not whichever task happens to be visible. */
function markFirstSendProfileOrigin(source: string): string {
  const edits: [RegExp, string][] = [
    [/\basync function autoTeamConfig\(\s*base\s*\)/g, 'async function autoTeamConfig(base, __firstSendTaskId)'],
    [/\bconfig\s*=\s*await autoTeamConfig\(\s*\)/g, 'config = await autoTeamConfig(undefined, task.id)'],
    [/base\s*\?\s*Promise\.resolve\(null\)\s*:\s*call\((['"])architect_profiles\1\)/g,
      'base ? Promise.resolve(null) : call("architect_profiles", { __firstSendOwner: __firstSendTaskId, __firstSendArmed: Boolean(__firstSendTaskId && councilFirstSends.has(__firstSendTaskId)) })'],
  ];
  for (const [anchor, replacement] of edits) {
    if (Array.from(source.matchAll(anchor)).length !== 1) throw new Error('First-send profile origin anchor is missing or ambiguous.');
    source = source.replace(anchor, replacement);
  }
  return source;
}

function installFirstSendProfileHold(): string {
  const w = window as any;
  const activeSession = () => document.querySelector<HTMLElement>('.composer-council-button')?.dataset.sessionId;
  const owner = activeSession();
  if (!owner) throw new Error('The new Council task has no active composer identity.');
  w.__firstSendProfileIngress = [];
  let released = false;
  const hold = new Promise<void>(done => { w.__release = () => { released = true; done(); }; });
  w.__firstSendProfileGate = (args: { __firstSendOwner?: string; __firstSendArmed?: boolean }) => {
    const active = activeSession();
    if (args.__firstSendOwner !== owner || args.__firstSendArmed !== true || active !== owner) return undefined;
    w.__firstSendProfileIngress.push({ owner, active, armed: true, released });
    w.__firstSendTrace?.('held-profile-ingress', 'architect_profiles', owner);
    return hold;
  };
  return owner;
}

test('a second Enter while Council turns on for the first send sends nothing more', async ({ page }) => {
  page.on('console', message => { if (message.text().startsWith('[council-first-send] ')) console.log(message.text()); });
  await page.addInitScript(installFirstSendTrace);
  await page.route('**/src/main.ts*', async route => {
    const response = await route.fetch();
    await route.fulfill({ response, body: markFirstSendProfileOrigin(await response.text()) });
  });
  await open(page);
  await newThreadsOn(page);
  // The team's start waits on a request the test holds, then releases: no timers.
  const owner = await page.evaluate(installFirstSendProfileHold);
  const witnessed = [{ owner, active: owner, armed: true, released: false }];
  const prompt = page.getByRole('textbox', { name: 'Message your coding agent' });
  await prompt.fill('Add a search box');
  await prompt.press('Enter');
  await expect.poll(() => page.evaluate(() => (window as any).__firstSendProfileIngress)).toEqual(witnessed);
  await prompt.press('Enter');
  const beforeRelease = await page.evaluate(() => {
    const w = window as any;
    const snapshot = structuredClone({ ingress: w.__firstSendProfileIngress, starts: w.__councilStarts ?? [],
      active: document.querySelector<HTMLElement>('.composer-council-button')?.dataset.sessionId });
    w.__release();
    return snapshot;
  });
  expect(beforeRelease).toEqual({ ingress: witnessed, starts: [], active: owner });
  await expect.poll(() => page.evaluate(() => (window as any).__councilStarts ?? [])).toEqual(['Add a search box']);
  expect(await calls(page)).toHaveLength(1);
});

function installFirstSendTrace() {
  const w = window as any;
  const promptIds = new WeakMap<Element, number>();
  let nextPromptId = 0;
  w.__firstSendTrace = (stage: string, command?: string, sessionId?: string) => {
    const prompt = document.querySelector<HTMLTextAreaElement>('#prompt');
    if (prompt && !promptIds.has(prompt)) promptIds.set(prompt, ++nextPromptId);
    console.log('[council-first-send] ' + JSON.stringify({ stage, command, sessionId,
      elapsed: Math.round(performance.now()), promptId: prompt ? promptIds.get(prompt) : null,
      length: prompt?.value.length ?? null, disabled: prompt?.disabled ?? null,
      activeSession: document.querySelector<HTMLElement>('.composer-council-button')?.dataset.sessionId,
      toastCount: w.__toasts?.length ?? 0 }));
  };
  document.addEventListener('input', event => {
    if (event.target instanceof Element && event.target.matches('#prompt')) w.__firstSendTrace('input');
  }, true);
  document.addEventListener('keydown', event => {
    if (event.key === 'Enter' && event.target instanceof Element && event.target.matches('#prompt')) w.__firstSendTrace('enter');
  }, true);
  document.addEventListener('submit', event => {
    if (event.target instanceof Element && event.target.matches('#composer')) w.__firstSendTrace('submit');
  }, true);
  let lastToast = '', lastPrompt: Element | null = null;
  new MutationObserver(() => {
    const prompt = document.querySelector('#prompt');
    if (prompt !== lastPrompt) { lastPrompt = prompt; w.__firstSendTrace('prompt-replaced'); }
    const text = document.querySelector('.toast')?.textContent ?? '';
    if (text !== lastToast) {
      lastToast = text;
      if (text) w.__firstSendTrace(text === 'Council did not turn on: Council is unavailable.' ? 'expected-toast' : 'other-toast');
    }
  }).observe(document, { subtree: true, childList: true, characterData: true });
}

async function observeFirstSendToast(page: Page, expected: string): Promise<() => Promise<string>> {
  let resolveMatch!: (match: { text: string; receivedAt: number }) => void;
  const match = new Promise<{ text: string; receivedAt: number }>(resolve => { resolveMatch = resolve; });
  await page.exposeFunction('__recordFirstSendToast', (text: string) => {
    if (text.includes(expected)) resolveMatch({ text, receivedAt: performance.now() });
  });
  await page.addInitScript(expectedToast => {
    const w = window as any;
    w.__toasts = [];
    let signaled = false;
    const record = (text: string | null) => {
      w.__toasts.push(text);
      if (!signaled && text?.includes(expectedToast)) {
        signaled = true;
        void w.__recordFirstSendToast(text).catch(() => undefined);
      }
    };
    new MutationObserver(records => { for (const recordItem of records) for (const node of recordItem.addedNodes) if (node instanceof HTMLElement && node.matches('.toast, .toast *')) record(node.textContent); })
      .observe(document, { subtree: true, childList: true, characterData: true });
    // A reused toast changes its text in place: read it on any change too.
    new MutationObserver(() => { const text = document.querySelector('.toast')?.textContent; if (text) record(text); }).observe(document, { subtree: true, childList: true, characterData: true });
  }, expected);
  return async () => {
    // Preserve the original five-second assertion budget after Enter. A
    // matching toast seen before the wait still counts, as in the old buffer.
    const deadline = performance.now() + 5000;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const observed = await Promise.race([match, new Promise<undefined>(resolve => {
        timer = setTimeout(() => resolve(undefined), 5000);
      })]);
      return observed && observed.receivedAt <= deadline ? observed.text : '';
    } finally {
      if (timer !== undefined) clearTimeout(timer);
    }
  };
}

test('a failed first-send enable is shown, and the message still goes', async ({ page }) => {
  page.on('console', message => { if (message.text().startsWith('[council-first-send] ')) console.log(message.text()); });
  await page.addInitScript(installFirstSendTrace);
  const expectedToast = 'Council did not turn on: Council is unavailable.';
  const waitForToast = await observeFirstSendToast(page, expectedToast);
  await open(page, '/', { architect_set_council: 'Council is unavailable.' });
  await newThreadsOn(page);
  await page.getByRole('textbox', { name: 'Message your coding agent' }).fill('Add a search box');
  await page.getByRole('textbox', { name: 'Message your coding agent' }).press('Enter');
  expect(await waitForToast()).toContain(expectedToast);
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
  const on = await toggle(page).evaluate(node => getComputedStyle(node).backgroundColor);
  await toggle(page).click(); await expect(toggle(page)).not.toBeChecked();
  const off = await toggle(page).evaluate(node => getComputedStyle(node).backgroundColor);
  expect(on).not.toBe(off);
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

test('queued Council inspection cannot start after supersession or loss of visibility', async ({ page }) => {
  await page.goto('/?council');
  const results = await page.evaluate(async () => {
    const { createCouncilInspector } = await import('/src/council-inspector.ts');
    const idle = (refresh: HTMLButtonElement): Promise<void> => new Promise(resolve => {
      const check = () => {
        if (!refresh.hasAttribute('aria-busy')) { observer.disconnect(); resolve(); }
      };
      const observer = new MutationObserver(check);
      observer.observe(refresh, { attributes: true, attributeFilter: ['aria-busy'] });
      check();
    });
    const run = async (mode: string) => {
      const reads: boolean[] = [];
      const dialog = document.createElement('dialog');
      const details = createCouncilInspector(async includeLocalUsage => {
        reads.push(Boolean(includeLocalUsage));
        return null;
      }, 'session-1') as HTMLDetailsElement;
      const refresh = details.querySelector<HTMLButtonElement>('.council-inspection-refresh')!;
      dialog.append(details);
      document.body.append(dialog);
      dialog.showModal();
      try {
        await new Promise<void>(resolve => {
          details.addEventListener('toggle', () => { void idle(refresh).then(resolve); }, { once: true });
          details.open = true;
        });
        if (mode === 'two-queued-invalidations') {
          details.dispatchEvent(new Event('council-evidence-invalidated'));
          details.dispatchEvent(new Event('council-evidence-invalidated'));
        } else {
          refresh.click();
          if (mode === 'close') dialog.close();
          if (mode === 'detach') details.remove();
          if (mode === 'collapse') details.open = false;
          if (mode === 'manual-superseded') details.dispatchEvent(new Event('council-evidence-invalidated'));
        }
        await idle(refresh);
        return { reads, busy: refresh.hasAttribute('aria-busy'), disabled: refresh.disabled };
      } finally { dialog.remove(); }
    };
    const results: Record<string, Awaited<ReturnType<typeof run>>> = {};
    for (const mode of ['close', 'detach', 'collapse', 'open', 'two-queued-invalidations', 'manual-superseded']) results[mode] = await run(mode);
    return results;
  });
  const retired = { reads: [false], busy: false, disabled: true };
  expect(results).toEqual({
    close: retired, detach: retired, collapse: retired,
    open: { reads: [false, true], busy: false, disabled: false },
    'two-queued-invalidations': { reads: [false, false], busy: false, disabled: false },
    'manual-superseded': { reads: [false, false], busy: false, disabled: false },
  });
});

test('a collapsed Council inspector cannot trap keyboard focus on its refresh action', async ({ page }) => {
  await open(page, '/?council');
  await button(page).click();
  const inspection = panel(page).locator('.council-inspection');
  await expect(inspection).toHaveCount(1);
  const refresh = inspection.locator('.council-inspection-refresh');
  await expect(refresh).toBeDisabled();
  await inspection.locator('summary').focus();
  await page.keyboard.press('Tab');
  await expect(panel(page).locator('.council-new-threads')).toBeFocused();
  await inspection.locator('summary').click();
  await expect(refresh).toBeEnabled();
  await inspection.locator('summary').click();
  await expect(refresh).toBeDisabled();
});

test('Tab and Shift+Tab stay inside the panel through every control, from any of them (WebKit too)', async ({ page }) => {
  await open(page, '/?council');
  await button(page).click();
  await expect(toggle(page)).toBeFocused();
  const where = () => page.evaluate(() => { const active = document.activeElement as HTMLElement; return active.closest('.council-panel') ? (active.classList.contains('council-switch') ? 'switch' : active.classList.contains('council-new-threads') ? 'new' : active.classList.contains('council-criteria-toggle') ? 'criteria' : active.matches('.council-inspection > summary') ? 'inspector' : active.matches('[data-council-strategy]') ? 'strategy' : active.closest<HTMLElement>('[data-field]')?.dataset.field ?? 'unmapped') : `outside:${active.tagName}`; });
  const order = ['switch', 'target', 'maxRounds', 'reviewers', 'strategy', 'criteria', ...(await panel(page).locator('.council-inspection > summary').count() ? ['inspector'] : []), 'new'];
  const seen: string[] = [];
  for (let step = 0; step < order.length; step++) { seen.push(await where()); await page.keyboard.press('Tab'); }
  expect(seen).toEqual(order);
  expect(await where()).toBe('switch');
  // Record actual focus transitions instead of crossing the Playwright boundary after
  // each key. All transitions still have to follow the exact sequence, including both wraps.
  await page.evaluate(() => {
    (window as any).__councilFocusTrail = [] as string[];
    document.addEventListener('focusin', event => {
      const active = event.target as HTMLElement;
      const field = active.closest<HTMLElement>('[data-field]');
      const location = !active.closest('.council-panel') ? `outside:${active.tagName}`
        : active.classList.contains('council-switch') ? 'switch'
        : active.classList.contains('council-new-threads') ? 'new'
        : active.classList.contains('council-criteria-toggle') ? 'criteria'
        : active.matches('.council-inspection > summary') ? 'inspector'
        : active.matches('[data-council-strategy]') ? 'strategy'
        : field?.dataset.field ?? 'unmapped';
      (window as any).__councilFocusTrail.push(location);
    }, true);
  });
  // Prove both directed keyboard edges from every control, including both
  // wraps. Two uninterrupted cycles in each direction additionally guard focus
  // retention without repeating equivalent WebKit keyboard walks 16 times.
  const focusAt = async (at: number) => {
    await page.evaluate(index => {
      const root = document.querySelector<HTMLElement>('.council-panel');
      if (!root) throw new Error('Council panel is missing');
      const controls = [...root.querySelectorAll<HTMLElement>('input:not(:disabled), select:not(:disabled), button:not(:disabled), details > summary')]
        .filter(control => control.tabIndex !== -1 && control.offsetParent !== null);
      if (!controls[index]) throw new Error('Missing Council focus target');
      controls[index].focus();
    }, at);
    expect(await where()).toBe(order[at]);
  };
  for (const at of order.keys()) {
    for (const [key, direction] of [['Tab', 1], ['Shift+Tab', -1]] as const) {
      await focusAt(at);
      await page.evaluate(() => { (window as any).__councilFocusTrail = []; });
      await page.keyboard.press(key);
      const expected = order[(at + direction + order.length) % order.length];
      const visited: string[] = await page.evaluate(() => (window as any).__councilFocusTrail);
      expect(visited).toEqual([expected]);
      expect(await where()).toBe(expected);
    }
  }
  for (const [key, direction] of [['Tab', 1], ['Shift+Tab', -1]] as const) {
    await focusAt(0);
    await page.evaluate(() => { (window as any).__councilFocusTrail = []; });
    for (let step = 0; step < order.length * 2; step++) await page.keyboard.press(key);
    const visited: string[] = await page.evaluate(() => (window as any).__councilFocusTrail);
    const expected = Array.from({ length: order.length * 2 }, (_, step) =>
      order[(direction * (step + 1) + order.length * 2) % order.length]);
    expect(visited).toEqual(expected);
    expect(await where()).toBe('switch');
  }
  expect(await panel(page).locator('.council-new-threads').getAttribute('tabindex')).toBe('0');
  expect(await toggle(page).getAttribute('tabindex')).toBe('0');
});

test('at 900×420 the composer panel fits above its button without scrolling', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 420 });
  await open(page, '/?council');
  // Panel geometry is independent of whether task history has enabled Send.
  // A preview task may show Stop instead of a submit button while still permitting Council settings.
  await button(page).click();
  await expect(panel(page)).toBeVisible();
  expect(await panel(page).evaluate(node => node.scrollHeight <= node.clientHeight)).toBe(true);
});

test('expanded review criteria retain focus and a bounded panel on short screens', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 420 });
  await open(page, '/?council');
  await button(page).click();
  const criteria = panel(page).getByRole('region', { name: 'Task review criteria' });
  await criteria.getByRole('button', { name: 'Review criteria' }).click();
  await expect(criteria.getByLabel('Criteria source')).toBeFocused();
  await criteria.getByLabel('Criteria source').selectOption('user');
  await page.keyboard.press('Tab');
  await expect(criteria.getByLabel('Criterion ID')).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(criteria.getByLabel('Criteria source')).toBeFocused();
  await panel(page).locator('.council-new-threads').focus();
  await page.keyboard.press('Tab');
  await expect(toggle(page)).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(panel(page).locator('.council-new-threads')).toBeFocused();
  expect(await panel(page).evaluate(node => node.getBoundingClientRect().height <= window.innerHeight - 20)).toBe(true);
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
  const [foot, meta] = await panel(page).locator('.council-new').evaluate(node => { const probe = document.createElement('span'); probe.style.fontSize = 'var(--ds-text-meta)'; node.append(probe); const sizes = [getComputedStyle(node).fontSize, getComputedStyle(probe).fontSize]; probe.remove(); return sizes; });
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

test('strategic direct acceptance submits the displayed review revision and rejects stale intent', async ({ page }) => {
  await open(page, '/?council=asking', {}, 0, '', {}, undefined, undefined, undefined, { strategy: 'two_phase' });
  const accept = strip(page).getByRole('button', { name: 'Accept and finish' });
  await expect(accept).toHaveAttribute('data-council-revision', /^\d+$/);
  const displayed = Number(await accept.getAttribute('data-council-revision'));
  await accept.click();
  const reasonDialog = page.getByRole('dialog', { name: 'Accept Council exception' });
  await expect(reasonDialog).toBeVisible();
  await reasonDialog.getByRole('button', { name: 'Cancel' }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__councilAcceptRequests?.length ?? 0)).toBe(0);
  await expect(accept).not.toHaveAttribute('aria-disabled', 'true');
  await accept.evaluate((element, revision) => {
    (element as HTMLElement).dataset.councilRevision = String(revision - 1);
  }, displayed);
  await accept.click();
  await reasonDialog.getByRole('textbox', { name: 'Acceptance reason' }).fill('The user accepts the remaining risk.');
  await reasonDialog.getByRole('button', { name: 'Accept exception' }).click();
  await expect(strip(page).getByRole('alert')).toContainText('review changed');
  await expect(strip(page)).toHaveAttribute('data-state', 'asking');
  await expect.poll(() => page.evaluate(() => (window as any).__councilAcceptRequests?.[0]?.expectedRevision)).toBe(displayed - 1);
  await expect(accept).toHaveAttribute('data-council-revision', String(displayed));
  await accept.click();
  await reasonDialog.getByRole('textbox', { name: 'Acceptance reason' }).fill('The user inspected the current review.');
  await reasonDialog.getByRole('button', { name: 'Accept exception' }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__councilAcceptRequests?.[1]?.expectedRevision)).toBe(displayed);
  await expect.poll(() => page.evaluate(() => (window as any).__councilAcceptRequests?.[1]?.reason)).toBe('The user inspected the current review.');
  await expect(strip(page).locator('.council-strip-state')).toContainText('Accepted');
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

for (const { state, name, value } of [
  { state: '', name: 'Council: Round 2 of 10 · reviewing', value: '' },
  { state: '=asking', name: 'Council needs you', value: 'asking' },
  { state: '=passed', name: /^Council: Passed/, value: 'settled' },
  { state: '=accepted', name: /^Council: Accepted/, value: '' },
] as const) test(`the tray button is settings only: no score badge and correct cue (${state || 'reviewing'})`, async ({ page }) => {
  // Each case used a full navigation already. Use independent fixtures so a
  // slow initial paint in one state cannot consume the next state's budget.
  await open(page, `/?council${state}`);
  await expect(button(page).locator('b')).toHaveCount(0);
  await expect(button(page)).toHaveAccessibleName(name);
  // Test native-derived UI state and a rendered 6px cue, without relying on
  // engine-specific serialization of the ::after empty-string content value.
  const cue = () => button(page).locator('.council-glyph');
  await expect(cue()).toHaveAttribute('data-cue', value);
  await expect.poll(() => cue().evaluate(node => {
    const after = getComputedStyle(node, '::after');
    return after.width === '6px' && after.height === '6px' && after.content !== 'none';
  })).toBe(value !== '');
});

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

test('native local usage coverage keeps missing attempts and estimated billing distinct', async ({ page }) => {
  const summary = { admittedAttempts: 3, observedAttempts: 1, observedTokens: 123,
    pricedAttempts: 1, estimatedApiCostUsd: 0.0123, source: 'local_harness_log', priceSource: 'bundled_litellm' };
  const attempt = { workerId: 'log-a', name: 'Reviewer', lens: 'Security', round: 1, reviewerSource: 'automatic',
    status: 'completed', score: 9.8, abandoned: false, provider: 'codex', model: 'gpt-model',
    attempt: 1, createdAt: 1001, startedAt: 1002, lastUpdatedAt: 1010,
    queueWaitMs: 1, observedSpanMs: 8, tokenCount: null, costAmount: null,
    costCurrency: null, usageProvenance: 'unknown' };
  const inspection = {
    sessionId: 'session-1', cycleStartedAt: 1000, teamRevision: 5,
    status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
    verifiedPass: false, criteria: [], attempts: [attempt,
      { ...attempt, workerId: 'log-b', status: 'queued', score: null },
      { ...attempt, workerId: 'log-c', status: 'queued', score: null }],
    usage: { uniqueAttempts: 3, queueMeasuredAttempts: 0, spanMeasuredAttempts: 0,
      cumulativeQueueWaitMs: null, cumulativeObservedSpanMs: null, settledReviewWindowMs: null,
      tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
    localLogObservations: [{ workerId: 'log-a', provider: 'codex', tokenCount: 123,
      source: 'local_harness_log', estimatedApiCostUsd: 0.0123, priceSource: 'bundled_litellm' }],
    localLogUsage: { root: summary, composed: summary,
      byRoundSource: [
        { round: 1, reviewerSource: 'automatic', usage: summary },
        { round: 2, reviewerSource: 'direct_bot', usage: { ...summary, observedAttempts: 4 } },
      ], children: [] },
  };
  await open(page, '/?council', {}, 0, '', {}, undefined, inspection);
  await button(page).click();
  await panel(page).getByText('Review evidence and usage').click();
  const usage = panel(page).getByRole('region', { name: 'Local reviewer usage logs' });
  await expect(usage).toContainText('Root: 1/3 admitted attempts observed · 123 observed tokens');
  await expect(usage).toContainText('Round 1 · automatic: 1/3 admitted attempts observed');
  await expect(usage).not.toContainText('Round 2 · direct bot');
  await expect(panel(page).locator('.council-usage-totals')).toContainText('Provider tokens unknown');
  await expect(panel(page).locator('.council-usage-totals')).toContainText('Cost unknown');
  // Re-render through the same production inspector with an internally
  // plausible but inconsistent native subtotal. The individual log rows
  // remain valid and must not inherit fabricated token/cost sums.
  const corrupt = await page.evaluate(async data => {
    const { councilInspectionHtml } = await import('/src/council-inspector.ts');
    const native = data.localLogUsage;
    const inflated = { ...native.root, observedTokens: 99999, estimatedApiCostUsd: 98765 };
    const root = councilInspectionHtml({ ...data, localLogUsage: {
      ...native, root: inflated, composed: inflated,
    } });
    const round = councilInspectionHtml({ ...data, localLogUsage: {
      ...native, byRoundSource: [{ round: 1, reviewerSource: 'automatic', usage: inflated }],
    } });
    const retry = councilInspectionHtml({ ...data, attempts: data.attempts.map(attempt =>
      attempt.workerId === 'log-a' ? { ...attempt, attempt: 2 } : attempt),
    });
    return { root, round, retry };
  }, inspection);
  for (const html of [corrupt.root, corrupt.round]) {
    expect(html).not.toContain('99999 observed tokens');
    expect(html).not.toContain('98,770');
    expect(html).not.toContain('98,765');
    expect(html).toContain('123 observed tokens');
    expect(html).toContain('Estimated API cost USD 0.0123');
  }
  expect(corrupt.root).not.toContain('council-local-log-coverage');
  expect(corrupt.round).toContain('council-local-log-coverage');
  expect(corrupt.round).not.toContain('Round 1 · automatic: 1/3 admitted attempts observed');
  // Native scopes reject retries; the display must not attribute ambiguous local
  // logs to a reused worker identity, even if the supplied totals agree.
  expect(corrupt.retry).not.toContain('123 observed tokens');
  expect(corrupt.retry).not.toContain('Estimated API cost USD 0.0123');
  expect(corrupt.retry).not.toContain('council-local-log-coverage');
  expect(corrupt.retry).toContain('Local usage unavailable for current reviewers.');
  expect(corrupt.retry).toContain('Native attempts: 3');
});
