import { expect, test, type Locator, type Page } from '@playwright/test';
import type { CouncilUsageRecord, TeamConfig, TeamSnapshot, TeamWorker } from '../src/architect-types';
import type { Message } from '../src/types';

type View = 'conversation' | 'board';
const errors = new WeakMap<Page, string[]>();
const setup = (page: Page) => page.getByRole('dialog').filter({ has: page.getByRole('heading', { name: 'Architect & workers', exact: true }) });
/** The Team button opens No team · Cheap · Balanced · Best; a team on carries `data-on`. */
const trigger = (page: Page) => page.locator('#team-trigger');
async function pickTeam(page: Page, kind: string): Promise<void> {
  await trigger(page).click();
  await page.getByRole('menuitemradio', { name: kind, exact: true }).click();
  await expect(page.getByRole('menuitemradio', { name: kind, exact: true })).toBeHidden();
}
const panel = (page: Page) => page.getByRole('dialog', { name: 'Workers', exact: true });
// The team's panel opens from the action dock's Agents item.
const openWorkers = (page: Page) => page.locator('#agents-toggle');
const row = (page: Page, id: string) => panel(page).locator(`.architect-worker-row[data-worker-id="${id}"]`);
const live = (page: Page) => panel(page).locator('.architect-worker-live');
const transcript = (page: Page) => page.getByRole('log', { name: 'Conversation', exact: true });
const calls = (page: Page, command: string) => page.evaluate(command => (window as any).__architectTest.calls.filter((call: any) => call.command === command), command);

const config = (): TeamConfig => ({
  workers: [
    { id: 'builder', name: 'Builder', provider: 'codex', model: 'gpt-6-astra', reasoningEffort: 'high' },
    { id: 'reviewer', name: 'Reviewer', provider: 'claude', model: 'sonnet', reasoningEffort: 'medium' },
  ],
  maxParallel: 2, maxRounds: 4, maxAssignments: 8, workspace: 'shared', summaryLimit: 1800,
});
const worker = (id: string, changes: Partial<TeamWorker> = {}): TeamWorker => ({
  ...config().workers[id === 'build' ? 0 : 1], id, profileId: id === 'build' ? 'builder' : 'reviewer',
  sessionId: `worker-${id}`, status: 'running', assignment: `Complete the ${id} assignment.`,
  summary: '', dependsOn: [], files: [], attempt: 1, createdAt: 1_800_000_000_000, updatedAt: 1_800_000_000_001,
  ...changes,
});
const team = (sessionId: string, changes: Partial<TeamSnapshot> = {}): TeamSnapshot => ({
  sessionId, config: config(), status: 'running', round: 1, revision: 1,
  workers: [worker('build'), worker('review')], updatedAt: 1_800_000_000_001, ...changes,
});
const userJson = '{"workers":[{"name":"Keep this user JSON","status":"ready"}]}';
const coordinationHistory = (sessionId: string): Message[] => [
  { id: 601, sessionId, role: 'user', content: userJson, createdAt: 1000 },
  { id: 602, sessionId, role: 'assistant', content: 'I will coordinate the requested work.', createdAt: 2000 },
  { id: 603, sessionId, role: 'coordination', coordinationKind: 'worker_update', content: 'Checking worker updates', createdAt: 3000 },
  { id: 604, sessionId, role: 'assistant', content: 'The worker completed the search implementation.', createdAt: 4000 },
  { id: 605, sessionId, role: 'changes', content: '', createdAt: 4000, turnChanges: { attributed: true, id: 'worker-update-files', files: [{ path: 'src/search.ts', status: 'added', additions: 12, deletions: 0 }], additions: 12, deletions: 0, truncated: false, concurrent: false } },
  { id: 606, sessionId, role: 'coordination', coordinationKind: 'worker_review', content: 'Reviewing worker results', createdAt: 5000 },
  { id: 607, sessionId, role: 'assistant', content: 'The review passed and the task is ready.', createdAt: 6000 },
  { id: 608, sessionId, role: 'changes', content: '', createdAt: 6000, turnChanges: { attributed: true, id: 'worker-review-files', files: [{ path: 'src/search.test.ts', status: 'added', additions: 5, deletions: 0 }], additions: 5, deletions: 0, truncated: false, concurrent: false } },
] as Message[];

test.afterEach(async ({ page }) => { expect(errors.get(page) ?? []).toEqual([]); });

// Local fixture hooks drive the actual UI event handlers without calling a model.
async function installArchitect(page: Page, snapshots: Record<string, TeamSnapshot> = {}, taskMessages: Record<string, Message[]> = {}, waitForHistory = true): Promise<void> {
  const runtimeErrors: string[] = []; errors.set(page, runtimeErrors);
  // WebKit reports a height change made before paint (a live reply growing) as an error; nothing is lost, the rest arrive next frame.
  page.on('pageerror', error => { if (!error.message.startsWith('ResizeObserver loop')) runtimeErrors.push(error.message); });
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch(); const source = await response.text();
    const marker = /async function invoke\(command, args\) \{/;
    expect(source).toMatch(marker);
    await route.fulfill({ response, body: source.replace(marker, `async function invoke(command, args) {
      window.__architectTest ??= {
        calls: [], snapshots: ${JSON.stringify(snapshots)}, taskMessages: ${JSON.stringify(taskMessages)}, histories: {}, messages: {}, subagents: {}, hold: {}, release: {}, failures: {},
        publish(snapshot) {
          this.snapshots[snapshot.sessionId] = structuredClone(snapshot);
          emit('architect-event', structuredClone(snapshot));
        },
        event(event) { agent(structuredClone(event)); },
        publishOverlay(target) { emit('overlay-open-task', structuredClone(target)); },
        refresh() { emit('sessions-changed', {}); },
      };
      const fixture = window.__architectTest;
      fixture.calls.push({ command, args: structuredClone(args) });
      if (command === 'turn_change_diff' && fixture.diffs) {
        const diff = fixture.diffs[args.changeId + ':' + args.path];
        if (!diff) throw new Error('No saved diff for this run.');
        return { path: args.path, patch: diff, binary: false, truncated: false };
      }
      if (command === 'get_messages' && fixture.messagesDelay) await new Promise(resolve => setTimeout(resolve, fixture.messagesDelay));
      if (fixture.failures[command]) throw new Error(fixture.failures[command]);
      if (command === 'get_messages' && Object.hasOwn(fixture.taskMessages, args.sessionId)) {
        // With pageSize set, pages work as the app's do: the newest pageSize messages before beforeId.
        const all = fixture.taskMessages[args.sessionId].filter(message => !args.beforeId || message.id < args.beforeId);
        const size = window.__pageSize ?? all.length;
        return { messages: structuredClone(all.slice(-size)), hasOlder: all.length > size };
      }
      if (command === 'architect_get' && Object.hasOwn(fixture.snapshots, args.sessionId)) {
        const value = structuredClone(fixture.snapshots[args.sessionId]);
        if (fixture.hold[args.sessionId]) await new Promise(resolve => { (fixture.release[args.sessionId] ??= []).push(resolve); });
        return value;
      }
      if (command === 'architect_worker_messages' && Object.hasOwn(fixture.histories, args.sessionId + ':' + args.workerId)) {
        const key = args.sessionId + ':' + args.workerId;
        const value = structuredClone(fixture.histories[key]);
        if (value.paginated) {
          const eligible = value.messages.filter(message => !args.beforeId || message.id < args.beforeId);
          value.messages = eligible.slice(-100); value.hasOlder = eligible.length > 100;
        }
        const holdKey = args.beforeId && fixture.hold[key + ':older'] ? key + ':older' : key;
        if (fixture.hold[holdKey]) await new Promise(resolve => { (fixture.release[holdKey] ??= []).push(resolve); });
        return value;
      }
      if (command === 'get_message_content') {
        const message = Object.values(fixture.histories).flatMap(history => history.messages).find(message => message.sessionId === args.sessionId && message.id === args.messageId);
        if (message) return message.content;
      }
      if (command === 'architect_team_messages' && Object.hasOwn(fixture.messages, args.sessionId)) return structuredClone(fixture.messages[args.sessionId]);
      if (command === 'list_subagents' && Object.hasOwn(fixture.subagents, args.sessionId)) return structuredClone(fixture.subagents[args.sessionId]);
    `) });
  });
  await page.goto('/');
  await page.locator('.task-item[data-id="session-2"]').click();
  await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-2');
  // The task ID is rendered before its team loads; wait for the final composer
  // so a pending task load cannot replace the popover's anchor during the click.
  if (waitForHistory) await expect(transcript(page).getByText('Loading conversation…', { exact: true })).toBeHidden();
}

async function selectTask(page: Page, id: string, view: View = 'conversation'): Promise<void> {
  await page.locator(view === 'board' ? `[data-action="board-open"][data-id="${id}"]` : `.task-item[data-id="${id}"]`).click();
}

async function publish(page: Page, snapshot: TeamSnapshot): Promise<void> {
  await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), snapshot);
}

async function nextPaint(page: Page): Promise<void> {
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
}

/** Team mode is one menu pick: the task's model leads and Panda Router (or the lead) picks worker models. */
async function saveDefaultTeam(page: Page): Promise<void> {
  await pickTeam(page, 'Balanced team');
  await expect(trigger(page)).toHaveAttribute('data-on', '');
  await expect(openWorkers(page)).toBeVisible();
}

async function chooseModel(page: Page, button: string, provider: string, model: string): Promise<void> {
  await setup(page).getByRole('button', { name: button, exact: true }).click();
  await page.getByRole('dialog', { name: 'Harness and model', exact: true }).getByRole('button', { name: `${provider} · ${model}`, exact: true }).click();
  await expect(page.getByRole('dialog', { name: 'Harness and model', exact: true })).toBeHidden();
  await expect(setup(page)).toBeVisible();
  await expect(setup(page).getByRole('button', { name: button, exact: true })).toContainText(model);
}

async function seedHistory(page: Page, sessionId: string, workerId: string, text = ''): Promise<void> {
  await page.evaluate(({ sessionId, workerId, text }) => {
    (window as any).__architectTest.histories[sessionId + ':' + workerId] = {
      messages: text ? [{ id: 101, sessionId: `worker-${workerId}`, role: 'assistant', content: text, createdAt: 1_800_000_000_001 }] : [], hasOlder: false,
    };
  }, { sessionId, workerId, text });
}

async function workerSurface(element: Locator) {
  return element.evaluate(node => {
    const style = getComputedStyle(node);
    const canvas = document.createElement('canvas'); canvas.width = canvas.height = 1;
    const context = canvas.getContext('2d')!;
    context.fillStyle = style.backgroundColor; context.fillRect(0, 0, 1, 1);
    return { color: style.backgroundColor, alpha: context.getImageData(0, 0, 1, 1).data[3] / 255,
      image: style.backgroundImage, blur: style.backdropFilter || style.getPropertyValue('-webkit-backdrop-filter') };
  });
}

