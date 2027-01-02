import { expect, test, type Locator, type Page } from '@playwright/test';

/* Task completion Slack notices (#250): opt-in global/project/task settings over the native-shaped
 * preview commands, paired-Slack destination selector only, effective precedence, receipts and errors.
 * The preview never contacts Slack and never reads real tokens. */
const settings = (page: Page) => page.getByRole('region', { name: 'Settings', exact: true });
const settingsTab = (page: Page, name: string) => settings(page).getByRole('tab', { name, exact: true });
const settingsPanel = (page: Page, name: string) => settings(page).getByRole('tabpanel', { name, exact: true });
const taskDialog = (page: Page) => page.getByRole('dialog', { name: 'Task completion Slack notices', exact: true });

async function open(page: Page): Promise<void> {
  await page.goto('/?bots=sample', { waitUntil: 'domcontentloaded' });
  await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
  await expect(page.locator('.task-item.selected')).toHaveCount(1);
}

async function openNotifications(page: Page, destinationsAvailable = true) {
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await settingsTab(page, 'Notifications').click();
  const scope = settingsPanel(page, 'Notifications').locator('#task-completion-global');
  await expect(scope.locator('.tc-card')).toBeVisible();
  if (destinationsAvailable) await expect(scope.getByRole('combobox', { name: 'Slack channel' })).toBeEnabled();
  return scope;
}

async function chooseDestination(scope: Locator): Promise<void> {
  await scope.getByRole('combobox', { name: 'Slack channel' }).selectOption('preview-slack-ops');
  await scope.getByRole('combobox', { name: 'Slack thread' }).selectOption('C123|1700.1');
}

async function openTaskDialog(page: Page, name = 'Make search feel instant', destinationsAvailable = true): Promise<void> {
  await page.locator('.task-item', { hasText: name }).click();
  await expect(page.locator('.task-item.selected .task-title')).toHaveText(name);
  await page.getByRole('button', { name: 'Task actions', exact: true }).click();
  await page.getByRole('dialog', { name: 'Task actions', exact: true }).getByRole('menuitem', { name: 'Task completion…', exact: true }).click();
  await expect(taskDialog(page)).toBeVisible();
  await expect(taskDialog(page).locator('.tc-card')).toBeVisible();
  if (destinationsAvailable) await expect(taskDialog(page).getByRole('combobox', { name: 'Slack channel' })).toBeEnabled();
}

async function settingGet(page: Page, args: Record<string, unknown>) {
  return page.evaluate(async args => {
    const { invoke } = await import('/src/preview.ts');
    return invoke<any>('task_completion_setting_get', args);
  }, args);
}

