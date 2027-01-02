import { expect, test, type Page } from '@playwright/test';
// The workspace view (Conversation, Board, GitHub) is picked from the sidebar's view menu.
const showView = async (page: Page, name: string) => { await page.getByRole('button', { name: /^Workspace view: / }).click(); await page.getByRole('menuitemradio', { name, exact: true }).click(); };

/* The GitHub view: repositories on the left, threads / pull requests / issues on the right,
 * and one-click work that opens as an ordinary linked thread. Runs on the preview's sample
 * GitHub (src/preview-github-hub.ts). */
const hub = (page: Page) => page.getByRole('region', { name: 'GitHub', exact: true });
const repoList = (page: Page) => hub(page).getByRole('listbox', { name: 'Repositories' });
const tab = (page: Page, name: RegExp) => hub(page).getByRole('tab', { name });
const row = (page: Page, number: number) => hub(page).locator(`.gh-item[data-gh-number="${number}"]`);
/** A thread opened from GitHub: a side panel next to it, like the board's. */
const side = (page: Page) => page.getByRole('region', { name: 'Task details', exact: true });
async function expectSideThread(page: Page): Promise<void> {
  await expect(hub(page)).toBeVisible();
  await expect(side(page)).toBeVisible();
  const [hubBox, sideBox] = [(await hub(page).boundingBox())!, (await side(page).boundingBox())!];
  expect(sideBox.x).toBeGreaterThanOrEqual(hubBox.x + hubBox.width - 1);
}

async function openHub(page: Page): Promise<void> {
  await page.goto('/');
  await page.locator('#navigation .task-item').first().waitFor();
  await showView(page, 'GitHub');
  await expect(hub(page)).toBeVisible();
  await expect(repoList(page).getByRole('option')).toHaveCount(4);
}

test('lists repositories and shows the chosen one’s threads, pull requests and issues', async ({ page }) => {
  await openHub(page);
  await expect(page.locator('.sidebar')).toBeHidden();
  await expect(page.locator('.conversation-pane')).toBeHidden();
  const orbit = repoList(page).getByRole('option', { name: /orbit\s*orbit-labs/ });
  await expect(orbit).toHaveAttribute('aria-selected', 'true');
  await expect(orbit.locator('.gh-local-dot')).toBeVisible();
  await expect(hub(page).getByRole('heading', { name: 'orbit-labs/orbit' })).toBeVisible();
  await expect(hub(page).locator('.gh-where')).toContainText('Projects/orbit');
  await expect(tab(page, /Threads/)).toHaveText('Threads3');
  await expect(tab(page, /Pull requests/)).toHaveText('Pull requests4');
  await expect(tab(page, /Issues/)).toHaveText('Issues5');
  await expect(hub(page).locator('.gh-thread')).toHaveCount(3);

  await tab(page, /Pull requests/).click();
  await expect(row(page, 130)).toContainText('Debounce library search and cache the index');
  await expect(row(page, 124).locator('.gh-review')).toHaveText('Changes requested');
  await expect(row(page, 124).locator('.gh-checks')).toHaveAttribute('data-checks', 'failing');
  await hub(page).getByRole('searchbox', { name: 'Search this tab' }).fill('vite');
  await expect(hub(page).locator('.gh-item')).toHaveCount(1);
  await hub(page).getByRole('searchbox', { name: 'Search this tab' }).fill('');

  await hub(page).getByRole('searchbox', { name: 'Filter repositories' }).fill('dot');
  await expect(repoList(page).getByRole('option')).toHaveCount(1);
  await hub(page).getByRole('searchbox', { name: 'Filter repositories' }).fill('');
  // Arrow keys move through repositories and select them.
  await orbit.focus();
  await page.keyboard.press('ArrowDown');
  await expect(repoList(page).getByRole('option', { name: /orbit-api/ })).toHaveAttribute('aria-selected', 'true');
  await expect(hub(page).getByRole('heading', { name: 'orbit-labs/orbit-api' })).toBeVisible();
  await expect(tab(page, /Pull requests/)).toHaveAttribute('aria-selected', 'true');
  await expect(row(page, 52)).toBeVisible();
});