test.describe('architect teams', () => {
  test('a higher-revision event from an earlier Council cycle cannot replace the current ledger', async ({ page }) => {
    const currentCycle = 200, rootId = `session-2:${currentCycle}`;
    const finding = (id: string, cycleId: string, summary: string) => ({
      id, cycleId, roundId: `${cycleId}:1`, seatId: 'review', artifactDigest: `artifact-${id}`,
      criterionId: 'security', severity: 'high' as const, category: 'Security', summary, evidenceRefs: [], locationStatus: 'missing' as const,
    });
    const current = team('session-2', {
      status: 'completed', revision: 20, councilSince: currentCycle,
      config: { ...config(), council: { target: 9.5, maxRounds: 10, reviewers: 0 } },
      councilStatus: { state: 'passed', round: 1, lowest: 9.5, target: 9.5, stale: false },
      workers: [worker('review', { status: 'completed', council: { round: 1, lens: 'Security', score: 9.5 }, reviewerBinding: { councilCycleId: rootId } })],
      councilFindings: [finding('current-finding', rootId, 'Current-cycle finding.')], councilFindingDispositions: [], councilChildReceipts: [], councilReviewReceipts: [], councilUsage: [],
    });
    // The history is independent of the Council event being verified; do not wait on its fixture load.
    await installArchitect(page, { 'session-2': current }, {}, false);
    await openWorkers(page).click();
    const summary = panel(page).locator('.council-summary');
    await expect(summary).toContainText('Current-cycle finding.');
    const delayed = { ...current, revision: 99, councilSince: 100, councilFindings: [finding('old-finding', 'session-2:100', 'Earlier-cycle finding.') ] };
    await publish(page, delayed);
    await nextPaint(page);
    await expect(summary).toContainText('Current-cycle finding.');
    await expect(summary).not.toContainText('Earlier-cycle finding.');
  });

  for (const theme of ['light', 'dark'] as const) for (const view of ['conversation', 'board'] as const) {
    test(`workers are one solid surface and keep detail sharp in ${theme} ${view}`, async ({ page, browserName }) => {
      await page.setViewportSize({ width: 1280, height: 820 });
      await page.addInitScript(theme => {
        localStorage.setItem('pandacode.theme', theme);
        localStorage.setItem('pandacode.wallpaperPreferences', JSON.stringify({ version: 3, enabled: true, visibility: 35, pinned: 'mon-morning' }));
      }, theme);
      await installArchitect(page, { 'session-2': team('session-2') });
      await seedHistory(page, 'session-2', 'build', '**Search is ready.** The index now reuses its cached entries.\n\n```ts\nconst index = cachedIndex;\n```');
      if (view === 'board') { await page.getByRole('button', { name: /^Workspace view: / }).click(); await page.getByRole('menuitemradio', { name: 'Board', exact: true }).click(); await selectTask(page, 'session-2', view); }
      await expect(page.locator('.workspace')).toHaveAttribute('data-wallpaper', 'mon-morning');
      await openWorkers(page).click();
      await expect(panel(page)).toBeVisible();
      await expect(panel(page)).toHaveCSS('opacity', '1'); await expect(panel(page)).toHaveCSS('filter', 'none');
      // The Agents flyout around the panel is the app's glass: translucent over a blur, with no gradient or border.
      const material = await workerSurface(page.locator('#agents-flyout'));
      expect(material.alpha).toBeLessThan(1); expect(material.image).toBe('none');
      expect(material.blur).toContain('blur');
      await expect(panel(page)).toHaveCSS('border-top-color', 'rgba(0, 0, 0, 0)');
      const normalRow = await row(page, 'build').evaluate(node => getComputedStyle(node).backgroundColor);
      await row(page, 'build').hover();
      await expect(row(page, 'build')).not.toHaveCSS('background-color', normalRow);
      await expect(row(page, 'build').locator('strong')).toBeVisible();
      await page.screenshot({ path: `/private/tmp/pandacode-workers-frost-${browserName}-${theme}-${view}-list.png`, animations: 'disabled' });
      await row(page, 'build').click();
      const detail = panel(page).locator('.architect-worker-message > div').first();
      await expect(detail).toContainText('Search is ready.');
      await expect(detail).toHaveCSS('filter', 'none'); await expect(detail).toHaveCSS('opacity', '1');
      expect(await workerSurface(page.locator('#agents-flyout'))).toEqual(material);
      expect(await panel(page).evaluate(node => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
      await page.screenshot({ path: `/private/tmp/pandacode-workers-frost-${browserName}-${theme}-${view}-detail.png`, animations: 'disabled' });
      // Both accessibility preferences must remove translucency even while a detail is open.
      const preferences = browserName === 'chromium' ? ['prefers-contrast', 'prefers-reduced-transparency'] : ['prefers-contrast'];
      const cdp = browserName === 'chromium' ? await page.context().newCDPSession(page) : null;
      for (const name of preferences) {
        if (cdp) await cdp.send('Emulation.setEmulatedMedia', { features: [{ name, value: name === 'prefers-contrast' ? 'more' : 'reduce' }] });
        else await page.emulateMedia({ contrast: 'more' });
        await expect(page.locator('.workspace')).not.toHaveAttribute('data-wallpaper');
        await expect(panel(page)).toBeVisible(); await expect(detail).toContainText('Search is ready.');
        const accessible = await workerSurface(page.locator('#agents-flyout'));
        expect(accessible.alpha).toBe(1); expect(accessible.blur).toBe('none'); expect(accessible.image).toBe('none');
        if (cdp) await cdp.send('Emulation.setEmulatedMedia', { features: [] });
        else await page.emulateMedia({ contrast: 'no-preference' });
        await expect(page.locator('.workspace')).toHaveAttribute('data-wallpaper', 'mon-morning');
        expect(await workerSurface(page.locator('#agents-flyout'))).toEqual(material);
      }
      await cdp?.detach();
    });
  }

  test('a team held for a usage limit reads as limited, not working, until it is lifted', async ({page}) => {
    const heldUntil = Date.now() + 4 * 3_600_000;
    const held = team('session-2', { status: 'waiting', workers: [worker('build', { status: 'completed' })], error: "The lead's turn failed: limit hit PandaCode tries again, and workers keep running.", leadFailure: { error: 'limit hit', heldUntil } });
    await installArchitect(page, {'session-2':held});
    await page.evaluate(until => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'limited', text: 'Usage limit reached', data: { resetsAt: until } }), heldUntil);
    const taskRow = page.locator('#task-row-session-2');
    await expect(taskRow.locator('.task-indicator.limited')).toBeAttached();
    await expect(taskRow.locator('.task-indicator.running')).toHaveCount(0);
    const banner = page.locator('.limit-banner');
    await expect(banner).toContainText('Usage limit reached');
    await expect(banner.locator('.limit-resume-switch')).toHaveCount(0);
    await expect(page.locator('.stop-button')).toBeVisible();
    await openWorkers(page).click();
    await expect(panel(page).locator('.architect-panel-summary')).toContainText('Usage limit, resumes at');
    await expect(panel(page).locator('.architect-panel-error')).toBeHidden();
    await banner.getByRole('button', { name: 'Continue now' }).click();
    await expect.poll(() => calls(page, 'clear_usage_limit').then(list => list.length)).toBe(1);
    await expect(banner).toHaveCount(0);
    await expect(panel(page).locator('.architect-panel-summary')).toHaveText('Architect is working…');
    const error = panel(page).locator('.architect-panel-error');
    await expect(error).toContainText('tries again');
    await expect(error).toHaveClass(/is-notice/);
    await expect(taskRow.locator('.task-indicator.running')).toBeAttached();
  });

  test('a paused team with a future heldUntil never promises a resume', async ({page}) => {
    const heldUntil = Date.now() + 3_600_000;
    await installArchitect(page, {'session-2':team('session-2', { status: 'paused', workers: [worker('build', { status: 'completed' })], error: 'Team paused.', leadFailure: { error: 'limit hit', heldUntil } })});
    await openWorkers(page).click();
    await expect(panel(page).locator('.architect-panel-summary')).toHaveText('Paused');
  });

  test('a worker still running keeps a held team working', async ({page}) => {
    const heldUntil = Date.now() + 3_600_000;
    await installArchitect(page, {'session-2':team('session-2', { status: 'waiting', workers: [worker('build')], leadFailure: { error: 'limit hit', heldUntil } })});
    await page.evaluate(until => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'limited', text: 'Usage limit reached', data: { resetsAt: until } }), heldUntil);
    await expect(page.locator('#task-row-session-2 .task-indicator.running')).toBeAttached();
    await expect(page.locator('.limit-banner')).toHaveCount(0);
  });

  test('worker messages expose forks and copy original saved or streaming Markdown', async ({page}) => {
    await page.addInitScript(() => {
      Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async (text:string) => { (window as any).__copiedMessage = text; }}});
    });
    await installArchitect(page, {'session-2':team('session-2')});
    const saved = '**Worker result**\n\n```ts\nconst count = 2;\n```';
    await seedHistory(page,'session-2','build',saved);
    await openWorkers(page).click(); await row(page,'build').click();
    const message = panel(page).locator('.architect-worker-message[data-message-id="101"]');
    await expect(message).toContainText('Worker result');
    await expect(message.getByRole('button',{name:'Fork from here'})).toHaveAttribute('data-message-session','worker-build');
    await message.getByRole('button',{name:'Copy message',exact:true}).click();
    await expect.poll(() => page.evaluate(() => (window as any).__copiedMessage)).toBe(saved);
    expect((await calls(page,'get_message_content')).at(-1).args).toEqual({sessionId:'worker-build',messageId:101});
    await page.evaluate(() => (window as any).__architectTest.event({sessionId:'worker-build',kind:'text',text:'**Still verifying** the worker result.'}));
    await expect(live(page)).toContainText('Still verifying');
    const actions = panel(page).locator('.architect-live-actions');
    await actions.getByRole('button',{name:'Copy message',exact:true}).click();
    await expect.poll(() => page.evaluate(() => (window as any).__copiedMessage)).toBe('**Still verifying** the worker result.');
    await expect(actions.getByRole('button',{name:'Fork from here'})).toHaveCount(0);
  });

  test('loads A2A messages on demand and keeps coordination separate from worker transcripts', async ({ page }) => {
    const snapshot = team('session-2');
    await installArchitect(page, { 'session-2': snapshot }); await seedHistory(page, 'session-2', 'build');
    await page.evaluate(() => { (window as any).__architectTest.messages['session-2'] = { messages: [
      { id: 1, sender: 'build', recipient: 'review', message: 'Please check <script>unsafe()</script> in the fixture.', createdAt: 1_800_000_000_001 },
    ], nextCursor: 1, hasMore: false }; });
    await openWorkers(page).click();
    expect(await calls(page, 'architect_team_messages')).toHaveLength(0);
    const messages = panel(page).locator('.team-messages');
    await messages.locator('summary').click();
    await expect(messages).toContainText('Builder → Reviewer');
    await expect(messages).toContainText('<script>unsafe()</script>');
    await expect(messages.locator('script')).toHaveCount(0);
    await page.evaluate(() => { (window as any).__messageNode = document.querySelector('[data-team-message-id="1"]'); });
    await row(page, 'build').click(); await expect(messages).toBeHidden();
    await expect(panel(page).locator('.architect-worker-detail')).not.toContainText('unsafe');
    await panel(page).getByRole('button', { name: 'Back to workers', exact: true }).click();
    await expect(messages).toBeVisible();
    expect(await calls(page, 'architect_team_messages')).toHaveLength(1);
    snapshot.revision++;
    await page.evaluate(() => { (window as any).__architectTest.messages['session-2'] = { messages: [
      { id: 2, sender: 'review', recipient: 'architect', message: 'Reviewed the fixture; ready to proceed.', createdAt: 1_800_000_001_000 },
    ], nextCursor: 2, hasMore: false }; });
    await publish(page, snapshot);
    await expect(messages).toContainText('Reviewer → Architect');
    await expect(messages.locator('li')).toHaveCount(2);
    expect((await calls(page, 'architect_team_messages')).at(-1).args.afterId).toBe(1);
    expect(await page.evaluate(() => (window as any).__messageNode === document.querySelector('[data-team-message-id="1"]'))).toBe(true);
  });

  test('shows durable worker checkpoints without replacing the expanded detail while progress changes', async ({ page }) => {
    const snapshot = team('session-2');
    snapshot.workers[0].checkpoint = { summary: 'Implemented the search index.', nextSteps: 'Verify keyboard navigation.', blocker: null, updatedAt: 1_800_000_000_001 };
    await installArchitect(page, { 'session-2': snapshot });
    await seedHistory(page, 'session-2', 'build'); await seedHistory(page, 'session-2', 'review');
    await openWorkers(page).click(); await row(page, 'build').click();
    const checkpoint = panel(page).locator('.architect-worker-checkpoint');
    await expect(checkpoint).toBeVisible(); await checkpoint.locator('summary').click();
    await expect(checkpoint).toContainText('Implemented the search index.');
    await expect(checkpoint).toContainText('Verify keyboard navigation.');
    await page.evaluate(() => { (window as any).__checkpointNode = document.querySelector('.architect-worker-checkpoint'); });
    snapshot.revision++; snapshot.workers[0].checkpoint = { summary: 'Keyboard navigation verified.', nextSteps: 'Complete the review.', blocker: 'Waiting for an API key.', updatedAt: 1_800_000_001_000 };
    await publish(page, snapshot);
    await expect(checkpoint).toContainText('Keyboard navigation verified.');
    await expect(checkpoint).toContainText('Waiting for an API key.');
    await expect(checkpoint).toHaveAttribute('open', '');
    expect(await page.evaluate(() => (window as any).__checkpointNode === document.querySelector('.architect-worker-checkpoint'))).toBe(true);
    await panel(page).getByRole('button', { name: 'Back to workers', exact: true }).click(); await row(page, 'review').click();
    await expect(checkpoint).toBeHidden();
  });

  test('a parked worker only waits on sub-workers while its team runs', async ({ page }) => {
    const snapshot = team('session-2', { workers: [worker('build', { status: 'parked' }), worker('review', { status: 'running', parentWorker: 'build' })] });
    await installArchitect(page, { 'session-2': snapshot });
    await seedHistory(page, 'session-2', 'build');
    await openWorkers(page).click();
    await expect(row(page, 'build')).toContainText('Waiting on sub-workers');
    for (const status of ['failed', 'paused'] as const) {
      snapshot.revision++; snapshot.status = status; snapshot.workers[1].status = 'failed';
      await publish(page, snapshot);
      await expect(row(page, 'build')).toContainText('Paused');
      await expect(row(page, 'build')).not.toContainText('Waiting on sub-workers');
      await expect(row(page, 'build').locator('.architect-worker-glyph')).toHaveAttribute('data-glyph', 'idle');
      await expect(panel(page).getByRole('button', { name: 'Resume team', exact: true })).toBeVisible();
    }
    await row(page, 'build').click();
    await expect(panel(page).locator('.architect-worker-meta')).toContainText('Paused');
    await expect(panel(page).locator('.architect-worker-meta')).not.toContainText('Waiting on sub-workers');
  });

  test('explains queued workers and updates the expanded detail without remounting', async ({ page, browserName }) => {
    const snapshot = team('session-2', {
      workers: [worker('build', { files: ['src'] }), worker('review', { status: 'queued', dependsOn: ['build'], files: ['src/review.ts'] })],
    });
    await installArchitect(page, { 'session-2': snapshot });
    await seedHistory(page, 'session-2', 'review');
    await openWorkers(page).click();
    await expect(row(page, 'review')).toContainText('Waiting for a dependency');
    await row(page, 'review').click();
    const detail = panel(page).locator('.architect-worker-detail');
    const reason = detail.locator('.architect-worker-queue');
    await expect(reason).toHaveText('Waiting for a dependency');
    await detail.locator('.architect-assignment summary').click();
    await page.evaluate(() => {
      (window as any).__queueDetail = document.querySelector('.architect-worker-detail');
      (window as any).__queueAssignment = document.querySelector('.architect-assignment');
    });
    snapshot.revision++; snapshot.config.maxParallel = 1; snapshot.workers[1].dependsOn = [];
    await publish(page, snapshot);
    await expect(reason).toHaveText('Waiting for an available worker slot');
    await expect(detail.locator('.architect-assignment')).toHaveAttribute('open', '');
    expect(await page.evaluate(() => (window as any).__queueDetail === document.querySelector('.architect-worker-detail')
      && (window as any).__queueAssignment === document.querySelector('.architect-assignment'))).toBe(true);
    await panel(page).getByRole('button', { name: 'Back to workers', exact: true }).click();
    await expect(row(page, 'review')).toContainText('Waiting for an available worker slot');
    snapshot.revision++; snapshot.config.maxParallel = 0;
    await publish(page, snapshot);
    await expect(row(page, 'review')).toContainText('Waiting for Builder to finish editing shared files');
    await row(page, 'review').click();
    await expect(reason).toHaveText('Waiting for Builder to finish editing shared files');
    await expect(reason).toHaveCSS('white-space', 'nowrap');
    await page.screenshot({ path: `/private/tmp/pandacode-worker-queue-${browserName}.png`, animations: 'disabled' });
    snapshot.revision++; snapshot.workers[1].status = 'running'; snapshot.workers[1].readOnly = true;
    await publish(page, snapshot);
    await expect(reason).toBeHidden();
    await expect(detail.locator('.architect-worker-meta')).toContainText('Read only');
    await expect(detail.locator('.architect-worker-meta')).toContainText('Working');
  });

  test('starts a configured team once and pauses, resumes and stops its hidden workers', async ({ page }) => {
    await page.clock.install();
    await installArchitect(page);
    await saveDefaultTeam(page);
    const visibleTasks = await page.locator('.task-item').count();
    await page.clock.pauseAt(await page.evaluate(() => Date.now() + 1000));
    await page.locator('#prompt').fill('Build the feature and independently review it.');
    await page.locator('#prompt').press('Enter');
    await expect.poll(() => calls(page, 'architect_start')).toHaveLength(1);
    expect(await calls(page, 'send_message')).toHaveLength(0);
    await openWorkers(page).click();
    await page.clock.runFor(250);
    await expect(panel(page).locator('.architect-worker-row')).toHaveCount(2);
    await expect(panel(page).locator('.architect-panel-count')).toHaveText('2 workers');
    await expect(page.locator('.task-item')).toHaveCount(visibleTasks);
    await expect(panel(page).getByRole('button', { name: 'Pause team', exact: true })).toBeVisible();
    await panel(page).getByRole('button', { name: 'Pause team', exact: true }).click();
    await expect(panel(page).locator('.architect-panel-summary')).toContainText('Paused');
    await expect(panel(page).getByRole('button', { name: 'Resume team', exact: true })).toBeVisible();
    await page.clock.runFor(5000);
    await expect(panel(page).locator('.architect-panel-summary')).toContainText('Paused');
    await panel(page).getByRole('button', { name: 'Resume team', exact: true }).click();
    await expect(panel(page).locator('.architect-panel-summary')).toHaveText('Architect is working…');
    await page.clock.runFor(250);
    await panel(page).getByRole('button', { name: 'Stop team', exact: true }).click();
    await expect(panel(page).getByRole('button', { name: 'Pause team', exact: true })).toBeHidden();
    await expect(panel(page).locator('.architect-panel-summary')).toContainText('Paused');
    await expect(panel(page).locator('.architect-panel-error')).toContainText('Team stopped');
    await expect(panel(page).locator('.architect-worker-row[data-status="stopped"]')).toHaveCount(2);
    await expect(page.locator('#prompt')).toBeEnabled();
    expect((await calls(page, 'architect_control')).map((call: any) => call.args)).toEqual([
      { sessionId: 'session-2', action: 'pause' }, { sessionId: 'session-2', action: 'resume' }, { sessionId: 'session-2', action: 'stop' },
    ]);
    await panel(page).getByRole('button', { name: 'Resume team', exact: true }).click();
    await page.clock.runFor(8000);
    await expect(panel(page).locator('.architect-panel-summary')).toContainText('Ready for review');
    await expect(panel(page).locator('.architect-worker-row[data-status="completed"]')).toHaveCount(2);
    await expect(transcript(page)).toContainText('Sample architect review');
    await expect(page.locator('#prompt')).toBeEnabled();
    await panel(page).getByRole('button', { name: 'Close workers', exact: true }).click();
    await page.getByRole('button', { name: /^Workspace view: / }).click(); await page.getByRole('menuitemradio', { name: 'Board', exact: true }).click();
    await expect(page.locator('[data-action="board-open"]')).toHaveCount(visibleTasks);
  });

  test('turns on an automatic team led by the selected model and explains it in a tooltip', async ({ page }) => {
    await installArchitect(page);
    const picker = page.getByRole('button', { name: /^Model: / });
    const lead = (await picker.textContent())!;
    await trigger(page).hover();
    const tip = page.getByRole('tooltip');
    await expect(tip).toContainText('Team: off.');
    await expect(tip).toContainText('Your model leads');
    await expect(tip).toContainText('Name workers in your prompt');
    await expect(trigger(page)).toHaveAttribute('aria-description', /^Team: off\. Your model leads/);
    await saveDefaultTeam(page);
    await expect(setup(page)).toHaveCount(0);
    const args = (await calls(page, 'architect_configure')).at(-1).args;
    expect(args).toMatchObject({ sessionId: 'session-2', architect: null, profileId: null, config: { auto: true, workspace: 'shared' } });
    // The roster lists installed models the lead may choose from; it is never hand-built.
    expect(args.config.workers.length).toBeGreaterThan(0);
    expect(new Set(args.config.workers.map((worker: any) => worker.id)).size).toBe(args.config.workers.length);
    await expect(page.locator('[data-team-model-label]')).toBeHidden();
    await expect(picker).toHaveText(lead);
    await expect(page.locator('#toast')).toBeHidden();
    // The model picker keeps choosing the lead's own model, not a team setup.
    await picker.click();
    await expect(page.getByRole('dialog', { name: 'Harness and model', exact: true })).toBeVisible();
    await expect(setup(page)).toHaveCount(0);
  });

  test('turns the team off again and returns the task to its single agent', async ({ page }) => {
    await installArchitect(page);
    await saveDefaultTeam(page);
    await pickTeam(page, 'No team');
    await expect(openWorkers(page)).toBeHidden();
    await expect(trigger(page)).not.toHaveAttribute('data-on');
    await expect(page.locator('[data-team-model-label]')).toBeHidden();
    expect((await calls(page, 'architect_configure')).at(-1).args).toMatchObject({ sessionId: 'session-2', config: null, profileId: null });
    await page.reload(); await selectTask(page, 'session-2');
    await expect(openWorkers(page)).toBeHidden();
    await expect(page.locator('#prompt')).toBeEnabled();
  });


  test('keeps autonomous goals separate from a configured architect team', async ({ page }) => {
    await installArchitect(page); await saveDefaultTeam(page);
    await page.locator('#prompt').fill('/goal '); await page.locator('#prompt').press('Enter');
    const goal = page.getByRole('dialog').filter({ has: page.getByRole('heading', { name: 'Goal', exact: true }) });
    await expect(goal).toBeVisible();
    await goal.getByRole('textbox', { name: 'Goal objective', exact: true }).fill('This goal must use a separate task.');
    await goal.getByRole('button', { name: 'Start goal', exact: true }).click();
    await expect(goal).toContainText('Goals and architect teams need separate tasks.');
    expect((await calls(page, 'task_goal')).map((call: any) => call.args.request.action)).toEqual(['get', 'set']);
    expect(await calls(page, 'architect_start')).toHaveLength(0);
    expect(await calls(page, 'send_message')).toHaveLength(0);
  });

  test('keeps a live architect turn in order around the worker lines it spawned', async ({ page }) => {
    const done = [worker('build', { status: 'completed' }), worker('review', { status: 'completed' })];
    await installArchitect(page, { 'session-2': team('session-2', { workers: [] }) }, { 'session-2': [
      { id: 301, sessionId: 'session-2', role: 'user', content: 'Build search and review it.', createdAt: 2000 },
    ] as Message[] });
    const tool = (id: string, name: string) => page.evaluate(tool => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'tool', text: '', tool }),
      { id, name, status: 'completed', input: '', output: 'Done.' });
    await tool('read-plan', 'Read');
    await tool('dispatch', 'mcp__pandacode_architect__pandacode_dispatch_workers');
    await publish(page, team('session-2', { status: 'completed', workers: done }));
    await tool('verify', 'Bash');
    const order = () => transcript(page).evaluate(root => {
      const all = [...root.querySelectorAll('[data-tool-key], .team-progress-worker')];
      const index = (selector: string) => all.indexOf(root.querySelector(selector)!);
      return ['[data-tool-key="tool:read-plan"]', '[data-tool-key="tool:dispatch"]', '.team-progress-worker[data-worker-id="build"]', '.team-progress-worker[data-worker-id="review"]', '[data-tool-key="tool:verify"]'].map(index);
    });
    await transcript(page).locator('.team-progress-toggle').click();
    await expect(transcript(page).locator('.team-progress-worker[data-worker-id="review"]')).toBeVisible();
    await expect(transcript(page).locator('[data-tool-key="tool:verify"]')).toBeAttached();
    // In order and all present; the sample thread's rows may still sit above them for a moment.
    await expect.poll(async () => {
      const rows = await order();
      return rows[0] >= 0 && rows.every((row, index) => row === rows[0] + index);
    }).toBe(true);
  });

  test('keeps earlier workers above a resumed coordination turn', async ({ page }) => {
    const earlier = [worker('build', { status: 'completed', createdAt: 2500 }), worker('review', { status: 'completed', createdAt: 2500 })];
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: earlier }) }, { 'session-2': [
      { id: 301, sessionId: 'session-2', role: 'user', content: 'Build search and review it.', createdAt: 2000 },
      { id: 302, sessionId: 'session-2', role: 'assistant', content: 'Delegated to the workers.', createdAt: 3000 },
    ] as Message[] });
    await expect(transcript(page).locator('.team-progress-worker[data-worker-id="build"]')).toBeAttached();
    // Workers settled; PandaCode resumes the architect before the coordination message loads.
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'tool', text: '', tool: { id: 'review-diff', name: 'Bash', status: 'running', input: 'git diff', output: '' } }));
    const later = transcript(page).locator('[data-tool-key="tool:review-diff"]');
    await expect(later).toBeAttached();
    expect(await transcript(page).locator('.team-progress-worker[data-worker-id="review"]').evaluate((row, tool) => Boolean(row.compareDocumentPosition(tool!) & Node.DOCUMENT_POSITION_FOLLOWING), await later.elementHandle())).toBe(true);
  });

  const wakeThread = (): Message[] => [
    { id: 301, sessionId: 'session-2', role: 'user', content: 'Build search and review it.', createdAt: 2000, turnDurationMs: 5000 },
    { id: 300, sessionId: 'session-2', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, id: 'spawn', name: 'Read', status: 'completed', input: 'README.md', output: 'Notes' }), createdAt: 2500 },
    { id: 302, sessionId: 'session-2', role: 'assistant', content: 'Delegated to the workers.', createdAt: 3000 },
    { id: 303, sessionId: 'session-2', role: 'changes', content: '', createdAt: 3100, turnChanges: { attributed: true, id: 'first-files', files: [{ path: 'src/a.ts', status: 'added', additions: 1, deletions: 0 }], additions: 1, deletions: 0, truncated: false, concurrent: false } },
  ] as Message[];
  const wakeMessage = { id: 304, sessionId: 'session-2', role: 'coordination', coordinationKind: 'worker_review', content: 'Reviewing worker results', createdAt: 900000 };
  const wakeTool = { id: 'review-diff', name: 'Bash', status: 'running', input: 'git diff', output: '' };

  test('a lead wake stays one card while it streams and after it ends', async ({ page }) => {
    const workers = [worker('build', { status: 'completed', createdAt: 2500 })];
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers }) }, { 'session-2': wakeThread() });
    const cards = transcript(page).locator('.turn-card'), card = cards.first();
    await expect(card.locator('> .turn-card-reply')).toContainText('Delegated to the workers.');
    await expect(cards).toHaveCount(1);
    const key = await card.getAttribute('data-turn-card');
    // The reader's open trace is theirs: it comes back open once the wake hands the card back.
    await card.locator('> details.turn-activity > summary').click();
    await page.evaluate(([wake, tool]) => {
      const fixture = (window as any).__architectTest;
      fixture.taskMessages['session-2'].push(wake);
      fixture.event({ sessionId: 'session-2', kind: 'tool', text: '', tool });
    }, [wakeMessage, wakeTool] as const);

    const live = transcript(page).locator('.turn-card.is-live');
    await expect(live.locator('.live-earlier .coordination-status[aria-label="Team status"]')).toBeAttached();
    await expect(cards).toHaveCount(1);
    await expect(transcript(page).locator('.user-message')).toHaveCount(1);
    await expect(live.locator('details.turn-activity')).toHaveAttribute('open', '');
    await expect(live.locator('.live-earlier')).toContainText('Delegated to the workers.');
    await expect(live.locator('.turn-card-foot')).toContainText('1 changed file');
    await expect(transcript(page).locator('.team-progress-slot')).toHaveCount(1);
    await expect(live.locator('.team-progress-worker[data-worker-id="build"]')).toBeAttached();
    // The earlier rows come first, outside the host paintLiveActivity manages; the time carries on from their total.
    expect(await live.locator('.turn-activity-body').evaluate(body => [...body.children].map(child => child.className).slice(0, 2))).toEqual(['live-earlier', 'live-tools']);
    await expect(live.locator('.live-tools [data-tool-key="tool:review-diff"]')).toBeAttached();
    await expect(live.locator('.turn-activity-label')).toContainText('Ran');
    await expect(live.locator('.turn-card-time')).toHaveText(/^[5-9]s$/);
    // Until the wake's first text the reply holds its skeleton, and the earlier text is still in the trace.
    await expect(live.locator('.turn-card-reply .live-message')).toBeHidden();
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'text', text: 'The review passed.' }));
    await expect(live.locator('.turn-card-reply .live-message')).toContainText('The review passed.');
    await expect(cards).toHaveCount(1);
    await expect(live.locator('.live-earlier')).toContainText('Delegated to the workers.');

    await page.evaluate(([tool]) => {
      const fixture = (window as any).__architectTest;
      fixture.taskMessages['session-2'].push(
        { id: 305, sessionId: 'session-2', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, ...tool, status: 'completed' }), createdAt: 900500 },
        { id: 306, sessionId: 'session-2', role: 'assistant', content: 'The review passed.', createdAt: 902000 },
      );
      // Native saves a wake's exact time on its coordination message when the run ends.
      fixture.taskMessages['session-2'].find((message: Message) => message.id === 304).turnDurationMs = 2000;
      fixture.event({ sessionId: 'session-2', kind: 'done', text: '' });
    }, [wakeTool] as const);
    const saved = transcript(page).locator('.turn-card:not(.is-live)');
    await expect(saved).toHaveCount(1);
    await expect(cards).toHaveCount(1);
    await expect(saved).toHaveAttribute('data-turn-card', key!);
    await expect(saved.locator('> .turn-card-reply')).toContainText('The review passed.');
    await expect(saved.locator('> details.turn-activity')).toHaveAttribute('open', '');
    await expect(saved.locator('> details.turn-activity > .turn-activity-body')).toContainText('Delegated to the workers.');
    await expect(saved.locator('.coordination-status')).toHaveCount(1);
    await expect(saved.locator('.turn-card-foot')).toContainText('1 changed file');
    // The work's total, without the 15 minutes spent waiting on workers.
    await expect(saved.locator('.turn-card-time')).toHaveText('7s');
    await expect(transcript(page).locator('.team-progress-slot')).toHaveCount(1);
    await expect(saved.locator('.team-progress-worker[data-worker-id="build"]')).toBeAttached();
  });

  test('a wake hands its live card to the saved one without moving its top, trace folded', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': wakeThread() });
    await expect(transcript(page).locator('.turn-card > .turn-card-reply')).toContainText('Delegated to the workers.');
    const finished = { ...wakeTool, status: 'completed', output: 'clean' };
    await page.evaluate(([wake, tool]) => {
      const fixture = (window as any).__architectTest;
      fixture.taskMessages['session-2'].push(wake);
      fixture.event({ sessionId: 'session-2', kind: 'tool', text: '', tool });
    }, [wakeMessage, finished] as const);
    const live = transcript(page).locator('.turn-card.is-live');
    await expect(live.locator('.live-earlier')).toBeAttached();
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'text', text: 'The review passed.' }));
    await expect(live.locator('details.turn-activity')).toHaveAttribute('data-folded', '');
    await expect(live.locator('details.turn-activity')).not.toHaveAttribute('open', '');
    const samples = await page.evaluate(async ([tool]) => {
      const fixture = (window as any).__architectTest;
      fixture.taskMessages['session-2'].push(
        { id: 305, sessionId: 'session-2', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, ...tool }), createdAt: 900500 },
        { id: 306, sessionId: 'session-2', role: 'assistant', content: 'The review passed.', createdAt: 902000 },
      );
      const top = () => document.querySelector('#transcript .turn-card')!.getBoundingClientRect().top;
      const seen = [top()];
      fixture.event({ sessionId: 'session-2', kind: 'done', text: '' });
      const until = performance.now() + 700;
      while (performance.now() < until) { await new Promise(requestAnimationFrame); seen.push(top()); }
      return { seen, live: Boolean(document.querySelector('.turn-card.is-live')), cards: document.querySelectorAll('#transcript .turn-card').length };
    }, [finished] as const);
    expect(samples.live).toBe(false);
    expect(samples.cards).toBe(1);
    expect(Math.max(...samples.seen) - Math.min(...samples.seen)).toBeLessThan(2);
    await expect(transcript(page).locator('.turn-card > details.turn-activity')).not.toHaveAttribute('open', '');
  });

  const toolMessage = (id: number, createdAt: number): Message => ({ id, sessionId: 'session-2', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, id: `step-${id}`, name: 'Read', status: 'completed', input: `src/file-${id}.ts`, output: 'ok' }), createdAt } as Message);
  const startWake = (page: Page) => page.evaluate(([wake, tool]) => {
    const fixture = (window as any).__architectTest;
    fixture.taskMessages['session-2'].push(wake);
    fixture.event({ sessionId: 'session-2', kind: 'tool', text: '', tool });
  }, [wakeMessage, wakeTool] as const);

  test('a long exchange does not make the card grow at wake start: its rows wait in one closed fold', async ({ page }) => {
    const steps = Array.from({ length: 24 }, (_, index) => toolMessage(1000 + index, 2100 + index));
    const [user, , reply, changes] = wakeThread();
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': [{ ...user, id: 301 }, ...steps, { ...reply, id: 1100 }, { ...changes, id: 1101 }] as Message[] });
    const card = transcript(page).locator('.turn-card').first();
    await expect(card.locator('> .turn-card-reply')).toContainText('Delegated to the workers.');
    const summary = await card.locator('> details.turn-activity .trace-summary-text').textContent();
    const before = await card.evaluate(node => node.getBoundingClientRect().height);
    await startWake(page);
    const live = transcript(page).locator('.turn-card.is-live'), fold = live.locator('details.live-earlier');
    await expect(fold).toBeAttached();
    await expect(transcript(page).locator('.turn-card')).toHaveCount(1);
    await expect(fold).not.toHaveAttribute('open', '');
    await expect(fold.locator('> summary')).toHaveText(summary!);
    const row = fold.locator('[data-tool-key="tool:step-1000"]');
    await expect(row).toBeHidden();
    await expect(fold.getByText('Delegated to the workers.')).toBeHidden();
    await expect(fold.locator('.coordination-status')).toBeHidden();
    const size = await live.evaluate(node => ({
      card: node.getBoundingClientRect().height,
      head: node.querySelector('.turn-activity-summary')!.getBoundingClientRect().height,
      skeleton: node.querySelector('.turn-card-reply')!.getBoundingClientRect().height,
    }));
    expect(size.card - before).toBeLessThanOrEqual(size.head + size.skeleton);
    // Measured: the saved card plus about one line; a flat 24-step trace would add well over 500 px.
    expect(size.card - before).toBeLessThan(120);
    // The earlier reply is one click away and the fold stays as the reader left it across the run.
    await fold.locator('> summary').click();
    await expect(fold.getByText('Delegated to the workers.')).toBeVisible();
    await expect(fold.locator('.coordination-status')).toBeVisible();
    await fold.locator('> summary').click();
    await expect(fold.getByText('Delegated to the workers.')).toBeHidden();
    // The reader has left the trace and the step finished, so the reply folds it as usual.
    await page.evaluate(([tool]) => {
      (document.activeElement as HTMLElement | null)?.blur();
      const fixture = (window as any).__architectTest;
      fixture.event({ sessionId: 'session-2', kind: 'tool', text: '', tool: { ...tool, status: 'completed', output: 'clean' } });
      fixture.event({ sessionId: 'session-2', kind: 'text', text: 'The review passed.' });
    }, [wakeTool] as const);
    await expect(live.locator('details.turn-activity')).not.toHaveAttribute('open', '');
    const handoff = await page.evaluate(async ([tool]) => {
      const fixture = (window as any).__architectTest;
      fixture.taskMessages['session-2'].push(
        { id: 2000, sessionId: 'session-2', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, ...tool, status: 'completed' }), createdAt: 900500 },
        { id: 2001, sessionId: 'session-2', role: 'assistant', content: 'The review passed.', createdAt: 902000 },
      );
      const top = () => document.querySelector('#transcript .turn-card')!.getBoundingClientRect().top;
      const seen = [top()];
      fixture.event({ sessionId: 'session-2', kind: 'done', text: '' });
      const until = performance.now() + 700;
      while (performance.now() < until) { await new Promise(requestAnimationFrame); seen.push(top()); }
      return { seen, live: document.querySelectorAll('.turn-card.is-live').length, cards: document.querySelectorAll('#transcript .turn-card').length };
    }, [wakeTool] as const);
    expect(handoff.live).toBe(0);
    expect(handoff.cards).toBe(1);
    expect(Math.max(...handoff.seen) - Math.min(...handoff.seen)).toBeLessThan(2);
    await expect(transcript(page).locator('.turn-card > details.turn-activity')).not.toHaveAttribute('open', '');
  });

  test('a fold the reader opens during a wake leaves the saved trace open at the end', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': wakeThread() });
    await expect(transcript(page).locator('.turn-card > .turn-card-reply')).toContainText('Delegated to the workers.');
    await startWake(page);
    const fold = transcript(page).locator('.turn-card.is-live details.live-earlier');
    await fold.locator('> summary').click();
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'done', text: '' }));
    await expect(transcript(page).locator('.turn-card.is-live')).toHaveCount(0);
    await expect(transcript(page).locator('.turn-card > details.turn-activity')).toHaveAttribute('open', '');
  });

  // Every frame from the run's first event, so a single frame with two cards fails.
  const sampleCards = (page: Page, ms: number) => page.evaluate(async ms => {
    const counts: number[] = [], until = performance.now() + ms;
    const placeholder = () => document.querySelector<HTMLTextAreaElement>('#prompt')?.placeholder ?? '';
    const before = placeholder();
    let composerMoved = false, heldFrames = 0;
    while (performance.now() < until) {
      await new Promise(requestAnimationFrame);
      const shown = document.querySelectorAll('#transcript .turn-card').length;
      counts.push(shown);
      if (!document.querySelector('.turn-card.is-live')) { heldFrames++; if (placeholder() !== before) composerMoved = true; }
    }
    return { counts, composerMoved, heldFrames };
  }, ms);

  test('a slow page load never shows the saved card beside the live one, and the composer does not wait', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': wakeThread() });
    await expect(transcript(page).locator('.turn-card > .turn-card-reply')).toContainText('Delegated to the workers.');
    await page.evaluate(() => { (window as any).__architectTest.messagesDelay = 180; });
    const [frames] = await Promise.all([sampleCards(page, 600), startWake(page)]);
    expect(frames.counts.length).toBeGreaterThan(5);
    expect(Math.max(...frames.counts)).toBe(1);
    expect(Math.min(...frames.counts)).toBe(1);
    expect(frames.heldFrames, 'the saved card stayed while the page loaded').toBeGreaterThan(0);
    expect(frames.composerMoved, 'the composer shows the run while the card waits').toBe(true);
    await expect(transcript(page).locator('.turn-card.is-live details.live-earlier')).toBeAttached();
  });

  test('a load slower than the hold still shows the live card, then joins up', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': wakeThread() });
    await expect(transcript(page).locator('.turn-card > .turn-card-reply')).toContainText('Delegated to the workers.');
    await page.evaluate(() => { (window as any).__architectTest.messagesDelay = 2500; });
    await startWake(page);
    const live = transcript(page).locator('.turn-card.is-live');
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'text', text: 'Still reaches the reader.' }));
    await expect(live.locator('.live-message')).toContainText('Still reaches the reader.', { timeout: 1500 });
    await expect(live.locator('details.live-earlier')).toBeAttached({ timeout: 5000 });
    await expect(transcript(page).locator('.turn-card')).toHaveCount(1);
    await expect(live.locator('.live-message')).toContainText('Still reaches the reader.');
  });

  test('a failed page load still shows the live card', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': wakeThread() });
    await expect(transcript(page).locator('.turn-card > .turn-card-reply')).toContainText('Delegated to the workers.');
    await page.evaluate(() => { (window as any).__architectTest.failures.get_messages = 'disk busy'; });
    await startWake(page);
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'text', text: 'Still reaches the reader.' }));
    await expect(transcript(page).locator('.turn-card.is-live .live-message')).toContainText('Still reaches the reader.', { timeout: 1500 });
  });

  test('a run that is not a wake paints its live card right after the page returns', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': wakeThread() });
    await expect(transcript(page).locator('.turn-card > .turn-card-reply')).toContainText('Delegated to the workers.');
    await page.evaluate(() => { (window as any).__architectTest.event({ sessionId: 'session-2', kind: 'text', text: 'A scheduled run.' }); });
    await expect(transcript(page).locator('.turn-card.is-live .live-message')).toContainText('A scheduled run.', { timeout: 1000 });
    await expect(transcript(page).locator('.turn-card:not(.is-live) > .turn-card-reply')).toContainText('Delegated to the workers.');
  });

  // A wake's first event reloads the newest page. With older history loaded, that must neither drop it nor ask for
  // more: not for a wake (its coordination message is on the newest page), nor for a run that already saved more than a page.
  for (const saved of [0, 105]) test(`a wake keeps the older history the reader loaded and asks for no older page (${saved} saved steps)`, async ({ page }) => {
    const older = Array.from({ length: 120 }, (_, index) => ({ id: 10 + index, sessionId: 'session-2', role: index % 2 ? 'assistant' : 'user', content: `Older message ${index + 1}`, createdAt: 1000 + index })) as Message[];
    const recent = wakeThread().map(message => ({ ...message, id: message.id + 200, createdAt: message.createdAt + 2000 }));
    await page.addInitScript(() => { (window as any).__pageSize = 100; });
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': [...older, ...recent] });
    await expect(transcript(page).locator('.turn-card > .turn-card-reply').last()).toContainText('Delegated to the workers.');
    await expect(transcript(page).getByText('Older message 1', { exact: true })).toHaveCount(0);
    await transcript(page).evaluate(element => { element.scrollTop = 0; element.dispatchEvent(new Event('scroll')); });
    await expect(transcript(page).getByText('Older message 1', { exact: true })).toBeAttached();
    const olderCalls = () => page.evaluate(() => (window as any).__architectTest.calls.filter((call: any) => call.command === 'get_messages' && call.args.beforeId).length);
    const before = await olderCalls();
    await page.evaluate(([wake, tool, saved]) => {
      const fixture = (window as any).__architectTest;
      fixture.taskMessages['session-2'].push(wake, ...Array.from({ length: saved }, (_, index) => ({ id: 1000 + index, sessionId: 'session-2', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, id: `saved-${index}`, name: 'Read', status: 'completed', input: `src/${index}.ts`, output: 'ok' }), createdAt: 900001 + index })));
      fixture.event({ sessionId: 'session-2', kind: 'tool', text: '', tool });
    }, [wakeMessage, wakeTool, saved] as const);
    await expect(transcript(page).locator('.turn-card.is-live')).toBeAttached();
    if (!saved) {
      await expect(transcript(page).locator('.turn-card.is-live details.live-earlier')).toBeAttached();
      await expect(transcript(page).locator('.turn-card')).toHaveCount(older.length / 2 + 1);
    }
    // Past the hold, whatever the load did is done.
    await page.waitForTimeout(500);
    await expect(transcript(page).getByText('Older message 1', { exact: true })).toBeAttached();
    await expect(transcript(page).getByText('Older message 120', { exact: true })).toBeAttached();
    expect(await olderCalls()).toBe(before);
  });

  const runChanges = (id: string, files: [string, 'added' | 'modified' | 'deleted', number, number][], extra = {}) => ({ attributed: true, id, files: files.map(([path, status, additions, deletions]) => ({ path, status, additions, deletions })), additions: files.reduce((sum, file) => sum + file[2], 0), deletions: files.reduce((sum, file) => sum + file[3], 0), truncated: false, concurrent: false, ...extra });
  const twoRuns = (): Message[] => [
    { id: 701, sessionId: 'session-2', role: 'user', content: 'Build search and review it.', createdAt: 1000, turnDurationMs: 3000 },
    { id: 702, sessionId: 'session-2', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, id: 'run-a', name: 'Read', status: 'completed', input: 'README.md', output: 'ok' }), createdAt: 1500 },
    { id: 703, sessionId: 'session-2', role: 'assistant', content: 'Delegated to the workers.', createdAt: 2000 },
    { id: 704, sessionId: 'session-2', role: 'changes', content: '', createdAt: 2100, turnChanges: runChanges('run-a', [['src/a.ts', 'modified', 3, 1], ['src/b.ts', 'added', 5, 0]]) },
    { id: 705, sessionId: 'session-2', role: 'coordination', coordinationKind: 'worker_update', content: 'Checking worker updates', createdAt: 5000, turnDurationMs: 1000 },
    { id: 706, sessionId: 'session-2', role: 'assistant', content: 'Merged the worker change.', createdAt: 5500 },
    { id: 707, sessionId: 'session-2', role: 'changes', content: '', createdAt: 5600, turnChanges: runChanges('run-b', [['src/a.ts', 'modified', 2, 2]], { truncated: true }) },
  ] as Message[];
  const diffPatch = (path: string, line: string) => `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -1 +1 @@\n-old\n+${line}\n`;

  test('a merged card has one changes footer for every run, and its viewer lists a file changed twice once', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': twoRuns() });
    await page.evaluate(([a, b, c]) => { (window as any).__architectTest.diffs = { 'run-a:src/a.ts': a, 'run-a:src/b.ts': b, 'run-b:src/a.ts': c }; }, [diffPatch('src/a.ts', 'first run'), diffPatch('src/b.ts', 'added'), diffPatch('src/a.ts', 'second run')]);
    const card = transcript(page).locator('.turn-card');
    await expect(card).toHaveCount(1);
    const foot = card.locator('.turn-card-foot');
    await expect(foot).toHaveCount(1);
    await expect(foot.locator('strong')).toHaveText('2 changed files');
    await expect(foot.locator('.turn-card-foot-runs')).toHaveText('across 2 runs');
    await expect(foot.locator('.change-additions')).toHaveText('+10');
    await expect(foot.locator('.change-deletions')).toHaveText('−3');
    await expect(foot.locator('.turn-changes-run')).toHaveCount(1);
    // The truncated run and the summed counts are said, not hidden.
    await expect(foot.locator('.turn-change-notice')).toContainText('Change tracking is limited');
    await expect(foot.locator('.turn-change-notice')).toContainText('added up across runs');
    await foot.locator('.turn-card-foot-open').click();
    const dialog = page.locator('dialog.change-review-dialog');
    const files = dialog.locator('.change-review-files button');
    await expect(files).toHaveCount(2);
    await expect(files.nth(0)).toHaveAttribute('data-path', 'src/a.ts');
    await expect(files.nth(0)).toContainText('2 runs, summed');
    await expect(files.nth(0).locator('.change-additions')).toHaveText('+5');
    await expect(dialog.locator('.change-review-summary')).toContainText('Across 2 runs');
    const tabs = dialog.locator('.change-review-runs button');
    await expect(tabs).toHaveText(['Run 1 of 2', 'Run 2 of 2']);
    await expect(tabs.nth(0)).toHaveAttribute('aria-pressed', 'true');
    await expect(dialog.locator('.change-review-viewer')).toContainText('first run');
    await tabs.nth(1).click();
    await expect(dialog.locator('.change-review-viewer')).toContainText('second run');
    // A file one run changed has that run alone, and its diff comes from that run's snapshot.
    await files.nth(1).click();
    await expect(tabs).toHaveText(['Run 1 of 2']);
    await expect(dialog.locator('.change-review-viewer')).toContainText('added');
    const asked = await page.evaluate(() => (window as any).__architectTest.calls.filter((call: any) => call.command === 'turn_change_diff').map((call: any) => `${call.args.changeId}:${call.args.path}`));
    expect(asked).toEqual(['run-a:src/a.ts', 'run-b:src/a.ts', 'run-a:src/b.ts']);
  });

  test('a live wake shows the earlier runs as one footer, and the handoff keeps one footer without moving the card', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': twoRuns() });
    await expect(transcript(page).locator('.turn-card-foot')).toHaveCount(1);
    await startWake(page);
    const live = transcript(page).locator('.turn-card.is-live');
    await expect(live.locator('details.live-earlier')).toBeAttached();
    await expect(transcript(page).locator('.turn-card-foot')).toHaveCount(1);
    await expect(live.locator('.turn-card-foot strong')).toHaveText('2 changed files');
    await expect(live.locator('.turn-card-foot .turn-card-foot-runs')).toHaveText('across 2 runs');
    await page.evaluate(([tool]) => {
      const fixture = (window as any).__architectTest;
      fixture.event({ sessionId: 'session-2', kind: 'tool', text: '', tool: { ...tool, status: 'completed', output: 'clean' } });
      fixture.event({ sessionId: 'session-2', kind: 'text', text: 'The review passed.' });
    }, [wakeTool] as const);
    await expect(live.locator('details.turn-activity')).not.toHaveAttribute('open', '');
    const handoff = await page.evaluate(async ([tool, changes]) => {
      const fixture = (window as any).__architectTest;
      fixture.taskMessages['session-2'].push(
        { id: 2000, sessionId: 'session-2', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, ...tool, status: 'completed' }), createdAt: 900500 },
        { id: 2001, sessionId: 'session-2', role: 'assistant', content: 'The review passed.', createdAt: 902000 },
        { id: 2002, sessionId: 'session-2', role: 'changes', content: '', createdAt: 902100, turnChanges: changes },
      );
      const read = () => ({ top: document.querySelector('#transcript .turn-card')!.getBoundingClientRect().top, feet: document.querySelectorAll('#transcript .turn-card-foot').length });
      const seen = [read()];
      fixture.event({ sessionId: 'session-2', kind: 'done', text: '' });
      const until = performance.now() + 700;
      while (performance.now() < until) { await new Promise(requestAnimationFrame); seen.push(read()); }
      return { seen, live: document.querySelectorAll('.turn-card.is-live').length };
    }, [wakeTool, runChanges('run-c', [['src/c.ts', 'added', 4, 0]])] as const);
    expect(handoff.live).toBe(0);
    expect(Math.max(...handoff.seen.map(frame => frame.feet))).toBe(1);
    expect(Math.min(...handoff.seen.map(frame => frame.feet))).toBe(1);
    const tops = handoff.seen.map(frame => frame.top);
    expect(Math.max(...tops) - Math.min(...tops), `card top per frame: ${tops.map(Math.round).join(',')}`).toBeLessThan(2);
    const foot = transcript(page).locator('.turn-card-foot');
    await expect(foot.locator('strong')).toHaveText('3 changed files');
    await expect(foot.locator('.turn-card-foot-runs')).toHaveText('across 3 runs');
    await expect(foot.locator('.change-additions')).toHaveText('+14');
  });

  test('a thread tile shows a live wake as one card', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [] }) }, { 'session-2': wakeThread() });
    await page.locator('.task-item[data-id="session-1"]').click({ modifiers: ['Meta'] });
    const tile = page.locator('.thread-tile[data-tile="session-2"] .thread-mirror');
    await expect(tile.locator('.turn-card')).toHaveCount(1);
    await page.evaluate(([wake, tool]) => {
      const fixture = (window as any).__architectTest;
      fixture.taskMessages['session-2'].push(wake);
      fixture.event({ sessionId: 'session-2', kind: 'tool', text: '', tool });
    }, [wakeMessage, wakeTool] as const);
    await expect(tile.locator('.turn-card.is-live .live-earlier .coordination-status')).toBeAttached();
    await expect(tile.locator('.turn-card')).toHaveCount(1);
    await expect(tile.locator('.turn-card.is-live .live-earlier')).toContainText('Delegated to the workers.');
    await expect(tile.locator('.turn-card.is-live .thread-mirror-time .turn-card-time')).toHaveText(/^[5-9]s$/);
  });

  test('workers in the thread have no surface of their own and stay collapsed until opened', async ({ page }) => {
    const workers = [worker('build', { status: 'completed' }), worker('review', { status: 'failed' })];
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers }) }, { 'session-2': [
      { id: 301, sessionId: 'session-2', role: 'user', content: 'Build it.', createdAt: 2000 },
    ] as Message[] });
    const list = transcript(page).locator('.team-progress'), toggle = list.locator('.team-progress-toggle');
    const row = list.locator('.team-progress-worker[data-worker-id="build"]');
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    await expect(row).toBeHidden();
    // Collapsed, the count says what needs the reader.
    await expect(list.locator('.team-progress-count')).toHaveText('1 failed');
    for (const [property, value] of [['background-color', 'rgba(0, 0, 0, 0)'], ['border-top-width', '0px'], ['box-shadow', 'none'], ['padding-left', '0px']] as const) await expect(list).toHaveCSS(property, value);
    // The line starts at the list's left edge, as the rows do.
    expect((await list.locator('.team-progress-label').boundingBox())!.x - (await toggle.boundingBox())!.x).toBeLessThan(30);
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    await expect(row).toBeVisible();
    await expect(row).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
    await toggle.click();
    await expect(row).toBeHidden();
  });

  test('the Workers inspector shows a saved composition and states when native ledger data is absent', async ({ page }) => {
    const composition = {
      schemaVersion: 1 as const, automatic: { enabled: true, count: 'auto' as const }, selected: [],
      criteriaSource: 'architect' as const, criteria: [], strategy: 'parallel' as const,
      limits: { maxDepth: 2, maxRootSeats: 8, maxConcurrentLeaves: 64, maxLeafReviewsPerRound: 128, timeoutMs: 86_400_000, maxEstimatedCostMicros: 1_000_000 },
    };
    const snapshot = team('session-2', {
      status: 'running', workers: [worker('review')],
      config: { ...config(), council: { target: 9, maxRounds: 10, reviewers: 0, composition } },
      councilStatus: { state: 'waiting', round: 0, lowest: null, target: 9, stale: false },
    });
    await page.goto('/');
    await page.evaluate(async value => {
      const { ArchitectView } = await import('/src/architect.ts');
      const view = new ArchitectView({ setup: () => {}, loadModels: async () => [], updated: () => {}, report: () => {} });
      document.body.append(view.host);
      view.setTask(value.sessionId, value, []);
      view.open(false);
    }, snapshot);
    const summary = panel(page).locator('.council-summary');
    await expect(summary).toContainText('Schema v1 · M1 · parallel strategy · architect criteria');
    await expect(summary.locator('.council-ledger-unavailable')).toHaveText('This host snapshot does not include Council ledger records.');
  });

  test('the Council inspector nests projected bot, child round and reviewer evidence with explicit unknown scores', async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 760 });
    const councilSince = 1_800_000_000_000, rootCycleId = `session-2:${councilSince}`, childCycleId = 'child-cycle:1';
    const composition = {
      schemaVersion: 1 as const, automatic: { enabled: true, count: 'auto' as const },
      selected: [{ botId: 'root-bot', mode: 'nested' as const, required: true, nested: { template: 'explicit_task' as const, childCriteriaSource: 'architect' as const, childReviewerCount: 3, target: 9, maxRounds: 3, escalation: 'on_trigger' as const } }],
      criteriaSource: 'architect' as const, criteria: [], strategy: 'parallel' as const,
      limits: { maxDepth: 2, maxRootSeats: 8, maxConcurrentLeaves: 64, maxLeafReviewsPerRound: 128, timeoutMs: 86_400_000, maxEstimatedCostMicros: 1_000_000 },
    };
    const usage: CouncilUsageRecord = {
      id: 'child-usage', rootCycleId, childCycleId, attemptId: 'attempt-1', reviewerId: 'leaf-reviewer',
      roundId: `${childCycleId}:2`, seatId: 'child-seat', scope: 'child', phase: 'review', strategy: 'parallel',
      startedAtMs: councilSince, finishedAtMs: councilSince + 1000, queueWaitMs: { status: 'measured', value: 5 },
      elapsedMs: { status: 'measured', value: 1000 }, retries: { status: 'measured', value: 0 }, escalations: { status: 'measured', value: 0 },
      provider: 'codex', model: 'gpt-6', harness: 'codex', inputTokens: { status: 'unknown' }, outputTokens: { status: 'unknown' },
      requestCount: { status: 'measured', value: 1 }, terminalStatus: 'passed',
      budgetConsumption: { concurrentLeaves: { status: 'measured', value: 1 }, leafReviews: { status: 'measured', value: 1 }, estimatedCostMicros: { status: 'unknown' } },
      costEstimate: null,
    };
    const snapshot = team('session-2', {
      status: 'completed', councilSince,
      config: { ...config(), council: { target: 9, maxRounds: 10, reviewers: 0, composition } },
      workers: [worker('review', { id: 'root-seat', name: 'Security reviewer', status: 'completed', createdAt: councilSince, council: { round: 1, lens: 'Security', score: 9.4 }, reviewerBinding: { reviewerBotId: 'root-bot', councilCycleId: rootCycleId } })],
      councilStatus: { state: 'passed', round: 1, lowest: 9.4, target: 9, stale: true },
      councilFindings: [{ id: 'child-finding', cycleId: childCycleId, roundId: `${childCycleId}:2`, seatId: 'child-seat', artifactDigest: 'child-artifact', criterionId: 'security', severity: 'high', category: 'Security', summary: 'A projected child Council finding.', evidenceRefs: ['src/child.ts'], locationStatus: 'verified', location: { file: 'src/child.ts', line: 12 } }],
      councilChildReceipts: [{ rootCycleId, parentSeatId: 'root-seat', childCycleId, botId: 'root-bot', artifactRevision: 'revision-2', policyFingerprint: 'child-policy', status: 'stale', minScore: 9.6, leafScoreRefs: ['opaque-score-ref'], findingsRefs: ['child-finding'], evidenceRefs: ['src/child.ts'], snapshotFingerprint: 'child-snapshot' }],
      councilReviewReceipts: [{ schemaVersion: 1, requestId: 'child-review-request', cycleId: childCycleId, taskId: 'child-task', assignmentId: 'child-seat', policyFingerprint: 'child-policy', artifactDigest: 'child-artifact', verdict: 'passed', findingsRefs: ['child-finding'], evidenceRefs: ['src/child.ts'], terminalRevision: 3, idempotencyKey: 'child-terminal' }],
      councilUsage: [usage],
    });
    await page.goto('/');
    await page.evaluate(async value => {
      const { ArchitectView } = await import('/src/architect.ts');
      const view = new ArchitectView({ setup: () => {}, loadModels: async () => [], updated: () => {}, report: () => {} });
      document.body.append(view.host);
      view.setTask(value.sessionId, value, []);
      view.open(false);
      const { councilReadOnlyPresenterHtml } = await import('/src/council-panel.ts');
      const { councilLedgerForCurrentCycle, councilProgress } = await import('/src/council.ts');
      const direct = document.createElement('section');
      direct.id = 'council-direct-fixture';
      direct.innerHTML = councilReadOnlyPresenterHtml({
        ...councilLedgerForCurrentCycle(value),
        progress: councilProgress(value),
        workers: value.workers,
        status: value.councilStatus,
      });
      document.body.append(direct);
    }, snapshot);

    const summary = panel(page).locator('.council-summary:visible');
    await expect(summary).toHaveCount(1);
    await expect(summary).toBeVisible();
    const hierarchy = summary.locator('.council-inspector-hierarchy');
    const directHierarchy = page.locator('#council-direct-fixture .council-inspector-hierarchy');
    const root = hierarchy.locator('[data-level="root-council"]');
    const bot = root.locator('[data-level="bot"][data-seat-id="root-seat"]');
    const child = bot.locator('[data-level="child-council"]');
    const round = child.locator('[data-level="round"]');
    const reviewer = round.locator('[data-level="reviewer"]');
    await expect(directHierarchy.locator('[data-level="root-council"]')).toHaveAttribute('data-cycle-id', rootCycleId);
    expect(await directHierarchy.evaluate(node => node.textContent)).toBe(await hierarchy.evaluate(node => node.textContent));
    await expect(root.locator(':scope > summary')).toContainText('Root Council · passed · lowest score 9.4 / 9.0 · stale');
    await expect(root).toHaveAttribute('data-stale', 'true');
    await expect(bot.locator(':scope > summary')).toContainText('Bot root-bot · Security · Round 1 · Score 9.4 / 10');
    await bot.locator(':scope > summary').focus();
    await page.keyboard.press('Enter');
    await expect(bot).toHaveAttribute('open', '');
    await expect(child.locator(':scope > summary')).toContainText('Child Council · stale · minimum score 9.6 / 10');
    await expect(child).toHaveAttribute('data-stale', 'true');
    await child.locator(':scope > summary').focus();
    await page.keyboard.press('Enter');
    await round.locator(':scope > summary').focus();
    await page.keyboard.press('Enter');
    await expect(round.locator(':scope > summary')).toContainText(`Round 2 · ${childCycleId}:2`);
    await reviewer.locator(':scope > summary').focus();
    await page.keyboard.press('Enter');
    await expect(reviewer.locator(':scope > summary')).toContainText('Reviewer leaf-reviewer · Score Unknown · passed');
    await expect(reviewer).toContainText('child reviewer scores are not included in this projection');
    const evidence = reviewer.locator('.council-inspector-evidence');
    await evidence.locator(':scope > summary').focus();
    await page.keyboard.press('Enter');
    await expect(evidence).toContainText('src/child.ts');
    await expect(child).toContainText('Numeric reviewer scores are not included in this projection.');
    const fit = await hierarchy.evaluate(node => ({ width: node.clientWidth, scrollWidth: node.scrollWidth, right: node.getBoundingClientRect().right }));
    expect(fit.scrollWidth).toBeLessThanOrEqual(fit.width + 1);
    expect(fit.right).toBeLessThanOrEqual(361);
  });

  test('a long worker line never makes a narrow thread scroll sideways', async ({ page }) => {
    await page.setViewportSize({ width: 700, height: 800 });
    const long = worker('build', { status: 'completed', name: 'Attachment chips in sent messages plus drop paths for anything that cannot be attached '.repeat(3) });
    await installArchitect(page, { 'session-2': team('session-2', { status: 'completed', workers: [long] }) }, { 'session-2': [
      { id: 301, sessionId: 'session-2', role: 'user', content: 'Build it.', createdAt: 2000 },
    ] as Message[] });
    const row = transcript(page).locator('.team-progress-worker[data-worker-id="build"]');
    await transcript(page).locator('.team-progress-toggle').click();
    await expect(row).toBeVisible();
    const fit = await transcript(page).evaluate(root => {
      const line = root.querySelector('.team-progress-worker')!.getBoundingClientRect();
      const box = root.getBoundingClientRect();
      return { scrolls: root.scrollWidth > root.clientWidth, inside: line.right <= box.right };
    });
    expect(fit).toEqual({ scrolls: false, inside: true });
  });



  for (const view of ['conversation', 'board'] as const) {
    test(`renders internal coordination as neutral Team status and preserves real user JSON in ${view}`, async ({ page }) => {
      await installArchitect(page, { 'session-2': team('session-2') }, { 'session-2': coordinationHistory('session-2') });
      if (view === 'board') { await page.getByRole('button', { name: /^Workspace view: / }).click(); await page.getByRole('menuitemradio', { name: 'Board', exact: true }).click(); await selectTask(page, 'session-2', view); }
      const verify = async () => {
        // One card for the whole exchange: the labels and earlier replies are rows in its trace.
        await expect(transcript(page).locator('.turn-card')).toHaveCount(1);
        const trace = transcript(page).locator('.turn-card > details.turn-activity');
        if (!await trace.evaluate(node => (node as HTMLDetailsElement).open)) await trace.locator('> summary').click();
        const status = transcript(page).locator('.coordination-status[aria-label="Team status"]');
        await expect(status).toHaveCount(2);
        await expect(status.nth(0)).toBeVisible(); await expect(status.nth(0)).toContainText('Checking worker updates');
        await expect(status.nth(1)).toBeVisible(); await expect(status.nth(1)).toContainText('Reviewing worker results');
        expect(await status.evaluateAll(rows => rows.every(el => !el.closest('.user-message, .agent-message')))).toBe(true);
        await expect(status.locator('.provider-logo, .message-avatar')).toHaveCount(0);
        expect(await status.evaluateAll(rows => rows.every(el => el.parentElement!.classList.contains('turn-activity-body')))).toBe(true);
        await expect(transcript(page).locator('.user-message')).toHaveCount(1);
        await expect(transcript(page).locator('.user-message .message-content')).toHaveText(userJson);
        const responses = transcript(page).locator('.agent-message .message-content');
        await expect(responses).toHaveCount(3);
        await expect(responses.nth(0)).toBeVisible(); await expect(responses.nth(0)).toHaveText('I will coordinate the requested work.');
        await expect(responses.nth(1)).toBeVisible(); await expect(responses.nth(1)).toHaveText('The worker completed the search implementation.');
        await expect(responses.nth(2)).toBeVisible(); await expect(responses.nth(2)).toHaveText('The review passed and the task is ready.');
        const cards = transcript(page).locator('.turn-changes:visible');
        // One footer for the merged card, covering both runs' files.
        await expect(cards).toHaveCount(1); await expect(cards).toContainText('2 changed filesacross 2 runs+17');
      };
      await verify();
      await page.reload();
      await selectTask(page, 'session-2', view);
      await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-2');
      await expect(transcript(page).getByText('Loading conversation…', { exact: true })).toBeHidden();
      await verify();
    });

    test(`replaces an architect's empty file summary with live worker progress in ${view}`, async ({ page }) => {
      const changes = { attributed: true, id: 'architect-handoff', files: [], additions: 0, deletions: 0, truncated: false, concurrent: false };
      const earlier = { ...changes, id: 'earlier-turn', files: [{ path: 'README.md', status: 'modified' as const, additions: 1, deletions: 0 }], additions: 1 };
      const assigned = [worker('build', { name: 'Search indexing' }), worker('review', { name: 'Accessibility audit' })];
      const snapshot = team('session-2', { workers: assigned });
      await installArchitect(page, { 'session-2': snapshot }, { 'session-2': [
        { id: 201, sessionId: 'session-2', role: 'user', content: 'Document the project.', createdAt: 100, turnDurationMs: 1000, turnChanges: earlier },
        { id: 202, sessionId: 'session-2', role: 'assistant', content: 'The project notes are ready.', createdAt: 1100 },
        { id: 301, sessionId: 'session-2', role: 'user', content: 'Build search and review its accessibility.', createdAt: 2000, turnDurationMs: 1000, turnChanges: changes },
        { id: 302, sessionId: 'session-2', role: 'assistant', content: 'Implementation and review are delegated to the workers.', createdAt: 3000 },
      ] });
      await seedHistory(page, 'session-2', 'review', 'Accessibility review is underway.');
      if (view === 'board') { await page.getByRole('button', { name: /^Workspace view: / }).click(); await page.getByRole('menuitemradio', { name: 'Board', exact: true }).click(); await selectTask(page, 'session-2', view); }
      const progress = transcript(page).locator('.team-progress[aria-label="Team progress"]');
      const builder = progress.locator('.team-progress-worker[data-worker-id="build"]');
      const reviewer = progress.locator('.team-progress-worker[data-worker-id="review"]');
      await expect(progress).toBeVisible();
      await progress.locator('.team-progress-toggle').click();
      // One inline line per spawned worker, no card or team heading.
      await expect(builder).toContainText('Spawned Search indexing'); await expect(reviewer).toContainText('Spawned Accessibility audit');
      await expect(progress.locator('.team-progress-heading')).toHaveCount(0);
      expect(Math.round((await builder.boundingBox())!.height)).toBeLessThanOrEqual(32);
      await expect(builder).toContainText('Search indexing'); await expect(builder).toContainText('Builder');
      // The harness is the logo; the text names role and model once each.
      await expect(builder.locator('.provider-logo[data-provider="codex"]')).toBeAttached(); await expect(builder).toContainText(/working/i);
      await expect(builder.locator('small')).toHaveText('Builder · GPT-6-Astra');
      // A working worker shows a spinning ring in place of the separator dot.
      await expect(builder.locator('.team-progress-spinner')).toBeVisible();
      expect(await builder.locator('.team-progress-spinner').evaluate(el => getComputedStyle(el).animationName)).toBe('state-pulse');
      // The line sits in the turn that spawned it, right after what the architect said there.
      expect(await builder.evaluate(row => {
        const slot = row.closest('.team-progress-slot');
        const previous = slot?.previousElementSibling;
        return Boolean(slot) && Boolean(previous?.textContent?.includes('Implementation and review are delegated to the workers.'));
      })).toBe(true);
      await expect(reviewer).toContainText('Accessibility audit'); await expect(reviewer).toContainText('Reviewer');
      await expect(reviewer.locator('.provider-logo[data-provider="claude"]')).toBeAttached(); await expect(reviewer).toContainText(/working/i);
      await expect(transcript(page).getByText('No files changed', { exact: true })).toBeHidden();
      await expect(transcript(page).locator('.turn-changes:visible')).toHaveCount(1);
      // The turn card's footer (`1 changed file`) replaced the per-turn file tree that listed README.md.
      await expect(transcript(page).locator('.turn-changes:visible')).toContainText('1 changed file+1');
      await progress.scrollIntoViewIfNeeded();
      await page.screenshot({ path: `/private/tmp/pandacode-team-progress-${view}.png`, animations: 'disabled' });
      await page.evaluate(() => { (window as any).__progressNodes = { host: document.querySelector('.team-progress'), build: document.querySelector('.team-progress-worker[data-worker-id="build"]'), review: document.querySelector('.team-progress-worker[data-worker-id="review"]') }; });
      await publish(page, team('session-3', { workers: [worker('other', { name: 'Unrelated background task' })] }));
      await nextPaint(page);
      await expect(progress).not.toContainText('Unrelated');
      await publish(page, { ...snapshot, status: 'paused', revision: 2 });
      await expect(builder.locator('.team-progress-status')).toHaveText('Paused');
      await expect(reviewer.locator('.team-progress-status')).toHaveText('Paused');
      await expect(builder.locator('.team-progress-spinner')).toBeHidden();
      await expect(progress).not.toContainText(/working/i);
      await publish(page, { ...snapshot, revision: 3, workers: assigned.map(entry => ({ ...entry, status: 'queued' })) });
      await expect(builder.locator('.team-progress-status')).toHaveText('Queued');
      await expect(reviewer.locator('.team-progress-status')).toHaveText('Queued');
      await expect(progress).not.toContainText(/working/i);
      const updated = assigned.map(entry => ({ ...entry, status: entry.id === 'build' ? 'completed' as const : 'waiting' as const }));
      await publish(page, { ...snapshot, status: 'waiting', revision: 4, workers: updated });
      await expect(builder).toContainText(/completed/i); await expect(reviewer).toContainText(/needs attention/i);
      expect(await page.evaluate(() => { const nodes = (window as any).__progressNodes; return nodes.host === document.querySelector('.team-progress') && nodes.build === document.querySelector('.team-progress-worker[data-worker-id="build"]') && nodes.review === document.querySelector('.team-progress-worker[data-worker-id="review"]'); })).toBe(true);
      // A text line does not shrink while pressed (that read as a flicker).
      await reviewer.scrollIntoViewIfNeeded();
      const reviewerBox = (await reviewer.boundingBox())!;
      await page.mouse.move(reviewerBox.x + 20, reviewerBox.y + reviewerBox.height / 2); await page.mouse.down();
      expect(await reviewer.evaluate(el => getComputedStyle(el).scale)).toMatch(/^(1|none)$/);
      await page.mouse.up();
      await expect(panel(page)).toBeVisible();
      await expect(panel(page).locator('.architect-worker-history')).toContainText('Accessibility review is underway.');
      expect((await calls(page, 'architect_worker_messages')).at(-1).args).toMatchObject({ sessionId: 'session-2', workerId: 'review' });
      await panel(page).getByRole('button', { name: 'Close workers', exact: true }).click();
      await publish(page, { ...snapshot, status: 'completed', revision: 5, workers: assigned.map(entry => ({ ...entry, status: 'completed' })) });
      await expect(builder).toContainText(/completed/i); await expect(reviewer).toContainText(/completed/i);
      await expect(transcript(page).locator('.turn-changes:visible')).toHaveCount(1);
      await expect(transcript(page).getByText('No files changed', { exact: true })).toBeHidden();
      await page.evaluate(changes => {
        const fixture = (window as any).__architectTest;
        const completed = { ...changes, id: 'architect-final', files: [{ path: 'src/search.ts', status: 'added', additions: 12, deletions: 0 }], additions: 12 };
        fixture.taskMessages['session-2'].push(
          { id: 303, sessionId: 'session-2', role: 'assistant', content: 'The worker changes are verified.', createdAt: 4000 },
          { id: 304, sessionId: 'session-2', role: 'changes', content: '', createdAt: 4000, turnChanges: completed },
        );
        fixture.event({ sessionId: 'session-2', kind: 'turn_changes', text: '', data: { messageId: 304, turnChanges: completed } });
      }, changes);
      await expect(transcript(page).locator('.turn-changes:visible')).toHaveCount(2);
      await expect(transcript(page).locator('.turn-changes:visible').last()).toContainText('1 changed file');
      await expect(transcript(page).locator('.turn-changes:visible').last()).toContainText('+12');
      await expect(transcript(page).getByText('No files changed', { exact: true })).toBeHidden();
      const queued = Array.from({ length: 6 }, (_, index) => worker('build', { id: `queued-${index}`, sessionId: `worker-queued-${index}`, name: `Queued assignment ${index + 1}`, status: 'queued' }));
      await publish(page, { ...snapshot, revision: 6, workers: [...queued,
        worker('build', { id: 'late-working', name: 'Late implementation' }),
        worker('review', { id: 'late-waiting', name: 'Late review', status: 'waiting' }),
      ] });
      await expect(progress.locator('.team-progress-worker')).toHaveCount(6);
      await expect(progress.locator('[data-worker-id="late-working"]')).toBeVisible();
      await expect(progress.locator('[data-worker-id="late-waiting"]')).toBeVisible();
      await expect(progress.locator('.team-progress-more')).toHaveText('2 more workers');
      await progress.locator('.team-progress-more').click();
      await expect(panel(page)).toBeVisible();
      await panel(page).getByRole('button', { name: 'Close workers', exact: true }).click();
      expect(await progress.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
      expect(await transcript(page).evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
    });

    test(`overlay navigation opens the requested hidden worker and streams its response in ${view}`, async ({ page }) => {
      await installArchitect(page, { 'session-2': team('session-2') });
      await seedHistory(page, 'session-2', 'build', 'Builder saved response.');
      await seedHistory(page, 'session-2', 'review', 'Reviewer saved response.');
      await selectTask(page, 'session-3');
      if (view === 'board') { await page.getByRole('button', { name: /^Workspace view: / }).click(); await page.getByRole('menuitemradio', { name: 'Board', exact: true }).click(); }
      await page.evaluate(() => (window as any).__architectTest.publishOverlay({ sessionId: 'session-2', workerId: 'review', workerSessionId: 'worker-review' }));
      await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-2');
      await expect(panel(page)).toBeVisible();
      await expect(panel(page).locator('.architect-worker-history')).toContainText('Reviewer saved response.');
      await expect(panel(page)).not.toContainText('Builder saved response.');
      if (view === 'board') await expect(page.getByRole('region', { name: 'Task details', exact: true })).toBeVisible();
      await page.evaluate(() => {
        (window as any).__architectTest.event({ sessionId: 'worker-review', kind: 'text', text: 'Reviewer live update.' });
        (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'text', text: 'Unselected worker output.' });
      });
      await expect(live(page)).toHaveText('Reviewer live update.');
      await expect(panel(page)).not.toContainText('Unselected worker output.');
      await page.evaluate(() => (window as any).__architectTest.refresh());
      await nextPaint(page);
      await expect(live(page)).toHaveText('Reviewer live update.');
      await expect(page.locator('.task-item[data-id^="worker-"], [data-action="board-open"][data-id^="worker-"]')).toHaveCount(0);
      expect((await calls(page, 'architect_worker_messages')).at(-1).args).toMatchObject({ sessionId: 'session-2', workerId: 'review' });
      expect(await calls(page, 'architect_start')).toHaveLength(0);
    });

    test(`overlay navigation opens a worker-owned subagent with isolated live work in ${view}`, async ({ page }) => {
      await installArchitect(page, { 'session-2': team('session-2') });
      await page.evaluate(() => {
        const fixture = (window as any).__architectTest;
        const child = { id: 'shared-child', parentId: null, name: 'Worker reviewer', prompt: 'Review the worker change.', status: 'running', response: 'Saved worker child response.', tools: [], startedAt: 1_800_000_000_000, updatedAt: 1_800_000_000_001 };
        fixture.subagents['worker-build'] = [child];
        fixture.subagents['session-2'] = [{ ...child, name: 'Parent reviewer', response: 'Parent child must stay separate.' }];
      });
      await selectTask(page, 'session-3');
      if (view === 'board') { await page.getByRole('button', { name: /^Workspace view: / }).click(); await page.getByRole('menuitemradio', { name: 'Board', exact: true }).click(); }
      await page.evaluate(() => (window as any).__architectTest.publishOverlay({ sessionId: 'session-2', workerId: 'build', workerSessionId: 'worker-build', subagentId: 'shared-child' }));
      const childPanel = page.locator('#worker-subagents-panel');
      await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-2');
      await expect(childPanel).toBeVisible();
      await expect(childPanel.locator('.subagent-detail-name')).toHaveText('Worker reviewer');
      await expect(childPanel.locator('.subagent-response')).toHaveText('Saved worker child response.');
      await expect(page.locator('#subagents-panel')).toHaveCount(0);
      await expect(panel(page)).toBeHidden();
      if (view === 'board') await expect(page.getByRole('region', { name: 'Task details', exact: true })).toBeVisible();
      await page.evaluate(() => {
        const fixture = (window as any).__architectTest;
        (window as any).__overlayWorkerChildNode = document.querySelector('#worker-subagents-panel');
        const child = { ...fixture.subagents['worker-build'][0], response: 'Live worker child response.', updatedAt: 1_800_000_000_002 };
        fixture.subagents['worker-build'] = [child];
        fixture.event({ sessionId: 'worker-build', kind: 'subagent', text: '', data: child });
        fixture.event({ sessionId: 'session-2', kind: 'subagent', text: '', data: { ...child, response: 'Parent child live update.' } });
        fixture.refresh();
      });
      await expect(childPanel.locator('.subagent-response')).toHaveText('Live worker child response.');
      await nextPaint(page);
      expect(await page.evaluate(() => (window as any).__overlayWorkerChildNode === document.querySelector('#worker-subagents-panel'))).toBe(true);
      await expect(transcript(page)).not.toContainText('Live worker child response.');
      await expect(childPanel).not.toContainText('Parent child live update.');
      expect((await calls(page, 'list_subagents')).some((call: any) => call.args.sessionId === 'worker-build')).toBe(true);
    });

    test(`streams two workers independently with stable controls in ${view}`, async ({ page }) => {
      await installArchitect(page, { 'session-2': team('session-2') });
      await seedHistory(page, 'session-2', 'build'); await seedHistory(page, 'session-2', 'review');
      if (view === 'board') { await page.getByRole('button', { name: /^Workspace view: / }).click(); await page.getByRole('menuitemradio', { name: 'Board', exact: true }).click(); await selectTask(page, 'session-2', view); }
      await openWorkers(page).click();
      await expect(row(page, 'build')).toContainText('Builder'); await expect(row(page, 'review')).toContainText('Reviewer');
      await row(page, 'build').click();
      await page.evaluate(() => {
        const fixture = (window as any).__architectTest;
        fixture.event({ sessionId: 'worker-build', kind: 'text', text: '**Builder output.** ' });
        fixture.event({ sessionId: 'worker-review', kind: 'text', text: '**Reviewer output.** ' });
        (window as any).__architectNodes = {
          panel: document.querySelector('.architect-panel'), back: document.querySelector('.architect-back'),
          live: document.querySelector('.architect-worker-live'), pause: document.querySelector('[data-team-control="pause"]'),
        };
      });
      await expect(live(page)).toHaveText('Builder output.');
      await expect(live(page).locator('strong')).toHaveText('Builder output.');
      await page.evaluate(async () => {
        for (let index = 1; index <= 25; index++) {
          (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'text', text: `word${index} ` });
          await new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
        }
      });
      await expect(live(page)).toContainText('word25');
      expect(await page.evaluate(() => {
        const nodes = (window as any).__architectNodes;
        return nodes.panel === document.querySelector('.architect-panel') && nodes.back === document.querySelector('.architect-back')
          && nodes.live === document.querySelector('.architect-worker-live') && nodes.pause === document.querySelector('[data-team-control="pause"]');
      })).toBe(true);
      await expect(transcript(page)).not.toContainText('Builder output');
      await panel(page).getByRole('button', { name: 'Back to workers', exact: true }).click();
      await row(page, 'review').click();
      await expect(live(page)).toHaveText('Reviewer output.');
      await expect(panel(page).locator('.architect-worker-empty')).not.toContainText('Loading');
      await expect(live(page)).not.toContainText('word25');
      await expect(page.locator('.task-item[data-id^="worker-"]')).toHaveCount(0);
      await page.screenshot({ path: `/private/tmp/pandacode-architect-${view}-worker.png`, animations: 'disabled' });
    });
  }

  test('renders internal coordination neutrally in worker history without changing assignments or saved files', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2') });
    await page.evaluate(messages => {
      (window as any).__architectTest.histories['session-2:build'] = { messages, hasOlder: false };
    }, coordinationHistory('worker-build'));
    await openWorkers(page).click(); await row(page, 'build').click();
    const history = panel(page).locator('.architect-worker-history');
    const status = history.locator('.coordination-status[aria-label="Team status"]');
    await expect(status).toHaveCount(2);
    await expect(status.nth(0)).toBeVisible(); await expect(status.nth(0)).toContainText('Checking worker updates');
    await expect(status.nth(1)).toBeVisible(); await expect(status.nth(1)).toContainText('Reviewing worker results');
    await expect(status.locator('.provider-logo')).toHaveCount(0);
    await expect(history.locator('[data-message-id="601"]')).toContainText(userJson);
    await expect(history.locator('[data-message-id="601"] > small')).toHaveText('Assignment');
    for (const id of [602, 604, 607]) await expect(history.locator(`[data-message-id="${id}"] > small`)).toHaveText('Builder');
    await expect(history.locator('.turn-changes')).toHaveCount(2);
    await expect(history.locator('.turn-changes').first()).toContainText('search.ts');
    await expect(history.locator('.turn-changes').last()).toContainText('search.test.ts');
  });

  test('isolates worker histories and background updates while switching tasks', async ({ page }) => {
    await installArchitect(page, {
      'session-2': team('session-2'),
      'session-3': team('session-3', { workers: [worker('build', { sessionId: 'third-build', name: 'Third task builder' })] }),
    });
    await seedHistory(page, 'session-2', 'build', 'Second task saved response.');
    await seedHistory(page, 'session-3', 'build', 'Third task saved response.');
    await openWorkers(page).click(); await row(page, 'build').click();
    await expect(panel(page).locator('.architect-worker-history')).toContainText('Second task saved response.');
    await selectTask(page, 'session-3');
    await openWorkers(page).click(); await row(page, 'build').click();
    await expect(panel(page).locator('.architect-worker-history')).toContainText('Third task saved response.');
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'text', text: 'Second task background output.' }));
    await publish(page, team('session-2', { revision: 2, summary: 'Second task update.' }));
    await nextPaint(page);
    await expect(panel(page)).not.toContainText('Second task');
    await selectTask(page, 'session-2');
    await openWorkers(page).click(); await row(page, 'build').click();
    await expect(live(page)).toHaveText('Second task background output.');
    await expect(panel(page)).not.toContainText('Third task saved response.');
  });

  test('ignores a stale worker history after opening a different worker', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2') });
    await seedHistory(page, 'session-2', 'build', 'Do not leak delayed builder history.');
    await seedHistory(page, 'session-2', 'review', 'Reviewer history belongs here.');
    await page.evaluate(() => { (window as any).__architectTest.hold['session-2:build'] = true; });
    await openWorkers(page).click(); await row(page, 'build').click();
    await expect.poll(() => page.evaluate(() => (window as any).__architectTest.release['session-2:build']?.length ?? 0)).toBeGreaterThan(0);
    await panel(page).getByRole('button', { name: 'Back to workers', exact: true }).click();
    await row(page, 'review').click();
    await expect(panel(page).locator('.architect-worker-history')).toContainText('Reviewer history belongs here.');
    await page.evaluate(() => {
      const fixture = (window as any).__architectTest;
      fixture.hold['session-2:build'] = false;
      for (const release of fixture.release['session-2:build']) release();
    });
    await nextPaint(page);
    await expect(panel(page)).not.toContainText('Do not leak');
    await expect(panel(page).locator('.architect-worker-history')).toContainText('Reviewer history belongs here.');
  });

  test('loads worker history while scrolling up within a bounded window and returns to the newest after completion', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2') });
    await page.evaluate(() => {
      (window as any).__architectTest.histories['session-2:build'] = { paginated: true, messages: Array.from({ length: 350 }, (_, i) => ({
        id: i + 1, sessionId: 'worker-build', role: i % 2 ? 'assistant' : 'user', content: `Worker history ${i + 1}.\n\n**Keep the requirements visible.**`, createdAt: i + 1,
      })) };
    });
    await openWorkers(page).click(); await row(page, 'build').click();
    const history = panel(page).locator('.architect-worker-history'), scroll = panel(page).locator('.architect-panel-scroll');
    await expect(history.locator('[data-message-id]')).toHaveCount(100);
    await expect(panel(page).getByRole('button', { name: 'Earlier worker messages', exact: true })).toHaveCount(0);
    // The transcript keeps a 200-message window: paging back drops the newest messages.
    for (const count of [200, 200, 200]) {
      await scroll.evaluate(node => { node.scrollTop = 0; node.dispatchEvent(new Event('scroll')); });
      await expect(history.locator('[data-message-id]')).toHaveCount(count);
    }
    await expect(history.locator('[data-message-id="1"]')).toHaveCount(1);
    await expect(history.locator('[data-message-id="350"]')).toHaveCount(0);
    await page.evaluate(() => {
      const fixture = (window as any).__architectTest;
      fixture.histories['session-2:build'].messages.push(...Array.from({ length: 180 }, (_, i) => ({ id: 351 + i, sessionId: 'worker-build', role: 'assistant', content: `The worker finished successfully. ${i}`, createdAt: 351 + i })));
      fixture.event({ sessionId: 'worker-build', kind: 'done', text: '' });
    });
    // Scrolling back to the bottom reloads the newest window.
    await scroll.evaluate(node => { node.scrollTop = node.scrollHeight; node.dispatchEvent(new Event('scroll')); });
    await expect(history.locator('[data-message-id="530"]')).toHaveCount(1);
    await expect(history.locator('[data-message-id="1"]')).toHaveCount(0);
    // The newest page reloads; older pages come back on scroll as before.
    await expect(history.locator('[data-message-id]')).toHaveCount(100);
    await expect(history).toContainText('The worker finished successfully.');
  });

  test('keeps worker scroll position and rejects delayed history after switching workers', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2') });
    await page.evaluate(() => {
      const fixture = (window as any).__architectTest;
      fixture.histories['session-2:build'] = { paginated: true, messages: Array.from({ length: 250 }, (_, i) => ({
        id: i + 1, sessionId: 'worker-build', role: 'assistant', content: `Saved builder ${i + 1}.`, createdAt: i + 1,
      })) };
      fixture.hold['session-2:build:older'] = true;
    });
    await seedHistory(page, 'session-2', 'review', 'Reviewer history belongs here.');
    await openWorkers(page).click(); await row(page, 'build').click();
    const scroll = panel(page).locator('.architect-panel-scroll');
    await expect(panel(page).locator('[data-message-id="151"]')).toHaveCount(1);
    await scroll.evaluate(node => { node.scrollTop = 0; node.dispatchEvent(new Event('scroll')); });
    await expect.poll(() => page.evaluate(() => (window as any).__architectTest.release['session-2:build:older']?.length ?? 0)).toBe(1);
    await page.evaluate(() => {
      const fixture = (window as any).__architectTest;
      fixture.event({ sessionId: 'worker-build', kind: 'text', text: 'Still working while reading history.' });
      fixture.hold['session-2:build:older'] = false;
      fixture.release['session-2:build:older'].shift()();
    });
    await expect(panel(page).locator('[data-message-id="51"]')).toHaveCount(1);
    await expect(live(page)).toContainText('Still working while reading history.');
    expect(await scroll.evaluate(node => node.scrollTop)).toBeGreaterThan(1000);
    await page.evaluate(() => { (window as any).__architectTest.hold['session-2:build:older'] = true; });
    await scroll.evaluate(node => { node.scrollTop = 0; node.dispatchEvent(new Event('scroll')); });
    await expect.poll(() => page.evaluate(() => (window as any).__architectTest.release['session-2:build:older']?.length ?? 0)).toBe(1);
    await panel(page).getByRole('button', { name: 'Back to workers', exact: true }).click(); await row(page, 'review').click();
    await expect(panel(page).locator('.architect-worker-history')).toContainText('Reviewer history belongs here.');
    await page.evaluate(() => { (window as any).__architectTest.release['session-2:build:older'].shift()(); });
    await nextPaint(page);
    await expect(panel(page).locator('.architect-worker-history')).not.toContainText('Saved builder');
  });

  test('renders worker text safely while allowing the next team setup to change', async ({ page }) => {
    const malicious = '<img src=x onerror="window.__architectXss=1">';
    await installArchitect(page, { 'session-2': team('session-2', { workers: [worker('build', { name: malicious, assignment: '<script>window.__architectXss=2</script>' })] }) });
    await seedHistory(page, 'session-2', 'build', '**Saved result.** <script>window.__architectXss=3</script> [bad](javascript:alert(1))');
    await openWorkers(page).click();
    await expect(row(page, 'build')).toContainText(malicious); await row(page, 'build').click();
    await expect(panel(page).locator('.architect-worker-history strong')).toHaveText('Saved result.');
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'text', text: '**Live result.** <img src=x onerror="window.__architectXss=4">' }));
    await expect(live(page).locator('strong')).toHaveText('Live result.');
    await expect(panel(page).locator('script, img[onerror], a[href^="javascript:"]')).toHaveCount(0);
    expect(await page.evaluate(() => (window as any).__architectXss)).toBeUndefined();
    await panel(page).getByRole('button', { name: 'View team setup', exact: true }).click();
    await expect(setup(page).getByRole('button', { name: 'Apply setup', exact: true })).toBeEnabled();
    await expect(setup(page).getByRole('button', { name: 'Choose architect model', exact: true })).toBeEnabled();
    await expect(setup(page).getByRole('button', { name: 'Add worker profile', exact: true })).toBeEnabled();
    await expect(setup(page).getByRole('button', { name: 'Use a single agent', exact: true })).toHaveCount(0);
    expect(await calls(page, 'architect_configure')).toHaveLength(0);
  });

  test('shows a persisted tool once when the same tool also has a live update', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2') });
    await page.evaluate(() => {
      const fixture = (window as any).__architectTest;
      const tool = { id: 'read-file', name: 'Read', status: 'completed', input: 'src/search.ts', output: 'Saved file contents.' };
      fixture.histories['session-2:build'] = { messages: [{ id: 105, sessionId: 'worker-build', role: 'tool', content: JSON.stringify({ type: 'tool_activity', version: 1, ...tool }), createdAt: 1_800_000_000_001 }], hasOlder: false };
      fixture.event({ sessionId: 'worker-build', kind: 'tool', text: '', tool: { ...tool, status: 'running', output: '' } });
    });
    await openWorkers(page).click(); await row(page, 'build').click();
    const tools = panel(page).locator('.architect-worker-detail .tool-activity');
    await expect(tools).toHaveCount(1);
    await expect(tools).toHaveAttribute('data-tool-status', 'completed');
    await tools.locator(':scope > summary').click();
    await expect(tools).toContainText('Saved file contents.');
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'tool', text: '', tool: { id: 'read-file', name: 'Read', status: 'completed', input: 'src/search.ts', output: 'Saved file contents.' } }));
    await nextPaint(page); await expect(tools).toHaveCount(1);
    await expect(tools).toHaveAttribute('open', '');
  });

  test('a worker approval reaches the panel only when auto-approval failed, and is the user\'s', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'running', workers: [worker('review', { status: 'queued' }), worker('build', { status: 'running' })] }) });
    await openWorkers(page).click();
    await expect(panel(page).locator('.architect-worker-row').first()).toHaveAttribute('data-worker-id', 'build');
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-review', kind: 'approval', requestId: 'failed-review', text: 'Run the worker verification command?' }));
    // It needs the user: warn tone, first in the list, and counted in the tally and the trigger.
    const state = row(page, 'review').locator('.architect-worker-state');
    // A short word on the row; the full state is its title and what screen readers hear.
    await expect(state.locator('[aria-hidden="true"]')).toHaveText('Approve?');
    await expect(state).toHaveAttribute('title', 'Needs you: approval');
    await expect(state.locator('.sr-only')).toHaveText('Needs you: approval');
    // The tone is a class on the word; data-state-tone is only on the leading icon.
    await expect(state).toHaveClass(/architect-worker-state-attention/);
    // Plain text, not a tone: the warn tone stays on the leading glyph.
    expect(await state.evaluate(element => getComputedStyle(element).color === getComputedStyle(document.body).color)).toBe(true);
    await expect(state).not.toHaveAttribute('data-tone');
    await expect(row(page, 'review').locator('.architect-worker-glyph')).toHaveAttribute('data-state-tone', 'near');
    // The same alert mark as the tally and the request, not the waiting dots.
    await expect(row(page, 'review').locator('.architect-worker-glyph')).toHaveAttribute('data-glyph', 'alert');
    await expect(panel(page).locator('.architect-worker-row').first()).toHaveAttribute('data-worker-id', 'review');
    // Read once: the "needs you" button says it, so the readable copy leaves it out.
    await expect(panel(page).locator('.architect-panel-tally-text').getByRole('button', { name: '1 needs you' })).toBeVisible();
    await expect(panel(page).locator('.architect-panel-tally-readable')).toHaveText('1 working');
    // The row only says so; it never carries the decision. Enter opens the transcript with the request focused.
    await expect(panel(page).locator('.architect-worker-item[data-worker-id="review"] .architect-worker-more')).toBeHidden();
    await expect(panel(page).locator('.architect-worker-list').getByRole('button', { name: 'Approve', exact: true })).toHaveCount(0);
    await row(page, 'review').focus();
    await page.keyboard.press('Enter');
    const card = panel(page).locator('.architect-worker-approvals .approval-card');
    await expect(card).toBeFocused();
    await expect(card).toHaveRole('group');
    await expect(card).toHaveAccessibleName(/^Reviewer needs you: approval: Run the worker verification command\?$/);
    await expect(card).toContainText('Automatic approval didn’t apply; your decision is needed.');
    await card.getByRole('button', { name: 'Approve', exact: true }).focus();
    await page.keyboard.press('Enter');
    await expect(card).toHaveCount(0);
    // Focus moves to the transcript's back button, never to the page.
    await expect(panel(page).getByRole('button', { name: 'Back to workers' })).toBeFocused();
    expect((await calls(page, 'respond_approval')).map((call: any) => call.args)).toEqual([{ sessionId: 'worker-review', requestId: 'failed-review', approved: true }]);
    await panel(page).getByRole('button', { name: 'Back to workers' }).click();
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-review', kind: 'approval', requestId: 'failed-review', text: 'Run the worker verification command?' }));
    await expect(state.locator('[aria-hidden="true"]')).toHaveText('Approve?');
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-review', kind: 'approval_cancelled', requestId: 'failed-review', text: '' }));
    // Queued with a reason: no word on screen (the reason says it); the full status stays for screen readers.
    await expect(statusOf(row(page, 'review'))).toHaveText('Queued');
    await expect(state).not.toHaveClass(/architect-worker-state-attention/);
    await expect(row(page, 'review').locator('.architect-worker-glyph')).toHaveAttribute('data-state-tone', 'worker-idle');
  });
  test('routes worker approvals to the worker session without changing its parent', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'waiting', workers: [worker('build', { status: 'waiting' })] }) });
    await seedHistory(page, 'session-2', 'build');
    await openWorkers(page).click(); await row(page, 'build').click();
    for (const [requestId, decision] of [['approve-build', 'Approve'], ['deny-build', 'Deny']] as const) {
      await page.evaluate(requestId => (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'approval', requestId, text: 'Run the worker verification command?' }), requestId);
      const card = panel(page).locator('.architect-worker-approvals .approval-card');
      await expect(card).toContainText('Run the worker verification command?');
      await expect(transcript(page)).not.toContainText('Run the worker verification command?');
      await card.getByRole('button', { name: decision, exact: true }).click();
      await expect(card).toHaveCount(0);
    }
    expect((await calls(page, 'respond_approval')).map((call: any) => call.args)).toEqual([
      { sessionId: 'worker-build', requestId: 'approve-build', approved: true },
      { sessionId: 'worker-build', requestId: 'deny-build', approved: false },
    ]);
    expect(await calls(page, 'architect_control')).toHaveLength(0);
  });
  test('tells the user when a worker needs input while the panel is closed', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'running', workers: [worker('build', { status: 'running' })] }) });
    await expect(openWorkers(page)).toBeVisible();
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'approval', requestId: 'ask-build', text: 'Run the worker verification command?' }));
    await expect(page.locator('#toast')).toContainText('A worker needs your approval');
    await expect(openWorkers(page)).toHaveAttribute('aria-label', 'Agents: 1 running');
  });
});


