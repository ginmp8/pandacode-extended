import { expect, test, type Page } from '@playwright/test';

const prompt = (page: Page) => page.getByRole('textbox', { name: 'Message your coding agent' });
const specialistButton = (page: Page) => page.locator('#composer-specialist');
const strip = (page: Page) => page.locator('[data-task-specialists]');
const rows = (page: Page) => page.locator('.task-specialist-row');
const dialog = (page: Page, name: string | RegExp) => page.getByRole('dialog', { name });

test.setTimeout(60_000);

async function open(page: Page, url = '/'): Promise<void> {
  await page.goto(url);
  await expect(prompt(page)).toBeEnabled({ timeout: 30_000 });
  await expect(specialistButton(page)).toBeVisible({ timeout: 30_000 });
}

test('control opens the specialist dialog and shows the completed sample result', async ({ page }) => {
  await open(page, '/?taskSpecialists=sample');
  await expect(strip(page)).toContainText('completed');
  await expect(strip(page)).toContainText('Code Reviewer');
  await expect(strip(page)).toContainText('claude/sonnet');
  await expect(strip(page)).toContainText('Configured skills (not invoked in this slice): code-review');
  await expect(strip(page)).toContainText('Commit 4f3c2a1b9e8d');
  await expect(strip(page)).toContainText('7c1e5a20-3b4d-4f6a-8c9d-0e1f2a3b4c5d');
  await expect(strip(page)).toContainText('Read-only review completed');

  await specialistButton(page).click();
  const choice = page.getByRole('dialog', { name: 'Choose a specialist', exact: true });
  await expect(choice).toBeVisible();
  await choice.getByRole('menuitemradio', { name: 'Code Reviewer', exact: true }).click();
  const form = dialog(page, 'Invoke Code Reviewer');
  await expect(form).toBeVisible();
  await expect(form.getByRole('textbox', { name: 'Assignment' })).toBeVisible();
  await expect(form.getByRole('textbox', { name: 'Acceptance criteria' })).toBeVisible();
  await expect(form.getByRole('textbox', { name: 'Saved change snapshot' })).toHaveValue('7c1e5a20-3b4d-4f6a-8c9d-0e1f2a3b4c5d');
});

test('invokes one specialist with a bounded assignment and cancels the active invocation', async ({ page }) => {
  await open(page, '/?taskSpecialists=sample');
  await specialistButton(page).click();
  const choice = page.getByRole('dialog', { name: 'Choose a specialist', exact: true });
  await choice.getByRole('menuitemradio', { name: 'Code Reviewer', exact: true }).click();
  const form = dialog(page, 'Invoke Code Reviewer');
  const actualForm = form.locator('#task-specialist-form');
  const assignment = form.getByRole('textbox', { name: 'Assignment' });
  const acceptance = form.getByRole('textbox', { name: 'Acceptance criteria' });
  await assignment.fill('Review the saved search snapshot for correctness and missing tests.');
  await acceptance.fill('List concrete findings with file paths and severity.');
  const sourceSessionId = await page.locator('#prompt').getAttribute('data-session-id');
  const openKey = await actualForm.getAttribute('data-session-id');
  expect(openKey).toBeTruthy();
  expect(openKey).toBe(sourceSessionId);
  await form.getByRole('button', { name: 'Invoke specialist', exact: true }).click();
  await expect(form).toBeHidden();

  const running = rows(page).filter({ has: page.locator('.task-specialist-status', { hasText: 'running' }) });
  await expect(running).toHaveCount(1);
  await expect(running).toContainText('Code Reviewer');
  await expect(running).toContainText('claude/sonnet');
  await expect(running).toContainText('Configured skills (not invoked in this slice): code-review');
  await expect(running).not.toContainText('Review the saved search snapshot for correctness and missing tests.');
  await expect(running).toHaveAttribute('data-session-id', openKey!);
  const cancel = running.getByRole('button', { name: 'Cancel', exact: true });
  const invocationId = await running.getAttribute('data-invocation-id');
  expect(invocationId).toBeTruthy();
  await expect(cancel).toHaveAttribute('data-session-id', openKey!);
  await expect(cancel).toHaveAttribute('data-invocation-id', invocationId!);

  await cancel.click();
  await expect(rows(page).filter({ has: page.locator('.task-specialist-status', { hasText: 'cancelled' }) })).toHaveCount(1);
  await expect(running).toHaveCount(0);
});

test('feature-off notice points to Settings > Feature controls', async ({ page }) => {
  await open(page);
  await specialistButton(page).click();
  const notice = dialog(page, 'Specialists');
  await expect(notice).toBeVisible();
  await expect(notice).toContainText(/off/i);
  await expect(notice).toContainText('Settings → Feature controls');
  await expect(notice.getByRole('button', { name: 'Open Feature controls', exact: true })).toBeVisible();
});