test('Solve starts a linked thread that works on the issue', async ({ page }) => {
  // Record the title rename: the window's call must say it is attended (a tab's is forced unattended).
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch(), source = await response.text();
    await route.fulfill({ response, body: source.replace(/switch\s*\(command\)\s*\{/, `if (command === 'update_session') (window.__updates ??= []).push(structuredClone(args));
      switch (command) {`) });
  });
  await openHub(page);
  await tab(page, /Issues/).click();
  await row(page, 128).hover();
  await row(page, 128).getByRole('button', { name: 'Solve' }).click();
  await expectSideThread(page);
  const sent = page.locator('#transcript .user-message').last();
  await expect(sent).toContainText('Fix issue #128: Search index rebuilds on every keystroke');
  await expect(page.locator('#navigation .task-item.selected')).toContainText('Fix #128: Search index rebuilds on every keystroke');
  const updates = await page.evaluate(() => (window as any).__updates as { attended?: boolean, title?: string }[]);
  expect(updates.filter(update => update.title?.startsWith('Fix #128'))).toEqual([expect.objectContaining({ attended: true })]);
  // Closing the side thread leaves GitHub as it was; the issue now links to its thread.
  await side(page).getByRole('button', { name: 'Close task details', exact: true }).click();
  await expect(side(page)).toBeHidden();
  await expect(hub(page)).toBeVisible();
  await expect(row(page, 128).getByRole('button', { name: 'Thread' })).toBeAttached();
  await expect(row(page, 128).getByRole('button', { name: 'Open in thread' })).toHaveCount(0);
  await row(page, 128).hover();
  await row(page, 128).getByRole('button', { name: 'Thread' }).click();
  await expectSideThread(page);
  await expect(page.locator('#navigation .task-item.selected')).toContainText('Fix #128');
  // Poll: under load WebKit can briefly resolve a not-yet-styled message to NaN.
  const message = sent.locator('.message-content');
  await expect(message).toBeVisible();
  await expect.poll(() => message.evaluate(el => parseFloat(getComputedStyle(el).fontSize))).toBeCloseTo(12, 2);
  await expect.poll(() => message.evaluate(el => parseFloat(getComputedStyle(el).lineHeight))).toBeCloseTo(19.2, 2);
  const { fontSize, lineHeight } = await message.evaluate(el => {
    const style = getComputedStyle(el);
    return { fontSize: style.fontSize, lineHeight: style.lineHeight };
  });
  const prompt = page.locator('#prompt');
  await expect(prompt).toHaveCSS('font-size', fontSize);
  await expect(prompt).toHaveCSS('line-height', lineHeight);
  await expect(prompt).toHaveCSS('min-height', '48px');
  // Chatting continues right there, and Escape closes the panel.
  await prompt.fill('Also add a regression test');
  await prompt.press('Enter');
  await expect(page.locator('#transcript .user-message').last()).toContainText('Also add a regression test');
  await expect(hub(page)).toBeVisible();
});

test('pull requests open for review, or in a thread with the prompt ready', async ({ page }) => {
  await openHub(page);
  await tab(page, /Pull requests/).click();
  await row(page, 130).hover();
  await row(page, 130).getByRole('button', { name: 'Review' }).click();
  await expect(page.locator('#transcript .user-message').last()).toContainText('Review pull request #130 (feat/instant-search → main)');
  await expect(page.locator('#navigation .task-item.selected')).toContainText('Review #130');
  await expectSideThread(page);

  await row(page, 127).hover();
  await row(page, 127).getByRole('button', { name: 'More actions for #127' }).click();
  const menu = page.locator('.choice-menu');
  await expect(menu).toContainText('Merge when ready');
  await menu.getByText('Open in thread', { exact: true }).click();
  await expect(page.locator('#prompt')).toHaveValue('Let’s work on pull request #127: '.replace('’', "'"));
  await expect(page.locator('#prompt')).toBeFocused();
  await expect(page.locator('#transcript .user-message')).toHaveCount(0);
});

test('a thread starts from the Threads tab', async ({ page }) => {
  await openHub(page);
  const compose = hub(page).getByRole('textbox', { name: 'New thread' });
  await compose.fill('Add a reading-time estimate to each article');
  await compose.press('Enter');
  await expect(page.locator('#transcript .user-message').last()).toContainText('Add a reading-time estimate to each article');
  await expectSideThread(page);
  await expect(page.locator('#breadcrumb')).toContainText('orbit');
});

test('typing survives the view re-rendering while it refreshes (#47)', async ({ page }) => {
  await openHub(page);
  const compose = hub(page).getByRole('textbox', { name: 'New thread' });
  await compose.click();
  await compose.pressSequentially('Add a reading');
  await compose.press('ArrowLeft');
  await compose.press('ArrowLeft');
  // A background refresh (without moving focus) redraws the body, as the workspace's updates do.
  await hub(page).locator('[data-gh="refresh"]').first().dispatchEvent('click');
  await expect(hub(page).locator('.gh-thread')).toHaveCount(3);
  await expect(compose).toHaveValue('Add a reading');
  await expect(compose).toBeFocused();
  expect(await compose.evaluate((field: HTMLInputElement) => field.selectionStart)).toBe(11);
  await compose.pressSequentially('x');
  await expect(compose).toHaveValue('Add a readixng');
});

test('a repository that is only on GitHub can be cloned, then worked on', async ({ page }) => {
  await openHub(page);
  await repoList(page).getByRole('option', { name: /meadow/ }).click();
  await expect(hub(page).locator('.gh-empty')).toContainText('Not on this computer yet');
  await hub(page).locator('.gh-head').getByRole('button', { name: 'Clone to this computer' }).click();
  await expect(hub(page).locator('.gh-where')).toContainText('new-project/meadow');
  await expect(repoList(page).getByRole('option', { name: /meadow/ }).locator('.gh-local-dot')).toBeVisible();
  await expect(hub(page).getByRole('textbox', { name: 'New thread' })).toBeVisible();
  await tab(page, /Issues/).click();
  await row(page, 3).hover();
  await row(page, 3).getByRole('button', { name: 'Open in thread' }).click();
  await expect(page.locator('#prompt')).toHaveValue("Let's work on issue #3: ");
  await expectSideThread(page);
  // The side thread already knows its project: no welcome heading or mark.
  await expect(side(page).locator('.new-task-welcome')).toBeHidden();
});

test('the GitHub view stays out of the way when GitHub is turned off', async ({ page }) => {
  await page.addInitScript(() => { localStorage.setItem('pandacode.github', 'off'); localStorage.setItem('pandacode.view', 'github'); });
  await page.goto('/');
  await page.locator('#navigation .task-item').first().waitFor();
  await page.getByRole('button', { name: 'Workspace view: Conversation', exact: true }).click();
  await expect(page.getByRole('menuitemradio', { name: 'Board', exact: true })).toBeVisible();
  await expect(page.getByRole('menuitemradio', { name: 'GitHub', exact: true })).toHaveCount(0);
  await expect(page.locator('.conversation-pane')).toBeVisible();
});

