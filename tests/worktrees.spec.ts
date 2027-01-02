import { expect, test, type Page } from '@playwright/test';

// The browser preview mirrors the native worktree rules; these tests exercise the
// single branch control, in-place conversion, cleanup offers, and recovery.
const previewBody = (source: string) => source + '\nwindow.__pandacodePreviewUrl = import.meta.url;\n';
const prompt = (page: Page) => page.getByRole('textbox', { name: 'Message your coding agent' });
const chip = (page: Page) => page.locator('#branch-chip');
const menu = (page: Page) => page.getByRole('dialog', { name: 'Branch and worktree', exact: true });
const calls = (page: Page, command: string): Promise<any[]> => page.evaluate(command => ((window as any).__worktreeCalls ?? []).filter((entry: any) => entry.command === command), command);

async function probe(page: Page, hook = ''): Promise<void> {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const source = await response.text();
    const marker = /switch\s*\(command\)\s*\{/;
    expect(source).toMatch(marker);
    await route.fulfill({ response, body: previewBody(source.replace(marker, `
      (window.__worktreeCalls ??= []).push({ command, args: structuredClone(args) });
      ${hook}
      switch (command) {
    `)) });
  });
  await page.goto('/');
  await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-1');
  await expect(prompt(page)).toBeEnabled();
}

test('one branch control: the prompt bar chip names the checkout and there is no statusbar', async ({ page }) => {
  await probe(page);
  await expect(page.locator('.composer-context')).toHaveCount(1);
  await expect(chip(page)).toContainText('feat/instant-search');
  await expect(page.locator('.statusbar')).toHaveCount(0);
  await chip(page).click();
  await expect(menu(page).getByRole('menuitem', { name: /New task in a worktree/ })).toBeVisible();
  await expect(menu(page).getByRole('menuitem', { name: /Work in a new worktree/ })).toHaveCount(0);
  await expect(menu(page)).toContainText('/Users/you/Projects/orbit');
  await page.keyboard.press('Escape');
  await expect(chip(page)).toBeFocused();
});

test('an unstarted task converts in place and keeps its draft, title, and selection', async ({ page }) => {
  await probe(page);
  await page.locator('.new-task-button').click();
  await expect(page.getByRole('heading', { name: /^What should we build in/ })).toBeVisible();
  await expect(page.locator('#prompt')).not.toHaveAttribute('data-session-id', 'session-1');
  const taskId = await page.locator('#prompt').getAttribute('data-session-id');
  await prompt(page).fill('Fix the login redirect loop when the session expires');
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  const dialog = page.locator('#dialog');
  const branch = dialog.getByRole('textbox', { name: 'Branch name', exact: true });
  await expect(branch).toHaveValue('fix-the-login-redirect-loop-when-the');
  await expect(dialog.locator('#branch-preview')).toContainText('pandacode/fix-the-login-redirect-loop-when-the');
  await expect(dialog.locator('#branch-base option')).toHaveCount(4);
  await branch.fill('login-loop');
  await dialog.locator('#branch-base').selectOption('branch:main');
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', taskId!);
  await expect(prompt(page)).toHaveValue('Fix the login redirect loop when the session expires');
  await expect(page.locator('.composer-local')).toHaveText('Worktree');
  await expect(chip(page)).toContainText('pandacode/login-loop');
  expect((await calls(page, 'attach_worktree')).at(-1).args).toMatchObject({ sessionId: taskId, branch: 'login-loop', base: 'main', existing: false });
  expect(await calls(page, 'create_worktree')).toHaveLength(0);
  await chip(page).click();
  await expect(menu(page).getByRole('menuitem', { name: /Remove worktree/ })).toBeVisible();
  await expect(menu(page).getByRole('menuitem', { name: /Push & open pull request/ })).toBeVisible();
  await page.keyboard.press('Escape');
});

test('an existing branch is offered for reuse instead of failing', async ({ page }) => {
  await probe(page);
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  const dialog = page.locator('#dialog');
  await dialog.getByRole('textbox', { name: 'Branch name', exact: true }).fill('reuse-me');
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog).toBeHidden();
  // A second task asking for the same branch name learns it exists and can reuse it.
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  await dialog.getByRole('textbox', { name: 'Branch name', exact: true }).fill('reuse-me');
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog.locator('.worktree-error')).toContainText('already exists');
  const existing = dialog.getByRole('checkbox', { name: /Use the existing branch/ });
  await expect(existing).toBeVisible();
  await expect(existing).toBeFocused();
  await existing.check();
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  // The preview treats a checked-out branch like Git does: the destination is taken.
  await expect(dialog.locator('.worktree-error')).toContainText('already exists');
});

