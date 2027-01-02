import { expect, test, type Page } from '@playwright/test';
import { exposePreviewMessages, pairs, settled } from './transcript-fixtures';

const sid = 'session-2';
const row = (page: Page, n: number) => page.locator(`#transcript .user-message[data-message-id="${100000 + n}"]`);
async function outline(page: Page) {
  await page.locator('#task-menu-trigger').click();
  await page.getByRole('menuitem', { name: 'Prompt outline', exact: true }).click();
  const menu = page.getByRole('menu', { name: 'Prompt outline' });
  await expect(menu.getByRole('menuitem')).toHaveCount(80);
  return menu;
}
test.beforeEach(async ({ page }) => {
  const history = pairs(80, sid);
  history[2].content = '\n\nAttached image: private.png';
  history[4].content += '\n\nScheduled wake-up (PandaCode scheduler)\nprivate trace';
  await exposePreviewMessages(page, { [sid]: history }, `
    if (command === 'prompt_outline' && window.__outlineReads) window.__outlineReads.push(args.sessionId);
    if (window.__historyReads && args.sessionId === 'session-2') {
      if (command === 'get_messages') {
        window.__historyReads.push('page:' + args.beforeId);
        if (window.__holdPage) await holdUntil('Page');
      }
      if (command === 'prompt_window') {
        window.__historyReads.push(args.messageId);
        if (window.__holdPrompt && args.messageId === 100000)
          await new Promise(resolve => window.__releasePrompt = resolve);
      }
    }
  `);
  await page.goto('/');
  await page.locator('.task-item[data-id="session-2"]').click();
  await expect(row(page, 158)).toBeInViewport();
  await settled(page);
  await page.evaluate(() => { (window as any).__historyReads = []; (window as any).__outlineReads = []; });
});
const reads = (page: Page) => page.evaluate(() => (window as any).__historyReads);