/* The Workers panel lists one dense line per worker, those that need the reader first, under a
 * one-line tally and a thin progress bar; each line unfolds its assignment and summary. The
 * `?workers` preview (src/preview-architect.ts) seeds a running team with a worker in every state. */

/** The tally as drawn, in words: the "needs you" button, each glyph count's title and the "+N" label. */
const visibleTally = (tally: Locator) => tally.evaluate(element => [...element.children].map(child => child.classList.contains('architect-tally-count') ? child.getAttribute('title')
  : child.classList.contains('architect-tally-more') ? child.getAttribute('aria-label')!.replace(/^(Show|Hide) /, '') : child.textContent));
/** Waits for the panel's open spring to settle: the tally's box holds still across two frames. */
const panelSettled = (page: Page) => expect.poll(() => panel(page).locator('.architect-panel-tally').evaluate(element => new Promise(resolve => {
  const before = JSON.stringify(element.getBoundingClientRect());
  requestAnimationFrame(() => requestAnimationFrame(() => resolve(before === JSON.stringify(element.getBoundingClientRect()))));
}))).toBe(true);
/** An element's text as drawn: screen-reader-only text left out. */
const drawnText = (locator: Locator) => locator.evaluate(element => { const copy = element.cloneNode(true) as HTMLElement; copy.querySelectorAll('.sr-only').forEach(node => node.remove()); return copy.textContent!.trim(); });
const tallySum = (parts: (string | null)[]) => parts.reduce((sum, part) => sum + Number(/^\d+/.exec(part ?? '')?.[0] ?? 0), 0);
/** A row's full status, as screen readers hear it (Working and Done have no visible word). */
const statusOf = (row: Locator) => row.locator('.architect-worker-state.sr-only, .architect-worker-state > .sr-only');
const compactItem = (page: Page, id: string) => panel(page).locator(`.architect-worker-item[data-worker-id="${id}"]`);

