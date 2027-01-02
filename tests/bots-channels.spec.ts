import { expect, test, type Page } from '@playwright/test';

const sidebar = (page: Page) => page.getByRole('region', { name: 'Bots', exact: true });

async function showBots(page: Page): Promise<void> {
  await page.goto('/?bots=sample');
  const bar = page.locator('.sidebar-bots-bar');
  if (await bar.getAttribute('aria-pressed') !== 'true') await bar.click();
  await expect(sidebar(page)).toBeVisible();
}

async function openPausedDozyChannel(page: Page, name: string): Promise<{ dozyId: string; channelId: string }> {
  await page.getByRole('button', { name: 'Bot actions' }).click();
  await page.getByRole('menu', { name: 'Bot actions' }).getByRole('menuitem', { name: 'New channel' }).click();
  const dialog = page.getByRole('dialog', { name: 'New channel' });
  await dialog.getByRole('textbox', { name: 'Channel name' }).fill(name);
  await dialog.getByRole('checkbox', { name: 'Dozy' }).check();
  await dialog.getByRole('button', { name: 'Create channel' }).click();
  await expect(page.locator('#breadcrumb')).toContainText(`#${name}`);
  await expect(page.locator('.conversation-pane.channel-thread .bc-channel .bc-history')).toBeVisible();
  return page.evaluate(async () => {
    const { invoke } = await import('/src/preview.ts');
    const bots = await invoke<any[]>('bots_list');
    const dozy = bots.find(bot => bot.name === 'Dozy');
    const channelId = document.querySelector<HTMLElement>('.bc-channel')?.dataset.channelId ?? '';
    return { dozyId: dozy?.id as string, channelId };
  });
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
      // Vite rewrites the spread to `...fails ? {} : { sourceMessageId: id }` and uses double quotes.
      // Match only that non-paused attempt (the paused branch has no `fails` spread), and require one site.
      const assignedPush = /\.\.\.(?:\(\s*)?fails\s*\?\s*\{\s*\}\s*:\s*\{\s*sourceMessageId:\s*id\s*\}(?:\s*\))?/g;
      const matches = [...source.matchAll(assignedPush)];
      if (matches.length !== 1) throw new Error(`Expected one non-paused shared-channel assignment seam, found ${matches.length}.`);
      const body = source.replace(assignedPush, '$&, ...(window.__sharedChannelCouncilDelivery ? { council: window.__sharedChannelCouncilDelivery } : {})');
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
      lowest: null, artifactRevision: `cycle:${snapshot.councilSince}`, reviewers: [],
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

  test('shared channel messages keep clear of the floating dock in both themes and sidebar states', async ({ page }, testInfo) => {
    test.setTimeout(120_000);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.setViewportSize({ width: 848, height: 916 });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
    await expect(page.locator('#action-dock')).toBeVisible();
    await page.evaluate(async () => {
      const { sharedChannelThreadHtml } = await import('/src/bot-shared-channels.ts');
      const bots = [{ id: 'writer', name: 'Writer', avatar: 'panda:1', color: '' }];
      const longUser = `User message ${'wrapped words across several lines '.repeat(8)}https://example.com/${'unbroken'.repeat(24)}`;
      const longBot = `Channel update ${'detailed response that wraps across lines '.repeat(8)}${'verylongtoken'.repeat(10)}`;
      const longNotice = `Council needs changes before delivery ${'with a detailed finding that wraps across lines '.repeat(5)}`;
      const channel = {
        id: 'sample-launch', name: 'launch', memberIds: ['writer'], leadBotId: 'writer',
        archived: false, updatedAt: 1, activeBotIds: [],
        messages: [
          { id: 'long-user', kind: 'user', authorBotId: null, text: longUser, status: null, createdAt: 1 },
          { id: 'long-bot', kind: 'bot_post', authorBotId: 'writer', text: longBot, status: 'Completed', createdAt: 2 },
          {
            id: 'long-assigned', kind: 'assigned', authorBotId: 'writer', text: 'Assigned to Writer', status: 'Failed', createdAt: 3,
            council: {
              cycleId: 'long-cycle', sessionId: 'long-session', state: 'Needs correction', round: 1, target: 9, lowest: 5.5,
              artifactRevision: '1:1', notice: longNotice,
              reviewers: [{ botId: 'writer', name: 'Writer', lens: 'correctness', round: 1, score: 5.5 }],
            },
          },
        ],
      };
      const transcript = document.querySelector<HTMLElement>('#transcript')!;
      transcript.innerHTML = sharedChannelThreadHtml(channel as any, bots as any);
      for (const node of transcript.querySelectorAll<HTMLElement>('.bc-message-text')) {
        const message = channel.messages.find(item => item.id === node.dataset.messageId);
        if (message) node.textContent = message.text;
      }
    });
    const measureGeometry = () => page.evaluate(() => {
      const rect = (node: Element) => { const box = node.getBoundingClientRect(); return { left: box.left, right: box.right, top: box.top, bottom: box.bottom, width: box.width, height: box.height }; };
      const dock = document.querySelector<HTMLElement>('#action-dock')!;
      const history = document.querySelector<HTMLElement>('.bc-history')!;
      const dockButtons = [...dock.querySelectorAll<HTMLButtonElement>('button')]
        .filter(button => !button.hidden && !button.hasAttribute('data-leaving'))
        .map(button => {
          const style = getComputedStyle(button), box = rect(button);
          return { label: button.getAttribute('aria-label') ?? button.textContent?.trim() ?? '', display: style.display, visibility: style.visibility, ...box };
        });
      return {
        dock: rect(dock),
        history: { ...rect(history), clientWidth: history.clientWidth, scrollWidth: history.scrollWidth },
        texts: [...document.querySelectorAll<HTMLElement>('.bc-message-text')].map(text => ({ ...rect(text), clientWidth: text.clientWidth, scrollWidth: text.scrollWidth })),
        assigned: [...document.querySelectorAll<HTMLElement>('.bc-assigned')].map(item => ({ ...rect(item), clientWidth: item.clientWidth, scrollWidth: item.scrollWidth })),
        assignedButtons: [...document.querySelectorAll<HTMLElement>('.bc-assigned button')].map(button => ({ label: button.textContent?.trim() ?? '', ...rect(button) })),
        archived: [...document.querySelectorAll<HTMLElement>('.bc-archived')].map(item => ({ ...rect(item), clientWidth: item.clientWidth, scrollWidth: item.scrollWidth })),
        dockPosition: getComputedStyle(dock).position,
        dockButtons,
        viewport: { width: innerWidth, height: innerHeight },
        documentOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      };
    });
    for (const theme of ['dark', 'light'] as const) {
      for (const collapsed of [false, true]) {
        await page.evaluate(async value => { const { setTheme } = await import('/src/theme.ts'); setTheme(value); }, theme);
        await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
        const isCollapsed = await page.locator('.workspace').evaluate(node => node.classList.contains('sidebar-collapsed'));
        if (isCollapsed !== collapsed) {
          await page.locator('#sidebar-toggle').click();
          if (collapsed) await expect(page.locator('.workspace')).toHaveClass(/sidebar-collapsed/);
          else await expect(page.locator('.workspace')).not.toHaveClass(/sidebar-collapsed/);
        }
        const layoutReady = (geometry: Awaited<ReturnType<typeof measureGeometry>>, archived: boolean) =>
          geometry.texts.length === 2
          && geometry.assigned.length === 1
          && geometry.assignedButtons.length >= 1
          && (!archived || geometry.archived.length === 1)
          && geometry.dockPosition === 'absolute'
          && geometry.texts.every(text => text.width > 80 && text.height > 44 && text.right < geometry.dock.left && text.scrollWidth <= text.clientWidth + 1)
          && geometry.assigned.every(item => item.right < geometry.dock.left && item.scrollWidth <= item.clientWidth + 1)
          && geometry.assignedButtons.every(button => button.right < geometry.dock.left && button.width > 0 && button.height > 0)
          && geometry.archived.every(item => item.right < geometry.dock.left && item.scrollWidth <= item.clientWidth + 1)
          && geometry.history.scrollWidth <= geometry.history.clientWidth + 1
          && geometry.documentOverflow <= 1
          && geometry.dockButtons.length > 0
          && geometry.dockButtons.every(button => button.display !== 'none' && button.visibility === 'visible'
            && button.width > 0 && button.height > 0
            && button.left >= 0 && button.right <= geometry.viewport.width + 1
            && button.top >= 0 && button.bottom <= geometry.viewport.height + 1);
        await expect.poll(async () => layoutReady(await measureGeometry(), false), { message: `dock clearance in ${theme}/${collapsed ? 'collapsed' : 'expanded'}` }).toBe(true);
        const geometry = await measureGeometry();
        await page.screenshot({ path: testInfo.outputPath(`shared-channel-dock-${theme}-${collapsed ? 'collapsed' : 'expanded'}.png`), animations: 'disabled' });
        expect(geometry.texts).toHaveLength(2);
        expect(geometry.assigned).toHaveLength(1);
        expect(geometry.assignedButtons).toHaveLength(1);
        expect(geometry.assignedButtons[0].label).toContain('View Council report');
        expect(geometry.dockPosition).toBe('absolute');
        for (const text of geometry.texts) {
          expect(text.width).toBeGreaterThan(80);
          expect(text.height, `long text wraps in ${theme}/${collapsed}`).toBeGreaterThan(44);
          expect(text.right, `message right ${text.right} vs dock ${geometry.dock.left}`).toBeLessThanOrEqual(geometry.dock.left);
          expect(geometry.dock.left - text.right, `clearance in ${theme}/${collapsed}`).toBeGreaterThan(0);
          expect(text.scrollWidth, `message overflow in ${theme}/${collapsed}`).toBeLessThanOrEqual(text.clientWidth + 1);
        }
        for (const item of geometry.assigned) {
          expect(item.height).toBeGreaterThan(20);
          expect(item.right, `assigned right ${item.right} vs dock ${geometry.dock.left}`).toBeLessThanOrEqual(geometry.dock.left);
          expect(item.scrollWidth, `assigned overflow in ${theme}/${collapsed}`).toBeLessThanOrEqual(item.clientWidth + 1);
        }
        for (const button of geometry.assignedButtons) {
          expect(button.right, `${button.label} right vs dock ${geometry.dock.left}`).toBeLessThanOrEqual(geometry.dock.left);
          expect(geometry.dock.left - button.right, `${button.label} clearance in ${theme}/${collapsed}`).toBeGreaterThan(0);
        }
        expect(geometry.history.scrollWidth).toBeLessThanOrEqual(geometry.history.clientWidth + 1);
        expect(geometry.documentOverflow).toBeLessThanOrEqual(1);
        expect(geometry.dockButtons.length).toBeGreaterThan(0);
        for (const button of geometry.dockButtons) {
          expect(button.display, `${button.label} visible`).not.toBe('none');
          expect(button.visibility, `${button.label} visible`).toBe('visible');
          expect(button.width, `${button.label} width`).toBeGreaterThan(0);
          expect(button.height, `${button.label} height`).toBeGreaterThan(0);
          expect(button.left, `${button.label} left`).toBeGreaterThanOrEqual(0);
          expect(button.right, `${button.label} right`).toBeLessThanOrEqual(geometry.viewport.width + 1);
          expect(button.top, `${button.label} top`).toBeGreaterThanOrEqual(0);
          expect(button.bottom, `${button.label} bottom`).toBeLessThanOrEqual(geometry.viewport.height + 1);
        }
      }
    }
    await page.evaluate(async () => {
      const { sharedChannelThreadHtml } = await import('/src/bot-shared-channels.ts');
      const bots = [{ id: 'writer', name: 'Writer', avatar: 'panda:1', color: '' }];
      const longUser = `User message ${'wrapped words across several lines '.repeat(8)}https://example.com/${'unbroken'.repeat(24)}`;
      const longBot = `Channel update ${'detailed response that wraps across lines '.repeat(8)}${'verylongtoken'.repeat(10)}`;
      const longNotice = `Council needs changes before delivery ${'with a detailed finding that wraps across lines '.repeat(5)}`;
      const channel = {
        id: 'sample-launch', name: 'launch', memberIds: ['writer'], leadBotId: 'writer',
        archived: true, updatedAt: 1, activeBotIds: [],
        messages: [
          { id: 'long-user', kind: 'user', authorBotId: null, text: longUser, status: null, createdAt: 1 },
          { id: 'long-bot', kind: 'bot_post', authorBotId: 'writer', text: longBot, status: 'Completed', createdAt: 2 },
          {
            id: 'long-assigned', kind: 'assigned', authorBotId: 'writer', text: 'Assigned to Writer', status: 'Failed', createdAt: 3,
            council: {
              cycleId: 'long-cycle', sessionId: 'long-session', state: 'Needs correction', round: 1, target: 9, lowest: 5.5,
              artifactRevision: '1:1', notice: longNotice,
              reviewers: [{ botId: 'writer', name: 'Writer', lens: 'correctness', round: 1, score: 5.5 }],
            },
          },
        ],
      };
      const transcript = document.querySelector<HTMLElement>('#transcript')!;
      transcript.innerHTML = sharedChannelThreadHtml(channel as any, bots as any);
      for (const node of transcript.querySelectorAll<HTMLElement>('.bc-message-text')) {
        const message = channel.messages.find(item => item.id === node.dataset.messageId);
        if (message) node.textContent = message.text;
      }
      const composer = document.querySelector<HTMLElement>('#composer-area');
      if (composer) { composer.innerHTML = ''; composer.style.display = 'none'; }
    });
    for (const theme of ['dark', 'light'] as const) {
      for (const collapsed of [false, true]) {
        await page.evaluate(async value => { const { setTheme } = await import('/src/theme.ts'); setTheme(value); }, theme);
        await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
        const isCollapsed = await page.locator('.workspace').evaluate(node => node.classList.contains('sidebar-collapsed'));
        if (isCollapsed !== collapsed) {
          await page.locator('#sidebar-toggle').click();
          if (collapsed) await expect(page.locator('.workspace')).toHaveClass(/sidebar-collapsed/);
          else await expect(page.locator('.workspace')).not.toHaveClass(/sidebar-collapsed/);
        }
        const archivedReady = (geometry: Awaited<ReturnType<typeof measureGeometry>>) =>
          geometry.texts.length === 2 && geometry.assigned.length === 1 && geometry.assignedButtons.length >= 1
          && geometry.archived.length === 1
          && geometry.dockPosition === 'absolute'
          && geometry.texts.every(text => text.right < geometry.dock.left)
          && geometry.assigned.every(item => item.right < geometry.dock.left)
          && geometry.assignedButtons.every(button => button.right < geometry.dock.left)
          && geometry.archived.every(item => item.right < geometry.dock.left && item.scrollWidth <= item.clientWidth + 1)
          && geometry.history.scrollWidth <= geometry.history.clientWidth + 1
          && geometry.documentOverflow <= 1
          && geometry.dockButtons.every(button => button.visibility === 'visible' && button.width > 0);
        await expect.poll(async () => archivedReady(await measureGeometry()), { message: `archived dock clearance in ${theme}/${collapsed ? 'collapsed' : 'expanded'}` }).toBe(true);
        const geometry = await measureGeometry();
        await page.screenshot({ path: testInfo.outputPath(`shared-channel-dock-${theme}-${collapsed ? 'collapsed' : 'expanded'}-archived.png`), animations: 'disabled' });
        expect(geometry.archived).toHaveLength(1);
        expect(geometry.archived[0].right, `archived right ${geometry.archived[0].right} vs dock ${geometry.dock.left}`).toBeLessThanOrEqual(geometry.dock.left);
        expect(geometry.dock.left - geometry.archived[0].right, `archived clearance in ${theme}/${collapsed}`).toBeGreaterThan(0);
        for (const text of geometry.texts) expect(text.right).toBeLessThanOrEqual(geometry.dock.left);
        for (const item of geometry.assigned) expect(item.right).toBeLessThanOrEqual(geometry.dock.left);
        for (const button of geometry.assignedButtons) expect(button.right).toBeLessThanOrEqual(geometry.dock.left);
      }
    }
  });

  test('shared channel stays clear of the dock across inspector suppression and active/archived states', async ({ page }) => {
    test.setTimeout(120_000);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.setViewportSize({ width: 848, height: 916 });
    await showBots(page);
    const workspace = page.locator('.workspace');
    const inspector = page.locator('#inspector');
    // Verify a real open overlay inspector on the checkout-backed conversation before entering a channel.
    await expect(page.locator('.conversation-pane')).not.toHaveClass(/channel-thread/);
    await expect(page.locator('.task-item.selected .task-title')).toHaveText('Make search feel instant');
    await expect(workspace).toHaveClass(/inspector-closed/);
    await expect(inspector).toBeHidden();
    await page.locator('#inspector-toggle').click();
    await expect(workspace).not.toHaveClass(/inspector-closed/);
    await expect(inspector).toBeVisible();
    await expect(inspector).toHaveCSS('position', 'absolute');
    const openInspector = await page.evaluate(() => {
      const inspectorNode = document.querySelector<HTMLElement>('#inspector')!;
      const box = inspectorNode.getBoundingClientRect();
      const dock = document.querySelector('#action-dock')!.getBoundingClientRect();
      return { width: box.width, left: box.left, right: box.right, dockRight: dock.right, viewport: innerWidth };
    });
    expect(openInspector.width).toBeGreaterThan(0);
    expect(openInspector.left).toBeGreaterThanOrEqual(0);
    expect(openInspector.right).toBeLessThanOrEqual(openInspector.viewport);
    expect(openInspector.dockRight).toBeLessThanOrEqual(openInspector.left + 1);

    // A shared channel has no checkout, so syncInspectorGeometry deliberately suppresses the inspector
    // during channel navigation. An overlay inspector over a channel is unreachable by product contract;
    // exercise the real transition from an open overlay to that suppressed, inspector-closed channel state.
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
    await expect(workspace).toHaveClass(/inspector-closed/);
    await expect(inspector).toBeHidden();

    const renderChannel = async (archived: boolean) => page.evaluate(async archived => {
      const { sharedChannelThreadHtml } = await import('/src/bot-shared-channels.ts');
      const bots = [{ id: 'writer', name: 'Writer', avatar: 'panda:1', color: '' }];
      const longUser = `User message ${'wrapped words across several lines '.repeat(8)}https://example.com/${'unbroken'.repeat(24)}`;
      const longBot = `Channel update ${'detailed response that wraps across lines '.repeat(8)}${'verylongtoken'.repeat(10)}`;
      const longNotice = `Council needs changes before delivery ${'with a detailed finding that wraps across lines '.repeat(5)}`;
      const channel = {
        id: 'sample-launch', name: 'launch', memberIds: ['writer'], leadBotId: 'writer',
        archived, updatedAt: 1, activeBotIds: [],
        messages: [
          { id: 'long-user', kind: 'user', authorBotId: null, text: longUser, status: null, createdAt: 1 },
          { id: 'long-bot', kind: 'bot_post', authorBotId: 'writer', text: longBot, status: 'Completed', createdAt: 2 },
          {
            id: 'long-assigned', kind: 'assigned', authorBotId: 'writer', text: 'Assigned to Writer', status: 'Failed', createdAt: 3,
            council: {
              cycleId: 'long-cycle', sessionId: 'long-session', state: 'Needs correction', round: 1, target: 9, lowest: 5.5,
              artifactRevision: '1:1', notice: longNotice,
              reviewers: [{ botId: 'writer', name: 'Writer', lens: 'correctness', round: 1, score: 5.5 }],
            },
          },
        ],
      };
      const transcript = document.querySelector<HTMLElement>('#transcript')!;
      transcript.innerHTML = sharedChannelThreadHtml(channel as any, bots as any);
      for (const node of transcript.querySelectorAll<HTMLElement>('.bc-message-text')) {
        const message = channel.messages.find(item => item.id === node.dataset.messageId);
        if (message) node.textContent = message.text;
      }
      const composer = document.querySelector<HTMLElement>('#composer-area');
      if (composer) {
        composer.innerHTML = '';
        composer.style.display = archived ? 'none' : '';
      }
    }, archived);

    const measureGeometry = () => page.evaluate(() => {
      const rect = (node: Element) => { const box = node.getBoundingClientRect(); return { left: box.left, right: box.right, top: box.top, bottom: box.bottom, width: box.width, height: box.height }; };
      const dock = document.querySelector<HTMLElement>('#action-dock')!;
      const inspector = document.querySelector<HTMLElement>('#inspector')!;
      const history = document.querySelector<HTMLElement>('.bc-history')!;
      return {
        dock: rect(dock),
        inspector: rect(inspector),
        inspectorHidden: inspector.hidden,
        inspectorClosed: document.querySelector('.workspace')!.classList.contains('inspector-closed'),
        history: { ...rect(history), clientWidth: history.clientWidth, scrollWidth: history.scrollWidth },
        texts: [...document.querySelectorAll<HTMLElement>('.bc-message-text')].map(text => ({ ...rect(text), clientWidth: text.clientWidth, scrollWidth: text.scrollWidth })),
        assigned: [...document.querySelectorAll<HTMLElement>('.bc-assigned')].map(item => ({ ...rect(item), clientWidth: item.clientWidth, scrollWidth: item.scrollWidth })),
        assignedButtons: [...document.querySelectorAll<HTMLButtonElement>('.bc-assigned button')].map(button => ({ ...rect(button), label: button.textContent?.trim() ?? '', tabIndex: button.tabIndex })),
        archived: [...document.querySelectorAll<HTMLElement>('.bc-archived')].map(item => ({ ...rect(item), clientWidth: item.clientWidth, scrollWidth: item.scrollWidth })),
        dockPosition: getComputedStyle(dock).position,
        viewport: { width: innerWidth, height: innerHeight },
        documentOverflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      };
    });

    const channelReady = (geometry: Awaited<ReturnType<typeof measureGeometry>>, archived: boolean) =>
      geometry.texts.length === 2 && geometry.assigned.length === 1 && geometry.assignedButtons.length === 1
      && (!archived || geometry.archived.length === 1)
      && geometry.dockPosition === 'absolute'
      && geometry.inspectorHidden && geometry.inspector.width === 0 && geometry.inspectorClosed
      && geometry.dock.left >= 0 && geometry.dock.right <= geometry.viewport.width + 1
      && geometry.dock.top >= 0 && geometry.dock.bottom <= geometry.viewport.height + 1
      && geometry.texts.every(text => text.right < geometry.dock.left && text.scrollWidth <= text.clientWidth + 1)
      && geometry.assigned.every(item => item.right < geometry.dock.left && item.scrollWidth <= item.clientWidth + 1)
      && geometry.assignedButtons.every(button => button.right < geometry.dock.left && button.tabIndex >= 0 && button.width > 0 && button.height > 0)
      && geometry.archived.every(item => item.right < geometry.dock.left && item.scrollWidth <= item.clientWidth + 1)
      && geometry.history.scrollWidth <= geometry.history.clientWidth + 1
      && geometry.documentOverflow <= 1;

    for (const [archived, collapsed, theme] of [
      [false, false, 'dark'], [false, true, 'light'], [true, false, 'dark'], [true, true, 'light'],
    ] as const) {
      await renderChannel(archived);
      await page.evaluate(async value => { const { setTheme } = await import('/src/theme.ts'); setTheme(value); }, theme);
      const isCollapsed = await workspace.evaluate(node => node.classList.contains('sidebar-collapsed'));
      if (isCollapsed !== collapsed) await page.locator('#sidebar-toggle').click();
      await expect.poll(async () => channelReady(await measureGeometry(), archived), { message: `suppressed inspector clearance archived=${archived} collapsed=${collapsed} ${theme}` }).toBe(true);
      const geometry = await measureGeometry();
      expect(geometry.inspectorHidden).toBe(true);
      expect(geometry.inspectorClosed).toBe(true);
      expect(geometry.inspector.width).toBe(0);
      expect(geometry.dock.left).toBeGreaterThanOrEqual(0);
      expect(geometry.dock.right).toBeLessThanOrEqual(geometry.viewport.width + 1);
      expect(geometry.dock.top).toBeGreaterThanOrEqual(0);
      expect(geometry.dock.bottom).toBeLessThanOrEqual(geometry.viewport.height + 1);
      for (const text of geometry.texts) expect(text.right).toBeLessThanOrEqual(geometry.dock.left);
      for (const button of geometry.assignedButtons) {
        expect(button.right).toBeLessThanOrEqual(geometry.dock.left);
        expect(button.tabIndex).toBeGreaterThanOrEqual(0);
      }
      if (archived) {
        expect(geometry.archived).toHaveLength(1);
        expect(geometry.archived[0].right).toBeLessThanOrEqual(geometry.dock.left);
        expect(geometry.archived[0].scrollWidth).toBeLessThanOrEqual(geometry.archived[0].clientWidth + 1);
      }
      const control = page.locator('.bc-assigned button').first();
      await control.focus();
      const focused = await control.evaluate(element => {
        const box = element.getBoundingClientRect();
        const dock = document.querySelector('#action-dock')!.getBoundingClientRect();
        return { focused: document.activeElement === element, inspectorHidden: document.querySelector<HTMLElement>('#inspector')!.hidden, left: box.left, right: box.right, top: box.top, bottom: box.bottom, dockLeft: dock.left, width: innerWidth, height: innerHeight };
      });
      expect(focused.focused).toBe(true);
      expect(focused.inspectorHidden).toBe(true);
      expect(focused.right).toBeLessThanOrEqual(focused.dockLeft);
      expect(focused.left).toBeGreaterThanOrEqual(0);
      expect(focused.top).toBeGreaterThanOrEqual(0);
      expect(focused.bottom).toBeLessThanOrEqual(focused.height);
      expect(focused.right).toBeLessThanOrEqual(focused.width);
    }

    // Cold state: return to the checkout conversation, hide the inspector explicitly, then enter the
    // channel again. The inspector stays suppressed without forcing invalid shared-channel state.
    await page.getByRole('button', { name: 'Back to conversation' }).click();
    await expect(page.locator('.conversation-pane')).not.toHaveClass(/channel-thread/);
    await expect(inspector).toBeVisible();
    await page.locator('#inspector-toggle').click();
    await expect(workspace).toHaveClass(/inspector-closed/);
    await expect(inspector).toBeHidden();
    if (await workspace.evaluate(node => node.classList.contains('sidebar-collapsed'))) await page.locator('#sidebar-toggle').click();
    await expect(sidebar(page)).toBeVisible();
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
    await expect(workspace).toHaveClass(/inspector-closed/);
    await expect(inspector).toBeHidden();
    await renderChannel(false);
    await expect.poll(async () => channelReady(await measureGeometry(), false), { message: 'cold suppressed inspector clearance active' }).toBe(true);
  });

  test('a paused channel member explains the denial and can be resumed before one visible retry', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    const info = await openPausedDozyChannel(page, 'night');
    expect(info.dozyId).toBeTruthy();
    expect(info.channelId).toBeTruthy();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    const actions = page.locator('#composer-area .bc-channel-actions');
    const userMessage = channel.locator('.bc-message.from-user');

    await page.getByRole('textbox', { name: 'Message channel' }).fill('Nightly check');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    await expect(actions).toContainText('Dozy is paused');
    await expect(actions).toContainText('wasn’t delivered');
    await expect(actions).toContainText('Resume Dozy');
    await expect(actions).not.toContainText('This message failed.');
    await expect(actions).not.toContainText('Dozy is paused.');
    await expect(channel.locator('.bc-assigned')).toHaveCount(1);
    await expect(channel.locator('.bc-assigned')).toContainText('Paused');
    await expect(channel.locator('.bc-assigned')).not.toContainText('Failed');
    await expect(channel.locator('.bc-assigned')).toHaveAttribute('data-failure', 'paused');
    await expect(userMessage.locator('.bc-message-status')).toHaveText('Paused');
    await expect(userMessage).not.toContainText('Failed');
    const continueButton = actions.getByRole('button', { name: 'Continue', exact: true });
    await expect(continueButton).toBeDisabled();
    await expect(actions.getByRole('button', { name: 'Resume Dozy' })).toBeVisible();
    await actions.getByRole('button', { name: /Reassign/ }).click();
    await expect(page.locator('#composer-area .bc-reassign-menu').getByRole('button', { name: 'Dozy', exact: true })).toBeDisabled();

    const detail = await page.evaluate(async channelId => {
      const { invoke } = await import('/src/preview.ts');
      const channel = await invoke<any>('bot_shared_channel_detail', { channelId });
      return channel.messages.map((message: any) => ({ id: message.id, kind: message.kind, status: message.status, failure: message.failure, sourceMessageId: message.sourceMessageId }));
    }, info.channelId);
    const message = detail.find((item: any) => item.kind === 'user');
    const attempt = detail.find((item: any) => item.kind === 'assigned');
    expect(message.status).toBe('Failed');
    expect(attempt).toMatchObject({ status: 'Failed', failure: 'paused', sourceMessageId: message.id });
    const pausedAttempt = channel.locator(`.bc-assigned[data-message-id="${attempt.id}"]`);
    await expect(pausedAttempt).toHaveCount(1);
    await expect(pausedAttempt).toHaveAttribute('data-failure', 'paused');
    await expect(pausedAttempt).toContainText('Paused');

    const guard = await page.evaluate(async ({ channelId, messageId, dozyId }) => {
      const { invoke } = await import('/src/preview.ts');
      let continueError = '', reassignError = '';
      try { await invoke('bot_shared_channel_continue', { channelId, messageId }); } catch (error) { continueError = error instanceof Error ? error.message : String(error); }
      try { await invoke('bot_shared_channel_reassign', { channelId, messageId, botId: dozyId }); } catch (error) { reassignError = error instanceof Error ? error.message : String(error); }
      const after = await invoke<any>('bot_shared_channel_detail', { channelId });
      return {
        continueError, reassignError,
        attempts: after.messages.filter((item: any) => item.kind === 'assigned').map((item: any) => ({ id: item.id, status: item.status, failure: item.failure, sourceMessageId: item.sourceMessageId })),
        userStatus: after.messages.find((item: any) => item.kind === 'user')?.status,
        activeBotIds: after.activeBotIds,
        count: after.messages.length,
      };
    }, { channelId: info.channelId, messageId: message.id, dozyId: info.dozyId });
    expect(guard.continueError).toBe('Dozy is paused.');
    expect(guard.reassignError).toBe('Dozy is paused.');
    expect(guard.count).toBe(2);
    expect(guard.userStatus).toBe('Failed');
    expect(guard.activeBotIds).toEqual([]);
    expect(guard.attempts).toEqual([{ id: attempt.id, status: 'Failed', failure: 'paused', sourceMessageId: message.id }]);
    await expect(page.locator('#toast')).not.toContainText('Dozy is paused.');
    // Denied continue/reassign attempts add no rows or duplicate markers.
    await expect(channel.locator('.bc-assigned')).toHaveCount(1);
    await expect(pausedAttempt).toHaveAttribute('data-failure', 'paused');
    await expect(actions).toContainText('Dozy is paused');
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeDisabled();

    await actions.getByRole('button', { name: 'Resume Dozy' }).click();
    await expect(actions.getByRole('button', { name: 'Resume Dozy' })).toHaveCount(0);
    await expect(actions).toContainText('Dozy was paused when this message was sent');
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();
    await expect(channel.locator('.bc-assigned')).toHaveCount(1);
    await expect(pausedAttempt).toHaveAttribute('data-failure', 'paused');
    await expect(pausedAttempt).toContainText('Paused');
    await expect(channel.locator('.bc-working')).toHaveCount(0);
    await expect(userMessage.locator('.bc-message-status')).toHaveText('Paused');
    await expect(userMessage).not.toContainText('Failed');
    await expect.poll(() => page.evaluate(async dozyId => {
      const { invoke } = await import('/src/preview.ts');
      const bots = await invoke<any[]>('bots_list');
      return bots.find(bot => bot.id === dozyId)?.paused;
    }, info.dozyId)).toBe(false);

    // Two activations in one task must still start one retry attempt.
    await actions.getByRole('button', { name: 'Continue', exact: true }).evaluate(button => {
      (button as HTMLButtonElement).click();
      (button as HTMLButtonElement).click();
    });
    const assigned = channel.locator('.bc-assigned');
    await expect(assigned).toHaveCount(2);
    const retryId = await assigned.last().getAttribute('data-message-id');
    expect(retryId).toBeTruthy();
    await expect(assigned.last()).toContainText('In progress');
    await expect(assigned.last()).toContainText('Assigned to Dozy');
    await expect(assigned.last()).not.toHaveAttribute('data-failure', 'paused');
    await expect(pausedAttempt).toHaveAttribute('data-failure', 'paused');
    await expect(pausedAttempt).toContainText('Paused');
    await expect(channel.locator('.bc-working-status')).toHaveText('Dozy is working');
    const attempts = await page.evaluate(async channelId => {
      const { invoke } = await import('/src/preview.ts');
      const channel = await invoke<any>('bot_shared_channel_detail', { channelId });
      return channel.messages.filter((item: any) => item.kind === 'assigned').map((item: any) => ({ id: item.id, status: item.status, failure: item.failure ?? null, sourceMessageId: item.sourceMessageId }));
    }, info.channelId);
    expect(attempts).toEqual([
      { id: attempt.id, status: 'Failed', failure: 'paused', sourceMessageId: message.id },
      { id: retryId, status: 'In progress', failure: null, sourceMessageId: message.id },
    ]);
    const historyBefore = await channel.locator('.bc-history').elementHandle();
    await page.evaluate(channelId => (window as any).__previewEmit('bot-shared-channel-changed', { channelId }), info.channelId);
    await expect.poll(() => page.evaluate(old => document.querySelector('.bc-history') !== old, historyBefore)).toBe(true);
    await expect(channel.locator('.bc-assigned')).toHaveCount(2);
    await expect(channel.locator(`.bc-assigned[data-message-id="${attempt.id}"]`)).toHaveAttribute('data-failure', 'paused');
    await expect(channel.locator(`.bc-assigned[data-message-id="${retryId}"]`)).not.toHaveAttribute('data-failure', 'paused');
  });

  test('an old paused attempt followed by a newer provider failure keeps distinct attempt markers', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    const info = await openPausedDozyChannel(page, 'retry-failure');
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    const actions = page.locator('#composer-area .bc-channel-actions');
    await page.getByRole('textbox', { name: 'Message channel' }).fill('Retry then fail [retry-fails]');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    await expect(actions).toContainText('Dozy is paused');
    await expect(channel.locator('.bc-assigned')).toHaveCount(1);
    const pausedId = await channel.locator('.bc-assigned').getAttribute('data-message-id');
    expect(pausedId).toBeTruthy();
    await actions.getByRole('button', { name: 'Resume Dozy' }).click();
    const continueButton = actions.getByRole('button', { name: 'Continue', exact: true });
    await expect(continueButton).toBeEnabled();
    await continueButton.click();
    await expect(channel.locator('.bc-assigned')).toHaveCount(2);
    const detail = await page.evaluate(async channelId => {
      const { invoke } = await import('/src/preview.ts');
      const channel = await invoke<any>('bot_shared_channel_detail', { channelId });
      return {
        user: channel.messages.find((item: any) => item.kind === 'user'),
        attempts: channel.messages.filter((item: any) => item.kind === 'assigned').map((item: any) => ({ id: item.id, status: item.status, failure: item.failure ?? null, sourceMessageId: item.sourceMessageId })),
        activeBotIds: channel.activeBotIds,
      };
    }, info.channelId);
    expect(detail.user.status).toBe('Failed');
    expect(detail.activeBotIds).toEqual([]);
    expect(detail.attempts).toHaveLength(2);
    expect(detail.attempts[0]).toEqual({ id: pausedId, status: 'Failed', failure: 'paused', sourceMessageId: detail.user.id });
    expect(detail.attempts[1]).toMatchObject({ status: 'Failed', failure: 'failed', sourceMessageId: detail.user.id });
    const failedId = detail.attempts[1].id;
    const userMessage = channel.locator(`.bc-message.from-user[data-message-id="${detail.user.id}"]`);
    await expect(userMessage.locator('.bc-message-status')).toHaveText('Failed');
    await expect(userMessage).not.toHaveAttribute('data-failure', 'paused');
    await expect(userMessage).not.toContainText('Paused');
    const historical = channel.locator(`.bc-assigned[data-message-id="${pausedId}"]`);
    await expect(historical).toHaveAttribute('data-failure', 'paused');
    await expect(historical).toContainText('Paused');
    await expect(historical).not.toContainText('Failed');
    const newer = channel.locator(`.bc-assigned[data-message-id="${failedId}"]`);
    await expect(newer).not.toHaveAttribute('data-failure', 'paused');
    await expect(newer).toContainText('Failed');
    await expect(newer).not.toContainText('Paused');
    await expect(actions).toContainText('This message failed.');
    await expect(actions).not.toContainText('paused');
    await expect(actions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();
  });

  test('reassignment keeps the previous paused attempt historical and reports only the newest attempt wave', async ({ page }) => {
    await page.goto('/?bots=sample');
    const fixtures = await page.evaluate(async () => {
      const { sharedChannelActionsHtml, sharedChannelThreadHtml } = await import('/src/bot-shared-channels.ts');
      const bots = [
        { id: 'dozy', name: 'Dozy', avatar: 'panda:8', color: '', paused: true },
        { id: 'scout', name: 'Scout', avatar: 'panda:5', color: '', paused: false },
      ];
      const render = (postStatus: string, newest: Record<string, unknown>) => {
        const channel = {
          id: 'reassigned', name: 'reassigned', memberIds: ['dozy', 'scout'], leadBotId: 'dozy', archived: false, updatedAt: 1, activeBotIds: [],
          messages: [
            { id: 'reassign-post', kind: 'user', authorBotId: null, text: 'Reassigned delivery', status: postStatus, createdAt: 1 },
            { id: 'old-paused', kind: 'assigned', authorBotId: 'dozy', text: 'Assigned to Dozy', status: 'Failed', createdAt: 2, sourceMessageId: 'reassign-post', failure: 'paused' },
            { id: 'new-attempt', kind: 'assigned', authorBotId: 'scout', text: 'Assigned to Scout', createdAt: 3, sourceMessageId: 'reassign-post', ...newest },
          ],
        };
        return {
          actions: sharedChannelActionsHtml(channel as any, bots as any),
          thread: sharedChannelThreadHtml(channel as any, bots as any),
        };
      };
      return {
        failed: render('Failed', { status: 'Failed', failure: 'failed' }),
        stopped: render('Stopped', { status: 'Stopped' }),
      };
    });

    await page.setContent(`<div id="failed">${fixtures.failed.thread}${fixtures.failed.actions}</div>`);
    const failed = page.locator('#failed');
    const failedUser = failed.locator('.bc-message.from-user[data-message-id="reassign-post"]');
    await expect(failedUser.locator('.bc-message-status')).toHaveText('Failed');
    await expect(failedUser).not.toHaveAttribute('data-failure', 'paused');
    const failedHistorical = failed.locator('.bc-assigned[data-message-id="old-paused"]');
    await expect(failedHistorical).toHaveAttribute('data-failure', 'paused');
    await expect(failedHistorical).toContainText('Paused');
    await expect(failedHistorical).not.toContainText('Failed');
    const failedNewest = failed.locator('.bc-assigned[data-message-id="new-attempt"]');
    await expect(failedNewest).toContainText('Assigned to Scout');
    await expect(failedNewest).toContainText('Failed');
    await expect(failedNewest).not.toHaveAttribute('data-failure', 'paused');
    await expect(failedNewest).not.toContainText('Paused');
    const failedActions = failed.locator('.bc-channel-actions');
    await expect(failedActions).toContainText('This message failed.');
    await expect(failedActions).not.toContainText('paused');
    await expect(failedActions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(failedActions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();

    await page.setContent(`<div id="stopped">${fixtures.stopped.thread}${fixtures.stopped.actions}</div>`);
    const stopped = page.locator('#stopped');
    const stoppedUser = stopped.locator('.bc-message.from-user[data-message-id="reassign-post"]');
    await expect(stoppedUser.locator('.bc-message-status')).toHaveText('Stopped');
    await expect(stoppedUser).not.toHaveAttribute('data-failure', 'paused');
    const stoppedHistorical = stopped.locator('.bc-assigned[data-message-id="old-paused"]');
    await expect(stoppedHistorical).toHaveAttribute('data-failure', 'paused');
    await expect(stoppedHistorical).toContainText('Paused');
    const stoppedNewest = stopped.locator('.bc-assigned[data-message-id="new-attempt"]');
    await expect(stoppedNewest).toContainText('Assigned to Scout');
    await expect(stoppedNewest).toContainText('Stopped');
    await expect(stoppedNewest).not.toHaveAttribute('data-failure', 'paused');
    const stoppedActions = stopped.locator('.bc-channel-actions');
    await expect(stoppedActions).toContainText('This message stopped.');
    await expect(stoppedActions).not.toContainText('paused');
    await expect(stoppedActions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(stoppedActions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();
  });

  test('paused reassignment rejects blocked targets, creates one retry, and reports only the new attempt', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    const info = await openPausedDozyChannel(page, 'reassign-paused');
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    const actions = page.locator('#composer-area .bc-channel-actions');
    await channel.getByRole('button', { name: 'Channel settings' }).click();
    const settings = page.getByRole('dialog', { name: 'Channel settings' });
    await settings.getByRole('checkbox', { name: 'Scout' }).check();
    await settings.getByRole('button', { name: 'Save' }).click();
    await expect(page.getByRole('dialog', { name: 'Channel settings' })).toHaveCount(0);
    await expect(channel.locator('.bc-member-names')).toContainText('Scout');
    await expect(channel.locator('.bc-member-names')).toContainText('Dozy');

    await page.getByRole('textbox', { name: 'Message channel' }).fill('Paused delivery then reassigned [retry-fails]');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    await expect(actions).toContainText('Dozy is paused');
    await expect(channel.locator('.bc-assigned')).toHaveCount(1);

    const readMessages = (channelId: string) => page.evaluate(async channelId => {
      const { invoke } = await import('/src/preview.ts');
      const channel = await invoke<any>('bot_shared_channel_detail', { channelId });
      return {
        activeBotIds: channel.activeBotIds as string[],
        messages: channel.messages.map((item: any) => ({
          id: item.id, kind: item.kind, authorBotId: item.authorBotId ?? null, text: item.text,
          status: item.status ?? null, failure: item.failure ?? null,
          sourceMessageId: item.sourceMessageId ?? null, createdAt: item.createdAt,
        })),
      };
    }, channelId);

    const before = await readMessages(info.channelId);
    const post = before.messages.find((item: any) => item.kind === 'user')!;
    const oldAttempt = before.messages.find((item: any) => item.kind === 'assigned')!;
    expect(post.status).toBe('Failed');
    expect(oldAttempt).toMatchObject({ status: 'Failed', failure: 'paused', sourceMessageId: post.id, authorBotId: info.dozyId });

    const guard = await page.evaluate(async ({ channelId, messageId, dozyId }) => {
      const { invoke } = await import('/src/preview.ts');
      const errorOf = async (command: string, args: Record<string, unknown>) => {
        try { await invoke(command, args); return null; }
        catch (error) { return error instanceof Error ? error.message : String(error); }
      };
      const errors = {
        continuePausedLead: await errorOf('bot_shared_channel_continue', { channelId, messageId }),
        pausedReassign: await errorOf('bot_shared_channel_reassign', { channelId, messageId, botId: dozyId }),
        nonMemberReassign: await errorOf('bot_shared_channel_reassign', { channelId, messageId, botId: 'missing-member' }),
      };
      const detail = await invoke<any>('bot_shared_channel_detail', { channelId });
      return {
        errors,
        activeBotIds: detail.activeBotIds,
        messages: detail.messages.map((item: any) => ({
          id: item.id, kind: item.kind, authorBotId: item.authorBotId ?? null, text: item.text,
          status: item.status ?? null, failure: item.failure ?? null,
          sourceMessageId: item.sourceMessageId ?? null, createdAt: item.createdAt,
        })),
      };
    }, { channelId: info.channelId, messageId: post.id, dozyId: info.dozyId });
    expect(guard.errors).toEqual({
      continuePausedLead: 'Dozy is paused.',
      pausedReassign: 'Dozy is paused.',
      nonMemberReassign: 'Choose a channel member.',
    });
    expect(guard.messages).toEqual(before.messages);
    expect(guard.activeBotIds).toEqual(before.activeBotIds);

    await actions.getByRole('button', { name: /Reassign/ }).click();
    const menu = page.locator('#composer-area .bc-reassign-menu');
    await expect(menu).toBeVisible();
    await expect(menu.getByRole('button', { name: 'Dozy', exact: true })).toBeDisabled();
    await menu.getByRole('button', { name: 'Scout', exact: true }).click();

    await expect(actions).toContainText('This message failed.');
    await expect(actions).not.toContainText('paused');
    await expect(actions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();
    const userMessage = channel.locator(`.bc-message.from-user[data-message-id="${post.id}"]`);
    await expect(userMessage.locator('.bc-message-status')).toHaveText('Failed');
    await expect(userMessage).not.toHaveAttribute('data-failure', 'paused');
    const historical = channel.locator(`.bc-assigned[data-message-id="${oldAttempt.id}"]`);
    await expect(historical).toHaveCount(1);
    await expect(historical).toHaveAttribute('data-failure', 'paused');
    await expect(historical).toContainText('Paused');
    await expect(historical).not.toContainText('Failed');

    const after = await readMessages(info.channelId);
    const userAfter = after.messages.find((item: any) => item.kind === 'user')!;
    const attempts = after.messages.filter((item: any) => item.kind === 'assigned');
    expect(userAfter.status).toBe('Failed');
    expect(attempts).toHaveLength(2);
    expect(attempts[0]).toEqual(oldAttempt);
    expect(attempts[1]).toMatchObject({ status: 'Failed', failure: 'failed', sourceMessageId: post.id, authorBotId: expect.any(String) });
    expect(attempts[1].authorBotId).not.toBe(info.dozyId);
    expect(attempts[1].createdAt).toBeGreaterThan(oldAttempt.createdAt);
    const newest = channel.locator(`.bc-assigned[data-message-id="${attempts[1].id}"]`);
    await expect(newest).toContainText('Assigned to Scout');
    await expect(newest).toContainText('Failed');
    await expect(newest).not.toHaveAttribute('data-failure', 'paused');
    await expect(newest).not.toContainText('Paused');

    // Continue retries the newest attempt's recipient (Scout), not the historical paused lead (Dozy).
    await actions.getByRole('button', { name: 'Continue', exact: true }).click();
    await expect(channel.locator('.bc-assigned')).toHaveCount(3);
    await expect(actions).toContainText('This message failed.');
    await expect(actions).not.toContainText('paused');
    await expect(actions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();
    await expect(historical).toHaveAttribute('data-failure', 'paused');
    await expect(historical).toContainText('Paused');
    const continued = await readMessages(info.channelId);
    const continuedAttempts = continued.messages.filter((item: any) => item.kind === 'assigned');
    expect(continuedAttempts).toHaveLength(3);
    expect(continuedAttempts[0]).toEqual(oldAttempt);
    expect(continuedAttempts[1]).toEqual(attempts[1]);
    expect(continuedAttempts[2]).toMatchObject({ authorBotId: attempts[1].authorBotId, status: 'Failed', failure: 'failed', sourceMessageId: post.id });
    expect(continuedAttempts[2].createdAt).toBeGreaterThan(attempts[1].createdAt);
    const continuedRow = channel.locator(`.bc-assigned[data-message-id="${continuedAttempts[2].id}"]`);
    await expect(continuedRow).toContainText('Assigned to Scout');
    await expect(continuedRow).toContainText('Failed');
    await expect(continuedRow).not.toHaveAttribute('data-failure', 'paused');
    await expect(continuedRow).not.toContainText('Paused');
  });

  test('mixed current paused and provider failures keep per-member classifications', async ({ page }) => {
    await page.goto('/?bots=sample');
    const fixture = await page.evaluate(async () => {
      const { sharedChannelActionsHtml, sharedChannelThreadHtml } = await import('/src/bot-shared-channels.ts');
      const bots = [
        { id: 'dozy', name: 'Dozy', avatar: 'panda:8', color: '', paused: true },
        { id: 'scout', name: 'Scout', avatar: 'panda:5', color: '', paused: false },
      ];
      const channel = {
        id: 'mixed', name: 'mixed', memberIds: ['dozy', 'scout'], leadBotId: 'dozy', archived: false, updatedAt: 1, activeBotIds: [],
        messages: [
          { id: 'mixed-post', kind: 'user', authorBotId: null, text: 'Mixed check', status: 'Failed', createdAt: 1 },
          // Both deliveries belong to one fan-out wave, so both are current attempts.
          { id: 'mixed-paused', kind: 'assigned', authorBotId: 'dozy', text: 'Assigned to Dozy', status: 'Failed', createdAt: 2, sourceMessageId: 'mixed-post', failure: 'paused' },
          { id: 'mixed-failed', kind: 'assigned', authorBotId: 'scout', text: 'Assigned to Scout', status: 'Failed', createdAt: 2, sourceMessageId: 'mixed-post', failure: 'failed' },
        ],
      };
      return {
        actions: sharedChannelActionsHtml(channel as any, bots as any),
        thread: sharedChannelThreadHtml(channel as any, bots as any),
      };
    });
    await page.setContent(`<div id="fixture">${fixture.thread}${fixture.actions}</div>`);
    const user = page.locator('.bc-message.from-user[data-message-id="mixed-post"]');
    await expect(user.locator('.bc-message-status')).toHaveText('Failed');
    await expect(user).not.toHaveAttribute('data-failure', 'paused');
    const paused = page.locator('.bc-assigned[data-message-id="mixed-paused"]');
    await expect(paused).toHaveAttribute('data-failure', 'paused');
    await expect(paused).toContainText('Paused');
    const failed = page.locator('.bc-assigned[data-message-id="mixed-failed"]');
    await expect(failed).not.toHaveAttribute('data-failure', 'paused');
    await expect(failed).toContainText('Failed');
    const actions = page.locator('.bc-channel-actions');
    await expect(actions).toContainText('This message failed.');
    await expect(actions.locator('[data-shared-action="resume-member"]')).toHaveCount(1);
    await expect(actions.locator('[data-shared-action="resume-member"][data-bot="dozy"]')).toHaveCount(1);
    await expect(actions.locator('[data-shared-action="continue"]')).toBeDisabled();
  });

  test('Continue guard follows the native recipient and never resumes non-target or removed members', async ({ page }) => {
    await page.goto('/?bots=sample');
    const fixtures = await page.evaluate(async () => {
      const { sharedChannelActionsHtml, sharedChannelThreadHtml } = await import('/src/bot-shared-channels.ts');
      const render = (bots: any[], channel: any) => ({
        actions: sharedChannelActionsHtml(channel, bots),
        thread: sharedChannelThreadHtml(channel, bots),
      });
      const dozy = { id: 'dozy', name: 'Dozy', avatar: 'panda:8', color: '', paused: true };
      const scout = { id: 'scout', name: 'Scout', avatar: 'panda:5', color: '', paused: false };
      const writer = { id: 'writer', name: 'Writer', avatar: 'panda:4', color: '', paused: false };
      const mixed = (status: string, leadAttempt: Record<string, unknown>) => ({
        id: 'mixed-target', name: 'mixed', memberIds: ['dozy', 'writer'], leadBotId: 'writer', archived: false, updatedAt: 1, activeBotIds: [],
        messages: [
          { id: 'mixed-post', kind: 'user', authorBotId: null, text: 'Mixed check', status, createdAt: 1 },
          { id: 'mixed-paused', kind: 'assigned', authorBotId: 'dozy', text: 'Assigned to Dozy', status: 'Failed', createdAt: 2, sourceMessageId: 'mixed-post', failure: 'paused' },
          { id: 'mixed-lead', kind: 'assigned', authorBotId: 'writer', text: 'Assigned to Writer', createdAt: 2, sourceMessageId: 'mixed-post', ...leadAttempt },
        ],
      });
      const removed = {
        id: 'removed-target', name: 'removed', memberIds: ['scout'], leadBotId: 'scout', archived: false, updatedAt: 1, activeBotIds: [],
        messages: [
          { id: 'removed-post', kind: 'user', authorBotId: null, text: 'Removed check', status: 'Failed', createdAt: 1 },
          { id: 'removed-paused', kind: 'assigned', authorBotId: 'dozy', text: 'Assigned to Dozy', status: 'Failed', createdAt: 2, sourceMessageId: 'removed-post', failure: 'paused' },
        ],
      };
      const stoppedThenPaused = {
        id: 'stopped-paused', name: 'stopped', memberIds: ['dozy'], leadBotId: 'dozy', archived: false, updatedAt: 1, activeBotIds: [],
        messages: [
          { id: 'stopped-post', kind: 'user', authorBotId: null, text: 'Stopped check', status: 'Stopped', createdAt: 1 },
          { id: 'stopped-attempt', kind: 'assigned', authorBotId: 'dozy', text: 'Assigned to Dozy', status: 'Stopped', createdAt: 2, sourceMessageId: 'stopped-post' },
        ],
      };
      return {
        mixedFailed: render([dozy, writer], mixed('Failed', { status: 'Failed', failure: 'failed' })),
        mixedStopped: render([dozy, writer], mixed('Stopped', { status: 'Stopped' })),
        removedActive: render([dozy, scout], removed),
        removedTargetPaused: render([dozy, { ...scout, paused: true }], removed),
        stoppedThenPaused: render([dozy], stoppedThenPaused),
      };
    });

    await page.setContent(`<div id="mixed-failed">${fixtures.mixedFailed.thread}${fixtures.mixedFailed.actions}</div>`);
    const mixedFailed = page.locator('#mixed-failed');
    const mixedFailedActions = mixedFailed.locator('.bc-channel-actions');
    await expect(mixedFailed.locator('.bc-message.from-user .bc-message-status')).toHaveText('Failed');
    await expect(mixedFailed.locator('.bc-assigned[data-message-id="mixed-paused"]')).toHaveAttribute('data-failure', 'paused');
    await expect(mixedFailed.locator('.bc-assigned[data-message-id="mixed-paused"]')).toContainText('Paused');
    await expect(mixedFailed.locator('.bc-assigned[data-message-id="mixed-lead"]')).toContainText('Failed');
    await expect(mixedFailedActions).toContainText('This message failed.');
    await expect(mixedFailedActions).not.toContainText('paused');
    await expect(mixedFailedActions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(mixedFailedActions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();

    await page.setContent(`<div id="mixed-stopped">${fixtures.mixedStopped.thread}${fixtures.mixedStopped.actions}</div>`);
    const mixedStopped = page.locator('#mixed-stopped');
    const mixedStoppedActions = mixedStopped.locator('.bc-channel-actions');
    await expect(mixedStopped.locator('.bc-message.from-user .bc-message-status')).toHaveText('Stopped');
    await expect(mixedStopped.locator('.bc-assigned[data-message-id="mixed-paused"]')).toHaveAttribute('data-failure', 'paused');
    await expect(mixedStopped.locator('.bc-assigned[data-message-id="mixed-paused"]')).toContainText('Paused');
    await expect(mixedStopped.locator('.bc-assigned[data-message-id="mixed-lead"]')).toContainText('Stopped');
    await expect(mixedStoppedActions).toContainText('This message stopped.');
    await expect(mixedStoppedActions).not.toContainText('paused');
    await expect(mixedStoppedActions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(mixedStoppedActions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();

    await page.setContent(`<div id="removed-active">${fixtures.removedActive.thread}${fixtures.removedActive.actions}</div>`);
    const removedActive = page.locator('#removed-active');
    const removedActiveActions = removedActive.locator('.bc-channel-actions');
    await expect(removedActive.locator('.bc-assigned[data-message-id="removed-paused"]')).toHaveAttribute('data-failure', 'paused');
    await expect(removedActive.locator('.bc-assigned[data-message-id="removed-paused"]')).toContainText('Paused');
    await expect(removedActiveActions).toContainText('This message failed.');
    await expect(removedActiveActions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(removedActiveActions).not.toContainText('Resume Dozy');
    await expect(removedActiveActions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();

    await page.setContent(`<div id="removed-paused-target">${fixtures.removedTargetPaused.thread}${fixtures.removedTargetPaused.actions}</div>`);
    const removedPaused = page.locator('#removed-paused-target');
    const removedPausedActions = removedPaused.locator('.bc-channel-actions');
    await expect(removedPausedActions).toContainText('This message failed. Scout is paused; resume Scout, then choose Continue.');
    await expect(removedPausedActions).not.toContainText('wasn’t delivered');
    await expect(removedPausedActions.getByRole('button', { name: 'Continue', exact: true })).toBeDisabled();
    await expect(removedPausedActions.locator('[data-shared-action="resume-member"]')).toHaveCount(1);
    await expect(removedPausedActions.locator('[data-shared-action="resume-member"][data-bot="scout"]')).toHaveCount(1);
    await expect(removedPausedActions.locator('[data-shared-action="resume-member"][data-bot="dozy"]')).toHaveCount(0);
    await expect(removedPaused.locator('.bc-assigned[data-message-id="removed-paused"]')).toHaveAttribute('data-failure', 'paused');

    await page.setContent(`<div id="stopped-paused">${fixtures.stoppedThenPaused.thread}${fixtures.stoppedThenPaused.actions}</div>`);
    const stoppedPaused = page.locator('#stopped-paused');
    const stoppedPausedActions = stoppedPaused.locator('.bc-channel-actions');
    await expect(stoppedPausedActions).toContainText('This message stopped. Dozy is paused; resume Dozy, then choose Continue.');
    await expect(stoppedPausedActions).not.toContainText('wasn’t delivered');
    await expect(stoppedPausedActions.getByRole('button', { name: 'Continue', exact: true })).toBeDisabled();
    await expect(stoppedPausedActions.locator('[data-shared-action="resume-member"][data-bot="dozy"]')).toHaveCount(1);
    await expect(stoppedPaused.locator('.bc-message.from-user[data-message-id="stopped-post"] .bc-message-status')).toHaveText('Stopped');
    await expect(stoppedPaused.locator('.bc-message.from-user[data-message-id="stopped-post"]')).not.toHaveAttribute('data-failure', 'paused');
    await expect(stoppedPaused.locator('.bc-assigned[data-message-id="stopped-attempt"]')).toContainText('Stopped');
    await expect(stoppedPaused.locator('.bc-assigned[data-message-id="stopped-attempt"]')).not.toHaveAttribute('data-failure', 'paused');
  });

  test('resuming a paused member from outside the channel refreshes its open actions', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    const info = await openPausedDozyChannel(page, 'external-resume');
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    const actions = page.locator('#composer-area .bc-channel-actions');
    await page.getByRole('textbox', { name: 'Message channel' }).fill('External resume check');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    await expect(actions).toContainText('Dozy is paused');
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeDisabled();
    await expect(channel.locator('.bc-message.from-user .bc-message-status')).toHaveText('Paused');
    await page.evaluate(async dozyId => {
      const { invoke } = await import('/src/preview.ts');
      await invoke('bot_set_paused', { botId: dozyId, paused: false });
    }, info.dozyId);
    await expect(actions.getByRole('button', { name: 'Resume Dozy' })).toHaveCount(0);
    await expect(actions).toContainText('Dozy was paused when this message was sent');
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();
    await expect(channel.locator('.bc-assigned')).toHaveCount(1);
    await expect(channel.locator('.bc-assigned')).toContainText('Paused');
    await expect(channel.locator('.bc-message.from-user .bc-message-status')).toHaveText('Paused');
    await expect(channel.locator('.bc-working')).toHaveCount(0);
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
    await expect(actions).not.toContainText('paused');
    await expect(actions.locator('[data-shared-action="resume-member"]')).toHaveCount(0);
    await expect(channel.locator('.bc-assigned').first()).not.toHaveAttribute('data-failure', 'paused');
    await expect(channel.locator('.bc-message.from-user .bc-message-status')).toHaveText('Failed');
    const providerPaused = await page.evaluate(async () => {
      const { sharedChannelActionsHtml, sharedChannelThreadHtml } = await import('/src/bot-shared-channels.ts');
      const render = (paused: boolean) => {
        const bots = [{ id: 'dozy', name: 'Dozy', avatar: 'panda:8', color: '', paused }];
        const channel = {
          id: 'sample-launch', name: 'launch', memberIds: ['dozy'], leadBotId: 'dozy', archived: false, updatedAt: 1, activeBotIds: [],
          messages: [
            { id: 'provider-prompt', kind: 'user', authorBotId: null, text: 'provider failed', status: 'Failed', createdAt: 1 },
            { id: 'provider-attempt', kind: 'assigned', authorBotId: 'dozy', text: 'Assigned to Dozy', status: 'Failed', createdAt: 2, sourceMessageId: 'provider-prompt' },
          ],
        };
        return {
          actions: sharedChannelActionsHtml(channel as any, bots as any),
          thread: sharedChannelThreadHtml(channel as any, bots as any),
        };
      };
      return { paused: render(true), resumed: render(false) };
    });
    expect(providerPaused.paused.actions).toContain('This message failed. Dozy is paused; resume Dozy, then choose Continue.');
    expect(providerPaused.paused.actions).toContain('data-shared-action="resume-member" data-bot="dozy">Resume Dozy</button>');
    expect(providerPaused.paused.actions).toContain('data-shared-action="continue" data-message="provider-prompt" disabled title="Resume the paused member before continuing.">Continue</button>');
    expect(providerPaused.paused.thread).toContain('Failed');
    expect(providerPaused.paused.thread).not.toContain('Paused');
    expect(providerPaused.paused.thread).not.toContain('data-failure="paused"');
    expect(providerPaused.resumed.actions).toContain('This message failed.');
    expect(providerPaused.resumed.actions).not.toContain('paused');
    expect(providerPaused.resumed.actions).toContain('data-shared-action="continue" data-message="provider-prompt">Continue</button>');
    expect(providerPaused.resumed.actions).not.toContain('data-shared-action="resume-member"');
    expect(providerPaused.resumed.thread).toContain('Failed');
    expect(providerPaused.resumed.thread).not.toContain('Paused');
    expect(providerPaused.resumed.thread).not.toContain('data-failure="paused"');
    const scoutId = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const bots = await invoke<any[]>('bots_list');
      return bots.find(bot => bot.name === 'Scout')?.id as string;
    });
    await page.evaluate(async botId => {
      const { invoke } = await import('/src/preview.ts');
      await invoke('bot_set_paused', { botId, paused: true });
    }, scoutId);
    await expect(actions).toContainText('This message failed. Scout is paused; resume Scout, then choose Continue.');
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeDisabled();
    await expect(actions.getByRole('button', { name: 'Resume Scout' })).toBeVisible();
    await expect(channel.locator('.bc-assigned').first()).toContainText('Failed');
    await expect(channel.locator('.bc-assigned').first()).not.toContainText('Paused');
    await expect(channel.locator('.bc-assigned').first()).not.toHaveAttribute('data-failure', 'paused');
    await page.evaluate(async botId => {
      const { invoke } = await import('/src/preview.ts');
      await invoke('bot_set_paused', { botId, paused: false });
    }, scoutId);
    await expect(actions.getByRole('button', { name: 'Resume Scout' })).toHaveCount(0);
    await expect(actions).toContainText('This message failed.');
    await expect(actions).not.toContainText('paused');
    await expect(actions.getByRole('button', { name: 'Continue', exact: true })).toBeEnabled();
    await expect(channel.locator('.bc-assigned').first()).toContainText('Failed');
    await expect(channel.locator('.bc-assigned').first()).not.toContainText('Paused');
    await expect(channel.locator('.bc-assigned').first()).not.toHaveAttribute('data-failure', 'paused');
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

  test('preview continue and reassign reject archived and non-user targets before mutating, and continue selects the native recipient', async ({ page }) => {
    test.setTimeout(120_000);
    await showBots(page);
    const result = await page.evaluate(async () => {
      const { invoke } = await import('/src/preview.ts');
      const bots = await invoke<any[]>('bots_list');
      const byName = (name: string) => bots.find(bot => bot.name === name)!;
      const scout = byName('Scout'), writer = byName('Writer');
      const errorOf = async (command: string, args: Record<string, unknown>) => {
        try { await invoke(command, args); return null; }
        catch (error) { return error instanceof Error ? error.message : String(error); }
      };
      const snapshot = async (channelId: string) => {
        const detail = await invoke<any>('bot_shared_channel_detail', { channelId });
        return {
          activeBotIds: detail.activeBotIds as string[],
          messages: detail.messages.map((item: any) => ({
            id: item.id, kind: item.kind, authorBotId: item.authorBotId ?? null, text: item.text,
            status: item.status ?? null, failure: item.failure ?? null,
            sourceMessageId: item.sourceMessageId ?? null, createdAt: item.createdAt,
          })),
        };
      };

      const archived = await invoke<any>('bot_shared_channel_create', { name: 'preview-archived', memberIds: [scout.id] });
      await invoke('bot_shared_channel_post', { channelId: archived.id, text: 'Archived post' });
      await invoke('bot_shared_channel_stop', { channelId: archived.id });
      const archivedBefore = await snapshot(archived.id);
      const archivedUser = archivedBefore.messages.find((item: any) => item.kind === 'user')!;
      await invoke('bot_shared_channel_archive', { channelId: archived.id, archived: true });
      const archivedAfterArchive = await snapshot(archived.id);
      const archivedErrors = {
        continueUser: await errorOf('bot_shared_channel_continue', { channelId: archived.id, messageId: archivedUser.id }),
        continueMissing: await errorOf('bot_shared_channel_continue', { channelId: archived.id, messageId: 'missing-message' }),
        reassignUser: await errorOf('bot_shared_channel_reassign', { channelId: archived.id, messageId: archivedUser.id, botId: writer.id }),
      };
      const archivedAfter = await snapshot(archived.id);

      const guard = await invoke<any>('bot_shared_channel_create', { name: 'preview-guard', memberIds: [scout.id] });
      await invoke('bot_shared_channel_post', { channelId: guard.id, text: 'Guard post' });
      await invoke('bot_shared_channel_stop', { channelId: guard.id });
      const guardBefore = await snapshot(guard.id);
      const guardAttempt = guardBefore.messages.find((item: any) => item.kind === 'assigned')!;
      const nonUserErrors = {
        continueAttempt: await errorOf('bot_shared_channel_continue', { channelId: guard.id, messageId: guardAttempt.id }),
        reassignAttempt: await errorOf('bot_shared_channel_reassign', { channelId: guard.id, messageId: guardAttempt.id, botId: writer.id }),
      };
      const guardAfterNonUser = await snapshot(guard.id);

      await invoke('bot_shared_channel_post', { channelId: guard.id, text: 'Still active' });
      const activeBefore = await snapshot(guard.id);
      const activeUser = activeBefore.messages.find((item: any) => item.kind === 'user' && item.status === 'In progress')!;
      const activeError = await errorOf('bot_shared_channel_continue', { channelId: guard.id, messageId: activeUser.id });
      const activeAfter = await snapshot(guard.id);

      const target = await invoke<any>('bot_shared_channel_create', { name: 'preview-target', memberIds: [writer.id, scout.id] });
      await invoke('bot_shared_channel_post', { channelId: target.id, text: '@Scout take this', recipients: [scout.id] });
      await invoke('bot_shared_channel_stop', { channelId: target.id });
      const targetBefore = await snapshot(target.id);
      const targetUser = targetBefore.messages.find((item: any) => item.kind === 'user')!;
      await invoke('bot_set_paused', { botId: scout.id, paused: true });
      const pausedError = await errorOf('bot_shared_channel_continue', { channelId: target.id, messageId: targetUser.id });
      const targetAfterPaused = await snapshot(target.id);
      await invoke('bot_set_paused', { botId: scout.id, paused: false });
      await invoke('bot_shared_channel_continue', { channelId: target.id, messageId: targetUser.id });
      const targetAfterContinue = await snapshot(target.id);

      const removed = await invoke<any>('bot_shared_channel_create', { name: 'preview-removed', memberIds: [scout.id, writer.id] });
      await invoke('bot_shared_channel_post', { channelId: removed.id, text: '@Scout then removed', recipients: [scout.id] });
      await invoke('bot_shared_channel_stop', { channelId: removed.id });
      await invoke('bot_shared_channel_update', { channelId: removed.id, name: 'preview-removed', memberIds: [writer.id], leadBotId: writer.id });
      const removedBefore = await snapshot(removed.id);
      const removedUser = removedBefore.messages.find((item: any) => item.kind === 'user')!;
      await invoke('bot_shared_channel_continue', { channelId: removed.id, messageId: removedUser.id });
      const removedAfter = await snapshot(removed.id);

      return {
        archivedErrors, archivedBefore, archivedAfterArchive, archivedAfter,
        guardAttempt, guardBefore, guardAfterNonUser, nonUserErrors,
        activeBefore, activeAfter, activeError,
        targetBefore, targetAfterPaused, targetAfterContinue, pausedError,
        removedBefore, removedAfter, scoutId: scout.id, writerId: writer.id,
      };
    });

    expect(result.archivedErrors).toEqual({
      continueUser: 'This channel is deleted.',
      continueMissing: 'This channel is deleted.',
      reassignUser: 'This channel is deleted.',
    });
    expect(result.archivedAfterArchive).toEqual(result.archivedBefore);
    expect(result.archivedAfter).toEqual(result.archivedBefore);
    expect(result.guardAttempt.status).toBe('Stopped');
    expect(result.nonUserErrors).toEqual({
      continueAttempt: 'This channel message no longer exists.',
      reassignAttempt: 'This channel message no longer exists.',
    });
    expect(result.guardAfterNonUser).toEqual(result.guardBefore);
    expect(result.activeError).toBe('This message is no longer stopped.');
    expect(result.activeAfter).toEqual(result.activeBefore);
    expect(result.pausedError).toBe('Scout is paused.');
    expect(result.targetAfterPaused).toEqual(result.targetBefore);
    const targetPost = result.targetBefore.messages.find((item: any) => item.kind === 'user')!;
    const targetAttempts = result.targetAfterContinue.messages.filter((item: any) => item.kind === 'assigned');
    expect(targetAttempts).toHaveLength(2);
    expect(targetAttempts[0]).toMatchObject({ authorBotId: result.scoutId, status: 'Stopped' });
    expect(targetAttempts[1]).toMatchObject({ authorBotId: result.scoutId, status: 'In progress', sourceMessageId: targetPost.id });
    expect(result.targetAfterContinue.activeBotIds).toEqual([result.scoutId]);
    const removedAttempts = result.removedAfter.messages.filter((item: any) => item.kind === 'assigned');
    expect(removedAttempts).toHaveLength(2);
    expect(removedAttempts[0]).toMatchObject({ authorBotId: result.scoutId, status: 'Stopped' });
    expect(removedAttempts[1]).toMatchObject({ authorBotId: result.writerId, status: 'In progress' });
    expect(result.removedAfter.activeBotIds).toEqual([result.writerId]);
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
});