test('the GitHub view is reachable from Go to anything', async ({ page }) => {
  await page.goto('/');
  await page.locator('#navigation .task-item').first().waitFor();
  await page.locator('.search-trigger').click();
  await page.getByRole('textbox', { name: 'Search tasks and commands' }).fill('github');
  await page.locator('#command-results').getByRole('button', { name: 'GitHub', exact: true }).click();
  await expect(hub(page)).toBeVisible();
});

test('when gh fails, the view says why and how to fix it', async ({ page }) => {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const body = (await response.text()).replace(/case "github_repos":/, 'case "github_repos": throw new Error("Failed to start GitHub CLI: No such file or directory (os error 2)");');
    await route.fulfill({ response, body });
  });
  await page.goto('/');
  await page.locator('#navigation .task-item').first().waitFor();
  await showView(page, 'GitHub');
  const empty = hub(page).locator('.gh-empty');
  await expect(empty).toContainText('Connect GitHub');
  await expect(empty).toContainText('brew install gh');
  // Inline code in the empty-state copy is 0.9em of its paragraph.
  const emptyCode = empty.locator('p code').first();
  await expect(emptyCode).toHaveText('brew install gh');
  const ratio = await emptyCode.evaluate(el => parseFloat(getComputedStyle(el).fontSize) / parseFloat(getComputedStyle(el.closest('p')!).fontSize));
  expect(ratio).toBeCloseTo(0.9, 1);
  expect(Math.abs(ratio - 0.9)).toBeLessThanOrEqual(0.02);
  await expect(empty.locator('.gh-error-detail')).toHaveText('Failed to start GitHub CLI: No such file or directory (os error 2)');
  await expect(empty.getByRole('button', { name: 'Try again' })).toBeVisible();
});

test('repositories not pushed to in 30 days wait under a collapsed Other', async ({ page }) => {
  await openHub(page);
  await expect(repoList(page).getByRole('option', { name: /tauri/ })).toHaveCount(0);
  const toggle = hub(page).getByRole('button', { name: /Other/ });
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(toggle).toContainText('1');
  const other = hub(page).getByRole('listbox', { name: 'Other repositories', includeHidden: true });
  await expect(other).toBeHidden();
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  // Ages and the Other count share one right edge, with or without the on-this-computer dot.
  const edges = await hub(page).locator('.gh-repo time, .gh-other-toggle small').evaluateAll(els => els.map(el => Math.round(el.getBoundingClientRect().right)));
  expect(new Set(edges).size).toBe(1);
  await other.getByRole('option', { name: /tauri/ }).click();
  await expect(hub(page).getByRole('heading', { name: 'you/tauri' })).toBeVisible();
  // The choice is remembered, and a search looks through both lists.
  await page.reload();
  // The app reopens in the GitHub view.
  await expect(hub(page)).toBeVisible();
  await expect(hub(page).getByRole('button', { name: /Other/ })).toHaveAttribute('aria-expanded', 'true');
  await hub(page).getByRole('button', { name: /Other/ }).click();
  await hub(page).getByRole('searchbox', { name: 'Filter repositories' }).fill('tau');
  await expect(hub(page).getByRole('listbox', { name: 'Other repositories' }).getByRole('option', { name: /tauri/ })).toBeVisible();
});

test('pull requests show their CI status, and Actions lists runs with a fix for failures', async ({ page }) => {
  await openHub(page);
  await tab(page, /Pull requests/).click();
  await expect(row(page, 130).locator('.gh-status')).toHaveText('Passed');
  await expect(row(page, 127).locator('.gh-status')).toHaveText('Pending');
  await expect(row(page, 124).locator('.gh-status')).toHaveAttribute('data-status', 'failed');

  await tab(page, /Actions/).click();
  await expect(tab(page, /Actions/)).toHaveText('Actions7');
  const run = (id: number) => hub(page).locator(`.gh-run[data-gh-run="${id}"]`);
  await expect(run(9120).locator('.gh-status')).toHaveText('In progress');
  await expect(run(9118).locator('.gh-status')).toHaveText('Queued');
  await expect(run(9105).locator('.gh-run-pull')).toHaveAttribute('title', /feat\/instant-search/);
  await expect(run(9050)).toContainText('main');
  await expect(run(9105).getByRole('button', { name: 'Fix' })).toHaveCount(0);
  await run(9087).hover();
  await run(9087).getByRole('button', { name: 'Fix' }).click();
  await expectSideThread(page);
  await expect(page.locator('#transcript .user-message').last()).toContainText('gh run view 9087 --log-failed');
  await expect(page.locator('#navigation .task-item.selected')).toContainText('Fix CI on devon/contrast');
});

test('Actions clear only the pull filter when switching repositories', async ({ page }) => {
  await openHub(page);
  await tab(page, /Actions/).click();
  const event = hub(page).getByRole('combobox', { name: 'Filter runs by event' });
  const pull = hub(page).getByRole('combobox', { name: 'Filter runs by pull request' });
  const latest = hub(page).getByRole('checkbox', { name: 'Latest per pull request' });
  await event.selectOption('pull_request');
  await latest.check();
  await pull.selectOption('130');
  await expect(pull).toHaveValue('130');

  await repoList(page).getByRole('option', { name: /meadow/ }).click();
  await expect(pull).toHaveValue('0');
  await expect(latest).toBeChecked();
  // Only Orbit has runs in the preview, so check the event preference there.
  await repoList(page).getByRole('option', { name: /orbit\s*orbit-labs/ }).click();
  await expect(event).toHaveValue('pull_request');
});