test('browser mode shows an explicit desktop-only notice without calling blocked commands', async ({ page }) => {
  const host = await page.context().newPage();
  await host.goto('/');
  await expect(host.locator('#prompt')).toBeEnabled();
  const commands: string[] = [];
  await page.route(url => url.pathname === '/', async route => {
    const response = await route.fetch();
    const html = (await response.text()).replace('<head>', '<head><meta name="pandacode-web" content="1"/>');
    await route.fulfill({ response, body: html });
  });
  await page.route('**/api/auth', route => route.fulfill({ status: 200, body: '' }));
  await page.route('**/api/invoke', async route => {
    const { command, args } = route.request().postDataJSON() as { command: string; args: Record<string, unknown> };
    commands.push(command);
    if (command.startsWith('task_specialist_')) {
      await route.fulfill({ status: 403, contentType: 'application/json', body: JSON.stringify({ error: 'This command is only available in the desktop app.' }) });
      return;
    }
    const reply = await host.evaluate(async ([name, values]) => {
      const preview = await import('/src/preview.ts');
      try { return { ok: true, value: await preview.invoke(name, values) }; }
      catch (error) { return { ok: false, value: String((error as Error)?.message ?? error) }; }
    }, [command, args] as const).catch(error => ({ ok: false, value: String(error) }));
    if (!reply.ok) { await route.fulfill({ status: 400, contentType: 'application/json', body: JSON.stringify({ error: reply.value }) }); return; }
    await route.fulfill({ status: 200, contentType: 'application/json', body: reply.value === undefined ? '' : JSON.stringify(reply.value) });
  });
  await page.routeWebSocket(/\/api\/events$/, ws => {
    ws.onMessage(message => {
      const frame = JSON.parse(String(message)) as { type: string; token?: string };
      if (frame.type === 'auth') ws.send(JSON.stringify({ type: frame.token === 'test-token' ? 'ready' : 'error' }));
    });
  });
  await page.goto('/#token=test-token');
  await expect(prompt(page)).toBeEnabled({ timeout: 30_000 });
  await expect(specialistButton(page)).toBeVisible({ timeout: 30_000 });
  await expect(strip(page)).toContainText('only available in the desktop app');
  await specialistButton(page).click();
  const notice = dialog(page, 'Specialists');
  await expect(notice).toBeVisible();
  await expect(notice).toContainText('only available in the desktop app');
  expect(commands.filter(command => command.startsWith('task_specialist_'))).toEqual([]);
  await host.close();
});

test('taskSpecialists feature control is visible, off by default, and toggles on', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  const settings = page.getByRole('region', { name: 'Settings', exact: true });
  await settings.getByRole('tab', { name: 'Feature controls', exact: true }).click();
  const panel = settings.getByRole('tabpanel', { name: 'Feature controls', exact: true });
  const control = panel.getByRole('checkbox', { name: 'Invoke persistent bots from ordinary tasks', exact: true });
  await expect(control).toBeVisible();
  await expect(control).not.toBeChecked();
  await expect(panel).toContainText('read-only review');
  await expect(panel).toContainText('browser tabs cannot invoke');
  await control.check();
  await expect(control).toBeChecked();
  const flags = await page.evaluate(async () => {
    const preview = await import('/src/preview.ts');
    return preview.invoke<Record<string, boolean>>('feature_controls_get', {});
  });
  expect(flags.taskSpecialists).toBe(true);
});

test('dialog marks best-effort screening and omits recipient saved memories', async ({ page }) => {
  await open(page, '/?taskSpecialists=sample');
  await specialistButton(page).click();
  const choice = page.getByRole('dialog', { name: 'Choose a specialist', exact: true });
  await choice.getByRole('menuitemradio', { name: 'Code Reviewer', exact: true }).click();
  const form = dialog(page, 'Invoke Code Reviewer');
  await expect(form).toContainText('The recipient uses its own role and instructions');
  await expect(form).toContainText('saved memories and this task\'s transcript are not included');
  await expect(form.locator('.task-specialist-target')).toContainText('Configured skills (not invoked in this slice): code-review');
  await expect(form).not.toContainText(/Skills loaded|Skills executed|Invoked skills/);
  await expect(form).toContainText('screened best-effort');
  await expect(form).toContainText('not a guarantee that no secret remains');
});

test('the status strip never shows the raw task prompt or transcript', async ({ page }) => {
  const secret = 'RAW_TASK_PROMPT_SHOULD_NOT_APPEAR';
  await open(page, '/?taskSpecialists=sample');
  await specialistButton(page).click();
  const choice = page.getByRole('dialog', { name: 'Choose a specialist', exact: true });
  await choice.getByRole('menuitemradio', { name: 'Code Reviewer', exact: true }).click();
  const form = dialog(page, 'Invoke Code Reviewer');
  await form.getByRole('textbox', { name: 'Assignment' }).fill(secret);
  await form.getByRole('button', { name: 'Invoke specialist', exact: true }).click();
  await expect(form).toBeHidden();
  await expect(strip(page)).not.toContainText(secret);
  const offered = await page.evaluate(async () => {
    const preview = await import('/src/preview.ts');
    const sessionId = document.querySelector<HTMLTextAreaElement>('#prompt')?.dataset.sessionId ?? '';
    const options = await preview.invoke<Record<string, unknown>>('task_specialist_options', { sessionId });
    return { text: JSON.stringify(options), keys: Object.keys(options), source: Object.keys((options.source as Record<string, unknown>) ?? {}) };
  });
  expect(offered.text).not.toContain('transcript');
  expect(offered.text).not.toContain('messages');
  expect(offered.source).not.toContain('transcript');
});