async function openShowcase(page: Page): Promise<void> {
  await page.goto('/?workers');
  await page.locator('#navigation .task-item').first().waitFor();
  const toggle = page.locator('#agents-toggle');
  // The toggle shows once the team loads; under parallel load that can take longer than the default 5 s.
  await expect(toggle).toBeVisible({ timeout: 15_000 });
  await toggle.click();
  await expect(panel(page)).toBeVisible();
  // The showcase's failed auto-approval arrives just after the team.
  await expect(compactItem(page, 'styles').locator('.architect-worker-state')).toHaveAttribute('title', 'Needs you: approval');
}

test.describe('compact workers list', () => {
test('worker labels fit their line heights at 160% in a narrow window', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('pandacode.uiScale', '1.6'));
  await openShowcase(page);
  await page.setViewportSize({ width: 540, height: 800 });
  const worker = row(page, 'styles');
  await expect(page.locator('html')).toHaveCSS('--ui-scale', '1.6');
  for (const [selector, role] of [
    ['.architect-worker-copy strong', 'subheading'],
    ['.architect-worker-state', 'caption'],
    ['.architect-worker-meta-line small', 'meta'],
    ['.architect-worker-effort', 'caption'],
    ['.architect-worker-attempt', 'caption'],
  ]) {
    const { height, leading, expected } = await worker.locator(selector).evaluate((element, role) => {
      const style = getComputedStyle(element);
      return {
        height: parseFloat(style.height),
        leading: parseFloat(style.lineHeight),
        expected: parseFloat(style.fontSize) * Number(style.getPropertyValue(`--type-${role}-leading`)),
      };
    }, role);
    expect.soft(leading, selector).toBeCloseTo(expected, 1);
    expect.soft(height, selector).toBeGreaterThanOrEqual(expected - 0.1);
  }
  const name = worker.locator('.architect-worker-copy strong');
  await expect(name).toHaveCSS('text-overflow', 'ellipsis');
  expect(await name.evaluate(element => element.scrollWidth > element.clientWidth)).toBe(true);
  expect(await worker.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
});

test('workers are dense rows ordered by status, with effort and attempt chips', async ({ page }) => {
  await openShowcase(page);
  const rows = panel(page).locator('.architect-worker-row');
  await expect(rows).toHaveCount(6);
  // Needs the user first, then failed, working, queued, stopped, and finished work last.
  await expect.poll(() => rows.evaluateAll(rows => rows.map(row => (row as HTMLElement).dataset.workerId))).toEqual(['styles', 'index', 'search', 'docs', 'audit', 'tests']);
  // Every row is one 38px line, a failed one too (its reason is cut, never wrapped).
  for (const height of await rows.evaluateAll(rows => rows.map(row => row.getBoundingClientRect().height))) {
    expect(height).toBeGreaterThanOrEqual(36); expect(height).toBeLessThanOrEqual(38);
  }
  // Effort and attempt sit on the meta line, so the name keeps the first line; status and elapsed share a column.
  const meta = compactItem(page, 'styles').locator('.architect-worker-meta-line');
  await expect(meta).toContainText('x-high');
  await expect(meta).toContainText('×2');
  // Visible status words share one right edge; Working and Done show none (the glyph says it), only reader text.
  const edges = await rows.evaluateAll(rows => rows.flatMap(row => [...row.querySelectorAll('.architect-worker-state:not(.sr-only)')].map(word => word.getBoundingClientRect().right)));
  // Approve? and Stopped: a queued row with a reason ("Waiting for a dependency") shows no word beside it.
  expect(edges.length).toBe(2);
  await expect(compactItem(page, 'docs').locator('.architect-worker-state:not(.sr-only)')).toHaveCount(0);
  await expect(statusOf(compactItem(page, 'docs'))).toHaveText('Queued');
  expect(new Set(edges.map(Math.round)).size).toBe(1);
  await expect(compactItem(page, 'search').locator('.architect-worker-state:not(.sr-only)')).toHaveCount(0);
  await expect(statusOf(compactItem(page, 'search'))).toHaveText('Working');
  await expect(statusOf(compactItem(page, 'tests'))).toHaveText('Done');
  await expect(compactItem(page, 'docs').locator('.architect-worker-glyph')).toHaveAttribute('data-state-tone', 'worker-idle');
  // Stopped has a mark of its own (ring and square), still muted, unlike queued's waiting dots.
  await expect(compactItem(page, 'audit').locator('.architect-worker-glyph')).toHaveAttribute('data-glyph', 'stopped');
  await expect(compactItem(page, 'audit').locator('.architect-worker-glyph')).toHaveAttribute('data-state-tone', 'worker-idle');
  await expect(compactItem(page, 'docs').locator('.architect-worker-glyph')).toHaveAttribute('data-glyph', 'pending');
  expect(await compactItem(page, 'audit').locator('.architect-worker-glyph').innerHTML()).not.toBe(await compactItem(page, 'docs').locator('.architect-worker-glyph').innerHTML());
  // Every status word fits its column untruncated.
  expect(await panel(page).locator('.architect-worker-state:not(.sr-only)').evaluateAll(words => words.every(word => word.scrollWidth <= word.clientWidth + 1))).toBe(true);
  // Elapsed time is spoken in full.
  await expect(compactItem(page, 'search').locator('.architect-worker-row')).toHaveAccessibleName(/^Make search results stream as they arrive, Working, running \d+ minutes? — open transcript$/);
  // Long runs stay compact: over an hour and over a day, each fitting the column, in full in the title.
  // 75 minutes reads "75m" (minutes up to 90m), never a floored "1h".
  await expect(compactItem(page, 'tests').locator('.architect-worker-elapsed')).toHaveText('75m');
  // A finished row's time says "ran" (a faint prefix), so it never reads like "1h ago"; a running one does not.
  await expect(compactItem(page, 'tests').locator('.architect-worker-elapsed')).toHaveAttribute('data-ran', '');
  expect(await compactItem(page, 'tests').locator('.architect-worker-elapsed').evaluate(cell => getComputedStyle(cell, '::before').content)).toMatch(/^"ran\s"/);
  await expect(compactItem(page, 'search').locator('.architect-worker-elapsed')).not.toHaveAttribute('data-ran');
  expect(await compactItem(page, 'search').locator('.architect-worker-elapsed').evaluate(cell => getComputedStyle(cell, '::before').content)).toBe('none');
  await expect(compactItem(page, 'tests').locator('.architect-worker-elapsed')).toHaveAttribute('title', 'ran 1 hour 15 minutes');
  await expect(compactItem(page, 'audit').locator('.architect-worker-elapsed')).toHaveText('1d');
  await expect(compactItem(page, 'audit').locator('.architect-worker-row')).toHaveAccessibleName('Audit search accessibility, Stopped, ran 1 day 2 hours — open transcript');
  expect(await panel(page).locator('.architect-worker-elapsed').evaluateAll(cells => cells.every(cell => cell.scrollWidth <= cell.clientWidth + 1))).toBe(true);
  // The meta line uses the full width, under the elapsed column too (no reserve).
  const metaRight = await compactItem(page, 'search').locator('.architect-worker-meta-line').evaluate(meta => ({ right: meta.getBoundingClientRect().right, pad: getComputedStyle(meta).paddingInlineEnd }));
  const elapsedRight = await compactItem(page, 'search').locator('.architect-worker-elapsed').evaluate(cell => cell.getBoundingClientRect().right);
  expect(metaRight.pad).toBe('0px');
  expect(Math.abs(metaRight.right - elapsedRight)).toBeLessThanOrEqual(1);
  // A queued row has no time and no status word: its elapsed column takes no width, and the name runs to the edge.
  const docsElapsed = compactItem(page, 'docs').locator('.architect-worker-elapsed');
  await expect(docsElapsed).toHaveText('');
  await expect(docsElapsed).toHaveCSS('display', 'none');
  const docsLine = await compactItem(page, 'docs').locator('.architect-worker-copy > .architect-worker-line').first().evaluate(line => ({ right: line.getBoundingClientRect().right, name: line.querySelector('strong')!.getBoundingClientRect().right }));
  expect(Math.abs(docsLine.right - docsLine.name)).toBeLessThanOrEqual(1);
  await expect(compactItem(page, 'search').locator('.architect-worker-effort [aria-hidden="true"]')).toHaveText('high');
  await expect(compactItem(page, 'search').locator('.architect-worker-effort .sr-only')).toHaveText('reasoning effort high');
  await expect(compactItem(page, 'styles').locator('.architect-worker-effort [aria-hidden="true"]')).toHaveText('x-high');
  await expect(compactItem(page, 'docs').locator('.architect-worker-effort')).toHaveCount(0);
  await expect(compactItem(page, 'index').locator('.architect-worker-attempt [aria-hidden="true"]')).toHaveText('×2');
  await expect(compactItem(page, 'index').locator('.architect-worker-attempt .sr-only')).toHaveText('attempt 2');
  await expect(compactItem(page, 'search').locator('.architect-worker-glyph')).toHaveAttribute('data-state-tone', 'team');
  // Failed reads as failed: the danger tone, never the amber of "needs you".
  await expect(compactItem(page, 'index').locator('.architect-worker-glyph')).toHaveAttribute('data-state-tone', 'danger');
  const toneOf = (locator: Locator) => locator.evaluate(element => getComputedStyle(element).color);
  expect(await page.evaluate(() => document.querySelectorAll('[data-state-tone="failed"]').length)).toBe(0);
  expect(await toneOf(compactItem(page, 'index').locator('.architect-worker-glyph'))).not.toBe(await toneOf(panel(page).locator('.architect-panel-tally-text .architect-tally-icon')));
  await expect(compactItem(page, 'tests').locator('.architect-worker-glyph')).toHaveAttribute('data-state-tone', 'ready');
  await expect(compactItem(page, 'search').locator('.architect-worker-elapsed')).toHaveText(/^\d+m$/);
  // A long name is cut to one line and keeps its full text in a title.
  const name = compactItem(page, 'search').locator('.architect-worker-copy strong');
  await expect(name).toHaveAttribute('title', 'Make search results stream as they arrive');
  // The tally fits the panel: the minor buckets move to its title when space is short.
  const tally = panel(page).locator('.architect-panel-tally-text');
  await expect(tally.locator('.architect-tally-asking')).toHaveText('1 needs you');
  await expect(tally.locator('.architect-tally-icon')).toHaveAttribute('data-state-tone', 'near');
  // Counted in the rows' order; a shortened line keeps a visible "+N more" so its counts add up to the workers.
  await expect(tally).toHaveAttribute('title', '1 needs you · 1 failed · 1 working · 1 queued · 1 stopped · 1 done');
  // Words first, glyphs as the fallback: at the default width the minor buckets (queued, stopped) fold into "+2 more"
  // while failed, working and done keep their words. "needs you" keeps its words: it is a button.
  await expect.poll(() => drawnText(tally)).toBe('1 needs you1 failed1 working1 done+2 more');
  // A dot separates the worded counts on screen: drawn out of flow in the gap (the line is no wider) with no content,
  // so screen readers skip it.
  for (const count of await tally.locator('.architect-tally-count[data-worded], .architect-tally-more').all()) {
    expect(await count.evaluate(element => { const dot = getComputedStyle(element, '::before'); return [dot.content, dot.position, dot.borderTopWidth]; })).toEqual(['""', 'absolute', '2px']);
  }
  for (const count of await tally.locator('.architect-tally-count').all()) { expect(await count.textContent()).toBe(await count.getAttribute('title')); await expect(count).toHaveAttribute('data-worded', ''); }
  // Wide enough, every bucket reads its words.
  await page.evaluate(() => { (document.querySelector('.agents-flyout') as HTMLElement).style.width = '600px'; });
  await expect.poll(() => drawnText(tally)).toBe('1 needs you1 failed1 working1 queued1 stopped1 done');
  for (const count of await tally.locator('.architect-tally-count').all()) { expect(await count.textContent()).toBe(await count.getAttribute('title')); await expect(count).toHaveAttribute('data-worded', ''); }
  // Narrower, the kept buckets go compact: the glyph (in its tone) and the number, the word in the title.
  await page.evaluate(() => { (document.querySelector('.agents-flyout') as HTMLElement).style.width = '340px'; });
  await expect.poll(() => drawnText(tally)).toBe('1 needs you111+2 more');
  await expect(tally.locator('.architect-tally-count').first().locator('.architect-tally-glyph')).toHaveAttribute('data-state-tone', 'danger');
  for (const count of await tally.locator('.architect-tally-count').all()) expect(await count.textContent()).toBe((await count.getAttribute('title'))!.split(' ')[0]);
  await page.evaluate(() => { (document.querySelector('.agents-flyout') as HTMLElement).style.width = '760px'; });
  await expect.poll(() => visibleTally(tally)).toEqual(['1 needs you', '1 failed', '1 working', '1 queued', '1 stopped', '1 done']);
  await expect(tally.locator('.architect-tally-more')).toHaveCount(0);
  await expect(panel(page).locator('.architect-panel-tally-readable')).toHaveText('1 failed · 1 working · 1 queued · 1 stopped · 1 done');
  // Read once: the visible line is hidden from screen readers except its button; the live copy speaks it.
  expect(await tally.evaluate(element => [...element.children].every(child => child.tagName === 'BUTTON' || child.classList.contains('architect-tally-more') || child.getAttribute('aria-hidden') === 'true'))).toBe(true);
  expect(await tally.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
  // The tally counts the workers, so the header's task count steps aside.
  await expect(panel(page).locator('.architect-panel-count')).toBeHidden();
  const bar = panel(page).getByRole('progressbar', { name: 'Workers done' });
  // Only done counts as progress: the failed and stopped workers do not.
  await expect(bar).toHaveAttribute('aria-valuenow', '1');
  await expect(bar).toHaveAttribute('aria-valuemax', '6');
  // Every row stays folded, the one that needs the user too: its row says so, and its transcript holds the request.
  await expect(panel(page).locator('.architect-worker-more:visible')).toHaveCount(0);
  await expect(statusOf(compactItem(page, 'styles'))).toHaveText('Needs you: approval');
  if (process.env.PANDACODE_SHOT) await panel(page).screenshot({ path: process.env.PANDACODE_SHOT });
});

test('a row unfolds its assignment and summary by click and keyboard, and opens its transcript', async ({ page }) => {
  await openShowcase(page);
  const failed = compactItem(page, 'index'), expand = failed.locator('.architect-worker-expand'), more = failed.locator('.architect-worker-more');
  const rowButton = failed.locator('.architect-worker-row');
  // The row only opens the transcript (no expanded state); the caret is the disclosure, and the row's
  // description says whether the details are shown.
  await expect(rowButton).not.toHaveAttribute('aria-expanded');
  await expect(rowButton).toHaveAccessibleName(/^Rebuild the index on change, Failed, ran \d+ minutes? — open transcript$/);
  await expect(rowButton).toHaveAccessibleDescription(/Details hidden/);
  await expect(expand).not.toHaveAttribute('aria-hidden');
  await expect(expand).toHaveAttribute('aria-expanded', 'false');
  await expect(expand).toHaveAttribute('aria-controls', /^architect-worker-more-/);
  // A neutral name; aria-expanded carries the state (the tooltip may say Show or Hide).
  await expect(expand).toHaveAccessibleName('Details for Rebuild the index on change');
  await expand.click();
  await expect(expand).toHaveAttribute('aria-expanded', 'true');
  await expect(rowButton).toHaveAccessibleDescription(/Details shown/);
  await expect(more).toBeVisible();
  await expect(more).toContainText('The sample build step failed');
  await expect(more).toContainText('Rebuild the index on change: sample assignment.');
  // The adjusted-effort note is in the details too (not only the meta line's title), below the error.
  await expect(more.locator('.architect-worker-error + .architect-worker-more-quiet')).toHaveText('Asked for high effort; this model ran at medium.');
  // The footer is the write scope only; model and effort are already on the row.
  await expect(more.locator('.architect-worker-more-foot small')).toHaveText('Write scope: src/index.ts');
  await expand.click();
  await expect(more).toBeHidden();

  // Keyboard: arrows walk the rows, right unfolds and left folds.
  const row = failed.locator('.architect-worker-row');
  await row.focus();
  await page.keyboard.press('ArrowRight');
  await expect(expand).toHaveAttribute('aria-expanded', 'true');
  await expect(rowButton).toHaveAccessibleDescription(/Details shown/);
  await page.keyboard.press('ArrowLeft');
  await expect(expand).toHaveAttribute('aria-expanded', 'false');
  await expect(rowButton).toHaveAccessibleDescription(/Details hidden/);
  await page.keyboard.press('ArrowDown');
  await expect(compactItem(page, 'search').locator('.architect-worker-row')).toBeFocused();

  // Enter on the current row opens its transcript; a failed auto-approval there is brought into view and focused.
  await compactItem(page, 'styles').locator('.architect-worker-row').focus();
  await page.keyboard.press('Enter');
  await expect(panel(page).locator('.architect-worker-approvals .approval-card')).toBeFocused();
  await expect(panel(page).locator('.architect-worker-approvals .approval-card')).toBeInViewport();
  // The worker's header (name and model) stays in view above it, whole.
  await expect(panel(page).locator('.architect-worker-meta')).toBeInViewport({ ratio: 1 });
  expect(await panel(page).locator('.architect-worker-meta').evaluate(meta => meta.getBoundingClientRect().top >= meta.closest('.architect-panel-scroll')!.getBoundingClientRect().top - 0.5)).toBe(true);
  // Deny and Approve sit apart from the request and from each other.
  const actions = panel(page).locator('.architect-worker-approvals .approval-card > div');
  expect(await actions.evaluate(row => {
    const [deny, approve] = [...row.querySelectorAll('button')].map(button => button.getBoundingClientRect());
    const request = row.parentElement!.querySelector('.architect-worker-request')!.getBoundingClientRect();
    return { gap: approve.left - deny.right >= 8, below: deny.top - request.bottom >= 8 };
  })).toEqual({ gap: true, below: true });
  await panel(page).getByRole('button', { name: 'Back to workers' }).click();

  // A finished worker shows its summary; its transcript is one click away.
  const done = compactItem(page, 'tests');
  await done.locator('.architect-worker-expand').click();
  await expect(done.locator('.architect-worker-more')).toContainText('Added three cases');
  await done.getByRole('button', { name: 'Open transcript', exact: true }).click();
  await expect(panel(page).locator('.architect-worker-detail')).toBeVisible();
  await expect(panel(page).locator('.architect-panel-tally')).toBeHidden();
  await panel(page).getByRole('button', { name: 'Back to workers' }).click();
  await expect(panel(page).locator('.architect-panel-tally')).toBeVisible();
});
});