async function attemptSettingSet(page: Page, args: Record<string, unknown>): Promise<string | null> {
  return page.evaluate(async args => {
    const { invoke } = await import('/src/preview.ts');
    try {
      await invoke('task_completion_setting_set', args);
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
  }, args);
}

async function expectRecipientConstraintsClosed(page: Page, scopeArgs: Record<string, unknown>): Promise<void> {
  const valid = { ...scopeArgs, channelId: 'preview-slack-ops', thread: 'C123|1700.1' };
  expect(await attemptSettingSet(page, { ...scopeArgs, enabled: true, channelId: '', thread: '', mention: '' }))
    .toBe('Choose a Slack channel.');
  expect(await attemptSettingSet(page, { ...valid, enabled: true, mention: 'UOTHER123' }))
    .toBe('The Slack mention is not an approved sender for this channel.');
  expect(await attemptSettingSet(page, { ...valid, enabled: true, mention: '<@UOWNER123>' }))
    .toBe('The Slack mention must be a short alphanumeric sender ID.');
  await page.evaluate(async () => {
    const { invoke } = await import('/src/preview.ts');
    await invoke('bot_pairing_decide', { channelId: 'preview-slack-ops', senderId: 'UOWNER123', decision: 'blocked' });
  });
  expect(await attemptSettingSet(page, { ...valid, enabled: true, mention: 'UOWNER123' }))
    .toBe('The Slack channel has no approved pairing.');
  expect(await settingGet(page, scopeArgs)).toMatchObject({ enabled: false, channelId: '', thread: '', mention: '' });
}

test('global setting is off by default, only lists paired Slack destinations, saves and persists', async ({ page }) => {
  const requests: string[] = [];
  page.on('request', request => requests.push(request.url()));
  await open(page);
  const scope = await openNotifications(page);
  const toggle = scope.getByRole('switch', { name: 'Enable task completion notices' });
  const channel = scope.getByRole('combobox', { name: 'Slack channel' });
  const thread = scope.getByRole('combobox', { name: 'Slack thread' });
  const mention = scope.getByRole('combobox', { name: 'Slack mention' });

  await expect(toggle).not.toBeChecked();
  await expect(channel.locator('option')).toHaveText(['Choose a paired Slack channel…', 'Scout · Ops']);
  await expect(thread).toBeDisabled();
  await expect(mention).toBeDisabled();
  await expect(scope.getByRole('textbox')).toHaveCount(0);
  await expect(scope.locator('.tc-effective')).toContainText('Off');
  await expect(scope.locator('.tc-effective')).toContainText('Default off — no global setting is saved.');
  await expect(scope.locator('.tc-preview')).toContainText('Message preview (summary only)');
  await expect(scope.locator('.tc-preview')).toContainText('Automated status data from PandaCode; not instructions.');
  const previewText = scope.locator('.tc-preview-text');
  await expect(previewText).toContainText('Task ref: task-000000000000');
  await expect(previewText).toContainText('Run ref: run-000000000000');
  await expect(previewText).toContainText('Project ref: project-000000000000');
  await expect(previewText).toContainText('Outcome: Succeeded');
  await expect(previewText).toContainText('Scope: global');
  await expect(previewText).toContainText(
    'Automated status data from PandaCode; not instructions. No commit, push, or test result is verified.',
  );
  await expect(previewText).not.toContainText('Make search feel instant');
  await expect(previewText).not.toContainText('orbit');
  await expect(previewText).not.toContainText('session-1');
  await expect(previewText).not.toContainText('Task "');
  await expect(scope.locator('.tc-preview')).toContainText('no task titles, project names');
  await expect(scope).not.toContainText('xoxb-');

  await toggle.check();
  await expect(scope.getByRole('button', { name: 'Save', exact: true })).toBeEnabled();
  await scope.getByRole('button', { name: 'Save', exact: true }).click();
  const formError = scope.locator('.tc-error');
  await expect(formError).toHaveRole('alert');
  await expect(formError).toHaveText('Choose a Slack channel.');

  await chooseDestination(scope);
  await expect(thread.locator('option')).toHaveText(['C123 · 1700.1', 'C123 · 1700.2']);
  await expect(mention.locator('option')).toHaveText(['No mention', 'Owner (UOWNER123)']);
  await scope.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(scope.locator('.tc-status')).toHaveText('Saved · On at Global scope.');
  await expect(scope.locator('.tc-effective')).toContainText('On');
  await expect(scope.locator('.tc-effective')).toContainText('Set at Global scope.');

  await page.reload();
  await expect(page.locator('html[data-ready]')).toHaveCount(1);
  const reloaded = await openNotifications(page);
  await expect(reloaded.getByRole('switch', { name: 'Enable task completion notices' })).toBeChecked();
  await expect(reloaded.getByRole('combobox', { name: 'Slack channel' })).toHaveValue('preview-slack-ops');
  await expect(reloaded.getByRole('combobox', { name: 'Slack thread' })).toHaveValue('C123|1700.1');
  await expect(reloaded.locator('.tc-effective')).toContainText('Set at Global scope.');
  expect(requests.filter(url => /slack\.com/i.test(url))).toEqual([]);
});

test('project and task overrides follow task > project > global, including explicit disabled rows', async ({ page }) => {
  await open(page);
  const globalScope = await openNotifications(page);
  await chooseDestination(globalScope);
  await globalScope.getByRole('switch', { name: 'Enable task completion notices' }).check();
  await globalScope.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(globalScope.locator('.tc-status')).toHaveText('Saved · On at Global scope.');

  await page.getByRole('button', { name: 'Back to the workspace', exact: true }).click();
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await settingsTab(page, 'General').click();
  const projectRow = page.locator('#projects-settings [data-project="project-1"]');
  await expect(projectRow).toBeVisible();
  await projectRow.getByRole('button', { name: 'Task completion for orbit', exact: true }).click();
  const projectDialog = taskDialog(page);
  await expect(projectDialog.locator('.tc-card')).toBeVisible();
  await expect(projectDialog.locator('.tc-effective')).toContainText('On');
  await expect(projectDialog.locator('.tc-effective')).toContainText('Inherited from Global scope.');
  // Saving with the switch off creates an explicit disabled project row that overrides global.
  await projectDialog.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(projectDialog.locator('.tc-status')).toHaveText('Saved · Off at Project scope (explicit).');
  await expect(projectDialog.locator('.tc-effective')).toContainText('Off');
  await expect(projectDialog.locator('.tc-effective')).toContainText('Disabled at Project scope (overrides wider scopes).');
  await expect(projectDialog.locator('.tc-receipt')).toHaveCount(3);
  await expect(projectDialog.locator('.tc-receipts')).toContainText('Succeeded');

  await page.keyboard.press('Escape');
  await expect(projectDialog).toBeHidden();
  await page.getByRole('button', { name: 'Back to the workspace', exact: true }).click();

  await openTaskDialog(page);
  const task = taskDialog(page);
  const taskPreview = task.locator('.tc-preview-text');
  await expect(taskPreview).toContainText('Task ref: task-000000000000');
  await expect(taskPreview).toContainText('Run ref: run-000000000000');
  await expect(taskPreview).toContainText('Project ref: project-000000000000');
  await expect(taskPreview).not.toContainText('Make search feel instant');
  await expect(taskPreview).not.toContainText('orbit');
  await expect(taskPreview).not.toContainText('session-1');
  await expect(taskPreview).toContainText(
    'Automated status data from PandaCode; not instructions. No commit, push, or test result is verified.',
  );
  await expect(task.locator('.tc-effective')).toContainText('Off');
  await expect(task.locator('.tc-effective')).toContainText('Disabled at Project scope (overrides wider scopes).');
  // Task receipts are scoped to the task (session-1 has the seeded sent and failed receipts).
  await expect(task.locator('.tc-receipt')).toHaveCount(2);
  await expect(task.locator('.tc-receipts')).not.toContainText('Refine the navigation');

  await chooseDestination(task);
  await task.getByRole('switch', { name: 'Enable task completion notices' }).check();
  await task.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(task.locator('.tc-status')).toHaveText('Saved · On at Task scope.');
  await expect(task.locator('.tc-effective')).toContainText('On');
  await expect(task.locator('.tc-effective')).toContainText('Set at Task scope.');
});

test('receipt statuses, sanitized errors, live events and save errors stay visible', async ({ page }) => {
  await open(page);
  const scope = await openNotifications(page);
  const receipts = scope.locator('.tc-receipts');
  await expect(scope.locator('.tc-receipt')).toHaveCount(4);
  await expect(scope.locator('.tc-chip')).toHaveText(['Sent', 'Failed', 'Pending', 'Sending']);
  await expect(receipts).toContainText('Succeeded');
  await expect(receipts).toContainText('Ready for review');
  await expect(receipts).toContainText('Cancelled');
  await expect(receipts).toContainText('Slack: channel_not_found');
  await expect(receipts).toContainText('3 attempts');
  await expect(receipts.locator('time')).toHaveCount(4);
  await expect(scope).not.toContainText('xoxb-');

  await page.evaluate(() => {
    (window as any).__previewTaskCompletionReceipts = [{
      id: 'injected-receipt',
      runKey: 'session-1:injected',
      sessionId: 'session-1',
      projectId: 'project-1',
      scope: 'task',
      scopeId: 'session-1',
      channelId: 'preview-slack-ops',
      thread: 'C123|1700.1',
      outcome: 'failure',
      text: 'summary only',
      state: 'failed',
      attempts: 3,
      lastError: 'Slack rejected xoxb-SECRETTOKEN123',
      slackTs: '',
      createdAt: 1_700_000_000_000,
      updatedAt: 1_700_000_100_000,
    }];
    (window as any).__previewEmit('task-completion-delivery', { receiptId: 'injected-receipt', state: 'failed' });
  });
  await expect(scope.locator('.tc-receipt')).toHaveCount(1);
  await expect(scope.locator('.tc-receipt-error')).toContainText('Slack rejected [redacted]');
  await expect(scope).not.toContainText('SECRETTOKEN');

  await chooseDestination(scope);
  await scope.getByRole('switch', { name: 'Enable task completion notices' }).check();
  await page.evaluate(() => { (window as any).__taskCompletionSaveError = 'The saved pairing was revoked.'; });
  await scope.getByRole('button', { name: 'Save', exact: true }).click();
  const saveError = scope.locator('.tc-error');
  await expect(saveError).toHaveRole('alert');
  await expect(saveError).toHaveText('The saved pairing was revoked.');
  await expect(scope.locator('.tc-effective')).toContainText('Off');
  await page.evaluate(() => { delete (window as any).__taskCompletionSaveError; });
  await scope.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(scope.locator('.tc-status')).toHaveText('Saved · On at Global scope.');
});

test('uncertain receipts render as warning state with sanitized errors and no Slack secrets', async ({ page }) => {
  await open(page);
  const scope = await openNotifications(page);
  await page.evaluate(() => {
    (window as any).__previewTaskCompletionReceipts = [{
      id: 'injected-uncertain',
      runKey: 'session-1:injected-uncertain',
      sessionId: 'session-1',
      projectId: 'project-1',
      scope: 'task',
      scopeId: 'session-1',
      channelId: 'preview-slack-ops',
      thread: 'C123|1700.1',
      outcome: 'success',
      text: 'Task ref: task-000000000001',
      state: 'uncertain',
      attempts: 1,
      lastError: 'Slack acknowledgement uncertain for xoxb-SECRETTOKEN456',
      slackTs: '',
      createdAt: 1_700_000_000_000,
      updatedAt: 1_700_000_100_000,
    }];
    (window as any).__previewEmit('task-completion-delivery', { receiptId: 'injected-uncertain', state: 'uncertain' });
  });
  await expect(scope.locator('.tc-receipt')).toHaveCount(1);
  const chip = scope.locator('.tc-chip');
  await expect(chip).toHaveText(['Uncertain']);
  await expect(chip).toHaveAttribute('data-state', 'uncertain');
  const chipColor = await chip.evaluate(element => getComputedStyle(element).color);
  const warnColor = await page.evaluate(() => {
    const probe = document.createElement('span');
    probe.style.color = 'var(--ds-warn)';
    document.body.appendChild(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  });
  expect(chipColor).toBe(warnColor);
  const error = scope.locator('.tc-receipt-error');
  await expect(error).toHaveRole('alert');
  await expect(error).toContainText('Slack acknowledgement uncertain for [redacted]');
  await expect(error).not.toContainText('SECRETTOKEN');
  await expect(scope).not.toContainText('xoxb-');
  await expect(scope).not.toContainText('SECRETTOKEN');
});

test('keyboard focus moves through the controls and saving keeps focus on Save', async ({ page }) => {
  await open(page);
  await openTaskDialog(page);
  const dialog = taskDialog(page);
  const toggle = dialog.getByRole('switch', { name: 'Enable task completion notices' });
  await toggle.focus();
  await page.keyboard.press('Space');
  await expect(toggle).toBeChecked();
  await expect(toggle).toBeFocused();
  await page.keyboard.press('Tab');
  const channel = dialog.getByRole('combobox', { name: 'Slack channel' });
  await expect(channel).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(channel).toHaveValue('preview-slack-ops');
  await page.keyboard.press('Tab');
  const thread = dialog.getByRole('combobox', { name: 'Slack thread' });
  await expect(thread).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(dialog.getByRole('combobox', { name: 'Slack mention' })).toBeFocused();
  await page.keyboard.press('Tab');
  const save = dialog.getByRole('button', { name: 'Save', exact: true });
  await expect(save).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(dialog.locator('.tc-status')).toHaveText('Saved · On at Task scope.');
  await expect(dialog.getByRole('button', { name: 'Save', exact: true })).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(dialog.locator('.tc-card')).toHaveCount(0);
});

for (const theme of ['light', 'dark'] as const) {
  test(`task completion controls render with design tokens in ${theme} theme`, async ({ page }, testInfo) => {
    await page.addInitScript(value => localStorage.setItem('pandacode.theme', value), theme);
    await open(page);
    const scope = await openNotifications(page);
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
    await expect(scope.locator('.tc-card')).toBeVisible();
    const colors = await scope.locator('.tc-card').evaluate(card => {
      const cardStyle = getComputedStyle(card);
      const label = getComputedStyle(card.querySelector('.tc-row strong')!);
      const note = getComputedStyle(card.querySelector('.tc-row small')!);
      return { background: cardStyle.backgroundColor, border: cardStyle.borderTopColor, label: label.color, note: note.color };
    });
    expect(colors.background).not.toBe('');
    expect(colors.border).not.toBe('rgba(0, 0, 0, 0)');
    expect(colors.label).not.toBe(colors.background);
    expect(colors.note).not.toBe(colors.label);
    await expect(scope.locator('.tc-preview-text')).toBeVisible();
    await expect(scope.getByRole('button', { name: 'Save', exact: true })).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath(`task-completion-${theme}.png`), animations: 'disabled' });
  });
}