test('settling a clean worktree task offers removal and reports a kept unmerged branch', async ({ page }) => {
  await probe(page);
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  await page.locator('#dialog').getByRole('textbox', { name: 'Branch name', exact: true }).fill('cleanup-me');
  await page.locator('#dialog').getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(page.locator('#dialog')).toBeHidden();
  await page.locator('#task-menu-trigger').click();
  await page.getByRole('dialog', { name: 'Task actions', exact: true }).getByRole('menuitem', { name: 'Settle task', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Settle task', exact: true });
  await expect(dialog).toContainText('worktree is clean');
  await expect(dialog).toContainText('not pushed or merged');
  const remove = dialog.getByRole('checkbox', { name: /Remove the worktree folder/ });
  await expect(remove).not.toBeChecked();
  await remove.check();
  await dialog.getByRole('button', { name: 'Settle task', exact: true }).click();
  await expect(page.locator('#toast')).toContainText('pandacode/cleanup-me was kept');
  expect((await calls(page, 'remove_worktree')).at(-1).args).toMatchObject({ deleteBranch: true, attended: true });
  expect((await calls(page, 'set_task_stage')).at(-1).args).toMatchObject({ stage: 'completed' });
  await expect(page.locator('.composer-area')).toContainText('This task is settled.');
});

test('a dirty worktree is never removed and cancel keeps the task active', async ({ page }) => {
  await probe(page, `
    if (command === 'worktree_status') return { exists: true, branch: 'pandacode/dirty', changes: 2, clean: false, hasUpstream: false, ahead: 1, merged: false };
  `);
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  await page.locator('#dialog').getByRole('textbox', { name: 'Branch name', exact: true }).fill('dirty');
  await page.locator('#dialog').getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(page.locator('#dialog')).toBeHidden();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Remove worktree/ }).click();
  const dialog = page.getByRole('dialog', { name: 'Remove worktree', exact: true });
  await expect(dialog).toContainText('2 uncommitted changes');
  await expect(dialog.getByRole('button', { name: 'Remove and settle', exact: true })).toBeDisabled();
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(dialog).toBeHidden();
  expect(await calls(page, 'remove_worktree')).toHaveLength(0);
  expect(await calls(page, 'update_session')).toHaveLength(0);
  await expect(page.locator('.composer-local')).toHaveText('Worktree');
});

test('a missing worktree folder is named in the chip and can be recreated', async ({ page }) => {
  await probe(page);
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  await page.locator('#dialog').getByRole('textbox', { name: 'Branch name', exact: true }).fill('vanish');
  await page.locator('#dialog').getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(page.locator('#dialog')).toBeHidden();
  await expect(chip(page)).toContainText('pandacode/vanish');
  // Delete the folder behind the app's back, then revisit the task.
  await page.evaluate(async () => {
    const { invoke } = await import((window as any).__pandacodePreviewUrl);
    const id = document.querySelector<HTMLElement>('#prompt')!.dataset.sessionId;
    await invoke('remove_worktree', { sessionId: id, deleteBranch: false });
  });
  await page.locator('.task-item[data-id="session-1"]').click();
  // A draft with a worktree is kept, not discarded; New task reopens it.
  await page.locator('.new-task-button').click();
  await expect(chip(page)).toContainText('Worktree missing');
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: 'Recreate worktree', exact: true }).click();
  await expect(page.locator('#toast')).toContainText('Worktree restored on pandacode/vanish');
  await expect(chip(page)).toContainText('pandacode/vanish');
  await page.locator('.inspector-tabs [data-action="tab-changes"]').click();
  await expect(page.locator('#inspector-content')).toContainText('pandacode/vanish');
});