test.describe('compact workers keyboard', () => {
  test('the list is one Tab stop: arrows move the current row, the caret is not a stop', async ({ page }) => {
    await openShowcase(page);
    const rows = panel(page).locator('.architect-worker-row');
    await expect(rows).toHaveCount(6);
    await expect(panel(page).locator('.architect-worker-row[tabindex="0"]')).toHaveCount(1);
    await expect(panel(page).locator('.architect-worker-expand:not([tabindex="-1"])')).toHaveCount(0);
    // The row opens the transcript; its description (meta line, details state, the one hint) tells it unfolds.
    const first = rows.first();
    await expect(first).not.toHaveAttribute('aria-expanded');
    await expect(first).not.toHaveAttribute('aria-controls');
    await expect(first).toHaveAttribute('aria-keyshortcuts', 'ArrowRight ArrowLeft Enter');
    await expect(first).not.toHaveAttribute('aria-description');
    // Each row: only its short details state and "Right arrow shows details"; the full hint is said once, by the list.
    // Each row: its meta line and its details state only; the keyboard hint is said once, by the list.
    await expect(first).toHaveAccessibleDescription(/GPT-6-Astra.*reasoning effort x-high.*attempt 2 Details hidden$/);
    await expect(panel(page).locator('.architect-worker-list')).toHaveAccessibleDescription(/Home and End jump to the first and last\. Right arrow shows details, left arrow hides them, Enter opens the transcript/);
    // A note is information, not an error.
    const docs = compactItem(page, 'docs');
    await docs.locator('.architect-worker-row').focus();
    await page.keyboard.press('ArrowRight');
    await expect(docs.locator('.architect-worker-more-quiet')).toContainText('has no reasoning effort setting');
    await expect(docs.locator('.architect-worker-error')).toHaveCount(0);
    // The queue reason is on the meta line (cut when short of room) and whole in the details.
    await expect(docs.locator('.architect-worker-meta-line')).toContainText('Waiting for a dependency');
    await expect(docs.locator('.architect-worker-more-queue')).toHaveText('Waiting for a dependency');
    await page.keyboard.press('ArrowLeft');
    await rows.first().focus();
    await page.keyboard.press('ArrowDown');
    await expect(rows.nth(1)).toBeFocused();
    await expect(rows.nth(1)).toHaveAttribute('tabindex', '0');
    await expect(rows.first()).toHaveAttribute('tabindex', '-1');
    await page.keyboard.press('End');
    await expect(rows.last()).toBeFocused();
    // Tab leaves the list rather than walking every row and caret.
    await page.keyboard.press('Tab');
    expect(await page.evaluate(() => document.activeElement?.closest('.architect-worker-item') === null || !!document.activeElement?.closest('.architect-worker-more'))).toBe(true);
    await page.keyboard.press('Shift+Tab');
    await expect(rows.last()).toBeFocused();
  });
});

