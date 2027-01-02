import { expect, test, type Page } from '@playwright/test';

const sidebar = (page: Page) => page.getByRole('region', { name: 'Bots', exact: true });

async function showBots(page: Page): Promise<void> {
  await page.goto('/?bots=sample');
  const bar = page.locator('.sidebar-bots-bar');
  if (await bar.getAttribute('aria-pressed') !== 'true') await bar.click();
  await expect(sidebar(page)).toBeVisible();
}

test.describe('shared bot channels', () => {

  test('loads actual file icons without importing the entire icon catalog in Channel preview', async ({ page }) => {
    // This is an asset-loading check, not a live wallpaper or motion test.
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const iconModules: string[] = [];
    page.on('request', request => {
      const url = new URL(request.url());
      if (url.pathname.includes('/material-icon-theme/icons/') &&
          url.searchParams.has('import') && url.searchParams.has('url')) iconModules.push(url.pathname);
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
    // This suite uses the actual Vite preview modules (including preview-bots
    // fixture routes), so exercise the same dev asset resolver as the application.
    const urls = await page.evaluate(async moduleUrl => {
      const { fileIconUrl } = await import(moduleUrl);
      const urls: string[] = [fileIconUrl('example.unknown', false), fileIconUrl('README.md', false)];
      await Promise.all(urls.map(async url => {
        const image = new Image();
        image.src = url;
        await image.decode();
      }));
      return urls;
    }, '/src/file-icons.ts');
    expect(urls.map(url => new URL(url).pathname.split('/').at(-1))).toEqual(['file.svg', 'markdown.svg']);
    expect(iconModules, 'unused SVG URL modules must not compete with Channel rendering').toEqual([]);
  });

  test('a completed post in a departed Channel cannot invalidate the active detail read', async ({ page }) => {
    test.setTimeout(60_000);
    await page.addInitScript(() => {
      const w = window as any;
      w.__previewSharedChannelGate = (operation: 'detail' | 'post', channelId: string) => {
        if (operation === 'post' && channelId === 'sample-launch')
          return new Promise<void>(resolve => { w.__releaseLaunchPost = resolve; });
        if (operation === 'detail' && w.__otherChannelGate) {
          if (channelId === 'sample-launch') w.__lateLaunchReads = (w.__lateLaunchReads ?? 0) + 1;
          if (channelId === w.__followupChannelId) {
            w.__otherChannelReadStarted = true;
            return w.__otherChannelGate;
          }
        }
      };
    });
    await showBots(page);
    const launch = sidebar(page).getByRole('button', { name: '#launch' });
    await expect(launch).toBeVisible();
    await page.evaluate(async path => {
      const { invoke } = await import(path);
      const initial = await invoke('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const next = await invoke('bot_shared_channel_create', { name: 'followup', memberIds: initial.memberIds.slice(0, 1) });
      (window as any).__followupChannelId = next.id;
      await invoke('bot_shared_channel_post', { channelId: next.id, text: 'Current Channel detail' });
    }, '/src/preview.ts');
    await launch.click();
    await page.getByRole('textbox', { name: 'Message channel' }).fill('Complete this post after navigation');
    await page.locator('#shared-channel-composer button[type=submit]').click();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseLaunchPost)).toBe('function');

    await page.evaluate(() => {
      const w = window as any;
      w.__otherChannelGate = new Promise<void>(resolve => { w.__releaseOtherChannel = resolve; });
    });
    await sidebar(page).getByRole('button', { name: '#followup' }).click();
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__otherChannelReadStarted))).toBe(true);

    const lateReads = await page.evaluate(async path => {
      const { listen } = await import(path);
      const w = window as any;
      const committed = new Promise<void>(resolve => {
        const stop = listen('bot-shared-channel-changed', (event: { channelId: string }) => {
          if (event.channelId !== 'sample-launch') return;
          stop();
          resolve();
        });
      });
      w.__releaseLaunchPost();
      await committed;
      // The preview event confirms the post committed. Give its caller's
      // promise continuations one task boundary before opening the detail gate.
      await new Promise(resolve => setTimeout(resolve, 0));
      const reads = w.__lateLaunchReads ?? 0;
      w.__releaseOtherChannel();
      return reads;
    }, '/src/preview.ts');
    expect.soft(lateReads, 'the departed Channel must not start another detail read').toBe(0);
    await expect(page.locator('#breadcrumb')).toContainText('#followup');
    await expect(page.locator('.bc-history')).toContainText('Current Channel detail');
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toBeVisible();
    await expect(page.locator('.bc-history')).not.toContainText('Complete this post after navigation');
  });

  test('shared channel composition derives all seven A/D/N mode readouts', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();

    const modes = [
      { id: 'M1', automatic: true, branches: [] },
      { id: 'M2', automatic: false, branches: ['direct'] },
      { id: 'M3', automatic: true, branches: ['direct'] },
      { id: 'M4', automatic: false, branches: ['nested'] },
      { id: 'M5', automatic: true, branches: ['nested'] },
      { id: 'M6', automatic: false, branches: ['direct', 'nested'] },
      { id: 'M7', automatic: true, branches: ['direct', 'nested'] },
    ] as const;
    const automatic = panel.locator('[data-bc-automatic-enabled]');
    const rows = panel.locator('[data-bc-reviewer-row]');
    await expect(panel.locator('[data-bc-source-mode]')).toHaveCount(7);
    for (const mode of modes) {
      await automatic.setChecked(mode.automatic);
      for (let index = 0; index < await rows.count(); index++) {
        const row = rows.nth(index);
        const reviewer = row.locator('[data-bc-reviewer]');
        if (await reviewer.isChecked()) await reviewer.uncheck();
      }
      for (const [index, branch] of mode.branches.entries()) {
        const row = rows.nth(index);
        await row.locator('[data-bc-reviewer]').check();
        await row.getByRole('combobox', { name: 'Reviewer branch' }).selectOption(branch);
      }

      const sources = [mode.automatic && 'A', mode.branches.includes('direct') && 'D', mode.branches.includes('nested') && 'N'].filter(Boolean).join(' + ');
      await expect(panel.locator('[data-bc-source-summary]')).toHaveText(`Sources ${sources} · ${mode.id}`);
      await expect(panel.locator('[data-bc-source-mode][aria-current="true"]')).toHaveCount(1);
      await expect(panel.locator(`[data-bc-source-mode="${mode.id}"]`)).toHaveAttribute('aria-current', 'true');
    }
  });

  test('shared channel schema-v1 preview shows the draft without implying review evidence', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();

    const preview = panel.locator('[data-bc-plan-preview]');
    const previewText = panel.locator('[data-bc-plan-preview-text]');
    await expect(preview).toBeVisible();
    await expect(previewText).toContainText('Draft only · configuration preview, not a review result');
    await expect(previewText).toContainText('Schema version: 1');
    await expect(previewText).toContainText('Reviewer sources: A · M1');
    await expect(previewText).toContainText('A · Automatic Architect reviewers: Auto');
    await expect(previewText).toContainText('Strategy: S1 · Parallel');
    await expect(previewText).toContainText('Architect-provided criteria are not included in this composer preview.');
    await expect(previewText).toContainText('Evidence status: not evaluated in this preview.');

    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
    await panel.locator('[data-bc-criterion-field="description"]').fill('Check the acceptance evidence.');
    await expect(previewText).toContainText('Criteria source: User');
    await expect(previewText).toContainText('Check the acceptance evidence.');
  });

  test('shared Council state ignores a higher-revision event from an earlier cycle', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('pandacode.teamClassic', 'false'));
    await showBots(page);
    await expect.poll(() => page.evaluate(() => typeof (window as any).__previewEmit), { timeout: 15_000 }).toBe('function');
    await expect.poll(() => page.evaluate(() => (window as any).__previewListenerCount?.('architect-event') ?? 0), { timeout: 15_000 }).toBeGreaterThan(0);
    const sessionId = await page.locator('#prompt').getAttribute('data-session-id');
    if (!sessionId) throw new Error('Expected the active conversation prompt to identify its session.');
    const current = {
      sessionId,
      config: { workers: [], maxParallel: 0, maxRounds: 1, maxAssignments: 0, workspace: 'shared', summaryLimit: 0, rosterOnly: true, name: 'Current cycle team' },
      status: 'running', round: 1, revision: 20, workers: [], councilSince: 200, updatedAt: 1_800_000_001_000,
    };
    const emit = (snapshot: unknown) => page.evaluate(value => (window as any).__previewEmit('architect-event', value), snapshot);
    const team = page.locator('#team-trigger');
    await emit(current);
    await expect(team).toHaveAttribute('aria-label', 'Current cycle team: on');

    await emit({ ...current, config: { ...current.config, name: 'Stale cycle team' }, status: 'completed', revision: 99, councilSince: 100 });
    await expect(team).toHaveAttribute('aria-label', 'Current cycle team: on');

    await emit({ ...current, config: { ...current.config, name: 'Next cycle team' }, revision: 100, councilSince: 300 });
    await expect(team).toHaveAttribute('aria-label', 'Next cycle team: on');
  });

  test('bot collaboration: Council opens from the channel footer, keeps settings in the form and closes with Escape', async ({ page }) => {
    // The full preview initializes channel state before exercising the Council controls.
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    const trigger = composer.locator('.bc-council-trigger');
    const panel = composer.getByRole('dialog', { name: 'Council' });

    await expect(trigger).toBeVisible({ timeout: 15_000 });
    await expect(panel).toBeHidden();
    await expect(composer.locator('.bc-council-controls')).toBeHidden();
    await trigger.click();
    await expect(panel).toBeVisible();
    await expect(trigger).toHaveAttribute('aria-expanded', 'true');
    const enabled = panel.getByRole('switch', { name: 'Council' });
    await expect(enabled).toBeFocused();
    await expect(panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' })).toBeVisible();
    const automaticReviewers = panel.getByRole('radio', { name: 'Automatic native reviewers' });
    const selectedChannelBots = panel.getByRole('radio', { name: 'Selected channel bots' });
    await expect(panel.getByRole('radio')).toHaveCount(2);
    await expect(automaticReviewers).toBeChecked();
    await expect(selectedChannelBots).not.toBeChecked();
    await page.keyboard.press('Tab');
    await expect(panel.getByRole('button', { name: '7.0', exact: true })).toBeFocused();
    await enabled.focus();
    await enabled.check();
    await panel.getByRole('button', { name: '8.5', exact: true }).click();
    await panel.getByRole('button', { name: '5', exact: true }).click();
    await expect(trigger).toHaveAttribute('aria-label', 'Council: on');
    await expect(panel.getByRole('button', { name: '8.5', exact: true })).toHaveAttribute('aria-pressed', 'true');
    const values = await composer.evaluate(form => {
      const data = new FormData(form as HTMLFormElement);
      return { enabled: data.get('councilEnabled'), target: data.get('councilTarget'), rounds: data.get('councilMaxRounds'), hasComposition: data.has('councilComposition') };
    });
    expect(values).toEqual({ enabled: 'on', target: '8.5', rounds: '5', hasComposition: false });

    // The number fields still permit values outside the presets.
    await panel.getByRole('spinbutton', { name: 'Custom target score' }).fill('6.5');
    await expect(panel.getByRole('button', { name: '8.5', exact: true })).toHaveAttribute('aria-pressed', 'false');
    await page.keyboard.press('Escape');
    await expect(panel).toBeHidden();
    await expect(trigger).toBeFocused();
    await expect(trigger).toHaveAttribute('aria-expanded', 'false');
    await expect(trigger).toHaveAttribute('aria-label', 'Council: on');
    await prompt.fill('Keep the message composer independent');
    await expect(prompt).toHaveValue('Keep the message composer independent');
    await expect(composer.locator('.bc-council-controls')).toBeHidden();
  });

  test('shared channel submission preserves schema-v1 Council composition', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    const councilTrigger = composer.locator('.bc-council-trigger');
    const reviewerRows = panel.locator('[data-bc-reviewer-row]');
    const reviewers = panel.locator('[data-bc-reviewer]');
    const configureComposition = async (strategy: string) => {
      await panel.getByRole('switch', { name: 'Council' }).check();
      await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
      await panel.getByRole('combobox', { name: 'Automatic reviewer count' }).selectOption('2');
      await reviewers.nth(1).check();
      await reviewers.nth(2).check();
      await reviewerRows.nth(1).getByRole('combobox', { name: 'Reviewer branch' }).selectOption('direct');
      const nestedPolicy = reviewerRows.nth(2).locator('[data-bc-nested-policy]');
      await reviewerRows.nth(2).getByRole('combobox', { name: 'Reviewer branch' }).selectOption('nested');
      await nestedPolicy.getByRole('combobox', { name: 'Task template' }).selectOption('validated_default');
      await nestedPolicy.getByRole('combobox', { name: 'Child criteria' }).selectOption('hybrid');
      await nestedPolicy.getByRole('spinbutton', { name: 'Child reviewers' }).fill('3');
      await nestedPolicy.getByRole('spinbutton', { name: 'Child target' }).fill('8.5');
      await nestedPolicy.getByRole('spinbutton', { name: 'Child max rounds' }).fill('4');
      await nestedPolicy.getByRole('combobox', { name: 'Escalation' }).selectOption('on_trigger');
      await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
      const criterion = panel.locator('[data-bc-criterion]').first();
      await criterion.getByRole('textbox', { name: 'Criterion ID' }).fill('channel-review');
      await criterion.getByRole('textbox', { name: 'Lens' }).fill('correctness');
      await criterion.getByRole('textbox', { name: 'Description' }).fill('Check correctness and evidence.');
      await criterion.getByRole('spinbutton', { name: 'Target' }).fill('8.5');
      const strategyPicker = panel.getByRole('combobox', { name: 'Execution strategy' });
      await expect(strategyPicker).toHaveValue('parallel');
      await expect(panel.getByRole('option', { name: 'S1 · Parallel' })).toBeEnabled();
      await expect(panel.getByRole('option', { name: 'S2 · Escalated / on-demand' })).toBeEnabled();
      await expect(panel.getByRole('option', { name: 'S3 · Two-phase' })).toBeEnabled();
      await strategyPicker.selectOption(strategy);
      const selectedBotIds = await reviewers.evaluateAll(inputs => inputs.filter(input => (input as HTMLInputElement).checked).map(input => (input as HTMLInputElement).value));
      return {
        selectedBotIds,
        composition: {
          schemaVersion: 1,
          automatic: { enabled: true, count: 2 },
          selected: [
            { botId: selectedBotIds[0], mode: 'direct', required: true },
            { botId: selectedBotIds[1], mode: 'nested', required: true, nested: { template: 'validated_default', childCriteriaSource: 'hybrid', childReviewerCount: 3, target: 8.5, maxRounds: 4, escalation: 'on_trigger' } },
          ],
          criteriaSource: 'user',
          criteria: [{ id: 'channel-review', lens: 'correctness', description: 'Check correctness and evidence.', required: true, target: 8.5, evidenceRequired: true, source: 'user' }],
          strategy,
          limits: { maxDepth: 2, maxRootSeats: 8, maxConcurrentLeaves: 64, maxLeafReviewsPerRound: 128, timeoutMs: 86_400_000, maxEstimatedCostMicros: 1_000_000 },
        },
      };
    };
    const posts = () => page.evaluate(() => (window as any).__previewSharedChannelPosts ?? []);
    for (const [index, value] of ['parallel', 'escalated', 'two_phase'].entries()) {
      if (index > 0) {
        await councilTrigger.click();
        await expect(panel).toBeVisible();
      }
      const { selectedBotIds, composition } = await configureComposition(value);
      await prompt.fill(`Preserve the ${value} Council plan`);
      await composer.locator('button[type="submit"]').click();
      await expect(panel).toBeHidden();
      await expect.poll(async () => (await posts()).length).toBe(index + 1);
      await expect(composer.locator('button[type="submit"]')).toBeEnabled();
      expect((await posts())[index]).toEqual({
        channelId: 'sample-launch',
        text: `Preserve the ${value} Council plan`,
        council: { target: 9, maxRounds: 10, reviewers: 2, reviewerBotIds: selectedBotIds, composition: { ...composition, strategy: value } },
      });
    }
  });

  test('no-mention M2 composition accepts two non-lead reviewers beside the fallback lead', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
    await panel.getByRole('checkbox', { name: 'Include automatic Architect reviewers (A)' }).uncheck();
    const rows = panel.locator('[data-bc-reviewer-row]');
    const names = await rows.locator('.council-composition-bot strong').allTextContents();
    expect(names).toEqual(['Scout', 'Writer', 'Ledger', 'Dozy']);
    const reviewers = panel.locator('[data-bc-reviewer]');
    await reviewers.nth(1).check();
    await reviewers.nth(2).check();
    await expect(panel.locator('[data-bc-source-summary]')).toHaveText('Sources D · M2');
    const selected = await reviewers.evaluateAll(inputs => inputs.filter(input => (input as HTMLInputElement).checked).map(input => (input as HTMLInputElement).value));
    await prompt.fill('Review the launch plan without naming an executor');
    expect(await prompt.inputValue()).not.toMatch(/@/);

    await composer.locator('button[type="submit"]').click();
    const posts = () => page.evaluate(() => (window as any).__previewSharedChannelPosts ?? []);
    await expect.poll(async () => (await posts()).length).toBe(1);
    expect((await posts())[0]).toMatchObject({
      channelId: 'sample-launch',
      text: 'Review the launch plan without naming an executor',
      council: {
        reviewers: 0,
        reviewerBotIds: selected,
        composition: {
          schemaVersion: 1,
          automatic: { enabled: false, count: 0 },
          selected: selected.map((botId: string) => ({ botId, mode: 'direct', required: true })),
        },
      },
    });
  });

  test('no-mention M2 composition rejects a selected fallback lead', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
    await panel.getByRole('checkbox', { name: 'Include automatic Architect reviewers (A)' }).uncheck();
    const rows = panel.locator('[data-bc-reviewer-row]');
    await expect(rows.first().locator('.council-composition-bot strong')).toHaveText('Scout');
    await panel.locator('[data-bc-reviewer]').nth(0).check();
    await panel.locator('[data-bc-reviewer]').nth(1).check();
    await expect(panel.locator('[data-bc-source-summary]')).toHaveText('Sources D · M2');
    await prompt.fill('Review without explicit @mentions');

    await composer.locator('button[type="submit"]').click();
    const posts = () => page.evaluate(() => (window as any).__previewSharedChannelPosts ?? []);
    expect(await posts()).toHaveLength(0);
    await expect(page.locator('#toast')).toContainText('A message executor cannot also be one of its Council reviewers.');
    await expect(composer).toHaveAttribute('aria-busy', 'false');
  });

  test('shared Channel preserves multiple distinct user criteria through refresh and rejects duplicates', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    let composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    let panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('hybrid');

    let criteria = panel.locator('[data-bc-criterion]');
    await criteria.first().locator('[data-bc-criterion-field="id"]').fill('security');
    await criteria.first().locator('[data-bc-criterion-field="lens"]').fill('Authorization boundary');
    await criteria.first().locator('[data-bc-criterion-field="description"]').fill('Verify access boundaries.');
    await panel.getByRole('button', { name: 'Add user criterion' }).click();
    await expect(criteria).toHaveCount(2);
    const second = criteria.nth(1);
    const secondId = second.locator('[data-bc-criterion-field="id"]');
    await secondId.fill('security');
    await second.locator('[data-bc-criterion-field="lens"]').fill('Data integrity');
    await second.locator('[data-bc-criterion-field="description"]').fill('Verify stored data.');
    await second.locator('[data-bc-criterion-field="evidenceRequired"]').uncheck();

    await composer.getByRole('textbox', { name: 'Message channel' }).fill('Check two required review criteria');
    await composer.locator('button[type="submit"]').click();
    await expect(secondId).toHaveAttribute('aria-invalid', 'true');
    expect(await page.evaluate(() => (window as any).__previewSharedChannelPosts ?? [])).toHaveLength(0);

    await secondId.fill('data_integrity');
    await expect(secondId).not.toHaveAttribute('aria-invalid', 'true');
    await page.keyboard.press('Escape');
    const previous = await composer.elementHandle();
    await page.evaluate(() => (window as any).__previewEmit('bot-shared-channel-changed', {}));
    await expect.poll(async () => page.evaluate(old => document.querySelector('#shared-channel-composer') !== old, previous)).toBe(true);
    composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: on' }).click();
    panel = composer.getByRole('dialog', { name: 'Council' });
    criteria = panel.locator('[data-bc-criterion]');
    await expect(criteria).toHaveCount(2);
    await expect(panel.getByRole('combobox', { name: 'Criteria source' })).toHaveValue('hybrid');
    await expect(criteria.nth(0).locator('[data-bc-criterion-field="id"]')).toHaveValue('security');
    await expect(criteria.nth(1).locator('[data-bc-criterion-field="id"]')).toHaveValue('data_integrity');
    await expect(criteria.nth(0).locator('[data-bc-criterion-field="evidenceRequired"]')).toBeChecked();
    await expect(criteria.nth(1).locator('[data-bc-criterion-field="evidenceRequired"]')).not.toBeChecked();

    await composer.getByRole('textbox', { name: 'Message channel' }).fill('Check two required review criteria');
    await composer.locator('button[type="submit"]').click();
    const posts = () => page.evaluate(() => (window as any).__previewSharedChannelPosts ?? []);
    await expect.poll(async () => (await posts()).length).toBe(1);
    const council = (await posts())[0].council;
    expect(council.composition.criteriaSource).toBe('hybrid');
    expect(council.composition.criteria).toEqual([
      { id: 'security', lens: 'Authorization boundary', description: 'Verify access boundaries.', required: true, target: 8.5, evidenceRequired: true, source: 'user' },
      { id: 'data_integrity', lens: 'Data integrity', description: 'Verify stored data.', required: true, target: 8.5, evidenceRequired: false, source: 'user' },
    ]);
  });

  test('shared channel legacy Council submission omits absent composition', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('button', { name: '8.5', exact: true }).click();
    await panel.getByRole('button', { name: '5', exact: true }).click();
    await prompt.fill('Keep the legacy Council payload');
    await composer.locator('button[type="submit"]').click();

    const posts = () => page.evaluate(() => (window as any).__previewSharedChannelPosts ?? []);
    await expect.poll(async () => (await posts()).length).toBe(1);
    expect((await posts())[0]).toEqual({
      channelId: 'sample-launch',
      text: 'Keep the legacy Council payload',
      council: { target: 8.5, maxRounds: 5, reviewers: 0 },
    });
  });

  test('shared channel legacy selected-bot Council submission stays available when composition is off', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.locator('input[name="councilMode"][value="selected"]').check();
    const reviewers = panel.locator('[data-bc-legacy-reviewer]');
    await reviewers.nth(1).check();
    await reviewers.nth(2).check();
    const selectedIds = await reviewers.evaluateAll(inputs => inputs.filter(input => (input as HTMLInputElement).checked).map(input => (input as HTMLInputElement).value));
    await expect(panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' })).not.toBeChecked();
    await prompt.fill('Keep selected legacy reviewers');
    const target = panel.getByRole('spinbutton', { name: 'Custom target score' });
    await target.fill('11');
    await composer.locator('button[type="submit"]').click();
    await expect(target).toHaveAttribute('aria-invalid', 'true');
    await expect(target).toBeFocused();
    const posts = () => page.evaluate(() => (window as any).__previewSharedChannelPosts ?? []);
    expect(await posts()).toHaveLength(0);

    // Correcting the legacy target clears its error without dropping the selected M2 reviewers.
    await target.fill('9');
    await expect(target).not.toHaveAttribute('aria-invalid', 'true');
    await composer.locator('button[type="submit"]').click();

    await expect.poll(async () => (await posts()).length).toBe(1);
    expect((await posts())[0]).toEqual({
      channelId: 'sample-launch',
      text: 'Keep selected legacy reviewers',
      council: { target: 9, maxRounds: 10, reviewers: 0, reviewerBotIds: selectedIds },
    });
  });

  test('shared channel Council submission announces and clears its loading state', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await page.getByRole('textbox', { name: 'Message channel' }).fill('Wait for the channel post');
    await page.evaluate(() => {
      (window as any).__channelPostLoadingState = new Promise(resolve => {
        document.addEventListener('submit', event => {
          if ((event.target as HTMLFormElement | null)?.id !== 'shared-channel-composer') return;
          queueMicrotask(() => {
            const form = document.querySelector<HTMLFormElement>('#shared-channel-composer')!;
            resolve({
              busy: form.getAttribute('aria-busy'),
              promptDisabled: form.querySelector<HTMLTextAreaElement>('#shared-channel-prompt')?.disabled,
              sendDisabled: form.querySelector<HTMLButtonElement>('button[type="submit"]')?.disabled,
              liveText: form.querySelector<HTMLElement>('[data-bc-post-status]')?.textContent?.trim(),
              liveRole: form.querySelector<HTMLElement>('[data-bc-post-status]')?.getAttribute('role'),
              liveMode: form.querySelector<HTMLElement>('[data-bc-post-status]')?.getAttribute('aria-live'),
            });
          });
        }, { once: true });
      });
    });
    await composer.locator('button[type="submit"]').click();
    const loading = await page.evaluate(() => (window as any).__channelPostLoadingState);
    expect(loading).toEqual({ busy: 'true', promptDisabled: true, sendDisabled: true, liveText: 'Sending message to channel…', liveRole: 'status', liveMode: 'polite' });
    await expect.poll(() => composer.getAttribute('aria-busy')).toBe('false');
    await expect(composer.getByRole('textbox', { name: 'Message channel' })).toBeEnabled();
    await expect(composer.locator('button[type="submit"]')).toBeEnabled();
  });

  test('shared channel post errors are announced in an assertive live region', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await page.getByRole('textbox', { name: 'Message channel' }).fill('Try the archived channel');
    await page.evaluate(async () => {
      const { invokeBots } = await import('/src/preview-bots.ts');
      await invokeBots('bot_shared_channel_archive', { channelId: 'sample-launch', archived: true }, {
        invoke: async () => null,
        emit: () => {},
        addProject: () => ({}) as any,
      } as any);
    });

    await page.locator('#shared-channel-composer button[type="submit"]').click();
    const status = page.locator('#shared-channel-composer [data-bc-post-status]');
    await expect(status).toHaveAttribute('role', 'alert');
    await expect(status).toHaveAttribute('aria-live', 'assertive');
    await expect(status).toHaveText('Message not sent. This channel is deleted.');
  });

  test('schema-v1 validation reopens the composition popover after it was closed', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
    await panel.getByRole('checkbox', { name: 'Include automatic Architect reviewers (A)' }).uncheck();
    const reviewer = panel.locator('[data-bc-reviewer-row]').first();
    await reviewer.locator('[data-bc-reviewer]').check();
    const branch = reviewer.getByRole('combobox', { name: 'Reviewer branch' });
    await prompt.fill('Validate from the closed popover');
    await page.keyboard.press('Escape');
    await expect(panel).toBeHidden();

    await composer.locator('button[type="submit"]').click();
    await expect(panel).toBeVisible();
    await expect(branch).toHaveAttribute('aria-invalid', 'true');
    await expect(branch).toBeFocused();
    await expect(panel.locator('[data-bc-validation-summary]')).toContainText('A/D/N selection provides fewer than 2 root reviewer seats');
  });

  test('schema-v1 Council popover contains forward and reverse Tab navigation', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    const enabled = panel.getByRole('switch', { name: 'Council' });
    await enabled.check();
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
    await panel.locator('[data-bc-reviewer]').first().check();
    const last = panel.locator('input[name="councilFilePath"]');
    await expect(last).toBeVisible();
    await last.focus();
    await page.keyboard.press('Tab');
    await expect(enabled).toBeFocused();
    await page.keyboard.press('Shift+Tab');
    await expect(last).toBeFocused();
  });

  test('shared channel Council submission focuses and scrolls an invalid nested field into view', async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width: 360, height: 440 });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
    await panel.getByRole('combobox', { name: 'Automatic reviewer count' }).selectOption('2');
    const rows = panel.locator('[data-bc-reviewer-row]');
    for (const index of [0, 1]) {
      await rows.nth(index).locator('[data-bc-reviewer]').check();
      await rows.nth(index).getByRole('combobox', { name: 'Reviewer branch' }).selectOption('nested');
    }
    const childTarget = rows.nth(1).locator('[data-bc-nested-field="target"]');
    await childTarget.fill('11');
    await prompt.fill('Show the invalid child target');
    await panel.evaluate(element => { element.scrollTop = 0; });
    const before = await childTarget.evaluate(element => {
      const panel = element.closest<HTMLElement>('.bc-council-panel')!;
      const field = element.getBoundingClientRect(), frame = panel.getBoundingClientRect();
      return field.bottom > frame.bottom || field.top < frame.top;
    });
    expect(before).toBe(true);

    await composer.locator('button[type="submit"]').click();
    await expect(childTarget).toHaveAttribute('aria-invalid', 'true');
    await expect(childTarget).toBeFocused();
    const after = await childTarget.evaluate(element => {
      const panel = element.closest<HTMLElement>('.bc-council-panel')!;
      const field = element.getBoundingClientRect(), frame = panel.getBoundingClientRect();
      const reviewerList = element.closest<HTMLElement>('[data-bc-reviewer-group]');
      return {
        insidePanel: field.top >= frame.top && field.bottom <= frame.bottom,
        scrolled: panel.scrollTop > 0 || Boolean(reviewerList?.scrollTop),
      };
    });
    expect(after).toEqual({ insidePanel: true, scrolled: true });
  });

  test('shared channel Council validation points to A/D/N, strategy, criteria and nested fields, then clears', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
    await prompt.fill('Validate the visible Council plan');

    // A alone with one automatic reviewer seat cannot meet the two-seat minimum.
    await panel.getByRole('combobox', { name: 'Automatic reviewer count' }).selectOption('1');
    await composer.locator('button[type="submit"]').click();
    const automaticCount = panel.getByRole('combobox', { name: 'Automatic reviewer count' });
    await expect(automaticCount).toHaveAttribute('aria-invalid', 'true');
    await expect(panel.locator('[data-bc-validation-summary]')).toContainText('A/D/N selection provides fewer than 2 root reviewer seats');
    await automaticCount.selectOption('2');
    await expect(automaticCount).not.toHaveAttribute('aria-invalid', 'true');
    await expect(panel.locator('[data-bc-validation-summary]')).toBeHidden();

    // D alone with one selected member also needs another root seat.
    await panel.getByRole('checkbox', { name: 'Include automatic Architect reviewers (A)' }).uncheck();
    const reviewers = panel.locator('[data-bc-reviewer]');
    await reviewers.nth(0).check();
    const firstBranch = panel.locator('[data-bc-reviewer-row]').nth(0).getByRole('combobox', { name: 'Reviewer branch' });
    await composer.locator('button[type="submit"]').click();
    await expect(firstBranch).toHaveAttribute('aria-invalid', 'true');
    await reviewers.nth(1).check();
    await expect(firstBranch).not.toHaveAttribute('aria-invalid', 'true');

    // N validation belongs to the selected nested reviewer branch.
    await reviewers.nth(1).uncheck();
    await firstBranch.selectOption('nested');
    await composer.locator('button[type="submit"]').click();
    await expect(firstBranch).toHaveAttribute('aria-invalid', 'true');
    await reviewers.nth(1).check();
    const secondBranch = panel.locator('[data-bc-reviewer-row]').nth(1).getByRole('combobox', { name: 'Reviewer branch' });
    await secondBranch.selectOption('nested');
    await expect(firstBranch).not.toHaveAttribute('aria-invalid', 'true');

    const strategy = panel.getByRole('combobox', { name: 'Execution strategy' });
    await strategy.evaluate(element => {
      const select = element as HTMLSelectElement;
      select.add(new Option('Unsupported strategy', 'unsupported'));
      select.value = 'unsupported';
      select.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await composer.locator('button[type="submit"]').click();
    await expect(strategy).toHaveAttribute('aria-invalid', 'true');
    await strategy.selectOption('parallel');
    await expect(strategy).not.toHaveAttribute('aria-invalid', 'true');

    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
    const description = panel.locator('[data-bc-criterion-field="description"]');
    await description.fill('');
    await composer.locator('button[type="submit"]').click();
    await expect(description).toHaveAttribute('aria-invalid', 'true');
    await description.fill('Check the published acceptance criteria.');
    await expect(description).not.toHaveAttribute('aria-invalid', 'true');

    const nestedTarget = panel.locator('[data-bc-reviewer-row]').first().locator('[data-bc-nested-field="target"]');
    await nestedTarget.fill('11');
    await composer.locator('button[type="submit"]').click();
    await expect(nestedTarget).toHaveAttribute('aria-invalid', 'true');
    await nestedTarget.fill('8.5');
    await expect(nestedTarget).not.toHaveAttribute('aria-invalid', 'true');
    await expect(panel.locator('[data-bc-validation-summary]')).toBeHidden();
  });

  test('bot collaboration: Council restores selection after a channel refresh without showing settings inline', async ({ page }) => {
    // The full preview initializes channel state before exercising the Council controls.
    test.setTimeout(120_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('button', { name: '9.5', exact: true }).click();
    await panel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' }).check();
    const reviewers = panel.locator('[data-bc-reviewer]');
    await expect(reviewers.first()).toBeVisible();
    await reviewers.first().check();
    await page.keyboard.press('Escape');

    const previous = await composer.elementHandle();
    await page.evaluate(() => (window as any).__previewEmit('bot-shared-channel-changed', {}));
    await expect.poll(async () => page.evaluate(old => document.querySelector('#shared-channel-composer') !== old, previous)).toBe(true);
    const restored = page.locator('#shared-channel-composer');
    await expect(restored.getByRole('button', { name: 'Council: on' })).toBeVisible();
    await expect(restored.locator('.bc-council-panel')).toBeHidden();
    await restored.getByRole('button', { name: 'Council: on' }).click();
    const restoredPanel = restored.getByRole('dialog', { name: 'Council' });
    await expect(restoredPanel.getByRole('switch', { name: 'Council' })).toBeChecked();
    await expect(restoredPanel.getByRole('button', { name: '9.5', exact: true })).toHaveAttribute('aria-pressed', 'true');
    await expect(restoredPanel.getByRole('checkbox', { name: 'Use a schema v1 composition plan' })).toBeChecked();
    await expect(restoredPanel.locator('[data-bc-reviewer]').first()).toBeChecked();
  });

  test('channel Council report shows the same current-cycle hierarchy and resolved evidence as Workers', async ({ page }) => {
    test.setTimeout(60_000);
    await page.addInitScript(() => localStorage.setItem('pandacode.teamClassic', 'false'));
    await page.goto('/?bots=sample&council=ledger');

    const directCycleId = await page.evaluate(async () => {
      const { call } = await import('/src/bridge.ts');
      const snapshot = await call<any>('architect_get', { sessionId: 'session-1' });
      if (!snapshot) return null;
      const { ArchitectView } = await import('/src/architect.ts');
      const view = new ArchitectView({ setup: () => {}, loadModels: async () => [], updated: () => {}, report: () => {} });
      document.body.append(view.host);
      view.setTask(snapshot.sessionId, snapshot, []);
      view.open(false);
      return document.querySelector('.architect-panel .council-ledger')?.getAttribute('data-cycle-id') ?? null;
    });
    expect(directCycleId).toBeTruthy();
    const directLedger = page.locator('.architect-panel .council-ledger');
    await expect(directLedger).toBeVisible();
    await expect(directLedger).toHaveAttribute('data-cycle-id', directCycleId!);
    const directHierarchy = directLedger.locator('.council-inspector-hierarchy');
    const directHierarchyText = await directHierarchy.evaluate(node => node.textContent?.replace(/\s+/g, ' ').trim() ?? '');
    const directRootFinding = directLedger.locator('.council-ledger-finding').filter({ hasText: 'A current root-cycle issue.' });
    await expect(directRootFinding).toHaveCount(1);

    const botBar = page.locator('.sidebar-bots-bar');
    if (await botBar.getAttribute('aria-pressed') !== 'true') await botBar.click();
    const channelButton = page.getByRole('button', { name: '#launch', exact: true });
    await expect(channelButton).toBeVisible();
    await channelButton.click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-channel')).toBeVisible();
    const channelMarkup = await page.evaluate(async cycleId => {
      const { sharedChannelThreadHtml } = await import('/src/bot-shared-channels.ts');
      return sharedChannelThreadHtml({
        id: 'sample-launch', name: 'launch', memberIds: [], leadBotId: null,
        archived: false, updatedAt: 1, activeBotIds: [],
        messages: [{
          id: 'report-delivery', kind: 'assigned', authorBotId: null,
          text: 'Council review completed', status: 'Completed', createdAt: 1,
          council: {
            cycleId, sessionId: 'session-1', state: 'Passed',
            round: 1, target: 9.5, lowest: 9.6, artifactRevision: `${cycleId.split(':').at(-1)}:1`, reviewers: [],
          },
        }],
      }, []);
    }, directCycleId!);
    await page.locator('.conversation-pane.channel-thread .bc-channel').evaluate((node, html) => { node.outerHTML = html; }, channelMarkup);
    const reportButton = page.getByRole('button', { name: 'View Council report' });
    await expect(reportButton).toHaveAttribute('data-delivery-id', 'report-delivery');
    await expect(reportButton).toHaveAttribute('data-cycle-id', directCycleId!);
    await reportButton.click();

    const dialog = page.getByRole('dialog', { name: 'Council report' });
    const report = dialog.locator('.bc-council-report');
    const reportLedger = report.locator('.council-ledger');
    await expect(reportLedger).toBeVisible();
    await expect(reportLedger).toHaveAttribute('data-cycle-id', directCycleId!);
    await expect(report).toHaveAttribute('data-cycle-id', directCycleId!);
    await expect(reportLedger).not.toContainText('earlier-cycle finding');
    const reportHierarchy = reportLedger.locator('.council-inspector-hierarchy');
    const reportHierarchyText = await reportHierarchy.evaluate(node => node.textContent?.replace(/\s+/g, ' ').trim() ?? '');
    expect(reportHierarchyText).toBe(directHierarchyText);
    await reportLedger.locator('details').filter({ hasText: 'Findings and dispositions' }).locator(':scope > summary').click();
    const rootFinding = reportLedger.locator('.council-ledger-finding').filter({ hasText: 'A current root-cycle issue.' });
    await expect(rootFinding).toBeVisible();
    await rootFinding.getByText('Evidence and accepted exceptions', { exact: true }).click();
    const evidenceButton = rootFinding.getByRole('button', { name: 'src/main.ts', exact: true }).first();
    await expect(evidenceButton).toHaveClass(/workspace-file-link/);

    const root = reportHierarchy.locator('[data-level="root-council"]');
    const bot = root.locator('[data-level="bot"]').filter({ hasText: 'Security' }).first();
    await bot.locator(':scope > summary').click();
    const child = bot.locator('[data-level="child-council"]');
    await child.locator(':scope > summary').click();
    const round = child.locator('[data-level="round"]').first();
    await round.locator(':scope > summary').click();
    const reviewer = round.locator('[data-level="reviewer"]').first();
    await reviewer.locator(':scope > summary').click();
    await expect(reviewer.locator(':scope > summary')).toContainText('Score Unknown');
    await expect(reviewer).toContainText('child reviewer scores are not included in this projection');
    const reviewerEvidence = reviewer.locator('.council-inspector-evidence');
    await reviewerEvidence.locator(':scope > summary').click();
    await expect(reviewerEvidence).toContainText('src/main.ts');

    await page.keyboard.press('Escape');
    await reportButton.evaluate(button => { (button as HTMLElement).dataset.artifactRevision = '0:stale'; });
    await reportButton.click();
    await expect(page.locator('#toast')).toContainText('This Council delivery report is unavailable.');
    await expect(page.getByRole('dialog', { name: 'Council report' })).toHaveCount(0);
  });

  test('channel Council report shows the legacy unavailable state for a snapshot without projections', async ({ page }) => {
    test.setTimeout(60_000);
    await page.addInitScript(() => localStorage.setItem('pandacode.teamClassic', 'false'));
    await page.route('**/src/preview-bots.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const assignedPush = /(channel\.messages\.push\(\{\s*id:\s*crypto\.randomUUID\(\),\s*kind:\s*['"]assigned['"],\s*authorBotId:\s*botId,[\s\S]*?createdAt:\s*now)\s*\}\);/;
      const body = source.replace(assignedPush, '$1, ...(window.__sharedChannelCouncilDelivery ? { council: window.__sharedChannelCouncilDelivery } : {}) });');
      if (body === source) throw new Error('Could not install the shared-channel Council report preview fixture.');
      const headers = response.headers();
      delete headers['content-length'];
      delete headers['content-encoding'];
      delete headers['transfer-encoding'];
      await route.fulfill({ status: response.status(), headers, body });
    });

    await page.goto('/?bots=sample&council=fixing');
    await expect(page.getByRole('toolbar', { name: 'Workspace actions' })).toBeVisible();
    const botBar = page.locator('.sidebar-bots-bar');
    if (await botBar.getAttribute('aria-pressed') !== 'true') await botBar.click();
    await expect(sidebar(page)).toBeVisible();

    const snapshot = await page.evaluate(async () => {
      const { call } = await import('/src/bridge.ts');
      return call<any>('architect_get', { sessionId: 'session-1' });
    });
    expect(snapshot.sessionId).toBe('session-1');
    expect(snapshot.config.council).toBeTruthy();
    expect(snapshot.config.council.composition).toBeUndefined();
    expect(snapshot.councilSince).toEqual(expect.any(Number));
    const projectionFields = ['councilFindings', 'councilFindingDispositions', 'councilChildReceipts', 'councilReviewReceipts', 'councilUsage'];
    expect(projectionFields.filter(field => Object.prototype.hasOwnProperty.call(snapshot, field))).toEqual([]);
    const delivery = {
      cycleId: `${snapshot.sessionId}:${snapshot.councilSince}`, sessionId: snapshot.sessionId,
      state: 'In progress', round: 1, target: snapshot.config.council.target,
      lowest: null, artifactRevision: `${snapshot.councilSince}:${snapshot.revision}`, reviewers: [],
    };
    await page.evaluate(value => { (window as any).__sharedChannelCouncilDelivery = value; }, delivery);

    await page.getByRole('button', { name: '#launch', exact: true }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-channel')).toBeVisible();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const councilPanel = composer.getByRole('dialog', { name: 'Council' });
    await councilPanel.getByRole('switch', { name: 'Council' }).check();
    await page.keyboard.press('Escape');
    await composer.getByRole('textbox', { name: 'Message channel' }).fill('Open the legacy Council report');
    await composer.getByRole('button', { name: 'Send message' }).click();

    const reportButton = page.getByRole('button', { name: 'View Council report' });
    await expect(reportButton).toBeVisible({ timeout: 15_000 });
    await expect(reportButton).toHaveAttribute('data-session-id', snapshot.sessionId);
    await expect(reportButton).toHaveAttribute('data-cycle-id', delivery.cycleId);
    await reportButton.click();
    const dialog = page.getByRole('dialog', { name: 'Council report' });
    await expect(dialog).toBeVisible({ timeout: 15_000 });
    const report = dialog.locator('.bc-council-report');
    await expect(report).toHaveAttribute('data-session-id', snapshot.sessionId);
    const ledger = report.locator('.council-ledger');
    const unavailable = ledger.locator('.council-ledger-unavailable');
    await expect(unavailable).toBeVisible();
    await expect(unavailable).toHaveText('This legacy Council configuration does not produce composition findings, receipts or usage.');
    await expect(page.locator('.conversation-pane.channel-thread .bc-channel')).toBeVisible();
  });

  test('renders isolated reviewer skill provenance with keyboard-readable details', async ({ page }) => {
    await page.goto('/?bots=sample');
    const html = await page.evaluate(async () => {
      const module = '/src/bot-shared-channels.ts';
      const { sharedChannelThreadHtml } = await import(module);
      return sharedChannelThreadHtml({
        id: 'channel-one', name: 'isolated', memberIds: [], leadBotId: null,
        archived: false, updatedAt: 1, activeBotIds: [],
        messages: [{
          id: 'delivery-one', kind: 'assigned', authorBotId: null,
          text: '', status: 'Completed', createdAt: 1,
          council: {
            cycleId: 'cycle-one', sessionId: 'private-session-one',
            state: 'Passed', round: 1, target: 9, lowest: 9.5,
            artifactRevision: 'frozen-revision',
            reviewers: [{
              botId: 'selected-bot', name: 'Selected bot', lens: 'security',
              round: 1, score: 9.5,
              skills: [{
                id: 'skill-a', status: 'not_verified',
                sha256: 'a'.repeat(64), sourceKind: 'github',
                sourceRef: 'main', sourceCommit: 'c'.repeat(40),
                required: true, nativeRetrieval: true,
                nativeCheckVerified: false,
                correctiveAction: 'Dispatch a new authorized Council round.',
              }],
            }],
          },
        }],
      }, []);
    });
    await page.setContent(html);
    const receipt = page.getByRole('note', { name: /skill-a.*not_verified/i });
    await expect(receipt).toBeVisible();
    await expect(receipt).toHaveAttribute('tabindex', '0');
    await expect(receipt).toHaveAttribute('title', /SHA-256 a{64}/);
    await expect(receipt).toContainText('Skills: 1');
    await expect(page.locator('.bc-council-summary')).toContainText('Selected bot');
    expect(html).not.toContain('sensitive/path');
  });

  test('switches directly from a shared channel to a bot conversation', async ({ page }) => {
    // Sample bot bootstrapping may leave no initial conversation selected.
    // Open a real bot conversation before asserting its composer and switching
    // to the channel; keep the complete navigation and draft-retention checks.
    test.setTimeout(60_000);
    await showBots(page);
    const initialBot = sidebar(page).getByRole('button', { name: /^Chat with Scout/ });
    await expect(initialBot).toBeVisible();
    await initialBot.click();
    await expect(page.locator('#composer-area #composer')).toBeVisible();
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    const channel = sidebar(page).getByRole('button', { name: '#launch' });
    await expect(channel).toBeVisible();
    await channel.click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-channel')).toBeVisible();

    // The new bot conversation must replace the channel without clicking Back.
    await page.getByRole('textbox', { name: 'Message channel' }).fill('Unsent channel draft');
    const bot = sidebar(page).getByRole('button', { name: /^Chat with Scout/ });
    await expect(bot).toBeVisible();
    await bot.click();
    // A positive destination assertion must pass before checking that the channel
    // class went away; otherwise a blank intermediate view could pass that check.
    await expect(page.locator('#breadcrumb .bot-crumb')).toContainText('Scout');
    await expect(page.locator('.conversation-pane')).not.toHaveClass(/channel-thread/);
    await expect(page.locator('#transcript .bc-channel')).toHaveCount(0);
    await expect(page.locator('#composer #prompt')).toBeVisible();
    await expect(sidebar(page).locator('.channel-row[aria-current="page"]')).toHaveCount(0);

    // The channel keeps a draft that was not sent before the switch.
    // Re-resolve the current channel row after the bot switch; the sidebar can
    // replace its nodes asynchronously, so clicking a detached old element is inert.
    await channel.click();
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveValue('Unsent channel draft');
    expect(pageErrors).toEqual([]);
  });

  test('creates a channel from the sidebar and opens its settings', async ({ page }) => {
    test.setTimeout(60_000);
    await showBots(page);
    await page.getByRole('button', { name: 'Bot actions' }).click();
    await page.getByRole('menu', { name: 'Bot actions' }).getByRole('menuitem', { name: 'New channel' }).click();

    const dialog = page.getByRole('dialog', { name: 'New channel' });
    await dialog.getByRole('textbox', { name: 'Channel name' }).fill('release-test');
    await dialog.getByRole('checkbox', { name: 'Scout' }).check();
    await dialog.getByRole('checkbox', { name: 'Writer' }).check();
    await dialog.getByRole('button', { name: 'Create channel' }).click();

    await expect(sidebar(page).getByRole('group', { name: 'Channels' })).toContainText('#release-test');
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(page.locator('#breadcrumb')).toContainText('#release-test');
    await expect(channel.getByText('Add bots in channel settings to start work.')).toHaveCount(0);
    await channel.getByRole('button', { name: 'Channel settings' }).click();
    await expect(page.getByRole('dialog', { name: 'Channel settings' })).toBeVisible();
  });

  test('an empty channel explains how to start and an archived channel is preview only', async ({ page }) => {
    test.setTimeout(60_000);
    await showBots(page);
    await page.getByRole('button', { name: 'Bot actions' }).click();
    await page.getByRole('menu', { name: 'Bot actions' }).getByRole('menuitem', { name: 'New channel' }).click();
    const create = page.getByRole('dialog', { name: 'New channel' });
    await create.getByRole('textbox', { name: 'Channel name' }).fill('notes');
    await create.getByRole('button', { name: 'Create channel' }).click();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(channel).toContainText('Add bots in channel settings to start work.');
    await expect(channel.locator('textarea')).toHaveCount(0);
    await page.getByRole('button', { name: 'Back to conversation' }).click();

    const row = sidebar(page).getByRole('button', { name: '#notes' });
    await row.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete' }).click();
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toContainText('#notes');
    await sidebar(page).getByRole('button', { name: '#notes' }).click();
    const archived = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(archived).toContainText('Deleted channel. Preview only.');
    await expect(archived.locator('textarea')).toHaveCount(0);
    await expect(archived.getByRole('button', { name: 'Channel settings' })).toHaveCount(0);
  });

  test('routes to at most two mentioned bots and lets the user stop and reassign', async ({ page }) => {
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await page.getByRole('textbox', { name: 'Message channel' }).fill('@Scout and @Writer and @Ledger, review launch.');
    await page.locator('#shared-channel-composer button[type=submit]').click();
    await expect(channel.locator('.bc-assigned')).toHaveCount(2);
    await expect(channel.locator('.bc-assigned')).toContainText(['Assigned to Scout', 'Assigned to Writer']);
    await expect(channel.locator('.bc-working-status')).toHaveText('Scout and Writer are working');
    await page.locator('#composer-area').getByRole('button', { name: 'Stop' }).click();
    await expect(page.locator('#composer-area .bc-channel-actions')).toContainText('This message stopped.');
    await page.locator('#composer-area').getByRole('button', { name: /Reassign/ }).click();
    await page.locator('#composer-area .bc-reassign-menu').getByRole('button', { name: 'Ledger' }).click();
    await expect(channel.locator('.bc-assigned').last()).toContainText('Assigned to Ledger');
    await expect(channel.locator('.bc-working-status')).toHaveText('Ledger is working');
  });

  test('keeps an open Reassign menu through a refresh and names who Stop stops', async ({ page }) => {
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await page.getByRole('textbox', { name: 'Message channel' }).fill('@Writer draft the post.');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    const actions = page.locator('#composer-area .bc-channel-actions');
    await expect(actions.getByRole('button', { name: 'Stop Writer' })).toBeVisible();
    await expect(actions.getByRole('status')).toHaveCount(0);
    await actions.getByRole('button', { name: 'Stop Writer' }).click();
    await actions.getByRole('button', { name: /Reassign/ }).click();
    const menu = page.locator('#composer-area .bc-reassign-menu');
    await expect(menu).toBeVisible();
    const before = await page.evaluate(() => document.querySelector('#composer-area .bc-reassign-menu'));
    await page.evaluate(() => (window as any).__previewEmit('bot-shared-channel-changed', {}));
    // The refresh rewrote the actions (a new menu element), and the menu is still open.
    await expect.poll(() => page.evaluate(old => document.querySelector('#composer-area .bc-reassign-menu') !== old, before)).toBe(true);
    await expect(menu).toBeVisible();
    await expect(actions.getByRole('button', { name: /Reassign/ })).toHaveAttribute('aria-expanded', 'true');
  });

  test('a failed post can be continued, and removing a member stops its work', async ({ page }) => {
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    const actions = page.locator('#composer-area .bc-channel-actions');
    await expect(channel.locator('.bc-history')).toBeVisible();
    await page.getByRole('textbox', { name: 'Message channel' }).fill('[post-fails] ship it');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    await expect(actions).toContainText('This message failed.');
    await actions.getByRole('button', { name: 'Continue' }).click();
    await expect(channel.locator('.bc-working-status')).toHaveText('Scout is working');
    await expect(channel.locator('.bc-assigned')).toHaveCount(2);

    await channel.getByRole('button', { name: 'Channel settings' }).click();
    const settings = page.getByRole('dialog', { name: 'Channel settings' });
    await settings.getByRole('checkbox', { name: 'Scout' }).uncheck();
    await settings.getByRole('button', { name: 'Save' }).click();
    await expect(actions).toContainText('This message stopped.');
    await expect(channel.locator('.bc-working')).toHaveCount(0);
    await expect(channel.locator('.bc-assigned').last()).toContainText('Stopped');
  });

  test('unsent channel text survives a reload, goes when sent, and a deleted channel\'s text goes at boot', async ({ page }) => {
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const box = page.getByRole('textbox', { name: 'Message channel' });
    await box.fill('half a thought');
    // Written within the draft batch window (launch-restore DRAFT_WRITE_DELAY), with no blur or send to flush it, as a
    // crash after that would find it; a channel that no longer exists has text left too.
    await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem('pandacode.draft:channel:sample-launch') ?? 'null')?.text), { timeout: 2_000 }).toBe('half a thought');
    await expect(box).toBeFocused();
    await page.evaluate(() => localStorage.setItem('pandacode.draft:channel:gone-channel', JSON.stringify({ t: Date.now(), text: 'orphan' })));
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(box).toHaveValue('half a thought');
    await expect.poll(() => page.evaluate(() => localStorage.getItem('pandacode.draft:channel:gone-channel'))).toBeNull();
    await box.fill('@Writer half a thought, finished');
    await box.press('Enter');
    await expect(page.locator('.conversation-pane.channel-thread .bc-assigned').last()).toContainText('Assigned to Writer');
    expect(await page.evaluate(() => localStorage.getItem('pandacode.draft:channel:sample-launch'))).toBeNull();
    await expect(box).toHaveValue('');
  });

  test('uses the channel lead when a post has no bot mention', async ({ page }) => {
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(sidebar(page).locator('.channel-row[aria-current="page"]')).toHaveText('#launch');
    await expect(sidebar(page).locator('.bot-row.selected')).toHaveCount(0);
    await expect(page.locator('#shared-channel-composer .send-button')).toBeVisible();
    await expect(channel.locator('.bc-history')).toBeVisible();
    // Enter sends, like the task composer.
    await page.getByRole('textbox', { name: 'Message channel' }).fill('Review launch.');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    await expect(channel.locator('.bc-assigned')).toHaveCount(1);
    await expect(channel.locator('.bc-assigned')).toContainText('Assigned to Scout');
  });

  test('archived channel offers Restore and Delete permanently, and Cancel keeps its history', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const channel = await invoke<any>('bot_shared_channel_create', { name: 'archive-check-158', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_post', { channelId: channel.id, text: 'Keep this history' });
    });
    const row = sidebar(page).getByRole('button', { name: '#archive-check-158' });
    await expect(row).toBeVisible();
    await row.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete', exact: true }).click();
    const deletedGroup = sidebar(page).getByRole('group', { name: 'Deleted channels' });
    await expect(deletedGroup).toContainText('#archive-check-158');
    await row.click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toContainText('Keep this history');

    await row.click({ button: 'right' });
    await expect(page.getByRole('menuitem', { name: 'Restore', exact: true })).toBeVisible();
    await expect(page.getByRole('menuitem', { name: 'Delete permanently', exact: true })).toBeVisible();
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Delete #archive-check-158 permanently?' });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText('#archive-check-158');
    await expect(dialog).toContainText(/cannot be restored/i);
    const cancel = dialog.getByRole('button', { name: 'Cancel' });
    await expect(cancel).toBeFocused();
    await cancel.click();
    await expect(dialog).toBeHidden();
    await expect(deletedGroup).toContainText('#archive-check-158');
    await expect(row).toBeVisible();
    await row.click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toContainText('Keep this history');

    await row.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Restore', exact: true }).click();
    const channelsGroup = sidebar(page).getByRole('group', { name: 'Channels' });
    await expect(channelsGroup).toContainText('#archive-check-158');
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });

  test('permanent delete removes only the selected channel, navigates away and rejects stale ids', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    const ids = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const keep = await invoke<any>('bot_shared_channel_create', { name: 'keep-158', memberIds: launch.memberIds.slice(0, 1) });
      const doomed = await invoke<any>('bot_shared_channel_create', { name: 'doomed-158', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_post', { channelId: keep.id, text: 'Unrelated channel history' });
      await invoke('bot_shared_channel_post', { channelId: doomed.id, text: 'History to delete' });
      await invoke('bot_shared_channel_archive', { channelId: doomed.id, archived: true });
      return { keepId: keep.id, doomedId: doomed.id };
    });
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toContainText('#doomed-158');
    await expect(sidebar(page).getByRole('button', { name: '#keep-158' })).toBeVisible();
    const row = sidebar(page).getByRole('button', { name: '#doomed-158' });
    await row.click();
    await expect(page.locator('#breadcrumb')).toContainText('#doomed-158');
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toContainText('History to delete');
    await row.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Delete #doomed-158 permanently?' });
    await dialog.getByRole('button', { name: 'Delete permanently' }).click();
    await expect(dialog).toBeHidden();
    await expect(page.locator('#toast')).toContainText('Channel deleted permanently');
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158' })).toHaveCount(0);
    await expect(page.locator('.conversation-pane.channel-thread')).toHaveCount(0);
    await expect(sidebar(page).locator('.channel-row[aria-current="page"]')).toHaveCount(0);
    await expect(page.locator('#breadcrumb')).not.toContainText('#doomed-158');
    await expect(sidebar(page).getByRole('button', { name: '#keep-158' })).toBeVisible();

    const result = await page.evaluate(async ([keepId, doomedId]) => {
      const { invoke } = await import('/src/preview.ts');
      const keep = await invoke<any>('bot_shared_channel_detail', { channelId: keepId });
      const bots = await invoke<any[]>('bots_list');
      const attempt = (command: string, args: Record<string, unknown>) => invoke(command, args)
        .then(() => ({ ok: true }), error => ({ ok: false, message: String((error as Error)?.message ?? error) }));
      return {
        keepMessages: keep.messages.map((message: any) => message.text),
        botNames: bots.map(bot => bot.name),
        detail: await attempt('bot_shared_channel_detail', { channelId: doomedId }),
        repeated: await attempt('bot_shared_channel_delete_permanently', { channelId: doomedId }),
        active: await attempt('bot_shared_channel_delete_permanently', { channelId: keepId }),
      };
    }, [ids.keepId, ids.doomedId]);
    expect(result.keepMessages).toContain('Unrelated channel history');
    expect(result.botNames).toEqual(expect.arrayContaining(['Scout', 'Writer', 'Ledger', 'Dozy']));
    expect(result.detail).toEqual({ ok: false, message: 'This channel no longer exists.' });
    expect(result.repeated).toEqual({ ok: false, message: 'This channel no longer exists.' });
    expect(result.active).toEqual({ ok: false, message: 'Archive this channel before deleting it permanently.' });
    await expect(sidebar(page).getByRole('button', { name: '#keep-158' })).toBeVisible();
    expect(pageErrors).toEqual([]);
  });

  test('permanent delete failure stays in the confirmation dialog and keeps the channel', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    const channelId = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const channel = await invoke<any>('bot_shared_channel_create', { name: 'restore-race-158', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_post', { channelId: channel.id, text: 'Do not delete me' });
      await invoke('bot_shared_channel_archive', { channelId: channel.id, archived: true });
      return channel.id as string;
    });
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toContainText('#restore-race-158');
    const row = sidebar(page).getByRole('button', { name: '#restore-race-158' });
    await row.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Delete #restore-race-158 permanently?' });
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await page.evaluate(async id => {
      const { invoke } = await import('/src/preview.ts');
      await invoke('bot_shared_channel_archive', { channelId: id, archived: false });
    }, channelId);
    await expect(sidebar(page).getByRole('group', { name: 'Channels' })).toContainText('#restore-race-158');

    const confirm = dialog.getByRole('button', { name: 'Delete permanently' });
    await confirm.click();
    const alert = dialog.getByRole('alert');
    await expect(alert).toBeVisible();
    await expect(alert).toHaveText('Archive this channel before deleting it permanently.');
    await expect(confirm).toBeEnabled();
    await expect(confirm).not.toHaveAttribute('aria-busy', 'true');
    await expect(dialog).toBeVisible();
    const detail = await page.evaluate(async id => {
      const { invoke } = await import('/src/preview.ts');
      return invoke<any>('bot_shared_channel_detail', { channelId: id });
    }, channelId);
    expect(detail.messages.map((message: any) => message.text)).toContain('Do not delete me');
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toBeHidden();
    await expect(page.locator('#toast')).not.toContainText('Channel deleted permanently');
    expect(pageErrors).toEqual([]);
  });


  test('permanent delete survives a failed channel list refresh without restoring the channel or its draft', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    const ids = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const keep = await invoke<any>('bot_shared_channel_create', { name: 'keep-158-fail', memberIds: launch.memberIds.slice(0, 1) });
      const doomed = await invoke<any>('bot_shared_channel_create', { name: 'doomed-158-fail', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_post', { channelId: keep.id, text: 'Keep sibling history' });
      await invoke('bot_shared_channel_post', { channelId: doomed.id, text: 'Doomed history' });
      return { keepId: keep.id as string, doomedId: doomed.id as string };
    });
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-fail' })).toBeVisible();
    await sidebar(page).getByRole('button', { name: '#keep-158-fail' }).click();
    const box = page.getByRole('textbox', { name: 'Message channel' });
    await box.fill('keep draft survives');
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toContainText('Keep sibling history');
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.keepId), { timeout: 2_000 }).toBe('keep draft survives');
    const doomedRow = sidebar(page).getByRole('button', { name: '#doomed-158-fail' });
    await doomedRow.click();
    await expect(page.locator('#breadcrumb')).toContainText('#doomed-158-fail');
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toContainText('Doomed history');
    // Stage the draft while the channel is active; an archived channel is read-only.
    await box.fill('doomed draft must go');
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.doomedId), { timeout: 2_000 }).toBe('doomed draft must go');
    await page.evaluate(async id => {
      const { invoke } = await import('/src/preview.ts');
      await invoke('bot_shared_channel_archive', { channelId: id, archived: true });
    }, ids.doomedId);
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toContainText('#doomed-158-fail');
    const archived = page.locator('.conversation-pane.channel-thread .bc-archived');
    await expect(archived).toContainText('Deleted channel. Preview only.');
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveCount(0);
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.doomedId), { timeout: 2_000 }).toBe('doomed draft must go');
    // Reopen the sibling, then the archived channel: its draft stays stored and it remains read-only.
    await sidebar(page).getByRole('button', { name: '#keep-158-fail' }).click();
    await expect(box).toHaveValue('keep draft survives');
    await doomedRow.click();
    await expect(page.locator('#breadcrumb')).toContainText('#doomed-158-fail');
    await expect(archived).toContainText('Deleted channel. Preview only.');
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveCount(0);
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.doomedId), { timeout: 2_000 }).toBe('doomed draft must go');

    await page.evaluate(() => {
      const w = window as any;
      w.__failChannelList = true;
      w.__channelListFailures = 0;
      w.__previewSharedChannelGate = (operation: string) => {
        if (operation === 'list' && w.__failChannelList) {
          w.__channelListFailures += 1;
          return Promise.reject(new Error('channel list failed'));
        }
      };
    });
    await doomedRow.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Delete #doomed-158-fail permanently?' });
    await dialog.getByRole('button', { name: 'Delete permanently' }).click();
    await expect(dialog).toBeHidden();
    await expect(page.locator('#toast')).toContainText('Channel deleted permanently');
    await expect.poll(() => page.evaluate(() => (window as any).__channelListFailures)).toBeGreaterThan(0);
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158-fail' })).toHaveCount(0);
    await expect(page.locator('.conversation-pane.channel-thread')).toHaveCount(0);
    await expect(sidebar(page).locator('.channel-row[aria-current="page"]')).toHaveCount(0);
    await expect(page.locator('#breadcrumb')).not.toContainText('#doomed-158-fail');
    await expect.poll(() => page.evaluate(id => localStorage.getItem(`pandacode.draft:channel:${id}`), ids.doomedId)).toBeNull();
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-fail' })).toBeVisible();
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.keepId)).toBe('keep draft survives');
    await page.evaluate(() => { (window as any).__failChannelList = false; });
    await sidebar(page).getByRole('button', { name: '#keep-158-fail' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toContainText('Keep sibling history');
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveValue('keep draft survives');
    expect(pageErrors).toEqual([]);
  });

  test('a held older channel list snapshot cannot restore the deleted channel or hide newer channel changes', async ({ page }) => {
    test.setTimeout(60_000);
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    const ids = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const keep = await invoke<any>('bot_shared_channel_create', { name: 'keep-158-old', memberIds: launch.memberIds.slice(0, 1) });
      const doomed = await invoke<any>('bot_shared_channel_create', { name: 'doomed-158-old', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_archive', { channelId: doomed.id, archived: true });
      return { keepId: keep.id as string, doomedId: doomed.id as string, memberId: launch.memberIds[0] as string };
    });
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-old' })).toBeVisible();
    await page.evaluate(() => {
      const w = window as any;
      w.__previewSharedChannelGate = (operation: string) => {
        if (operation === 'list' && !w.__oldListHeld) {
          w.__oldListHeld = true;
          return new Promise<void>(resolve => { w.__releaseOldChannelList = resolve; });
        }
      };
    });
    await page.evaluate(id => (window as any).__previewEmit('bot-shared-channel-changed', { channelId: id }), ids.keepId);
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__oldListHeld))).toBe(true);

    await page.evaluate(async ([keepId, memberId]) => {
      const { invoke } = await import('/src/preview.ts');
      const keep = await invoke<any>('bot_shared_channel_detail', { channelId: keepId });
      await invoke('bot_shared_channel_update', { channelId: keepId, name: 'keep-158-new', memberIds: keep.memberIds, leadBotId: keep.leadBotId });
      await invoke('bot_shared_channel_create', { name: 'fresh-158-new', memberIds: [memberId] });
    }, [ids.keepId, ids.memberId]);
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-new' })).toBeVisible();
    await expect(sidebar(page).getByRole('button', { name: '#fresh-158-new' })).toBeVisible();

    const doomedRow = sidebar(page).getByRole('button', { name: '#doomed-158-old' });
    await doomedRow.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Delete #doomed-158-old permanently?' });
    await dialog.getByRole('button', { name: 'Delete permanently' }).click();
    await expect(dialog).toBeHidden();
    await expect(page.locator('#toast')).toContainText('Channel deleted permanently');
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158-old' })).toHaveCount(0);

    await page.evaluate(() => (window as any).__releaseOldChannelList());
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 100)));
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-new' })).toBeVisible();
    await expect(sidebar(page).getByRole('button', { name: '#fresh-158-new' })).toBeVisible();
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-old' })).toHaveCount(0);
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158-old' })).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });

  test('cancelling or failing permanent delete keeps the selected channel, its draft and sibling state', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    const ids = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const keep = await invoke<any>('bot_shared_channel_create', { name: 'keep-158-keep', memberIds: launch.memberIds.slice(0, 1) });
      const doomed = await invoke<any>('bot_shared_channel_create', { name: 'doomed-158-keep', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_post', { channelId: keep.id, text: 'Sibling history stays' });
      await invoke('bot_shared_channel_post', { channelId: doomed.id, text: 'Selected history stays' });
      return { keepId: keep.id as string, doomedId: doomed.id as string };
    });
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-keep' })).toBeVisible();
    const box = page.getByRole('textbox', { name: 'Message channel' });
    await sidebar(page).getByRole('button', { name: '#keep-158-keep' }).click();
    await box.fill('sibling draft stays');
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.keepId), { timeout: 2_000 }).toBe('sibling draft stays');
    const doomedRow = sidebar(page).getByRole('button', { name: '#doomed-158-keep' });
    await doomedRow.click();
    await expect(page.locator('#breadcrumb')).toContainText('#doomed-158-keep');
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toContainText('Selected history stays');
    // Stage the draft while the channel is active; an archived channel is read-only.
    await box.fill('selected draft stays');
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.doomedId), { timeout: 2_000 }).toBe('selected draft stays');
    await page.evaluate(async id => {
      const { invoke } = await import('/src/preview.ts');
      await invoke('bot_shared_channel_archive', { channelId: id, archived: true });
    }, ids.doomedId);
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toContainText('#doomed-158-keep');
    const archived = page.locator('.conversation-pane.channel-thread .bc-archived');
    await expect(archived).toContainText('Deleted channel. Preview only.');
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveCount(0);
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.doomedId), { timeout: 2_000 }).toBe('selected draft stays');

    await doomedRow.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    let dialog = page.getByRole('dialog', { name: 'Delete #doomed-158-keep permanently?' });
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toBeHidden();
    await expect(sidebar(page).locator('.channel-row[aria-current="page"]')).toHaveText('#doomed-158-keep');
    await expect(page.locator('#breadcrumb')).toContainText('#doomed-158-keep');
    await expect(archived).toContainText('Deleted channel. Preview only.');
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveCount(0);
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.doomedId)).toBe('selected draft stays');
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.keepId)).toBe('sibling draft stays');
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-keep' })).toBeVisible();

    await page.evaluate(id => {
      const w = window as any;
      w.__previewSharedChannelGate = (operation: string, channelId: string) => {
        if (operation === 'delete' && channelId === id) {
          w.__nativeDeleteFailed = true;
          return Promise.reject(new Error('native delete failed'));
        }
      };
    }, ids.doomedId);
    await doomedRow.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    dialog = page.getByRole('dialog', { name: 'Delete #doomed-158-keep permanently?' });
    const confirm = dialog.getByRole('button', { name: 'Delete permanently' });
    await confirm.click();
    await expect(dialog.getByRole('alert')).toHaveText('native delete failed');
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__nativeDeleteFailed))).toBe(true);
    await expect(confirm).toBeEnabled();
    await expect(confirm).not.toHaveAttribute('aria-busy', 'true');
    await expect(dialog).toBeVisible();
    await expect(sidebar(page).locator('.channel-row[aria-current="page"]')).toHaveText('#doomed-158-keep');
    await expect(page.locator('#breadcrumb')).toContainText('#doomed-158-keep');
    await expect(archived).toContainText('Deleted channel. Preview only.');
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveCount(0);
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.doomedId)).toBe('selected draft stays');
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.keepId)).toBe('sibling draft stays');
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-keep' })).toBeVisible();
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toBeHidden();
    await expect(archived).toContainText('Deleted channel. Preview only.');
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.doomedId)).toBe('selected draft stays');
    expect(pageErrors).toEqual([]);
  });

  test('a sibling channel keeps its row, history and draft across another channel\'s permanent delete', async ({ page }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    const ids = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const keep = await invoke<any>('bot_shared_channel_create', { name: 'keep-158-sibling', memberIds: launch.memberIds.slice(0, 1) });
      const doomed = await invoke<any>('bot_shared_channel_create', { name: 'doomed-158-sibling', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_post', { channelId: keep.id, text: 'Sibling history survives delete' });
      await invoke('bot_shared_channel_post', { channelId: doomed.id, text: 'Deleted channel history' });
      await invoke('bot_shared_channel_archive', { channelId: doomed.id, archived: true });
      return { keepId: keep.id as string, doomedId: doomed.id as string };
    });
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-sibling' })).toBeVisible();
    const box = page.getByRole('textbox', { name: 'Message channel' });
    await sidebar(page).getByRole('button', { name: '#keep-158-sibling' }).click();
    await box.fill('sibling draft survives delete');
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.keepId), { timeout: 2_000 }).toBe('sibling draft survives delete');
    const doomedRow = sidebar(page).getByRole('button', { name: '#doomed-158-sibling' });
    await doomedRow.click();
    await expect(page.locator('#breadcrumb')).toContainText('#doomed-158-sibling');
    await doomedRow.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Delete #doomed-158-sibling permanently?' });
    await dialog.getByRole('button', { name: 'Delete permanently' }).click();
    await expect(dialog).toBeHidden();
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158-sibling' })).toHaveCount(0);
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-sibling' })).toBeVisible();
    await expect.poll(() => page.evaluate(id => JSON.parse(localStorage.getItem(`pandacode.draft:channel:${id}`) ?? 'null')?.text, ids.keepId)).toBe('sibling draft survives delete');
    await sidebar(page).getByRole('button', { name: '#keep-158-sibling' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toContainText('Sibling history survives delete');
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveValue('sibling draft survives delete');
    expect(pageErrors).toEqual([]);
  });

  test('an older channel list resolved behind a delayed sibling read cannot overwrite newer channels or restore a deleted channel', async ({ page }) => {
    test.setTimeout(60_000);
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    const ids = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const keep = await invoke<any>('bot_shared_channel_create', { name: 'keep-158-delayed', memberIds: launch.memberIds.slice(0, 1) });
      const doomed = await invoke<any>('bot_shared_channel_create', { name: 'doomed-158-delayed', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_archive', { channelId: doomed.id, archived: true });
      return { keepId: keep.id as string, doomedId: doomed.id as string, memberId: launch.memberIds[0] as string };
    });
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-delayed' })).toBeVisible();
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toContainText('#doomed-158-delayed');
    await page.evaluate(() => {
      const w = window as any;
      w.__previewSharedChannelGate = (operation: string) => {
        if (operation === 'list' && !w.__firstChannelListHeld) {
          w.__firstChannelListHeld = true;
          return new Promise<void>(resolve => { w.__releaseFirstChannelList = resolve; });
        }
      };
      w.__previewBotsListGate = () => {
        if (!w.__heldBotsList) {
          w.__heldBotsList = true;
          return new Promise<void>(resolve => { w.__releaseHeldBotsList = resolve; });
        }
      };
    });
    await page.evaluate(id => (window as any).__previewEmit('bot-shared-channel-changed', { channelId: id }), ids.keepId);
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__firstChannelListHeld && (window as any).__heldBotsList))).toBe(true);
    // The older channel list resolves now, while its reload is still held on bots_list.
    await page.evaluate(() => (window as any).__releaseFirstChannelList());
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 50)));

    await page.evaluate(async ([keepId, memberId]) => {
      const { invoke } = await import('/src/preview.ts');
      const keep = await invoke<any>('bot_shared_channel_detail', { channelId: keepId });
      await invoke('bot_shared_channel_update', { channelId: keepId, name: 'keep-158-newer', memberIds: keep.memberIds, leadBotId: keep.leadBotId });
      await invoke('bot_shared_channel_create', { name: 'fresh-158-newer', memberIds: [memberId] });
    }, [ids.keepId, ids.memberId]);
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-newer' })).toBeVisible();
    await expect(sidebar(page).getByRole('button', { name: '#fresh-158-newer' })).toBeVisible();

    const doomedRow = sidebar(page).getByRole('button', { name: '#doomed-158-delayed' });
    await doomedRow.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete permanently', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Delete #doomed-158-delayed permanently?' });
    await dialog.getByRole('button', { name: 'Delete permanently' }).click();
    await expect(dialog).toBeHidden();
    await expect(page.locator('#toast')).toContainText('Channel deleted permanently');
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158-delayed' })).toHaveCount(0);
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-newer' })).toBeVisible();

    await page.evaluate(() => (window as any).__releaseHeldBotsList());
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 100)));
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-newer' })).toBeVisible();
    await expect(sidebar(page).getByRole('button', { name: '#fresh-158-newer' })).toBeVisible();
    await expect(sidebar(page).getByRole('button', { name: '#keep-158-delayed' })).toHaveCount(0);
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158-delayed' })).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });

  test('keyboard permanent delete lands focus on a mounted control and a stale list cannot reclaim the channel', async ({ page }) => {
    test.setTimeout(60_000);
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    const ids = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const launch = await invoke<any>('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const keep = await invoke<any>('bot_shared_channel_create', { name: 'keep-158-ux', memberIds: launch.memberIds.slice(0, 1) });
      const doomed = await invoke<any>('bot_shared_channel_create', { name: 'doomed-158-ux', memberIds: launch.memberIds.slice(0, 1) });
      await invoke('bot_shared_channel_post', { channelId: keep.id, text: 'Kept channel history' });
      await invoke('bot_shared_channel_post', { channelId: doomed.id, text: 'Deleted channel history' });
      await invoke('bot_shared_channel_archive', { channelId: doomed.id, archived: true });
      return { keepId: keep.id as string, doomedId: doomed.id as string };
    });
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toContainText('#doomed-158-ux');
    await page.evaluate(() => {
      const w = window as any;
      w.__previewSharedChannelGate = (operation: string) => {
        if (operation === 'list' && !w.__oldListHeld) {
          w.__oldListHeld = true;
          return new Promise<void>(resolve => { w.__releaseOldChannelList = resolve; });
        }
      };
    });
    await page.evaluate(id => (window as any).__previewEmit('bot-shared-channel-changed', { channelId: id }), ids.keepId);
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__oldListHeld))).toBe(true);

    const doomedRow = sidebar(page).getByRole('button', { name: '#doomed-158-ux' });
    await doomedRow.focus();
    await page.keyboard.press('Shift+F10');
    const deleteItem = page.getByRole('menuitem', { name: 'Delete permanently', exact: true });
    await expect(deleteItem).toBeVisible();
    await page.keyboard.press('ArrowDown');
    await expect(deleteItem).toBeFocused();
    await page.keyboard.press('Enter');
    const dialog = page.getByRole('dialog', { name: 'Delete #doomed-158-ux permanently?' });
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await page.keyboard.press('Tab');
    const confirm = dialog.getByRole('button', { name: 'Delete permanently' });
    await expect(confirm).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(dialog).toBeHidden();

    const status = page.locator('#toast .toast-text[role="status"]');
    await expect(status).toBeVisible();
    await expect(status).toContainText('Channel deleted permanently');
    const keepRow = sidebar(page).getByRole('button', { name: '#keep-158-ux' });
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158-ux' })).toHaveCount(0);
    await expect(keepRow).toBeFocused();
    await expect(keepRow).toBeVisible();
    const focused = await page.evaluate(() => {
      const active = document.activeElement as HTMLElement | null;
      return Boolean(active && active !== document.body && active.isConnected && active.getClientRects().length);
    });
    expect(focused, 'focus lands on a mounted control, not body or the removed row').toBe(true);

    await page.evaluate(() => {
      const w = window as any;
      w.__focusAfterDelete = document.activeElement;
      w.__releaseOldChannelList();
    });
    await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 100)));
    await expect(sidebar(page).getByRole('button', { name: '#doomed-158-ux' })).toHaveCount(0);
    await expect(keepRow).toBeVisible();
    const result = await page.evaluate(() => {
      const active = document.activeElement as HTMLElement | null;
      const prior = (window as any).__focusAfterDelete as HTMLElement | null;
      return { same: active === prior, mounted: Boolean(active && active !== document.body && active.isConnected && active.getClientRects().length), channel: active?.dataset?.channel ?? null };
    });
    expect(result).toEqual({ same: true, mounted: true, channel: ids.keepId });
    expect(pageErrors).toEqual([]);
  });

});