test('keyboard jumps use saved IDs, leave the reader in place and keep latest and Find', async ({ page }) => {
  await expect(row(page, 0)).toHaveCount(0);
  const menu = await outline(page);
  await expect(menu).not.toContainText('private');
  await expect(menu.getByRole('menuitem', { name: 'Untitled prompt' })).toHaveCount(1);
  await page.keyboard.press('End');
  await expect(menu.getByRole('menuitem', { name: 'Message 158' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(menu).toBeHidden();
  await expect(row(page, 158)).toBeFocused();
  expect(await reads(page)).toEqual([]);
  await outline(page);
  await page.keyboard.press('Home');
  await page.keyboard.press('Enter');
  await expect(row(page, 0)).toBeInViewport();
  await expect(row(page, 0)).toBeFocused();
  await settled(page);
  expect(await reads(page)).toEqual([100000]);
  await page.evaluate(() => (window as any).__previewEmit('agent-event', { sessionId: 'session-2', kind: 'text', text: 'Incoming reply' }));
  await expect(page.locator('#stream-region')).toContainText('Incoming reply');
  await expect(row(page, 0)).toBeInViewport();
  await page.locator('[data-scroll-action="latest"]').click();
  await expect(row(page, 158)).toBeInViewport();
  await page.keyboard.press('ControlOrMeta+f');
  await page.locator('.thread-find input').fill('Message 158');
  await expect(page.locator('.thread-find-count')).toHaveText('1 of 1');
  await expect(row(page, 0)).toHaveCount(0);
});

for (const next of ['switch', '158', '040']) test(`late window loses to ${next}`, async ({ page }) => {
  await page.evaluate(() => { (window as any).__holdPrompt = true; });
  await (await outline(page)).getByText('Message 000').click();
  await expect.poll(() => reads(page)).toEqual([100000]);
  if (next === 'switch') await page.locator('.task-item[data-id="session-1"]').click();
  else {
    await (await outline(page)).getByText('Message ' + next).click();
    await expect(row(page, Number(next))).toBeInViewport();
  }
  await page.evaluate(() => (window as any).__releasePrompt());
  await settled(page);
  await expect(row(page, 0)).toHaveCount(0);
  if (next === 'switch') await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-1');
  else {
    await expect(row(page, Number(next))).toBeInViewport();
    expect(await reads(page)).toEqual(next === '158' ? [100000] : [100000, 100040]);
  }
});

test('switching tasks during lazy outline loading does not request the old list', async ({ page }) => {
  let started!: () => void, resume!: () => void;
  const requested = new Promise<void>(resolve => { started = resolve; });
  const release = new Promise<void>(resolve => { resume = resolve; });
  await page.route('**/src/prompt-outline.ts*', async route => {
    started();
    await release;
    await route.continue();
  });
  await page.locator('#task-menu-trigger').click();
  await page.getByRole('menuitem', { name: 'Prompt outline', exact: true }).click();
  await requested;
  const received = page.waitForResponse(response => response.url().includes('/src/prompt-outline.ts') && response.ok());
  try {
    await page.locator('.task-item[data-id="session-1"]').click();
    await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-1');
  } finally { resume(); }
  await received;
  await settled(page);
  await expect(page.getByRole('menu', { name: 'Prompt outline' })).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__outlineReads)).toEqual([]);
  await page.locator('.task-item[data-id="session-2"]').click();
  await outline(page);
  expect(await page.evaluate(() => (window as any).__outlineReads)).toEqual([sid]);
});

test('deleted target is recoverable', async ({ page }) => {
  const menu = await outline(page);
  await page.evaluate(() => (window as any).__previewMessages['session-2'].shift());
  await menu.getByText('Message 000').click();
  await expect(page.getByText('Prompt unavailable')).toBeVisible();
  await expect(row(page, 158)).toBeInViewport();
});

test('ordinary upward paging continues above the historical window', async ({ page }) => {
  await (await outline(page)).getByText('Message 040').click();
  await expect(row(page, 40)).toBeFocused();
  await settled(page);
  expect(await reads(page)).toEqual([100040]);
  await page.locator('#transcript').evaluate(node => {
    node.scrollTop = 0;
    node.dispatchEvent(new WheelEvent('wheel', { deltaY: -100 }));
  });
  await expect(row(page, 0)).toHaveCount(1);
  await settled(page);
  expect(await reads(page)).toEqual([100040, 'page:100028']);
  await expect(row(page, 28)).toHaveCount(1);
  await page.locator('[data-scroll-action="latest"]').click();
  await expect(row(page, 158)).toBeInViewport();
  await expect(row(page, 0)).toHaveCount(0);
});

test('a pending older page joins below the jump and Find navigates unique matches', async ({ page }) => {
  await page.evaluate(() => {
    const w = window as any;
    w.__holdPage = true;
    for (const n of [40, 50]) w.__previewMessages['session-2'][n].content += ' find-marker';
  });
  await page.locator('[data-scroll-action="earlier"]').click();
  await page.waitForFunction(() => !!(window as any).__releasePage);
  await (await outline(page)).getByText('Message 040').click();
  await expect(row(page, 40)).toBeFocused();
  await page.evaluate(() => (window as any).__releasePage());
  await expect(page.locator('#transcript')).not.toHaveAttribute('aria-busy', 'true');
  await settled(page);
  await expect(row(page, 40)).toBeInViewport();
  await page.keyboard.press('ControlOrMeta+f');
  expect(await reads(page)).toEqual(['page:100110', 100040]);
  const input = page.locator('.thread-find input');
  await input.fill('Message 040');
  const current = () => page.evaluate(() => {
    const range = (CSS.highlights.get('thread-find-current') as any)?.values().next().value as Range | undefined;
    return range?.startContainer.parentElement?.closest('[data-message-id]')?.getAttribute('data-message-id');
  });
  await expect.poll(current).toBe('100040');
  await input.fill('find-marker');
  await expect(page.locator('.thread-find-count')).toHaveText('1 of 2');
  await expect.poll(current).toBe('100040');
  await input.press('Enter');
  await expect.poll(current).toBe('100050');
  await expect(row(page, 50)).toBeInViewport();
  await input.press('Shift+Enter');
  await expect.poll(current).toBe('100040');
  await input.fill('Message 054');
  await expect.poll(current).toBe('100054');
  await expect(row(page, 54)).toBeInViewport();
  await expect(row(page, 40)).toHaveCount(1);
  await expect(row(page, 50)).toHaveCount(1);
});