test('the checkout items share one row with the model, the branch and PR at its far right', async ({ page }) => {
  await page.goto('/');
  await page.locator('#navigation .task-item', { hasText: 'Add keyboard shortcuts' }).click();
  const tray = page.locator('#composer-area .composer-tray');
  const branch = tray.locator('#branch-chip'), pull = tray.locator('.link-chip');
  await expect(branch).toBeVisible();
  await expect(pull).toBeVisible();
  await expect(tray.locator('.composer-local')).toBeVisible();
  // No directory name, no context meter, and nothing below the tray.
  await expect(page.locator('#composer .composer-project')).toHaveCount(0);
  await expect(page.locator('#composer').getByRole('meter')).toHaveCount(0);
  expect(await page.locator('#composer').evaluate(form => form.lastElementChild!.classList.contains('composer-tray'))).toBe(true);
  const fits = () => tray.evaluate(el => {
    const edge = el.getBoundingClientRect().right, items = [...el.querySelectorAll<HTMLElement>('button,.composer-local,.branch-chip,.link-chip')].filter(item => item.offsetWidth);
    return { overflow: el.scrollWidth - el.clientWidth, past: items.filter(item => item.getBoundingClientRect().right > edge + 1).length, tops: new Set(items.map(item => Math.round(item.getBoundingClientRect().top + item.offsetHeight / 2))).size };
  });
  const last = (await pull.boundingBox())!, box = (await tray.boundingBox())!;
  expect(box.x + box.width - (last.x + last.width)).toBeLessThan(8);
  expect((await branch.boundingBox())!.x).toBeLessThan(last.x);
  expect(await fits()).toEqual({ overflow: 0, past: 0, tops: 1 });
  await page.locator('#composer-area').evaluate(el => { el.style.maxWidth = '420px'; });
  await expect(tray.locator('.composer-local')).toBeHidden();
  await expect(pull).toBeVisible();
  expect(await fits()).toEqual({ overflow: 0, past: 0, tops: 1 });
});

test('the prompt box is one card with no fold button', async ({ page }) => {
  await page.goto('/');
  const box = page.locator('#composer-area .composer');
  await expect(box.locator('.composer-local')).toBeVisible();
  await expect(page.locator('#composer-area').getByRole('button', { name: /checkout details/ })).toHaveCount(0);
});

test('the branch menu switches the checkout to main or another local branch', async ({ page }) => {
  await probe(page);
  await expect(chip(page)).toContainText('feat/instant-search');
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Switch to main/ }).click();
  await expect(page.locator('#toast')).toContainText('Switched to main');
  await expect(chip(page)).toContainText('main');
  await chip(page).click();
  await expect(menu(page).getByRole('menuitem', { name: /Switch to main/ })).toHaveCount(0);
  await menu(page).getByRole('menuitem', { name: /Other branch/ }).click();
  const picker = page.locator('.choice-menu[aria-label="Switch branch"]');
  await expect(picker.getByRole('menuitemradio', { name: /^main/ })).toHaveCount(0);
  await picker.getByRole('menuitemradio', { name: /release\/1\.4/ }).click();
  await expect(page.locator('#toast')).toContainText('Switched to release/1.4');
  await expect(chip(page)).toContainText('release/1.4');
  expect((await calls(page, 'git_switch_branch')).map(call => call.args.branch)).toEqual(['main', 'release/1.4']);
});

for (const theme of ['dark', 'light'] as const) {
  // One box: the composer and its input's inner card carry the reference's hairline; the context line has none.
  test(`the prompt box and its input carry a hairline in ${theme} mode, solid under increased contrast`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.addInitScript(value => localStorage.setItem('pandacode.theme', value), theme);
    await probe(page);
    await page.locator('#prompt').focus();
    const border = (selector: string) => page.locator(selector).evaluate(el => getComputedStyle(el).borderTopColor);
    // A hairline: visible but faint (alpha well under the solid border).
    const alpha = (value: string) => Number(/\/\s*([\d.]+)\)$/.exec(value)?.[1] ?? (value.startsWith('rgba(0, 0, 0, 0)') ? 0 : 1));
    for (const selector of ['#composer-area .composer', '#composer-area .composer-input']) {
      await expect.poll(async () => alpha(await border(selector))).toBeGreaterThan(0);
      await expect.poll(async () => alpha(await border(selector))).toBeLessThan(0.2);
    }
    await page.emulateMedia({ colorScheme: theme, contrast: 'more' });
    await expect.poll(async () => alpha(await border('#composer-area .composer'))).toBe(1);
  });
}