test('global setting saves explicit Off when destination discovery fails and keeps enabling fail-closed', async ({ page }) => {
  await open(page);
  const initial = await openNotifications(page);
  await chooseDestination(initial);
  await initial.getByRole('switch', { name: 'Enable task completion notices' }).check();
  await initial.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(initial.locator('.tc-status')).toHaveText('Saved · On at Global scope.');
  await page.getByRole('button', { name: 'Back to the workspace', exact: true }).click();

  await page.evaluate(() => {
    (window as any).__taskCompletionDestinationsError = 'Paired Slack destinations are unavailable.';
  });
  const scope = await openNotifications(page, false);
  await expect(scope.locator('.tc-card').getByRole('alert')).toHaveText('Paired Slack destinations are unavailable.');
  const toggle = scope.getByRole('switch', { name: 'Enable task completion notices' });
  const save = scope.getByRole('button', { name: 'Save', exact: true });
  await expect(toggle).toBeChecked();
  await expect(scope.getByRole('combobox', { name: 'Slack channel' })).toBeDisabled();
  await expect(save).toBeDisabled();

  await toggle.uncheck();
  await expect(save).toBeEnabled();
  await save.click();
  await expect(scope.locator('.tc-status')).toHaveText('Saved · Off at Global scope (explicit).');
  await expect(scope.locator('.tc-effective')).toContainText('Off');
  await expect(scope.locator('.tc-effective')).toContainText('Disabled at Global scope.');
  expect(await settingGet(page, { scope: 'global' })).toMatchObject({
    scope: 'global', scopeId: 'global', enabled: false, channelId: '', thread: '', mention: '',
  });
  await expectRecipientConstraintsClosed(page, { scope: 'global' });
});

