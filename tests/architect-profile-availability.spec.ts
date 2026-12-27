import { expect, test, type Page } from '@playwright/test';
import type { ModelSelection } from '../src/architect-types';
import type { Provider } from '../src/types';

const savedModelId = 'architect-profile-availability-model';
const savedSelection: ModelSelection = { provider: 'claude', model: savedModelId };

function syntheticProvider(installed: boolean, models: Provider['models'] = []): Provider {
  return {
    id: 'claude',
    name: 'Claude Code',
    installed,
    path: null,
    version: '',
    models,
  };
}

async function blockExternalRequests(page: Page): Promise<string[]> {
  const externalCalls: string[] = [];
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.protocol === 'http:' && ['localhost', '127.0.0.1'].includes(url.hostname)) {
      return route.continue();
    }
    externalCalls.push(url.href);
    return route.abort();
  });
  return externalCalls;
}

async function renderSelection(page: Page, providers: readonly Provider[]) {
  const before = { ...savedSelection };
  await page.route('**/architect-profile-availability-fixture', route => route.fulfill({contentType: 'text/html', body: '<main id="architect-profile-availability-saved-model"></main>'}));
  await page.goto('/architect-profile-availability-fixture');
  const returned = await page.evaluate(async ({ selection, providers }) => {
    const modulePath = '/src/architect-view-catalog.ts';
    const { modelMarkup } = await import(modulePath);
    document.querySelector('#architect-profile-availability-saved-model')!.innerHTML = modelMarkup(selection, providers);
    return selection;
  }, { selection: savedSelection, providers });
  expect(returned).toEqual(before);
  const display = page.locator('#architect-profile-availability-saved-model');
  await expect(display).toBeVisible();
  expect(savedSelection).toEqual(before);
  return display;
}

test('an explicitly uninstalled harness keeps the saved model identity and says it is not installed', async ({ page }) => {
  const externalCalls = await blockExternalRequests(page);
  const display = await renderSelection(page, [syntheticProvider(false)]);

  await expect(display).toContainText(savedModelId);
  await expect(display).toContainText('Harness not installed');
  expect(externalCalls).toEqual([]);
});

test('an absent harness keeps the saved model identity and marks availability unknown', async ({ page }) => {
  const externalCalls = await blockExternalRequests(page);
  const display = await renderSelection(page, []);

  await expect(display).toContainText(savedModelId);
  await expect(display).toContainText('Harness availability unknown');
  expect(externalCalls).toEqual([]);
});

test('an installed harness keeps the existing display without an availability warning', async ({ page }) => {
  const externalCalls = await blockExternalRequests(page);
  const display = await renderSelection(page, [syntheticProvider(true, [
    { id: savedModelId, name: savedModelId, description: 'Fictional test model' },
  ])]);

  await expect(display).toContainText(savedModelId);
  await expect(display).not.toContainText('Harness not installed');
  await expect(display).not.toContainText('Harness availability unknown');
  expect(externalCalls).toEqual([]);
});

test('the unavailable warning remains fully visible inside a narrow inert profile control', async ({ page }) => {
  const externalCalls = await blockExternalRequests(page);
  await renderSelection(page, [syntheticProvider(false)]);
  const bounds = await page.evaluate(async () => {
    const cssPath = '/src/architect.css?raw';
    const { default: css } = await import(cssPath);
    const style = document.createElement('style');
    style.textContent = css + ':root { --type-body:14px; --type-meta:12px; } .provider-small { width:18px; flex-shrink:0; } .provider-small svg { width:18px; }';
    document.head.append(style);
    const host = document.querySelector<HTMLElement>('#architect-profile-availability-saved-model')!;
    host.style.width = '220px';
    const control = document.createElement('button');
    control.type = 'button';
    control.className = 'architect-model';
    control.innerHTML = host.innerHTML;
    host.replaceChildren(control);
    const warning = [...control.querySelectorAll('small')].find(node => node.textContent?.includes('Harness not installed'))!;
    const range = document.createRange();
    range.selectNodeContents(warning);
    const clip = warning.parentElement!.getBoundingClientRect();
    const textRects = [...range.getClientRects()];
    return { allVisible: textRects.every(rect => rect.left >= clip.left - 1 && rect.right <= clip.right + 1), rectCount: textRects.length };
  });
  expect(bounds.rectCount).toBeGreaterThan(0);
  expect(bounds.allVisible).toBe(true);
  expect(externalCalls).toEqual([]);
});
