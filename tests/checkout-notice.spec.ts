import { expect, test, type Page } from '@playwright/test';

const compare = (sessionId: string) => ({ command: 'checkout_delta', args: { projectId: 'project-1', sessionId } });
const search = compare('session-1');
const navigation = compare('session-2');
const calls = (page: Page) => page.evaluate(() => (window as any).__checkout?.calls ?? []);
const notice = (page: Page) => page.locator('#composer [role="status"]').filter({ hasText: 'Checkout' });
const heading = 'Checkout changed since last turn';
const tracked = 'Tracked files changed (metadata only)';

async function installFixture(page: Page, defer = false) {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch(), source = await response.text();
    const marker = /async function invoke\(command, args\) \{/;
    expect(source).toMatch(marker);
    await route.fulfill({ response, body: source.replace(marker, `async function invoke(command, args) {
      const fixture = window.__checkout ??= { calls: [] };
      // Observe turn starts and baseline operations without interfering with idle prewarming.
      if (/checkout|baseline|^(send_message|start_task)$/.test(command))
        fixture.calls.push({ command, args: structuredClone(args) });
      if (command === 'checkout_delta') {
        if (fixture.calls.length === 1) return null;
        if (args.sessionId === 'session-1') return ${defer} ? { commit: false, tracked: true } : null;
        const delta = { commit: true, tracked: true };
        if (${defer}) {
          fixture.response = new Promise(resolve => { fixture.release = () => resolve(delta); });
          return fixture.response;
        }
        return delta;
      }
    `) });
  });
}

async function mount(page: Page, defer = false) {
  await installFixture(page, defer);
  await page.goto('/');
  await expect.poll(() => calls(page)).toEqual([search]);
  const a = page.getByRole('button', { name: /^Refine the navigation\b/ });
  const b = page.getByRole('button', { name: /^Make search feel instant\b/ });
  await a.click();
  await expect.poll(() => calls(page)).toEqual([search, navigation]);
  return { a, b };
}

test('dismissing a checkout notice leaves the same comparison on reopen', async ({ page }) => {
  const { a, b } = await mount(page);
  const both = `${heading} · Commit changed · ${tracked}`;
  await expect(notice(page)).toHaveText(both);
  await page.getByRole('button', { name: 'Dismiss checkout notice' }).click();
  await expect(notice(page)).toHaveCount(0);
  await b.click();
  await expect.poll(() => calls(page)).toEqual([search, navigation, search]);
  await expect(notice(page)).toHaveCount(0);
  await a.click();
  await expect(notice(page)).toHaveText(both);
  expect(await calls(page)).toEqual([search, navigation, search, navigation]);
});

test('a late checkout response cannot replace the current task’s notice', async ({ page }) => {
  const { b } = await mount(page, true);
  await b.click();
  await expect(notice(page)).toHaveText(`${heading} · ${tracked}`);
  const released = await page.evaluate(async () => {
    const fixture = (window as any).__checkout;
    fixture.release();
    return await fixture.response;
  });
  expect(released).toEqual({ commit: true, tracked: true });
  await expect(notice(page)).toHaveText(`${heading} · ${tracked}`);
  // The stale generation skips its own render. Rebuild from the current notice state.
  const replaced = await notice(page).evaluate(old => {
    window.dispatchEvent(new Event('pandacode-github-change'));
    return !old.isConnected;
  });
  expect(replaced).toBe(true);
  await expect(notice(page)).toHaveText(`${heading} · ${tracked}`);
  expect(await calls(page)).toEqual([search, navigation, search]);
});


test('switching tasks during the deferred module load only compares the current checkout', async ({ page }) => {
  await installFixture(page);
  let started!: () => void, resume!: () => void;
  const requested = new Promise<void>(resolve => { started = resolve; });
  const released = new Promise<void>(resolve => { resume = resolve; });
  await page.route('**/src/checkout-notice.ts*', async route => {
    started();
    await released;
    await route.continue();
  });
  await page.goto('/');
  await requested;
  const received = page.waitForResponse(response => response.url().includes('/src/checkout-notice.ts') && response.ok());
  const a = page.getByRole('button', { name: /^Refine the navigation\b/ });
  const b = page.getByRole('button', { name: /^Make search feel instant\b/ });
  try {
    expect(await calls(page)).toEqual([]);
    await a.click();
    await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', 'session-2');
  } finally { resume(); }
  await received;
  await expect.poll(() => calls(page)).toEqual([navigation]);
  await b.click();
  await expect.poll(() => calls(page)).toEqual([navigation, search]);
  await a.click();
  await expect(notice(page)).toHaveText(`${heading} · Commit changed · ${tracked}`);
  expect(await calls(page)).toEqual([navigation, search, navigation]);
});