test('merges a worktree into main locally, then offers to remove it', async ({ page }) => {
  await probe(page);
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  await page.locator('#dialog').getByRole('textbox', { name: 'Branch name', exact: true }).fill('ship-it');
  await page.locator('#dialog').getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(page.locator('#dialog')).toBeHidden();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /^Merge into main/ }).click();
  await expect(page.locator('#toast')).toContainText('Merged 1 commit from pandacode/ship-it into main');
  // The branch is merged now, so the cleanup offer removes the folder and the branch.
  const dialog = page.getByRole('dialog', { name: 'Remove worktree', exact: true });
  await expect(dialog).toContainText('its branch is merged');
  await expect(dialog.getByRole('checkbox')).toBeChecked();
  await dialog.getByRole('button', { name: 'Remove and settle', exact: true }).click();
  await expect(page.locator('#toast')).toContainText('deleted pandacode/ship-it');
  expect((await calls(page, 'remove_worktree')).at(-1).args).toMatchObject({ deleteBranch: true, attended: true });
  // The settled draft is never reopened: New task, from here or elsewhere, starts a fresh one.
  for (const from of [null, 'session-1']) {
    if (from) await page.locator(`.task-item[data-id="${from}"]`).click();
    await page.locator('.new-task-button').click();
    await expect(page.locator('.board-completed-note')).toHaveCount(0);
    await expect(prompt(page)).toBeEnabled();
  }
});

test('a merge that conflicts says so and leaves the worktree alone', async ({ page }) => {
  await probe(page, `
    if (command === 'merge_worktree') throw new Error('Merging pandacode/clash into main conflicts in src/app.ts. Nothing was changed; merge main into the worktree, resolve it there, and try again.');
  `);
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  await page.locator('#dialog').getByRole('textbox', { name: 'Branch name', exact: true }).fill('clash');
  await page.locator('#dialog').getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(page.locator('#dialog')).toBeHidden();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /^Merge into main/ }).click();
  await expect(page.locator('#toast')).toContainText('Couldn’t merge: Merging pandacode/clash into main conflicts in src/app.ts');
  await expect(page.getByRole('dialog', { name: 'Remove worktree', exact: true })).toHaveCount(0);
  expect(await calls(page, 'remove_worktree')).toHaveLength(0);
  await expect(page.locator('.composer-local')).toHaveText('Worktree');
});

test('starts a worktree task from an explicit GitHub pull request head and shows its confirmation', async ({ page }) => {
  await probe(page);
  const url = 'https://github.com/orbit-labs/orbit/pull/12';
  const sha = 'ab'.repeat(20);
  await page.locator('.new-task-button').click();
  await expect(page.getByRole('heading', { name: /^What should we build in/ })).toBeVisible();
  const taskId = await page.locator('#prompt').getAttribute('data-session-id');
  const modeBefore = await page.locator('#mode-picker-trigger').getAttribute('data-mode');
  await prompt(page).fill(url);
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  const dialog = page.locator('#dialog');
  await expect(dialog.locator('#branch-pr')).toBeHidden();
  expect(await calls(page, 'resolve_worktree_pull_request')).toHaveLength(0);
  await dialog.locator('#branch-base').selectOption('pull-request');
  await expect(dialog.locator('#branch-pr')).toBeVisible();
  await dialog.getByRole('textbox', { name: 'Branch name', exact: true }).fill('pr-review');
  await dialog.locator('#branch-pr').fill('12');
  await dialog.getByRole('button', { name: 'Fetch PR head', exact: true }).click();
  const status = dialog.locator('#pr-status');
  await expect(status).toContainText('Pull request #12');
  await expect(status).toContainText('orbit-labs/orbit');
  await expect(status).toContainText('feat/pr-review');
  await expect(status).toContainText(sha);
  expect((await calls(page, 'resolve_worktree_pull_request')).at(-1).args).toMatchObject({ sessionId: taskId, reference: '12', attended: true });
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog).toBeHidden();
  const attached = (await calls(page, 'attach_worktree')).at(-1);
  expect(attached.args).toMatchObject({ sessionId: taskId, branch: 'pr-review', pr: { number: 12, sha }, existing: false });
  expect(attached.args).not.toHaveProperty('base');
  await expect(prompt(page)).toHaveValue(url);
  expect(await page.locator('#mode-picker-trigger').getAttribute('data-mode')).toBe(modeBefore);
  expect((await calls(page, 'update_session')).filter(call => 'mode' in call.args)).toHaveLength(0);
});