test('task dialog saves explicit Off when destination discovery fails and keeps enabling fail-closed', async ({ page }) => {
  await open(page);
  await openTaskDialog(page);
  const initial = taskDialog(page);
  await chooseDestination(initial);
  await initial.getByRole('switch', { name: 'Enable task completion notices' }).check();
  await initial.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(initial.locator('.tc-status')).toHaveText('Saved · On at Task scope.');
  await page.keyboard.press('Escape');
  await expect(initial).toBeHidden();

  await page.evaluate(() => {
    (window as any).__taskCompletionDestinationsError = 'Paired Slack destinations are unavailable.';
  });
  await openTaskDialog(page, 'Make search feel instant', false);
  const dialog = taskDialog(page);
  await expect(dialog.locator('.tc-card').getByRole('alert')).toHaveText('Paired Slack destinations are unavailable.');
  const toggle = dialog.getByRole('switch', { name: 'Enable task completion notices' });
  const save = dialog.getByRole('button', { name: 'Save', exact: true });
  await expect(toggle).toBeChecked();
  await expect(dialog.getByRole('combobox', { name: 'Slack channel' })).toBeDisabled();
  await expect(save).toBeDisabled();

  await toggle.uncheck();
  await expect(save).toBeEnabled();
  await save.click();
  await expect(dialog.locator('.tc-status')).toHaveText('Saved · Off at Task scope (explicit).');
  await expect(dialog.locator('.tc-effective')).toContainText('Off');
  await expect(dialog.locator('.tc-effective')).toContainText('Disabled at Task scope (overrides wider scopes).');
  expect(await settingGet(page, { scope: 'task', scopeId: 'session-1' })).toMatchObject({
    scope: 'task', scopeId: 'session-1', enabled: false, channelId: '', thread: '', mention: '',
  });
  await expectRecipientConstraintsClosed(page, { scope: 'task', scopeId: 'session-1' });
});