test.describe('compact workers tally', () => {
  test('"needs you" jumps to the worker, and the full tally returns when the panel widens', async ({ page }) => {
    await openShowcase(page);
    const tally = panel(page).locator('.architect-panel-tally-text');
    await tally.getByRole('button', { name: '1 needs you' }).click();
    await expect(compactItem(page, 'styles').locator('.architect-worker-row')).toBeFocused();
    const full = '1 needs you · 1 failed · 1 working · 1 queued · 1 stopped · 1 done';
    await expect(tally).toHaveAttribute('title', full);
    await page.evaluate(() => { (document.querySelector('.agents-flyout') as HTMLElement).style.width = '320px'; });
    // Narrow, it ends with a "+N" button that names what it hides; the visible counts still add up.
    await expect.poll(async () => (await visibleTally(tally)).at(-1)).toMatch(/^\d+ more: /);
    expect(tallySum(await visibleTally(tally))).toBe(6);
    const more = tally.locator('.architect-tally-more');
    // A real button: keyboard focus and Enter unfold the hidden counts on a line of their own, and fold them again.
    await expect(panel(page).locator('.architect-panel-tally-readable')).toHaveText(full.replace('1 needs you · ', ''));
    await expect(more).toHaveAttribute('title', /stopped/);
    // On screen it says "+N more"; its accessible name still lists what it hides.
    await expect(more).toHaveText(/^\+\d more$/);
    await expect(more).toHaveAccessibleName(/^Show \d more: /);
    const hidden = panel(page).locator('#architect-tally-hidden');
    await expect(more).toHaveAttribute('aria-expanded', 'false');
    await expect(more).toHaveAttribute('aria-controls', 'architect-tally-hidden');
    await expect(hidden).toBeHidden();
    await more.focus();
    await expect(more).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(more).toHaveAttribute('aria-expanded', 'true');
    await expect(hidden).toBeVisible();
    // Open, the button says "Hide" (its name still starts with what it says), and the unfolded line uses the same
    // compact glyph counts, each saying its word to screen readers.
    await expect(more).toHaveText('Hide');
    await expect(more).toHaveAccessibleName(/^Hide \d more: /);
    await expect(hidden.locator('.architect-tally-count[title="1 stopped"] .architect-tally-glyph svg')).toHaveCount(1);
    await expect(hidden.locator('.architect-tally-count[title="1 stopped"] .sr-only')).toHaveText('1 stopped');
    expect(await drawnText(hidden)).toMatch(/^1+$/);
    // The shown counts plus the unfolded ones add up to every worker.
    expect(tallySum((await visibleTally(tally)).slice(0, -1)) + tallySum(await visibleTally(hidden))).toBe(6);
    expect(await tally.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true);
    await page.keyboard.press('Enter');
    await expect(more).toHaveAttribute('aria-expanded', 'false');
    await expect(more).toHaveText(/^\+\d more$/);
    await expect(more).toHaveAccessibleName(/^Show \d more: /);
    await expect(hidden).toBeHidden();
    // Its one focus ring is inset and inside the tally's clip box.
    await page.keyboard.press('Shift');
    await tally.getByRole('button', { name: '1 needs you' }).focus();
    const ring = await tally.getByRole('button', { name: '1 needs you' }).evaluate(button => {
      const style = getComputedStyle(button), box = button.getBoundingClientRect(), clip = button.parentElement!.getBoundingClientRect();
      return { visible: button.matches(':focus-visible'), style: style.outlineStyle, offset: style.outlineOffset, inside: box.top >= clip.top - 0.5 && box.bottom <= clip.bottom + 0.5 && box.left >= clip.left - 0.5 };
    });
    expect(ring).toEqual({ visible: true, style: 'solid', offset: '-2px', inside: true });
    await page.evaluate(() => { (document.querySelector('.agents-flyout') as HTMLElement).style.width = '760px'; });
    await expect.poll(() => visibleTally(tally)).toEqual(full.split(' · '));
  });
});