test('a moved pull request head is reported and requires reselection', async ({ page }) => {
  await probe(page, `
    if (command === 'attach_worktree') throw new Error('Pull request #12 moved to ' + 'cd'.repeat(20) + '. Refresh the selection before creating the worktree; nothing was created.');
  `);
  await page.locator('.new-task-button').click();
  await expect(page.getByRole('heading', { name: /^What should we build in/ })).toBeVisible();
  await prompt(page).fill('Review PR 12');
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  const dialog = page.locator('#dialog');
  await dialog.locator('#branch-base').selectOption('pull-request');
  await dialog.getByRole('textbox', { name: 'Branch name', exact: true }).fill('pr-moved');
  await dialog.locator('#branch-pr').fill('12');
  await dialog.getByRole('button', { name: 'Fetch PR head', exact: true }).click();
  await expect(dialog.locator('#pr-status')).toContainText('ab'.repeat(20));
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.locator('.worktree-error')).toContainText('moved');
  await expect(page.locator('.composer-local')).toHaveText('Local');
  await expect(dialog.locator('#pr-status')).toBeEmpty();
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog.locator('.worktree-error')).toContainText('Fetch the pull request head before creating the worktree.');
  expect(await calls(page, 'attach_worktree')).toHaveLength(1);
});

test('a failed pull request fetch is reported without creating a worktree', async ({ page }) => {
  await probe(page, `
    if (command === 'resolve_worktree_pull_request') throw new Error("Couldn't fetch pull request #12 head from origin: fatal: couldn't find remote ref refs/pull/12/head");
  `);
  await page.locator('.new-task-button').click();
  await expect(page.getByRole('heading', { name: /^What should we build in/ })).toBeVisible();
  await prompt(page).fill('Review PR 12');
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  const dialog = page.locator('#dialog');
  await dialog.locator('#branch-base').selectOption('pull-request');
  await dialog.locator('#branch-pr').fill('12');
  await dialog.getByRole('button', { name: 'Fetch PR head', exact: true }).click();
  await expect(dialog.locator('.worktree-error')).toContainText("Couldn't fetch pull request #12 head from origin: fatal: couldn't find remote ref refs/pull/12/head");
  await expect(page.locator('.composer-local')).toHaveText('Local');
  expect(await calls(page, 'attach_worktree')).toHaveLength(0);
  expect(await calls(page, 'create_worktree')).toHaveLength(0);
});

test('a local branch named @pr stays a local start branch', async ({ page }) => {
  await probe(page, `
    if (command === 'git_branches' && !previewBranches.has('@pr')) previewBranches.add('@pr');
  `);
  await page.locator('.new-task-button').click();
  await expect(page.getByRole('heading', { name: /^What should we build in/ })).toBeVisible();
  const taskId = await page.locator('#prompt').getAttribute('data-session-id');
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  const dialog = page.locator('#dialog');
  await expect(dialog.locator('#branch-base option[value="branch:@pr"]')).toHaveCount(1);
  await dialog.locator('#branch-base').selectOption('branch:@pr');
  await expect(dialog.locator('.worktree-pr-row')).toBeHidden();
  await dialog.getByRole('textbox', { name: 'Branch name', exact: true }).fill('pr-at-literal');
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog).toBeHidden();
  const attached = (await calls(page, 'attach_worktree')).at(-1);
  expect(attached.args).toMatchObject({ sessionId: taskId, branch: 'pr-at-literal', base: '@pr', existing: false });
  expect(attached.args).not.toHaveProperty('pr');
  expect(await calls(page, 'resolve_worktree_pull_request')).toHaveLength(0);
});

test('a local branch named __pr__ stays a local start branch', async ({ page }) => {
  await probe(page, `
    if (command === 'git_branches' && !previewBranches.has('__pr__')) previewBranches.add('__pr__');
  `);
  await page.locator('.new-task-button').click();
  await expect(page.getByRole('heading', { name: /^What should we build in/ })).toBeVisible();
  const taskId = await page.locator('#prompt').getAttribute('data-session-id');
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  const dialog = page.locator('#dialog');
  await expect(dialog.locator('#branch-base option[value="branch:__pr__"]')).toHaveCount(1);
  await dialog.locator('#branch-base').selectOption('branch:__pr__');
  await expect(dialog.locator('.worktree-pr-row')).toBeHidden();
  await dialog.getByRole('textbox', { name: 'Branch name', exact: true }).fill('pr-literal');
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog).toBeHidden();
  const attached = (await calls(page, 'attach_worktree')).at(-1);
  expect(attached.args).toMatchObject({ sessionId: taskId, branch: 'pr-literal', base: '__pr__', existing: false });
  expect(attached.args).not.toHaveProperty('pr');
  expect(await calls(page, 'resolve_worktree_pull_request')).toHaveLength(0);
});