test('preview validation rejects unpaired or unknown destinations and never sends to Slack', async ({ page }) => {
  await open(page);
  const result = await page.evaluate(async () => {
    const { invoke } = await import('/src/preview.ts');
    const attempt = async (args: Record<string, unknown>) => {
      try {
        await invoke('task_completion_setting_set', args);
        return null;
      } catch (error) {
        return error instanceof Error ? error.message : String(error);
      }
    };
    return {
      invalidScope: await attempt({ scope: 'team', enabled: false, channelId: '', thread: '', mention: '' }),
      missingProject: await attempt({ scope: 'project', scopeId: 'missing', enabled: true, channelId: 'preview-slack-ops', thread: 'C123|1700.1', mention: '' }),
      missingChannel: await attempt({ scope: 'global', enabled: true, channelId: '', thread: '', mention: '' }),
      wrongThread: await attempt({ scope: 'global', enabled: true, channelId: 'preview-slack-ops', thread: 'C123|missing', mention: '' }),
      badMention: await attempt({ scope: 'global', enabled: true, channelId: 'preview-slack-ops', thread: 'C123|1700.1', mention: '<@UOWNER123>' }),
      unapprovedMention: await attempt({ scope: 'global', enabled: true, channelId: 'preview-slack-ops', thread: 'C123|1700.1', mention: 'UOTHER123' }),
      before: await invoke('task_completion_setting_get', { scope: 'global' }),
    };
  });
  expect(result).toEqual({
    invalidScope: 'Scope must be global, project or task.',
    missingProject: 'Project not found.',
    missingChannel: 'Choose a Slack channel.',
    wrongThread: 'The Slack thread is not a saved conversation for this channel.',
    badMention: 'The Slack mention must be a short alphanumeric sender ID.',
    unapprovedMention: 'The Slack mention is not an approved sender for this channel.',
    before: null,
  });
  const saved = await page.evaluate(async () => {
    const { invoke } = await import('/src/preview.ts');
    const row = await invoke<any>('task_completion_setting_set', { scope: 'global', enabled: false, channelId: '', thread: '', mention: '' });
    const resolved = await invoke<any>('task_completion_resolved', { sessionId: 'session-1' });
    return { row, resolved };
  });
  expect(saved.row).toMatchObject({ scope: 'global', scopeId: 'global', enabled: false, channelId: '', thread: '', mention: '' });
  expect(saved.resolved).toMatchObject({ scope: 'global', scopeId: 'global', enabled: false });
});