test.describe('worker approval card reveal', () => {
  test('a short window keeps the sticky worker header in view over the revealed card, which names its worker', async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 700 });
    await openShowcase(page);
    await compactItem(page, 'styles').locator('.architect-worker-row').focus();
    await page.keyboard.press('Enter');
    const card = panel(page).locator('.architect-worker-approvals .approval-card');
    await expect(card).toBeFocused();
    await expect(card).toHaveAccessibleName(/ needs you: approval: /);
    const name = await panel(page).locator('.architect-worker-meta strong').textContent();
    expect((await card.getAttribute('aria-label'))!.startsWith(`${name} needs you: approval: `)).toBe(true);
    const meta = panel(page).locator('.architect-worker-meta');
    await expect(meta).toHaveCSS('position', 'sticky');
    // The pinned band runs edge to edge of the scroller (inside any scrollbar gutter), once the panel has settled.
    await expect.poll(() => meta.evaluate(element => {
      const scroller = element.closest('.architect-panel-scroll')!, box = element.getBoundingClientRect(), outer = scroller.getBoundingClientRect();
      return Math.abs(box.left - outer.left - scroller.clientLeft) <= 0.5 && Math.abs(box.right - (outer.left + scroller.clientLeft + scroller.clientWidth)) <= 0.5;
    })).toBe(true);
    // Whole and inside the scroller, and the card's top is not under it.
    await expect.poll(() => meta.evaluate(element => {
      const box = element.getBoundingClientRect(), scroller = element.closest('.architect-panel-scroll')!.getBoundingClientRect();
      const card = document.querySelector('.architect-worker-approvals .approval-card')!.getBoundingClientRect();
      return box.top >= scroller.top - 0.5 && box.bottom <= scroller.bottom + 0.5 && card.top >= box.bottom - 0.5;
    })).toBe(true);
    await expect(meta).toBeInViewport({ ratio: 1 });
    await expect(card).toBeInViewport();
  });
});

