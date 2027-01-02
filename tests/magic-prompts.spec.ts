import { expect, test, type Page } from '@playwright/test';

const CONFIG_PROMPT = 'Draft release notes from the merged changes.\n';

async function installProbe(page: Page): Promise<void> {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const source = await response.text();
    const marker = /switch\s*\(command\)\s*\{/;
    expect(source).toMatch(marker);
    await route.fulfill({
      response,
      body: source.replace(marker, `
      window.__magicCalls ??= [];
      window.__magicCalls.push({ command, args: structuredClone(args) });
      switch (command) {`),
    });
  });
}

const calls = (page: Page, command: string): Promise<any[]> => page.evaluate(
  name => ((window as any).__magicCalls ?? []).filter((entry: any) => entry.command === name),
  command,
);

async function openApp(page: Page): Promise<void> {
  await installProbe(page);
  await page.goto('/');
  await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-1');
  await expect(page.locator('#prompt')).toBeEnabled();
}

const picker = (page: Page) => page.getByRole('dialog', { name: 'Magic Prompts', exact: true });

async function openPicker(page: Page) {
  await page.locator('[data-action="magic-prompts"]').click();
  const dialog = picker(page);
  await expect(dialog).toBeVisible();
  await expect(dialog.locator('[role="option"]')).toHaveCount(4);
  return dialog;
}

test('mounted picker lists configured custom directory, filters, previews and inserts without sending', async ({ page }) => {
  await openApp(page);
  const dialog = await openPicker(page);
  const custom = dialog.locator('[data-prompt-id="custom:team-prompts/release-notes.md"]');
  await expect(custom).toContainText('Release notes');
  await expect(custom.locator('.magic-prompts-source')).toHaveText('Custom · team-prompts/release-notes.md');
  await custom.click();
  await expect(dialog.locator('.magic-prompts-preview-title')).toHaveText('Release notes');
  await expect(dialog.locator('.magic-prompts-content')).toHaveText(CONFIG_PROMPT.trimEnd());

  const search = dialog.getByRole('combobox', { name: 'Search magic prompts' });
  await search.fill('summarize');
  await expect(dialog.locator('[role="option"]')).toHaveCount(1);
  await expect(dialog.locator('.magic-prompts-content')).toContainText('Summarize the current task');
  await search.fill('release');
  await expect(dialog.locator('[role="option"]')).toHaveCount(1);
  await expect(custom).toBeVisible();
  await dialog.getByRole('button', { name: 'Insert', exact: true }).click();
  await expect(dialog).toBeHidden();

  await expect(page.locator('#prompt')).toHaveValue(CONFIG_PROMPT);
  const toast = page.locator('#toast');
  await expect(toast).toContainText('Prompt inserted');
  await expect(toast.getByRole('button', { name: 'Undo', exact: true })).toBeVisible();
  expect(await calls(page, 'send_message')).toHaveLength(0);
});

test('immediate Undo restores prior draft; editing after insert keeps the edit on Undo', async ({ page }) => {
  await openApp(page);
  const prompt = page.locator('#prompt');
  await prompt.fill('Keep this draft');
  let dialog = await openPicker(page);
  await dialog.locator('[data-prompt-id="custom:team-prompts/release-notes.md"]').click();
  await dialog.getByRole('button', { name: 'Insert', exact: true }).click();
  await expect(prompt).toHaveValue(`Keep this draft\n${CONFIG_PROMPT}`);
  await page.locator('#toast').getByRole('button', { name: 'Undo', exact: true }).click();
  await expect(prompt).toHaveValue('Keep this draft');

  dialog = await openPicker(page);
  await dialog.locator('[data-prompt-id="custom:team-prompts/release-notes.md"]').click();
  await dialog.getByRole('button', { name: 'Insert', exact: true }).click();
  const inserted = `Keep this draft\n${CONFIG_PROMPT}`;
  const edited = `${inserted}My later edit`;
  await prompt.fill(edited);
  await page.locator('#toast').getByRole('button', { name: 'Undo', exact: true }).click();
  await expect(prompt).toHaveValue(edited);
});

test('Undo no-ops after switching tasks even when the new draft equals the inserted text', async ({ page }) => {
  await openApp(page);
  const prompt = page.locator('#prompt');
  await expect(prompt).toHaveValue('');
  const dialog = await openPicker(page);
  await dialog.locator('[data-prompt-id="custom:team-prompts/release-notes.md"]').click();
  await dialog.getByRole('button', { name: 'Insert', exact: true }).click();
  await expect(prompt).toHaveValue(CONFIG_PROMPT);
  await expect(page.locator('#toast')).toContainText('Prompt inserted');

  await page.locator('.task-item[data-id="session-2"]').click();
  await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-2');
  await expect(prompt).toBeEnabled();
  await expect(prompt).toHaveValue('');
  await prompt.fill(CONFIG_PROMPT);
  await page.locator('#toast').getByRole('button', { name: 'Undo', exact: true }).click();
  await expect(prompt).toHaveValue(CONFIG_PROMPT);

  await page.locator('.task-item[data-id="session-1"]').click();
  await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-1');
  await expect(prompt).toHaveValue(CONFIG_PROMPT);
});

test('task switching refreshes the picker for the new task and project context', async ({ page }) => {
  await openApp(page);
  let dialog = await openPicker(page);
  await dialog.getByRole('combobox', { name: 'Search magic prompts' }).fill('release');
  await expect(dialog.locator('[role="option"]')).toHaveCount(1);
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).toBeHidden();

  const beforeTask = (await calls(page, 'list_files')).length;
  await page.locator('.task-item[data-id="session-2"]').click();
  await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-2');
  dialog = await openPicker(page);
  await expect(dialog.getByRole('combobox', { name: 'Search magic prompts' })).toHaveValue('');
  await expect(dialog.locator('[data-prompt-id="custom:team-prompts/release-notes.md"]')).toBeVisible();
  const taskLists = (await calls(page, 'list_files')).slice(beforeTask);
  expect(taskLists.length).toBeGreaterThan(0);
  expect(taskLists.every(entry => entry.args.sessionId === 'session-2' && entry.args.projectId === 'project-1')).toBe(true);
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).toBeHidden();

  const beforeProject = (await calls(page, 'list_files')).length;
  await page.locator('.task-item[data-id="session-4"]').click();
  await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-4');
  dialog = await openPicker(page);
  const projectLists = (await calls(page, 'list_files')).slice(beforeProject);
  expect(projectLists.length).toBeGreaterThan(0);
  expect(projectLists.every(entry => entry.args.sessionId === 'session-4' && entry.args.projectId === 'project-2')).toBe(true);
});