test('Actions expose both GitHub links and filter by the secondary PR', async ({ page }) => {
  await page.route('**/src/preview-github-hub.ts*', async route => {
    const response = await route.fetch();
    const body = (await response.text()).replace(/pulls: *\[127\]/, 'pulls: [127, 132]');
    await route.fulfill({ response, body });
  });
  await openHub(page);
  await tab(page, /Actions/).click();
  const run = hub(page).locator('[data-gh-run="9120"]');
  await expect(run.locator('.gh-run-pull')).toHaveText(['#127', '#132']);
  for (const number of [127, 132])
    await expect(run.locator(`[data-gh-run-pull="${number}"]`)).toHaveAccessibleName(new RegExp(`#${number} .*Linked by GitHub`));
  await hub(page).getByRole('combobox', { name: 'Filter runs by pull request' }).selectOption('132');
  await expect(hub(page).locator('.gh-run')).toHaveCount(1);
  await expect(run).toBeVisible();
});

test('Actions show each run’s event, pull request, attempts and duration, filtered by event and pull request', async ({ page }) => {
  await openHub(page);
  await tab(page, /Actions/).click();
  const run = (id: number) => hub(page).locator(`.gh-run[data-gh-run="${id}"]`);
  await expect(run(9087).locator('.gh-event')).toHaveText('Pull request');
  await expect(run(9050).locator('.gh-event')).toHaveText('Push');
  await expect(run(9087).locator('.gh-run-pull')).toHaveText('#124');
  await expect(run(9087).locator('.gh-run-pull')).toHaveAccessibleName(/#124 .*Linked by GitHub/);
  // A fork's run has no pull request link from GitHub; its head branch finds it.
  await expect(run(9118).locator('[data-gh-run-relation]')).toHaveAttribute('data-gh-run-relation', 'unknown');
  await expect(run(9118).locator('.gh-run-pull')).toHaveText('#127');
  await expect(run(9118).locator('.gh-run-pull')).toHaveAccessibleName(/#127 .*Inferred from same head branch/);
  await expect(run(9087).locator('.gh-attempt')).toHaveText('×2');
  await expect(run(9105).locator('.gh-duration')).toHaveText('4m 30s');

  const event = hub(page).getByRole('combobox', { name: 'Filter runs by event' });
  const pull = hub(page).getByRole('combobox', { name: 'Filter runs by pull request' });
  await event.selectOption('push');
  await expect(hub(page).locator('.gh-run')).toHaveCount(1);
  await hub(page).getByRole('button', { name: 'Clear' }).click();
  await expect(event).toHaveValue('');
  await expect(hub(page).locator('.gh-run')).toHaveCount(7);
  await pull.selectOption('130');
  await expect(hub(page).locator('.gh-run')).toHaveCount(2);
  await hub(page).getByRole('checkbox', { name: 'Latest per pull request' }).check();
  await expect(hub(page).locator('.gh-run')).toHaveCount(1);
  await expect(run(9105)).toBeVisible();
  await hub(page).getByRole('button', { name: 'Clear' }).click();

  // A run's pull request chip filters to that pull request, and so does a pull request's Runs action.
  await run(9087).locator('.gh-run-pull').click();
  await expect(pull).toHaveValue('124');
  await expect(hub(page).locator('.gh-run')).toHaveCount(1);
  await tab(page, /Pull requests/).click();
  await row(page, 127).hover();
  await row(page, 127).getByRole('button', { name: 'Runs' }).click();
  await expect(tab(page, /Actions/)).toHaveAttribute('aria-selected', 'true');
  await expect(pull).toHaveValue('127');
  await expect(hub(page).locator('.gh-run')).toHaveCount(2);
});

test('a run expands to its jobs with durations and its artifacts', async ({ page }) => {
  await openHub(page);
  await tab(page, /Actions/).click();
  const run = hub(page).locator('.gh-run[data-gh-run="9087"]');
  await run.hover();
  await run.getByRole('button', { name: 'Details' }).click();
  await expect(run.getByRole('button', { name: 'Details' })).toHaveAttribute('aria-expanded', 'true');
  const details = hub(page).locator('#gh-run-9087');
  const jobs = details.locator('.gh-run-section').first().locator('.gh-job');
  await expect(jobs).toHaveCount(2);
  await expect(jobs.nth(0)).toContainText('lint');
  await expect(jobs.nth(0).locator('.gh-job-head .gh-duration')).toHaveText('45s');
  await expect(jobs.nth(1).locator('.gh-job-head .gh-status')).toHaveText('Failed');
  await expect(details).toContainText('attempt 2');
  await expect(details.locator('.gh-artifact').nth(0)).toContainText('playwright-report');
  await expect(details.locator('.gh-artifact').nth(0)).toContainText('2.3 MB');
  await expect(details.locator('.gh-artifact').nth(1)).toContainText('Expired');
  await run.getByRole('button', { name: 'Details' }).click();
  await expect(details).toHaveCount(0);
});

test('a run’s jobs show their steps and summary, and a re-run lists its earlier attempts', async ({ page }) => {
  await openHub(page);
  await tab(page, /Actions/).click();
  const run = hub(page).locator('.gh-run[data-gh-run="9087"]');
  await run.hover();
  await run.getByRole('button', { name: 'Details' }).click();
  const details = hub(page).locator('#gh-run-9087');
  const steps = details.getByRole('list', { name: 'Steps of test (ubuntu-latest)' }).first().locator('.gh-step');
  await expect(steps).toHaveCount(3);
  await expect(steps.nth(2)).toContainText('Run tests');
  await expect(steps.nth(2).locator('.gh-status')).toHaveText('Failed');
  await expect(steps.nth(2).locator('.gh-duration')).toHaveText('3m 30s');
  // The summary is Markdown, sanitized: no script survives.
  const summary = details.locator('.gh-job-summary');
  await expect(summary).toHaveClass(/\bmarkdown\b/);
  await expect(summary).toHaveAccessibleName('Summary of test (ubuntu-latest)');
  await expect(summary).toHaveCSS('overflow-y', 'auto');
  await expect(summary.locator('strong')).toHaveText('2 failed');
  await expect(summary.locator('li')).toHaveCount(2);
  await expect(summary.locator('li').first()).toHaveCSS('display', 'list-item');
  await expect(summary.locator('script')).toHaveCount(0);
  // The summary is compact meta copy (12px), a step below the job title (14px subheading) above it.
  const jobTitle = details.locator('.gh-job:has(.gh-job-summary) > .gh-job-head .gh-row-title').first();
  await expect(jobTitle).toBeVisible();
  const [summarySize, titleSize] = await Promise.all([summary.first(), jobTitle].map(el => el.evaluate(node => parseFloat(getComputedStyle(node).fontSize))));
  expect(summarySize).toBeCloseTo(12, 1);
  expect(titleSize).toBeCloseTo(14, 1);
  expect(summarySize).toBeLessThan(titleSize);
  const attempts = details.locator('.gh-attempts');
  await expect(attempts).toContainText('Earlier attempts');
  await expect(attempts.locator('.gh-attempt-item')).toHaveCount(1);
  await expect(attempts.locator('.gh-attempt-item .gh-job-head').first()).toContainText('Attempt 1');
  await expect(attempts.getByRole('button', { name: 'Open attempt 1 on GitHub' })).toBeVisible();
  // Fix on a re-run asks the agent to compare attempts.
  await run.hover();
  await run.getByRole('button', { name: 'Fix' }).click();
  await expect(page.locator('#transcript .user-message').last()).toContainText('gh run view 9087 --attempt N');
});

test('Check workflow files hands the workflow check to an agent', async ({ page }) => {
  await openHub(page);
  await tab(page, /Actions/).click();
  await hub(page).getByRole('button', { name: 'Check workflow files' }).click();
  await expectSideThread(page);
  await expect(page.locator('#transcript .user-message').last()).toContainText('runs-on');
  await expect(page.locator('#navigation .task-item.selected')).toContainText('Check workflow files');
});

test('a run GitHub couldn’t start reads “Didn’t start”, and Fix looks at the workflow file', async ({ page }) => {
  await openHub(page);
  await tab(page, /Actions/).click();
  const run = hub(page).locator('.gh-run[data-gh-run="9060"]');
  await expect(run.locator('.gh-status')).toHaveText('Didn’t start');
  await expect(run.locator('.gh-status')).toHaveAttribute('data-status', 'blocked');
  await expect(run.locator('.gh-duration')).toHaveCount(0);
  await run.hover();
  await run.getByRole('button', { name: 'Details' }).click();
  await expect(hub(page).locator('#gh-run-9060 .gh-run-blocked')).toContainText('workflow file is likely invalid');
  await run.hover();
  await run.getByRole('button', { name: 'Fix' }).click();
  await expectSideThread(page);
  await expect(page.locator('#transcript .user-message').last()).toContainText('startup failure');
  await expect(page.locator('#navigation .task-item.selected')).toContainText('Fix .github/workflows/nightly.yml workflow file');
});

test('Actions keeps PR-head evidence, retry identity and stale snapshots separate', async ({ page }) => {
  await page.route('**/actions-evidence-fixture', route => route.fulfill({
    contentType: 'text/html', body: '<main aria-label="Actions evidence fixture"></main>',
  }));
  await page.goto('/actions-evidence-fixture');
  await page.addStyleTag({ url: '/src/styles.css' });
  await page.addStyleTag({ url: '/src/design-system.css' });
  expect(await page.evaluate(() => {
    const styles = getComputedStyle(document.documentElement);
    return {
      titlebarHeight: Boolean(styles.getPropertyValue('--titlebar-height').trim()),
      iconSm: Boolean(styles.getPropertyValue('--icon-sm').trim()),
    };
  })).toEqual({ titlebarHeight: true, iconSm: true });
  await page.evaluate(async () => {
    const modulePath = '/src/github-hub.ts';
    const { mountGithubHub } = await import(modulePath);
    const repo = 'example/synthetic', oldHead = 'a'.repeat(40), head = 'b'.repeat(40), tested = 'c'.repeat(40);
    const stamp = new Date().toISOString();
    const pr = { number: 175, repo, headOid: head, headRepoId: 'R_fixture', mergeTestOid: tested, head: 'topic', title: 'Synthetic PR', state: 'open' };
    const run = (id: number, workflowId: number, state: string, sourceHeadSha: string | null, more = {}) => ({
      id, workflow: 'CI', workflowId, repo, headRepoId: 'R_fixture', state, branch: 'topic', event: 'pull_request',
      title: 'Synthetic evidence', url: '/synthetic/run/' + id, attempt: 1, attemptVerified: true, pulls: [],
      createdAt: stamp, startedAt: stamp, updatedAt: stamp, testedSha: sourceHeadSha ?? tested,
      associations: sourceHeadSha ? [{ repo, pull: 175, sourceHeadSha }] : [], ...more,
    });
    const push = run(25, 9, 'passed', null, { event: 'push', branch: 'main' });
    const olderGreen = run(10, 7, 'passed', oldHead);
    const queued = run(11, 7, 'queued', head, { attempt: 2 });
    const unverified = run(12, 8, 'passed', null, { testedSha: head });
    const otherWorkflow = run(13, 8, 'in_progress', head);
    const previousCurrent = run(9, 7, 'passed', head);
    const foreign = run(14, 7, 'passed', null, { repo: 'different/fork' });
    const retargeted = run(15, 7, 'passed', head, { testedSha: oldHead });
    const wrongMerge = run(16, 7, 'passed', head, { testedSha: 'd'.repeat(40) });
    const mergeRef = run(20, 10, 'queued', head, { testedSha: tested });
    const targetRef = run(21, 10, 'passed', head, { testedSha: tested, event: 'pull_request_target' });
    const directTarget = run(22, 10, 'passed', head, { event: 'pull_request_target' });
    const replacedAttempt = run(11, 7, 'passed', head);
    const identity1 = run(23, 11, 'passed', head);
    const identity2 = run(23, 12, 'queued', oldHead, { attempt: 2, headRepoId: 'R_conflicting', event: 'push' });
    const rawHint = run(24, 11, 'passed', null, { pulls: [175], associations: [] });
    const wrongHeadRepo = run(17, 7, 'passed', head, { headRepoId: 'R_other' });
    const missingHeadRepo = run(18, 7, 'passed', head, { headRepoId: null });
    const unknownAttempt = run(19, 7, 'passed', head, { attempt: 2, attemptVerified: false });
    const shared = run(26, 7, 'passed', oldHead, { pulls: [175, 176], associations:
      [175, 176].map(pull => ({ repo, pull, sourceHeadSha: oldHead })) });
    const pageOf = (runs: unknown[], totalCount = runs.length) => ({ runs, totalCount, complete: totalCount === runs.length });
    let snapshot: unknown = pageOf([olderGreen, queued, unverified, otherWorkflow, previousCurrent, foreign, retargeted, wrongMerge, mergeRef, targetRef, wrongHeadRepo, missingHeadRepo, unknownAttempt, directTarget, rawHint]);
    let fail = false;
    let failPulls = false;
    let late: ((value: unknown) => void) | undefined;
    let blockOnce = false;
    Object.defineProperty(window, 'actionsEvidenceFixture', { value: {
      resolveLate: () => late?.(pageOf([])),
      set: (mode: 'prior' | 'incomplete' | 'legacy' | 'failure' | 'late' | 'ambiguous' | 'duplicates' | 'unpaired' | 'complete') => {
        fail = mode === 'failure';
        failPulls = mode === 'unpaired';
        if (mode === 'late') blockOnce = true;
        if (mode === 'prior') snapshot = pageOf([shared, push]);
        if (mode === 'ambiguous') snapshot = pageOf([retargeted, wrongMerge, wrongHeadRepo]);
        if (mode === 'incomplete' || mode === 'unpaired') snapshot = pageOf([previousCurrent], 51);
        if (mode === 'complete') snapshot = pageOf([previousCurrent]);
        if (mode === 'duplicates') snapshot = pageOf([queued, replacedAttempt, identity1, identity2]);
        if (mode === 'legacy') snapshot = [];
      },
    } });
    mountGithubHub(document.querySelector('main'), {
      call: async (command: string) => {
        if (command === 'github_repos') return [{ nameWithOwner: repo, url: '/synthetic', pushedAt: stamp, defaultBranch: 'main' }];
        if (command === 'github_repo_pulls') {
          if (failPulls) throw new Error('synthetic pull-request refresh failure');
          return [pr, { ...pr, number: 176, head: 'other', headOid: oldHead }];
        }
        if (command === 'github_repo_runs') {
          if (blockOnce) { blockOnce = false; return new Promise(resolve => { late = resolve; }); }
          if (fail) throw new Error('synthetic refresh failure');
          return snapshot;
        }
        if (command === 'github_project_repos' || command === 'github_repo_issues') return [];
        throw new Error('Unexpected fixture command: ' + command);
      },
      projects: () => [], sessions: () => [],
    });
  });
  const fixture = page.getByRole('main', { name: 'Actions evidence fixture' });
  const run = (id: number) => fixture.locator(`[data-gh-run="${id}"]`);
  const relation = (id: number) => run(id).locator('[data-gh-run-relation]');
  const mode = async (next: 'prior' | 'incomplete' | 'legacy' | 'failure' | 'late' | 'ambiguous' | 'duplicates' | 'unpaired' | 'complete') => {
    await page.evaluate(value => {
      const w = window as Window & { actionsEvidenceFixture: { set(mode: typeof value): void } };
      w.actionsEvidenceFixture.set(value);
    }, next);
    await fixture.getByRole('button', { name: 'Refresh', exact: true }).click();
  };
  await fixture.getByRole('tab', { name: /Actions/ }).click();
  await fixture.getByRole('combobox', { name: 'Filter runs by pull request' }).selectOption('175');
  await expect(relation(11)).toHaveAttribute('data-gh-run-relation', 'current');
  await expect(run(11).locator('.gh-status')).toHaveText('Queued');
  await expect(run(11).locator('[title^="Reported workflow run SHA"]')).toHaveAttribute('title', 'Reported workflow run SHA: ' + 'b'.repeat(40));
  await expect(relation(10)).toHaveAttribute('data-gh-run-relation', 'earlier');
  await expect(relation(12)).toHaveAttribute('data-gh-run-relation', 'unknown');
  await expect(run(14)).toHaveCount(0);
  for (const id of [15, 16, 17, 18, 19, 21, 22, 24]) await expect(relation(id)).toHaveAttribute('data-gh-run-relation', 'unknown');
  await expect(run(24).locator('.gh-run-pull')).toHaveCount(0);
  await expect(run(24).getByRole('button', { name: 'Open', exact: true })).toBeVisible();
  await expect(relation(20)).toHaveAttribute('data-gh-run-relation', 'current');
  await expect(run(20).locator('[title^="Reported workflow run SHA"]')).toHaveAttribute('title', 'Reported workflow run SHA: ' + 'c'.repeat(40));
  await expect(run(19).locator('.gh-attempt')).toHaveCount(0);
  await fixture.getByRole('checkbox', { name: 'Latest per pull request' }).check();
  await expect(run(13)).toBeVisible(); // Same workflow name but a different workflow ID.
  await expect(run(9)).toHaveCount(0);
  await fixture.getByText('Earlier runs (1)', { exact: true }).click();
  await expect(fixture.getByRole('button', { name: 'Open run 9: CI' })).toBeVisible();
  await mode('failure');
  await expect(fixture.getByText('Refresh failed. Latest run status is unverified.')).toBeVisible();
  await expect(relation(11)).toHaveAttribute('data-gh-run-relation', 'stale');
  await expect(run(11).locator('.gh-status')).toHaveText('Last known: Queued');
  await expect(fixture.getByText(/^Last successful run refresh:/)).toBeVisible();
  await mode('prior');
  await expect(fixture.getByText('No run yet for this PR head.')).toBeVisible();
  await expect(relation(26)).toHaveAttribute('data-gh-run-relation', 'earlier');
  await expect(run(26).locator('.gh-run-pull')).toHaveText(['#175', '#176']);
  await run(26).locator('[data-gh-run-pull="176"]').click();
  await expect(relation(26)).toHaveAttribute('data-gh-run-relation', 'current');
  await expect(fixture.getByText('At the last refresh, runs matched this PR head.')).toBeVisible();
  await run(26).locator('[data-gh-run-pull="175"]').click();
  await fixture.getByRole('searchbox', { name: 'Search this tab' }).fill('does not exist');
  await expect(fixture.getByText('No run yet for this PR head.')).toHaveCount(0);
  await fixture.getByRole('searchbox', { name: 'Search this tab' }).clear();
  const event = fixture.getByRole('combobox', { name: 'Filter runs by event' });
  await event.selectOption('push');
  await expect(fixture.getByText('No run yet for this PR head.')).toHaveCount(0);
  await event.selectOption('');
  await mode('ambiguous');
  await expect(relation(15)).toHaveAttribute('data-gh-run-relation', 'unknown');
  await expect(fixture.getByText('No run yet for this PR head.')).toHaveCount(0);
  await mode('prior');
  await expect(fixture.getByText('No run yet for this PR head.')).toBeVisible();
  await mode('late');
  await expect(fixture.getByText('No run yet for this PR head.')).toHaveCount(0);
  await expect(fixture.getByText('Refreshing; showing the last successful run data.')).toBeVisible();
  await mode('incomplete');
  await expect(fixture.getByText('Partial run snapshot. Latest run status is unverified.')).toBeVisible();
  await expect(fixture.getByText(/^Loaded 1 of 51 runs/)).toBeVisible();
  await expect(run(26).locator('.gh-run-pull')).toHaveText(['#175', '#176']);
  await expect(relation(9)).toHaveAttribute('data-gh-run-relation', 'stale');
  await expect(run(9).locator('.gh-status')).toHaveText('Last known: Passed');
  await expect(run(9).locator('.gh-status')).not.toHaveAttribute('data-status', 'passed');
  await expect(relation(26)).toHaveAttribute('data-gh-run-relation', 'stale');
  await expect(run(26).locator('.gh-status')).toHaveText('Last known: Passed');
  await expect(run(26).locator('.gh-status')).not.toHaveAttribute('data-status', 'passed');
  await expect(run(9).getByRole('button', { name: 'Open', exact: true })).toBeVisible();
  await expect(run(26).getByRole('button', { name: 'Open', exact: true })).toBeVisible();
  await expect(fixture.getByText('Current-head run status unverified.')).toBeVisible();
  await page.evaluate(async () => {
    const w = window as Window & { actionsEvidenceFixture: { resolveLate(): void } };
    w.actionsEvidenceFixture.resolveLate();
    await new Promise(resolve => requestAnimationFrame(resolve));
  });
  await expect(fixture.getByText('No run yet for this PR head.')).toHaveCount(0);
  await mode('legacy');
  await expect(fixture.getByText('Current-head run status unverified.')).toBeVisible();
  await expect(fixture.getByText('No run yet for this PR head.')).toHaveCount(0);
  await mode('prior');
  await mode('unpaired');
  await expect(fixture.getByText('Refresh failed. Latest run status is unverified.')).toBeVisible();
  for (const id of [9, 26]) {
    await expect(relation(id)).toHaveAttribute('data-gh-run-relation', 'stale');
    await expect(run(id).locator('.gh-status')).toHaveText('Last known: Passed');
    await expect(run(id).locator('.gh-status')).not.toHaveAttribute('data-status', 'passed');
    await expect(run(id).getByRole('button', { name: 'Open', exact: true })).toBeVisible();
  }
  await mode('complete');
  await expect(relation(9)).toHaveAttribute('data-gh-run-relation', 'current');
  await expect(run(26)).toHaveCount(0);
  await mode('duplicates');
  await expect(fixture.getByText(/^Loaded 2 runs. Total unknown/)).toBeVisible();
  await expect(run(11).locator('.gh-status')).toHaveText('Last known: Queued');
  await expect(run(23).locator('[data-gh-run-relation]')).toHaveText('PR head unverified');
  await expect(fixture.getByText('Current-head run status unverified.')).toBeVisible();
});

for (const [action, command, edit] of [
  ['Open in thread', 'set_task_link', 'selection'],
  ['Solve', 'update_session', 'selection'],
  ['Solve', 'create_session', 'selection'],
  ['Solve', 'set_task_link', 'deletion'],
  ['Solve', 'set_task_link', 'composition'],
  ['Solve', 'set_task_link', 'reopened draft'],
] as const) {
  test(`GitHub preserves prompt edits during ${action} while ${command} is pending (${edit})`, async ({ page }) => {
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const body = (await response.text())
        .replace(new RegExp(`case ["']${command}["']\\s*:\\s*\\{`), `$&
          if (window.__holdHub) await new Promise(resolve => { window.__releaseHub = resolve; });`)
        .replace(/case ["']send_message["']\s*:\s*\{/, '$& window.__hubSends = (window.__hubSends ?? 0) + 1;');
      await route.fulfill({ response, body });
    });
    await openHub(page);
    const prompt = page.locator('#prompt');
    await tab(page, /Issues/).click();
    if (edit === 'reopened draft') {
      await row(page, 128).hover();
      await row(page, 128).getByRole('button', { name: 'Open in thread' }).click();
      await expect(prompt).toHaveValue("Let's work on issue #128: ");
      await prompt.fill('kept text');
      await tab(page, /Threads/).click();
      await hub(page).locator('.gh-thread').first().click();
      await expect(prompt).toHaveValue('');
      await tab(page, /Issues/).click();
    }
    await page.evaluate(() => { (window as any).__holdHub = true; });
    await row(page, 128).hover();
    await row(page, 128).getByRole('button', { name: action, exact: true }).click();
    await page.waitForFunction(() => typeof (window as any).__releaseHub === 'function');
    const busy = page.locator('.new-task-button');
    await expect(busy).toHaveAttribute('aria-busy', 'true');
    await expect(prompt).toBeVisible();
    if (edit === 'composition') {
      await prompt.focus();
      await prompt.dispatchEvent('compositionstart');
    } else if (edit === 'reopened draft') {
      await expect(prompt).toHaveValue('kept text');
    } else {
      await prompt.pressSequentially('abcd');
      await expect(prompt).toHaveValue('abcd');
      if (edit === 'deletion') {
        await prompt.selectText();
        await prompt.press('Backspace');
      } else {
        await prompt.press('ArrowLeft');
        await prompt.press('Shift+ArrowLeft');
      }
    }
    const read = () => prompt.evaluate((field: HTMLTextAreaElement) => [field.value, field.selectionStart, field.selectionEnd]);
    const expected = await read();
    if (edit === 'selection') expect(expected).toEqual(['abcd', 2, 3]);
    if (edit === 'deletion' || edit === 'composition') expect(expected).toEqual(['', 0, 0]);
    await page.evaluate(() => (window as any).__releaseHub());
    // pressCreation stays busy through linking, titling and any automatic send.
    await expect(busy).not.toHaveAttribute('aria-busy', 'true');
    expect(await page.evaluate(() => (window as any).__hubSends ?? 0)).toBe(0);
    expect(await read()).toEqual(expected);
    await expect(prompt).toBeFocused();
    if (edit === 'composition') await prompt.dispatchEvent('compositionend');
  });
}

test('different Solve actions held during creation never mix links and prompts', async ({ page }) => {
  test.setTimeout(45_000);
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    let body = await response.text();
    body = body.replace(/case ["']create_session["']\s*:\s*\{/, '$& if (!window.__hubCreated) { window.__hubCreated = true; await new Promise(resolve => { window.__releaseHubCreation = resolve; }); }');
    body = body.replace(/case ["']set_task_link["']\s*:\s*\{/, '$& (window.__hubLinks ??= []).push({ sessionId: args.sessionId, number: args.link?.number });');
    body = body.replace(/case ["']send_message["']\s*:\s*\{/, '$& (window.__hubSends ??= []).push({ sessionId: args.sessionId, text: args.text });');
    await route.fulfill({ response, body });
  });
  await openHub(page);
  await tab(page, /Issues/).click();
  await row(page, 128).hover();
  await row(page, 128).getByRole('button', { name: 'Solve', exact: true }).click();
  await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseHubCreation)).toBe('function');
  await row(page, 131).hover();
  await row(page, 131).getByRole('button', { name: 'Solve', exact: true }).click();
  await page.evaluate(() => (window as any).__releaseHubCreation());
  await expect.poll(() => page.evaluate(() => (window as any).__hubSends?.length ?? 0), { timeout: 15_000 }).toBe(2);
  const { links, sends } = await page.evaluate(() => ({ links: (window as any).__hubLinks as { sessionId: string; number: number }[], sends: (window as any).__hubSends as { sessionId: string; text: string }[] }));
  expect(new Set(sends.map(send => send.sessionId)).size).toBe(2);
  for (const number of [128, 131]) {
    const matching = links.filter(link => link.number === number);
    expect(matching).toHaveLength(1);
    const sent = sends.find(send => send.sessionId === matching[0].sessionId);
    expect(sent?.text).toContain(`Fix issue #${number}:`);
    expect(links.filter(link => link.sessionId === matching[0].sessionId)).toHaveLength(1);
  }
});