test.describe('compact workers tally announcements', () => {
  test('a repaint with unchanged counts leaves the tally untouched, and its live region holds plain text', async ({ page }) => {
    const start = team('session-2', { workers: [worker('build', { status: 'running' }), worker('review', { status: 'queued' })] });
    await installArchitect(page, { 'session-2': start });
    await openWorkers(page).click();
    const live = panel(page).locator('.architect-panel-live');
    // Opening the panel announces nothing.
    await expect(panel(page).locator('.architect-panel-tally-readable')).toHaveText('1 working · 1 queued');
    await expect(live).toHaveText('');
    await expect(live).toHaveAttribute('aria-live', 'polite');
    await expect(live.locator('button')).toHaveCount(0);
    await expect(panel(page).locator('.architect-panel-tally-text')).not.toHaveAttribute('aria-live');
    await page.evaluate(() => {
      const tally = document.querySelector('.architect-panel-tally')!;
      (window as any).__tallyMutations = 0;
      new MutationObserver(records => { (window as any).__tallyMutations += records.length; }).observe(tally, { subtree: true, childList: true, characterData: true, attributes: true });
    });
    // A summary changes (a repaint) but no count does.
    await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), { ...start, revision: 2, workers: [worker('build', { status: 'running', summary: 'Half done.' }), worker('review', { status: 'queued' })] });
    await panel(page).locator('.architect-worker-item[data-worker-id="build"] .architect-worker-expand').click();
    await expect(panel(page).locator('.architect-worker-item[data-worker-id="build"] .architect-worker-more')).toContainText('Half done.');
    expect(await page.evaluate(() => (window as any).__tallyMutations)).toBe(0);
    // Working → done is not announced; a failure is.
    await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), { ...start, revision: 3, workers: [worker('build', { status: 'completed' }), worker('review', { status: 'queued' })] });
    await expect(panel(page).locator('.architect-panel-tally-text')).toHaveAttribute('title', '1 queued · 1 done');
    await expect(live).toHaveText('');
    // What a screen reader finds on the tally is current, though nothing was announced.
    const readable = panel(page).locator('.architect-panel-tally-readable');
    await expect(readable).toHaveText('1 queued · 1 done');
    await expect(readable).not.toHaveAttribute('aria-live');
    await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), { ...start, revision: 4, workers: [worker('build', { status: 'completed' }), worker('review', { status: 'failed' })] });
    await expect(live).toHaveText('1 failed · 1 done');
  });
});

test.describe('compact workers states', () => {
  test('an empty team is a sentence, not a list; a queued worker shows its reason without an effort', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { status: 'running', workers: [] }) });
    await openWorkers(page).click();
    const list = panel(page).locator('.architect-worker-list');
    await expect(list).toContainText('The architect is planning its first assignments.');
    await expect(list).not.toHaveAttribute('role');
    await expect(list).not.toHaveAttribute('aria-label');
    await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), team('session-2', { revision: 2, workers: [worker('build', { status: 'running' }), worker('review', { status: 'queued', dependsOn: ['build'] })] }));
    await expect(list).toHaveAttribute('role', 'list');
    await expect(list).toHaveAttribute('aria-label', 'Workers');
    const meta = panel(page).locator('.architect-worker-item[data-worker-id="review"] .architect-worker-meta-line');
    // Queued: only the reason on the meta line (the model is in the details); the effort is its own label, never cut.
    await expect(meta.locator('small')).toHaveAttribute('title', /^Waiting for .+$/);
    await page.evaluate(() => { (document.querySelector('.agents-flyout') as HTMLElement).style.width = '220px'; });
    const effort = meta.locator('.architect-worker-effort');
    await expect(effort.locator('[aria-hidden="true"]')).toHaveText('medium');
    await expect(effort).toBeVisible();
    expect(await effort.evaluate(element => element.scrollWidth <= element.clientWidth + 1 && element.getBoundingClientRect().width > 0)).toBe(true);
    expect(await meta.locator('small').evaluate(element => element.scrollWidth > element.clientWidth)).toBe(true);
    await page.evaluate(() => { (document.querySelector('.agents-flyout') as HTMLElement).style.width = ''; });
    // The whole reason is in the row's title and in its unfolded details.
    const queued = panel(page).locator('.architect-worker-item[data-worker-id="review"]');
    await expect(queued.locator('.architect-worker-row')).toHaveAttribute('title', /^Reviewer · Waiting for .+$/);
    await queued.locator('.architect-worker-expand').click();
    await expect(queued.locator('.architect-worker-more-queue')).toHaveText(/^Waiting for .+$/);
    await expect(panel(page).locator('.architect-worker-item[data-worker-id="build"] .architect-worker-effort [aria-hidden="true"]')).toHaveText('high');
  });
  test('a long request scrolls in a labelled region with a hint, above Approve', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { workers: [worker('build', { status: 'running' })] }) });
    await openWorkers(page).click();
    await row(page, 'build').click();
    const command = Array.from({ length: 60 }, (_, line) => `rm -rf ./build/output-${line} && echo "cleaned ${line}" # step ${line} of a long cleanup`).join('\n');
    await page.evaluate(text => (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'approval', requestId: 'long-build', text }), command);
    // The one legacy path: the transcript's card.
    const card = panel(page).locator('.architect-worker-approvals .approval-card');
    const request = card.locator('.architect-worker-request');
    await expect(request).toHaveText(command);
    await expect(card.locator('.architect-worker-more-label')).toHaveText('Request');
    const layout = await card.evaluate(element => {
      const request = element.querySelector<HTMLElement>('.architect-worker-request')!, approve = [...element.querySelectorAll<HTMLElement>('button')].find(button => button.textContent === 'Approve')!;
      const line = parseFloat(getComputedStyle(request).lineHeight);
      return { scrolls: request.scrollHeight > request.clientHeight + 1, lines: Math.round((request.clientHeight - 12) / line), font: getComputedStyle(request).fontFamily, below: approve.getBoundingClientRect().top >= request.getBoundingClientRect().bottom };
    });
    // Capped at twelve lines; the rest scrolls, and Approve stays below.
    expect(layout).toMatchObject({ scrolls: true, lines: 12, below: true });
    expect(layout.font).toMatch(/mono/i);
    await expect(request).toHaveRole('region');
    await expect(request).toHaveAccessibleName('Request (scroll for more)');
    await expect(request).toHaveAttribute('tabindex', '0');
    await expect(card.locator('.architect-worker-request-hint')).toBeVisible();
    await expect(card.locator('.architect-worker-request-hint')).toHaveText('Scroll to read the full request');
    await request.focus();
    await expect(request).toBeFocused();
    await page.keyboard.press('End');
    await expect.poll(() => request.evaluate(element => element.scrollTop)).toBeGreaterThan(0);
    // A short request needs neither: no Tab stop, no hint.
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'approval_cancelled', requestId: 'long-build', text: '' }));
    await page.evaluate(() => (window as any).__architectTest.event({ sessionId: 'worker-build', kind: 'approval', requestId: 'short-build', text: 'Run the tests?' }));
    await expect(request).toHaveText('Run the tests?');
    await expect(request).not.toHaveAttribute('tabindex');
    await expect(card.locator('.architect-worker-request-hint')).toBeHidden();
  });
  test('an open row still shows hover, and the keyboard row lights its caret', async ({ page }) => {
    await installArchitect(page, { 'session-2': team('session-2', { workers: [worker('build', { status: 'running' }), worker('review', { status: 'queued' })] }) });
    await openWorkers(page).click();
    const item = panel(page).locator('.architect-worker-item[data-worker-id="build"]');
    await item.locator('.architect-worker-expand').click();
    await page.mouse.move(2, 2);
    const fill = () => item.evaluate(element => getComputedStyle(element).backgroundColor);
    const rowFill = () => item.locator('.architect-worker-row').evaluate(element => getComputedStyle(element).backgroundColor);
    // Fills fade (~180 ms): read each only once it has settled (two reads a fade apart agree).
    const settled = async (read: () => Promise<string>) => {
      let value = '';
      await expect.poll(async () => { const first = await read(); await page.waitForTimeout(250); value = await read(); return first === value; }, { timeout: 5000 }).toBe(true);
      return value;
    };
    const open = await settled(fill), rowOpen = await settled(rowFill);
    // Open is its own, persistent look (card fill and hairline), not the hover fill of a closed row.
    const closed = panel(page).locator('.architect-worker-item[data-worker-id="review"]');
    await closed.locator('.architect-worker-row').hover();
    const hovered = await settled(() => closed.evaluate(element => getComputedStyle(element).backgroundColor));
    expect(hovered).not.toBe(open);
    expect(await item.evaluate(element => getComputedStyle(element).boxShadow)).not.toBe('none');
    await page.mouse.move(2, 2);
    // The open card keeps its single fill under the pointer (no second tint on its header); the caret brightens.
    const caretColor = () => item.locator('.architect-worker-expand').evaluate(element => getComputedStyle(element).color);
    const caretIdle = await settled(caretColor);
    await item.locator('.architect-worker-row').hover();
    await expect.poll(caretColor).not.toBe(caretIdle);
    expect(await settled(rowFill)).toBe(rowOpen);
    expect(await settled(fill)).toBe(open);
    await item.locator('.architect-worker-more').hover({ position: { x: 40, y: 10 } });
    expect(await settled(fill)).toBe(open);
    // Buttons inside a hovered item add no second fill.
    await item.getByRole('button', { name: 'Open transcript', exact: true }).hover();
    expect(await item.getByRole('button', { name: 'Open transcript', exact: true }).evaluate(button => getComputedStyle(button).backgroundColor)).toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
    await page.mouse.move(2, 2);
    await page.keyboard.press('Shift');
    await panel(page).locator('.architect-worker-item[data-worker-id="review"] .architect-worker-row').focus();
    const caret = panel(page).locator('.architect-worker-item[data-worker-id="review"] .architect-worker-expand');
    // One focus indicator: the row's ring; the caret only brightens (no ring of its own).
    const idle = await panel(page).locator('.architect-worker-item[data-worker-id="build"] .architect-worker-expand').evaluate(element => getComputedStyle(element).color);
    await expect.poll(() => caret.evaluate(element => getComputedStyle(element).color)).not.toBe(idle);
    expect(await caret.evaluate(element => getComputedStyle(element).boxShadow)).toBe('none');
  });
});

test.describe('compact workers order', () => {
  const ids = (page: Page) => panel(page).locator('.architect-worker-row').evaluateAll(rows => rows.map(row => (row as HTMLElement).dataset.workerId));
  test('rows hold still under the pointer and keyboard focus, and reorder once the reader leaves', async ({ page }) => {
    const start = team('session-2', { workers: [worker('build', { status: 'running' }), worker('review', { status: 'queued' })] });
    await installArchitect(page, { 'session-2': start });
    await openWorkers(page).click();
    await expect.poll(() => ids(page)).toEqual(['build', 'review']);
    // The pointer rests on the list: build finishing does not move it under the pointer.
    await row(page, 'review').hover();
    await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), { ...start, revision: 2, workers: [worker('build', { status: 'completed' }), worker('review', { status: 'queued' })] });
    await expect(statusOf(row(page, 'build'))).toHaveText('Done');
    expect(await ids(page)).toEqual(['build', 'review']);
    await page.mouse.move(2, 2);
    await expect.poll(() => ids(page)).toEqual(['review', 'build']);
    // Keyboard focus holds the order too, and keeps its row.
    await row(page, 'build').focus();
    await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), { ...start, revision: 3, workers: [worker('build', { status: 'completed' }), worker('review', { status: 'failed' })] });
    await expect(statusOf(row(page, 'review'))).toHaveText('Failed');
    // Build works again and review stops: working now comes before stopped, but the focused order holds.
    await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), { ...start, revision: 4, workers: [worker('build', { status: 'running' }), worker('review', { status: 'stopped' })] });
    await expect(statusOf(row(page, 'build'))).toHaveText('Working');
    expect(await ids(page)).toEqual(['review', 'build']);
    await expect(row(page, 'build')).toBeFocused();
    await panel(page).locator('.architect-close').focus();
    await expect.poll(() => ids(page)).toEqual(['build', 'review']);
    // A sub-worker arriving while the order is held joins its parent, not the end (unheld, review would lead).
    await row(page, 'review').hover();
    const child = { ...worker('build', { status: 'running' }), id: 'build-child', name: 'Build helper', sessionId: 'worker-build-child', parentWorker: 'build' };
    await page.evaluate(snapshot => (window as any).__architectTest.publish(snapshot), { ...start, revision: 5, workers: [worker('build', { status: 'completed' }), worker('review', { status: 'failed' }), child] });
    await expect(row(page, 'build-child')).toBeAttached();
    expect(await ids(page)).toEqual(['build', 'build-child', 'review']);
  });
});

