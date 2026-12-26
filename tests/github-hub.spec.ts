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
  await openHub(page);
  await tab(page, /Issues/).click();
  await row(page, 128).hover();
  await row(page, 128).getByRole('button', { name: 'Solve' }).click();
  await expectSideThread(page);
  const sent = page.locator('#transcript .user-message').last();
  await expect(sent).toContainText('Fix issue #128: Search index rebuilds on every keystroke');
  await expect(page.locator('#navigation .task-item.selected')).toContainText('Fix #128: Search index rebuilds on every keystroke');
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
  // Chatting continues right there, and Escape closes the panel.
  await page.locator('#prompt').fill('Also add a regression test');
  await page.locator('#prompt').press('Enter');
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

test('Actions show each run’s event, pull request, attempts and duration, filtered by event and pull request', async ({ page }) => {
  await openHub(page);
  await tab(page, /Actions/).click();
  const run = (id: number) => hub(page).locator(`.gh-run[data-gh-run="${id}"]`);
  await expect(run(9087).locator('.gh-event')).toHaveText('Pull request');
  await expect(run(9050).locator('.gh-event')).toHaveText('Push');
  await expect(run(9087).locator('.gh-run-pull')).toHaveText('#124');
  // A fork's branch can make a run relevant, but does not prove the PR or head.
  await expect(run(9118).locator('.gh-run-pull')).toHaveCount(0);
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
  await expect(summary.locator('strong')).toHaveText('2 failed');
  await expect(summary.locator('li')).toHaveCount(2);
  await expect(summary.locator('script')).toHaveCount(0);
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
    const replacedAttempt = run(11, 7, 'passed', head);
    const foreign = run(14, 7, 'passed', null, { repo: 'different/fork' });
    const retargeted = run(15, 7, 'passed', head, { testedSha: oldHead });
    const wrongMerge = run(16, 7, 'passed', head, { testedSha: 'd'.repeat(40) });
    const mergeRef = run(20, 10, 'queued', head, { testedSha: tested });
    const targetRef = run(21, 10, 'passed', head, { testedSha: tested, event: 'pull_request_target' });
    const directTarget = run(22, 10, 'passed', head, { event: 'pull_request_target' });
    const identity1 = run(23, 11, 'passed', head);
    const identity2 = run(23, 12, 'queued', oldHead, { attempt: 2, headRepoId: 'R_conflicting', event: 'push' });
    const rawHint = run(24, 11, 'passed', null, { pulls: [175], associations: [] });
    const wrongHeadRepo = run(17, 7, 'passed', head, { headRepoId: 'R_other' });
    const missingHeadRepo = run(18, 7, 'passed', head, { headRepoId: null });
    const unknownAttempt = run(19, 7, 'passed', head, { attempt: 2, attemptVerified: false });
    let snapshot: unknown = { items: [olderGreen, queued, unverified, otherWorkflow, previousCurrent, replacedAttempt, foreign, retargeted, wrongMerge, mergeRef, targetRef, wrongHeadRepo, missingHeadRepo, unknownAttempt, directTarget, identity1, identity2, rawHint], complete: true };
    let fail = false;
    let failPulls = false;
    let late: ((value: unknown) => void) | undefined;
    let blockOnce = false;
    Object.defineProperty(window, 'actionsEvidenceFixture', { value: {
      resolveLate: () => late?.({ items: [], complete: true }),
      set: (mode: 'prior' | 'incomplete' | 'legacy' | 'failure' | 'late' | 'ambiguous' | 'unpaired' | 'complete') => {
        fail = mode === 'failure';
        failPulls = mode === 'unpaired';
        if (mode === 'late') blockOnce = true;
        if (mode === 'prior') snapshot = { items: [olderGreen, push], complete: true };
        if (mode === 'ambiguous') snapshot = { items: [retargeted, wrongMerge, wrongHeadRepo], complete: true };
        if (mode === 'incomplete' || mode === 'unpaired') snapshot = { items: [previousCurrent], complete: false };
        if (mode === 'complete') snapshot = { items: [previousCurrent], complete: true };
        if (mode === 'legacy') snapshot = [];
      },
    } });
    mountGithubHub(document.querySelector('main'), {
      call: async (command: string) => {
        if (command === 'github_repos') return [{ nameWithOwner: repo, url: '/synthetic', pushedAt: stamp, defaultBranch: 'main' }];
        if (command === 'github_repo_pulls') {
          if (failPulls) throw new Error('synthetic pull-request refresh failure');
          return [pr];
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
  const mode = async (next: 'prior' | 'incomplete' | 'legacy' | 'failure' | 'late' | 'ambiguous' | 'unpaired' | 'complete') => {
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
  for (const id of [15, 16, 17, 18, 19, 21, 22, 23, 24]) await expect(relation(id)).toHaveAttribute('data-gh-run-relation', 'unknown');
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
  await expect(relation(10)).toHaveAttribute('data-gh-run-relation', 'earlier');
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
  await expect(relation(9)).toHaveAttribute('data-gh-run-relation', 'stale');
  await expect(run(9).locator('.gh-status')).toHaveText('Last known: Passed');
  await expect(run(9).locator('.gh-status')).not.toHaveAttribute('data-status', 'passed');
  await expect(relation(10)).toHaveAttribute('data-gh-run-relation', 'stale');
  await expect(run(10).locator('.gh-status')).toHaveText('Last known: Passed');
  await expect(run(10).locator('.gh-status')).not.toHaveAttribute('data-status', 'passed');
  await expect(run(9).getByRole('button', { name: 'Open', exact: true })).toBeVisible();
  await expect(run(10).getByRole('button', { name: 'Open', exact: true })).toBeVisible();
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
  for (const id of [9, 10]) {
    await expect(relation(id)).toHaveAttribute('data-gh-run-relation', 'stale');
    await expect(run(id).locator('.gh-status')).toHaveText('Last known: Passed');
    await expect(run(id).locator('.gh-status')).not.toHaveAttribute('data-status', 'passed');
    await expect(run(id).getByRole('button', { name: 'Open', exact: true })).toBeVisible();
  }
  await mode('complete');
  await expect(relation(9)).toHaveAttribute('data-gh-run-relation', 'current');
  await expect(run(10)).toHaveCount(0);
});