test('PR mode hides and unchecks the existing-branch row after a local collision', async ({ page }) => {
  await probe(page);
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  let dialog = page.locator('#dialog');
  await dialog.getByRole('textbox', { name: 'Branch name', exact: true }).fill('pr-collision');
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog).toBeHidden();
  await page.locator('.new-task-button').click();
  await chip(page).click();
  await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
  dialog = page.locator('#dialog');
  await dialog.getByRole('textbox', { name: 'Branch name', exact: true }).fill('pr-collision');
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog.locator('.worktree-error')).toContainText('already exists');
  const existingRow = dialog.locator('.worktree-existing');
  const existing = existingRow.locator('input');
  await expect(existingRow).toBeVisible();
  await existing.check();
  await dialog.locator('#branch-base').selectOption('pull-request');
  await expect(existingRow).toBeHidden();
  await expect(existing).not.toBeChecked();
  await dialog.locator('#branch-pr').fill('12');
  await dialog.getByRole('button', { name: 'Fetch PR head', exact: true }).click();
  await expect(dialog.locator('#pr-status')).toContainText('orbit-labs/orbit');
  await dialog.getByRole('button', { name: 'Use a worktree', exact: true }).click();
  await expect(dialog.locator('.worktree-error')).toContainText('already exists');
  await expect(existingRow).toBeHidden();
  await expect(existing).not.toBeChecked();
  expect(await existing.evaluate(el => el === document.activeElement)).toBe(false);
});

for (const [reference, message] of [
  ['https://github.com/orbit-labs/orbit/pull/12/files', 'Enter a GitHub pull request number or URL from this repository.'],
  ['https://github.com/orbit-labs/orbit/pull/0', 'Enter a GitHub pull request number or URL from this repository.'],
  ['https://github.com/other/repo/pull/12', "Pull request other/repo is from a different repository than this project's origin (orbit-labs/orbit)."],
] as const) {
  test(`preview rejects pull request reference ${reference}`, async ({ page }) => {
    await probe(page);
    await page.locator('.new-task-button').click();
    await chip(page).click();
    await menu(page).getByRole('menuitem', { name: /Work in a new worktree/ }).click();
    const dialog = page.locator('#dialog');
    await dialog.locator('#branch-base').selectOption('pull-request');
    await dialog.locator('#branch-pr').fill(reference);
    await dialog.getByRole('button', { name: 'Fetch PR head', exact: true }).click();
    await expect(dialog.locator('.worktree-error')).toHaveText(message);
    await expect(dialog.locator('#pr-status')).toBeEmpty();
    expect(await calls(page, 'attach_worktree')).toHaveLength(0);
  });
}

test('the preview worktree rejects mixed PR start options and a malformed head SHA', async ({ page }) => {
  await probe(page);
  const errors = await page.evaluate(async () => {
    const { invoke } = await import((window as any).__pandacodePreviewUrl);
    const count = async () => (await invoke<any[]>('list_sessions', {})).length;
    const before = await count();
    const attempt = async (args: Record<string, unknown>) => {
      try {
        await invoke('create_worktree', { sessionId: 'session-1', branch: 'pr-invalid', attended: true, ...args });
        return 'created';
      } catch (error) {
        return error instanceof Error ? error.message : String(error);
      }
    };
    const sha = 'ab'.repeat(20);
    const base = await attempt({ pr: { number: 12, sha }, base: 'main' });
    const existing = await attempt({ pr: { number: 12, sha }, existing: true });
    const number = await attempt({ pr: { number: 0, sha } });
    const badSha = await attempt({ pr: { number: 12, sha: 'abc' } });
    return { base, existing, number, badSha, before, after: await count() };
  });
  expect(errors.base).toBe('Choose either a start branch or a pull request head.');
  expect(errors.existing).toBe('Choose either a start branch or a pull request head.');
  expect(errors.number).toBe('Enter a GitHub pull request number greater than zero.');
  expect(errors.badSha).toBe('The pull request head must be a 40-character commit SHA. Refresh the selection and try again.');
  expect(errors.after).toBe(errors.before);
});
