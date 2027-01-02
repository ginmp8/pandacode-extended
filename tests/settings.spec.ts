import { showHarness } from './model-picker-helper';
import { expect, test, type Locator, type Page } from '@playwright/test';

// Settings is a full page (a region over the workspace) with a vertical list of groups.
// Existing settings tests were split into tests/settings/*.spec.ts; this file keeps the
// additional Settings tests added on main (Solid surfaces, Reduce animations, Tool health).
const dialog = (page: Page) => page.getByRole('region', { name: 'Settings', exact: true });
const tab = (page: Page, name: string) => dialog(page).getByRole('tab', { name, exact: true });
const panel = (page: Page, name: string) => dialog(page).getByRole('tabpanel', { name, exact: true });
const back = (page: Page) => dialog(page).getByRole('button', { name: 'Back to the workspace', exact: true });
const GROUPS = ['Recommended', 'General', 'Notifications', 'Appearance', 'Voice', 'Agents', 'Local Models', 'Schedules', 'Tools', 'Feature controls', 'Git', 'Connections', 'About'];
const FIRST: Record<string,string> = { Agents: 'Harnesses', Tools: 'Add-ons', Connections: 'Cloud sandboxes' };
const prompt = (page: Page) => page.getByRole('textbox', { name: 'Message your coding agent' });
const tokenColor = (target: Locator, token: string) => target.evaluate((node, token) => {
  const probe = document.createElement('span');
  probe.style.color = `var(${token})`;
  node.append(probe);
  const color = getComputedStyle(probe).color;
  probe.remove();
  return color;
}, token);

test('reading width and still sky preferences survive reloads', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await tab(page, 'Appearance').click();
  const appearance = panel(page, 'Appearance');
  const wide = appearance.getByRole('button', { name: 'Wide', exact: true });
  const still = appearance.getByRole('checkbox', { name: 'Still sky', exact: true });
  await wide.click();
  await expect(wide).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('html')).toHaveAttribute('data-reading-width', 'wide');
  await still.check();
  await expect.poll(() => page.evaluate(() => localStorage.getItem('pandacode.sky.still'))).toBe('1');
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-reading-width', 'wide');
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await tab(page, 'Appearance').click();
  await expect(wide).toHaveAttribute('aria-pressed', 'true');
  await expect(still).toBeChecked();
  await appearance.getByRole('button', { name: 'Comfortable', exact: true }).click();
  await still.uncheck();
  await expect(page.locator('html')).not.toHaveAttribute('data-reading-width', /.+/);
  await expect.poll(() => page.evaluate(() => localStorage.getItem('pandacode.sky.still'))).toBeNull();
});

test('open Settings paints nothing of the workspace underneath and takes it out of the tab order', async ({ page }) => {
  await page.goto('/?sections');
  await expect(page.locator('#navigation .task-item.selected')).toHaveCount(1);
  await page.evaluate(() => document.querySelector('.sidebar')!.insertAdjacentHTML('beforeend', '<div class="folder-row"><button type="button" class="folder-heading" aria-expanded="false">Orbit<span class="folder-count">3</span></button></div>'));
  const shown = (selector: string) => page.evaluate(selector => [...document.querySelectorAll(selector)].filter(el => el.checkVisibility({ opacityProperty: true, visibilityProperty: true })).length, selector);
  const panes = '.workspace>:is(.sidebar,.main-pane,.inspector,.sidebar-resize-handle)';
  const painted = () => page.evaluate(panes => [...document.querySelectorAll(panes)].flatMap(pane => [pane, ...pane.querySelectorAll('*')])
    .filter(el => el.checkVisibility({ opacityProperty: true, visibilityProperty: true })).map(el => `${el.tagName.toLowerCase()}.${[...el.classList].join('.')}`), panes);
  const inert = () => page.evaluate(panes => [...document.querySelectorAll<HTMLElement>(`${panes},.sidebar-resize-handle`)].map(pane => pane.closest('[inert]') !== null), panes);
  expect(await shown('.sidebar .task-age')).toBeGreaterThan(0);
  expect(await shown('.folder-count')).toBe(1);
  expect(await inert()).toEqual([false, false, false, false]);

  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await expect(dialog(page)).toBeVisible();
  await expect.poll(painted).toEqual([]);
  expect(await inert()).toEqual([true, true, true, true]);

  await back(page).click();
  await expect(dialog(page)).toBeHidden();
  expect(await inert()).toEqual([false, false, false, false]);
  await expect.poll(() => shown('.sidebar .task-age')).toBeGreaterThan(0);
  expect(await shown('.folder-count')).toBe(1);
  await expect(page.locator('.sidebar')).toBeVisible();
});

test('solid surfaces stops the sky, removes menu glass, and persists across reloads', async ({ page }, testInfo) => {
  await page.goto('/');
  const workspace = page.locator('.workspace');
  const sky = page.locator('.main-pane > .thread-sky');
  await expect(workspace).toHaveAttribute('data-scene', 'sky');
  await expect(sky).toBeVisible();

  await page.evaluate(async () => {
    const { initializeNativeAppearance } = await import('/src/appearance.ts');
    initializeNativeAppearance(async ({ reducedTransparency }) => ({
      platform: 'macos', material: reducedTransparency ? 'solid' : 'liquidGlass',
    }));
  });
  await expect(page.locator('html')).toHaveAttribute('data-native-material', 'liquidGlass');
  const openAppearance = async () => {
    await page.getByRole('button', { name: 'Settings', exact: true }).click();
    await tab(page, 'Appearance').click();
  };
  await openAppearance();
  const solid = panel(page, 'Appearance').getByRole('checkbox', { name: 'Solid surfaces', exact: true });
  await expect(solid).not.toBeChecked();
  await solid.focus();
  await page.keyboard.press('Space');
  await expect(solid).toBeChecked();
  await expect(page.locator('html')).toHaveAttribute('data-native-material', 'solid');
  await expect(workspace).not.toHaveAttribute('data-scene', /.+/);
  await expect(sky).toBeHidden();
  await page.screenshot({ path: testInfo.outputPath('solid-surfaces.png'), animations: 'disabled' });
  await back(page).click();

  await page.getByRole('button', { name: 'Filter projects', exact: true }).click();
  const menu = page.getByRole('dialog', { name: 'Filter projects', exact: true });
  await expect(menu).toHaveCSS('backdrop-filter', 'none');
  await expect(menu).toHaveCSS('background-color', await tokenColor(menu, '--panel'));
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 640, height: 900 });
  const dock = page.locator('#action-dock');
  await expect(dock).toBeVisible();
  await expect(dock).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await page.emulateMedia({ contrast: 'more' });
  await expect(dock).toHaveCSS('background-color', await tokenColor(dock, '--bg'));
  await page.emulateMedia({ contrast: null });
  await page.setViewportSize({ width: 1440, height: 940 });
  await page.reload();
  await expect(sky).toBeHidden();
  await expect(workspace).not.toHaveAttribute('data-scene', /.+/);
  await openAppearance();
  await expect(solid).toBeChecked();
  await solid.uncheck();
  await expect(workspace).toHaveAttribute('data-scene', 'sky');
});

test('reduce animations stops CSS motion, persists across reloads, and turns back off', async ({ page }) => {
  await page.goto('/');
  // Its own animation and transition: the switch's rules are !important, so they have to win.
  const probe = () => page.evaluate(() => {
    if (!document.querySelector('#motion-probe')) {
      const style = document.createElement('style');
      style.textContent = '@keyframes motion-probe{to{transform:rotate(360deg)}}#motion-probe{animation:motion-probe 1s linear infinite;transition:opacity 200ms}';
      document.head.append(style);
      const node = document.createElement('div');
      node.id = 'motion-probe';
      document.body.append(node);
    }
    const computed = getComputedStyle(document.querySelector('#motion-probe')!);
    return [computed.animationName, computed.transitionDuration];
  });
  expect(await probe()).toEqual(['motion-probe', '0.2s']);

  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await tab(page, 'Appearance').click();
  const reduce = panel(page, 'Appearance').getByRole('checkbox', { name: 'Reduce animations', exact: true });
  await expect(reduce).not.toBeChecked();
  await reduce.check();
  await expect(page.locator('html')).toHaveAttribute('data-reduce-motion', '');
  expect(await page.evaluate(() => localStorage.getItem('pandacode.reduceMotion'))).toBe('1');
  expect(await probe()).toEqual(['none', '0s']);

  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-reduce-motion', '');
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await tab(page, 'Appearance').click();
  const saved = panel(page, 'Appearance').getByRole('checkbox', { name: 'Reduce animations', exact: true });
  await expect(saved).toBeChecked();
  await saved.uncheck();
  await expect(page.locator('html')).not.toHaveAttribute('data-reduce-motion');
  expect(await page.evaluate(() => localStorage.getItem('pandacode.reduceMotion'))).toBeNull();
  expect(await probe()).toEqual(['motion-probe', '0.2s']);
});

test('solid surfaces: the app menu checkbox turns it off, clears the saved key, and tells the native window', async ({ page }) => {
  await page.addInitScript(() => { if (!sessionStorage.getItem('seeded')) { localStorage.setItem('pandacode.solidSurfaces', '1'); sessionStorage.setItem('seeded', '1'); } });
  await page.goto('/');
  const html = page.locator('html'), sky = page.locator('.main-pane > .thread-sky');
  await expect(html).toHaveAttribute('data-solid-surfaces', '');
  await expect(sky).toBeHidden();
  await page.evaluate(async () => {
    const { initializeNativeAppearance } = await import('/src/appearance.ts');
    const w = window as any;
    w.__nativeSolid = [];
    initializeNativeAppearance(async ({ reducedTransparency, solidSurfaces }) => {
      w.__nativeSolid.push(solidSurfaces);
      return { platform: 'macos', material: reducedTransparency ? 'solid' : 'liquidGlass' };
    });
  });
  await expect.poll(() => page.evaluate(() => (window as any).__nativeSolid.at(-1))).toBe(true);
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await tab(page, 'Appearance').click();
  const solid = panel(page, 'Appearance').getByRole('checkbox', { name: 'Solid surfaces', exact: true });
  await expect(solid).toBeChecked();
  await expect(panel(page, 'Appearance')).toContainText('Faster on slower computers');

  // app_menu.rs emits this when the checkbox is clicked, even while the page cannot be read (#556).
  await page.evaluate(() => (window as any).__previewEmit('app-menu://solid-surfaces', { enabled: false }));
  await expect(html).not.toHaveAttribute('data-solid-surfaces');
  expect(await page.evaluate(() => localStorage.getItem('pandacode.solidSurfaces'))).toBeNull();
  await expect(solid).not.toBeChecked();
  await expect(html).toHaveAttribute('data-native-material', 'liquidGlass');
  await expect.poll(() => page.evaluate(() => (window as any).__nativeSolid.at(-1))).toBe(false);
  await page.reload();
  await expect(html).not.toHaveAttribute('data-solid-surfaces');
  await expect(page.locator('.workspace')).toHaveAttribute('data-scene', 'sky');
});

const providerCalls = (page: Page) => page.evaluate(() => (window as any).__settingsProviders.calls);

for (const theme of ['dark', 'light']) for (const { width, scale } of [{ width: 460, scale: 1.4 }, { width: 540, scale: 1.6 }, { width: 1100, scale: 1 }]) {
  test(`settings organization keeps full Agents tabs readable at ${width}px ${scale * 100}% ${theme}`, async ({ page }, testInfo) => {
    await page.setViewportSize({ width, height: 740 });
    await page.addInitScript(({ theme, scale }) => {
      localStorage.setItem('pandacode.theme', theme);
      localStorage.setItem('pandacode.uiScale', String(scale));
    }, { theme, scale });
    await open(page);
    await settings(page);
    await tab(page, 'Agents').click();
    await tab(page, 'Providers').click();
    const track = dialog(page).getByRole('tablist', { name: 'Agents', exact: true });
    await expect(page.getByRole('region', { name: 'Claude Code accounts', exact: true })).toBeVisible();
    const rows: number[] = [];
    for (const name of ['Harnesses', 'Providers', 'Agent teams', 'Model routing']) {
      const button = track.getByRole('tab', { name, exact: true });
      const text = await button.evaluate(button => {
        const range = document.createRange(); range.selectNodeContents(button);
        const glyphs = range.getBoundingClientRect(), bounds = button.getBoundingClientRect();
        return { left: glyphs.left - bounds.left, right: bounds.right - glyphs.right, width: glyphs.width, top: bounds.top };
      });
      expect(text.width, name).toBeGreaterThan(40);
      expect(text.left, `${name} left inset`).toBeGreaterThanOrEqual(8);
      expect(text.right, `${name} right inset`).toBeGreaterThanOrEqual(8);
      rows.push(text.top);
    }
    if (width === 1100) expect(Math.max(...rows) - Math.min(...rows)).toBeLessThan(1);
    for (const reducedMotion of ['no-preference', 'reduce'] as const) {
      await page.emulateMedia({ reducedMotion });
      await tab(page, 'Providers').focus();
      for (const [key, name] of [['ArrowRight', 'Agent teams'], ['End', 'Model routing'], ['Home', 'Harnesses'], ['ArrowRight', 'Providers']]) {
        await page.keyboard.press(key);
        const selected = track.getByRole('tab', { name, exact: true });
        await expect(selected).toBeFocused();
        await expect(selected).toHaveAttribute('aria-selected', 'true');
        const bounds = await selected.boundingBox();
        expect(bounds!.x).toBeGreaterThanOrEqual(0);
        expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width);
        await expect.poll(() => track.evaluate(track => {
          const selected = track.querySelector('[aria-selected="true"]')!.getBoundingClientRect();
          const thumb = track.querySelector('.segment-thumb')!.getBoundingClientRect();
          return Math.max(Math.abs(selected.x - thumb.x), Math.abs(selected.y - thumb.y), Math.abs(selected.width - thumb.width));
        })).toBeLessThan(1.1);
      }
    }
    await page.screenshot({ path: testInfo.outputPath('agents-providers.png') });
    expect(await page.locator('.settings-content').evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    expect(await page.evaluate(() => document.scrollingElement!.scrollLeft)).toBe(0);
  });
}

for (const theme of ['dark', 'light']) test(`settings organization separates the account hint from its inner card at 140% ${theme}`, async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 1100, height: 740 });
  await page.addInitScript(theme => {
    localStorage.setItem('pandacode.theme', theme);
    localStorage.setItem('pandacode.uiScale', '1.4');
  }, theme);
  await open(page);
  await settings(page);
  await tab(page, 'Agents').click();
  await tab(page, 'Providers').click();
  const pool = page.getByRole('region', { name: 'Claude Code accounts', exact: true });
  await expect(pool.locator('.account-pool-hint')).toBeVisible();
  const gap = await pool.evaluate(pool => {
    const hint = pool.querySelector('.account-pool-hint')!.getBoundingClientRect();
    const inner = getComputedStyle(pool, '::before'), style = getComputedStyle(pool);
    // Absolute grid children use their grid area as the containing block.
    const gridOffset = inner.gridRowStart === 'auto' ? 0 : parseFloat(style.borderTopWidth) + parseFloat(style.paddingTop)
      + style.gridTemplateRows.split(' ').slice(0, Number(inner.gridRowStart) - 1).reduce((sum, size) => sum + parseFloat(size), 0);
    return pool.getBoundingClientRect().top + gridOffset + parseFloat(inner.top) - hint.bottom;
  });
  await page.screenshot({ path: testInfo.outputPath('account-heading.png') });
  expect(gap).toBeGreaterThanOrEqual(8);
});

test('settings organization keeps long default model names clear of labels', async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem('pandacode.defaultProvider', 'claude');
    localStorage.setItem('pandacode.defaultModel.claude', 'custom-provider/model-' + 'x'.repeat(160));
  });
  await open(page);
  await settings(page);
  await tab(page, 'Agents').click();
  const model = page.getByRole('button', { name: 'Default model for new tasks', exact: true });
  for (const width of [1440, 900]) {
    await page.setViewportSize({ width, height: 940 });
    const label = (await model.locator('..').locator('strong').boundingBox())!;
    const button = (await model.boundingBox())!;
    expect(label.width).toBeGreaterThan(60);
    expect(label.x + label.width + 8).toBeLessThanOrEqual(button.x);
    expect(button.x + button.width).toBeLessThanOrEqual(width);
  }
});

test('settings organization selects the default provider and model without changing the current task', async ({ page }) => {
  // Multi-stage functional scenario (including reload/catalog discovery); retain the default per-assertion timeout.
  test.setTimeout(60_000);
  await open(page);
  const selected = await page.locator('.task-item.selected').getAttribute('data-id');
  const currentModel = await page.locator('#model-picker-trigger').textContent();
  await prompt(page).fill('Keep this draft while selecting defaults.');
  await settings(page);
  await tab(page, 'Agents').click();
  await page.getByRole('button', { name: 'Default agent for new tasks', exact: true }).click();
  await page.getByRole('dialog', { name: 'Default agent', exact: true }).getByRole('menuitemradio', { name: 'Claude Code', exact: true }).click();
  const model = page.getByRole('button', { name: 'Default model for new tasks', exact: true });
  await model.click();
  await showHarness(page, 'claude');
  await page.locator('.model-menu-option[data-provider="claude"][data-model="opus"]').click();
  await expect(model).toContainText('Opus');
  await back(page).click();
  await expect(page.locator('.task-item.selected')).toHaveAttribute('data-id', selected!);
  await expect(page.locator('#model-picker-trigger')).toHaveText(currentModel!);
  await expect(prompt(page)).toHaveValue('Keep this draft while selecting defaults.');
  await page.locator('.new-task-button').click();
  await expect(page.locator('#model-picker-trigger')).toContainText('Opus');
  await expect(page.locator('#model-picker-trigger .provider-logo[data-provider="claude"]')).toBeVisible();
  await page.locator('#model-picker-trigger').click();
  await showHarness(page, 'codex');
  await page.locator('.model-menu-option[data-provider="codex"][data-model="default"]').click();
  await page.locator('.new-task-button').click();
  await expect(page.locator('#model-picker-trigger')).toContainText('Opus');
  await expect(page.locator('#model-picker-trigger .provider-logo[data-provider="claude"]')).toBeVisible();
  await page.reload();
  await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
  await expect(prompt(page)).toBeEnabled();
  await settings(page);
  await tab(page, 'Agents').click();
  await expect(model).toContainText('Opus');
  await page.getByRole('button', { name: 'Default agent for new tasks', exact: true }).click();
  await page.getByRole('dialog', { name: 'Default agent', exact: true }).getByRole('menuitemradio', { name: 'Kimi Code', exact: true }).click();
  await expect(model).not.toContainText('Opus');
});

test('settings organization disables a harness whose default model catalog failed and recovers', async ({ page }) => {
  await open(page);
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const source = await response.text();
    await route.fulfill({ response, body: source.replace(/switch\s*\(command\)\s*\{/, `
      if (command === 'list_provider_models' && args.provider === 'claude' && !window.__allowDefaultModels) throw new Error('Catalog unavailable');
      switch (command) {
    `) });
  });
  await page.reload();
  await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
  await expect(prompt(page)).toBeEnabled();
  await settings(page);
  await tab(page, 'Agents').click();
  const model = page.getByRole('button', { name: 'Default model for new tasks', exact: true });
  await model.click();
  const picker = page.getByRole('dialog', { name: 'Harness and model', exact: true });
  await showHarness(page, 'claude');
  await expect(picker.locator('[data-tip="Catalog unavailable"]').first()).toBeAttached();
  await expect(picker.locator('.model-menu-option[data-provider="claude"]').first()).toBeDisabled();
  await page.keyboard.press('Escape');
  await page.evaluate(() => { (window as any).__allowDefaultModels = true; });
  await model.click();
  await showHarness(page, 'claude');
  await expect(picker.locator('.model-menu-option[data-provider="claude"][data-model="opus"]')).toBeEnabled();
  await expect(picker.locator('[data-tip="Catalog unavailable"]')).toHaveCount(0);
});

async function open(page: Page): Promise<void> {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const source = await response.text();
    const marker = /switch\s*\(command\)\s*\{/;
    expect(source).toMatch(marker);
    await route.fulfill({ response, body: source.replace(marker, `
      window.__settingsProviders ??= { calls: 0, hold: false, pending: false };
      window.__settingsSupport ??= { calls: 0, fail: false };
      if (command === 'support_details') {
        window.__settingsSupport.calls++;
        if (window.__settingsSupport.fail) throw new Error('Support details unavailable');
      }
      if (command === 'list_providers') {
        const request = window.__settingsProviders;
        request.calls++;
        if (request.hold) {
          request.pending = true;
          await new Promise(resolve => request.release = resolve);
          request.pending = false;
        }
      }
      switch (command) {
    `) });
  });
  await page.goto('/', { waitUntil: 'domcontentloaded' });
  await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
  await expect(prompt(page)).toBeEnabled();
  await expect(page.locator('.task-item.selected')).toHaveCount(1);
}

test('support details are loaded on demand and copied only by the customer', async ({ page }) => {
  await page.addInitScript(() => {
    (window as any).__supportCopies = [];
    Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text: string) => { (window as any).__supportCopies.push(text); } }, configurable: true });
  });
  await open(page);
  await settings(page);
  await tab(page, 'About').click();
  expect(await page.evaluate(() => (window as any).__settingsSupport.calls)).toBe(0);
  const details = page.locator('.support-details');
  await expect(details.getByRole('textbox')).toBeHidden();
  await details.locator('summary').click();
  const expected = 'PandaCode: Preview\nPlatform: Browser preview\nArchitecture: Not reported';
  await expect(details.getByRole('textbox')).toHaveValue(expected);
  expect(await page.evaluate(() => (window as any).__supportCopies)).toEqual([]);
  await details.getByRole('button', { name: 'Copy app details' }).click();
  await expect(details.getByRole('status')).toContainText('App details copied');
  expect(await page.evaluate(() => (window as any).__supportCopies)).toEqual([expected]);
  await details.locator('summary').click();
  await details.locator('summary').click();
  expect(await page.evaluate(() => (window as any).__settingsSupport.calls)).toBe(1);
});

test('support details recover from a fetch error and offer manual copying when clipboard access fails', async ({ page }) => {
  await page.addInitScript(() => Object.defineProperty(navigator, 'clipboard', { value: { writeText: async () => { throw new Error('Clipboard denied'); } }, configurable: true }));
  await open(page);
  await settings(page);
  await tab(page, 'About').click();
  await page.evaluate(() => { (window as any).__settingsSupport.fail = true; });
  const details = page.locator('.support-details');
  await details.locator('summary').click();
  await expect(details.getByRole('status')).toHaveText('Could not load app details.');
  await expect(details.getByRole('button', { name: 'Copy app details' })).toBeDisabled();
  await page.evaluate(() => { (window as any).__settingsSupport.fail = false; });
  await details.getByRole('button', { name: 'Try again' }).click();
  await details.getByRole('button', { name: 'Copy app details' }).click();
  await expect(details.getByRole('status')).toHaveText('Copy the selected app details using your keyboard.');
  await expect(details.getByRole('textbox')).toBeFocused();
  expect(await details.getByRole('textbox').evaluate((node: HTMLTextAreaElement) => node.selectionStart === 0 && node.selectionEnd === node.value.length)).toBe(true);
});

async function settings(page: Page): Promise<void> {
  await page.keyboard.press('Meta+,');
  await expect(dialog(page).getByRole('heading', { name: 'Settings', exact: true })).toBeVisible();
  await expect(tab(page, 'Recommended')).toHaveAttribute('aria-selected', 'true');
  await expect(tab(page, 'Recommended')).toBeFocused();
}

for (const pending of [false, true]) {
  test(`settings organization refreshes models for an unchanged executable with ${pending ? 'an older request still pending' : 'a cached catalog'}`, async ({ page }) => {
    // Multi-stage functional scenario (including reload/catalog discovery); retain the default per-assertion timeout.
    test.setTimeout(60_000);
    await page.addInitScript(() => {
      localStorage.setItem('pandacode.provider', 'antigravity');
      localStorage.setItem('pandacode.model.antigravity', 'model-a');
    });
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const marker = /switch\s*\(command\)\s*\{/;
      expect(source).toMatch(marker);
      await route.fulfill({ response, body: source.replace(marker, `
        window.__refreshModels ??= { calls: 0, discoveries: [], firstFinished: false };
        const refreshModels = window.__refreshModels;
        if (command === 'list_providers') {
          refreshModels.discoveries.push(Boolean(args.force));
          return structuredClone(providers.map(provider => provider.id === 'antigravity'
            ? {...provider, installed:true, path:'/sample/bin/agy_acp_server.par', version:'ACP', models:[]}
            : provider));
        }
        if (command === 'list_provider_models' && args.provider === 'antigravity') {
          const first = ++refreshModels.calls === 1;
          const models = [{id:'model-a', name:first ? 'Old model name' : 'Fresh model name', description:''}];
          if (first && ${pending}) await new Promise(resolve => refreshModels.releaseFirst = resolve);
          if (first) refreshModels.firstFinished = true;
          return models;
        }
        switch (command) {
      `) });
    });
    await page.goto('/', { waitUntil: 'domcontentloaded' });
    await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
    await expect(prompt(page)).toBeEnabled();
    await page.locator('.new-task-button').click();
    const calls = () => page.evaluate(() => (window as any).__refreshModels.calls);
    await expect.poll(calls).toBe(1);
    const trigger = page.getByRole('button', { name: /^Model: / });
    if (!pending) await expect(trigger).toContainText('Old model name');
    await settings(page);
    await tab(page, 'Agents').click();
    const refresh = page.getByRole('button', { name: 'Refresh agents', exact: true });
    await expect(refresh).toBeEnabled();
    const before = await page.evaluate(() => (window as any).__refreshModels.discoveries.length);
    await refresh.click();
    await expect.poll(() => page.evaluate(() => (window as any).__refreshModels.discoveries.length)).toBe(before + 1);
    await expect(refresh).toBeEnabled();
    expect(await page.evaluate(() => (window as any).__refreshModels.discoveries.at(-1))).toBe(true);
    await back(page).click();
    await expect(dialog(page)).toBeHidden();
    await trigger.click();
    const picker = page.getByRole('dialog', { name: 'Harness and model', exact: true });
    await expect.poll(calls).toBe(2);
    await expect(picker).toBeVisible();
    await showHarness(page, 'antigravity');
    await expect(picker.locator('.model-menu-option[data-provider="antigravity"][data-model="model-a"]')).toContainText('Fresh model name');
    if (pending) {
      await page.evaluate(() => (window as any).__refreshModels.releaseFirst());
      await expect.poll(() => page.evaluate(() => (window as any).__refreshModels.firstFinished)).toBe(true);
      await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => resolve())));
    }
    await expect(trigger).toContainText('Fresh model name');
    await page.keyboard.press('Escape');
    await trigger.click();
    await showHarness(page, 'antigravity');
    await expect(picker.locator('.model-menu-option[data-provider="antigravity"][data-model="model-a"]')).toContainText('Fresh model name');
    await expect(picker.getByRole('option', { name: 'Antigravity · Old model name', exact: true })).toHaveCount(0);
    expect(await calls()).toBe(2);
  });
}

test('settings organization shows General at once and supports keyboard groups during agent discovery', async ({ page }) => {
  await open(page);
  const startupCalls = await providerCalls(page);
  await page.evaluate(() => { (window as any).__settingsProviders.hold = true; });
  await settings(page);
  await tab(page, 'General').click();
  await expect(page.getByRole('group', { name: 'Interface size', exact: true })).toBeVisible();
  await expect(page.getByRole('checkbox', { name: 'Compact conversation', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Default agent for new tasks', exact: true })).toBeHidden();
  await expect(page.getByRole('button', { name: 'Refresh agents', exact: true })).toBeHidden();
  expect(await providerCalls(page)).toBe(startupCalls);
  const retainedGeneral = await panel(page, 'General').elementHandle();
  await tab(page, 'General').focus();
  await page.keyboard.press('ArrowDown');
  await expect(tab(page, 'Notifications')).toBeFocused();
  expect(await providerCalls(page)).toBe(startupCalls);
  await page.keyboard.press('ArrowDown');
  await expect(tab(page, 'Appearance')).toBeFocused();
  expect(await providerCalls(page)).toBe(startupCalls);
  await page.keyboard.press('ArrowDown');
  await expect(tab(page, 'Voice')).toBeFocused();
  expect(await providerCalls(page)).toBe(startupCalls);
  await page.keyboard.press('ArrowDown');
  await expect(tab(page, 'Agents')).toBeFocused();
  await expect(tab(page, 'Agents')).toHaveAttribute('aria-selected', 'true');
  await expect(panel(page, 'Harnesses')).toBeVisible();
  await expect.poll(() => providerCalls(page)).toBe(startupCalls + 1);
  await expect(page.getByRole('button', { name: 'Refresh agents', exact: true })).toBeDisabled();
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('ArrowUp');
  await expect(tab(page, 'General')).toBeFocused();
  await expect(tab(page, 'General')).toHaveAttribute('aria-selected', 'true');
  await expect(panel(page, 'General')).toBeVisible();
  await page.evaluate(() => { const request = (window as any).__settingsProviders; request.hold = false; request.release(); });
  await expect.poll(() => page.evaluate(() => (window as any).__settingsProviders.pending)).toBe(false);
  await expect(tab(page, 'General')).toHaveAttribute('aria-selected', 'true');
  expect(await retainedGeneral!.evaluate(node => node.isConnected)).toBe(true);
  await page.keyboard.press('End');
  await expect(tab(page, 'About')).toBeFocused();
  await expect(tab(page, 'About')).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('Home');
  await expect(tab(page, 'Recommended')).toBeFocused();
  await expect(tab(page, 'Recommended')).toHaveAttribute('aria-selected', 'true');
  expect(await providerCalls(page)).toBe(startupCalls + 1);
});

test('settings organization keeps agent diagnostics collapsed and retains the default agent across reopening', async ({ page }) => {
  // Multi-stage functional scenario (including reload/catalog discovery); retain the default per-assertion timeout.
  test.setTimeout(60_000);
  await open(page);
  await settings(page);
  await tab(page, 'Agents').click();
  await expect(page.getByRole('button', { name: 'Refresh agents', exact: true })).toBeEnabled();
  for (const [id, name] of [['claude', 'Claude Code'], ['codex', 'Codex'], ['kimi', 'Kimi Code']]) {
    const row = dialog(page).locator('.provider-diagnostic').filter({ has: page.locator(`.provider-logo[data-provider="${id}"]`) });
    await expect(row).toBeVisible();
    await expect(row.locator('summary')).toContainText(name);
    await expect(row.locator('code')).toBeHidden();
    await row.locator('summary').click();
    await expect(row.locator('code')).toContainText(`/sample/bin/${id}`);
    await expect(row.locator('code')).toBeVisible();
    await row.locator('summary').click();
    await expect(row.locator('code')).toBeHidden();
  }
  // Key-based plans are set up under Providers, not listed as agents.
  await expect(dialog(page).locator('.provider-diagnostic[data-provider="kilo"]')).toBeVisible();
  await expect(dialog(page).locator('.provider-diagnostic[data-provider="glm"], .provider-diagnostic[data-provider="mimo"]')).toHaveCount(0);
  const defaultAgent = page.getByRole('button', { name: 'Default agent for new tasks', exact: true });
  await defaultAgent.click();
  await page.getByRole('dialog', { name: 'Default agent', exact: true }).getByRole('menuitemradio', { name: 'Kimi Code', exact: true }).click();
  await expect(defaultAgent).toHaveText('Kimi Code');
  await expect.poll(() => page.evaluate(() => localStorage.getItem('pandacode.provider'))).toBe('kimi');
  await back(page).click();
  await expect(dialog(page)).toBeHidden();
  await page.reload();
  await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
  await expect(prompt(page)).toBeEnabled();
  await settings(page);
  await tab(page, 'Agents').click();
  await expect(defaultAgent).toHaveText('Kimi Code');
});

test('settings organization lists the reconciled harnesses and receives deferred preview versions', async ({ page }) => {
  await page.addInitScript(() => { (window as any).__previewHoldVersions = true; });
  await page.goto('/', { waitUntil: 'domcontentloaded' });
  await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
  await expect(prompt(page)).toBeEnabled();
  await settings(page);
  await tab(page, 'Agents').click();
  await expect(page.locator('.provider-diagnostic[data-provider="cursor"] .settings-installed')).toHaveText('Installed');
  await tab(page, 'Providers').click();
  await expect(dialog(page).getByRole('heading', { name: /Alibaba Token Plan/ })).toBeVisible();
  await tab(page, 'Harnesses').click();
  await page.getByRole('button', { name: 'Default model for new tasks', exact: true }).click();
  await showHarness(page, 'alibaba');
  await expect(page.getByRole('dialog', { name: 'Harness and model' }).locator('.model-menu-option[data-provider="alibaba"][data-available="true"]').first()).toBeEnabled();
  await page.keyboard.press('Escape');
  const row = page.locator('.provider-diagnostic[data-provider="cursor"]');
  await row.locator('summary').click();
  await expect(row.locator('.settings-provider-version')).toHaveText('Checking…');
  await page.evaluate(() => (window as any).__previewReleaseVersions());
  await expect(row.locator('.settings-provider-version')).toHaveText('2026.10.22-27dcf5f (sample)');
});

test('provider version reports update an open diagnostics row without replacing it', async ({ page }) => {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const source = await response.text();
    const marker = /switch\s*\(command\)\s*\{/;
    expect(source).toMatch(marker);
    await route.fulfill({ response, body: source.replace(marker, `
      if (command === 'list_providers') {
        window.__reportProviderVersions = (versions, done = false) => {
          listeners.get('provider-versions')?.forEach(callback => callback({ versions, done }));
        };
        return structuredClone(providers.map(provider => provider.id === 'claude'
          ? {...provider, installed:true, path:'/sample/bin/claude', version:''}
          : provider));
      }
      switch (command) {
    `) });
  });
  await page.goto('/', { waitUntil: 'domcontentloaded' });
  await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
  await expect(prompt(page)).toBeEnabled();
  await expect(page.locator('.task-item.selected')).toHaveCount(1);
  await settings(page);
  await tab(page, 'Agents').click();
  const row = page.locator('.provider-diagnostic[data-provider="claude"]');
  await row.locator('summary').click();
  const retained = await row.elementHandle();
  await expect(row.locator('.settings-provider-version')).toHaveText('Checking…');
  await page.evaluate(() => (window as any).__reportProviderVersions({claude:'2.1.99'}, true));
  await expect(row.locator('.settings-provider-version')).toHaveText('2.1.99');
  expect(await retained!.evaluate(node => node === document.querySelector('.provider-diagnostic[data-provider="claude"]') && (node as HTMLDetailsElement).open)).toBe(true);
});

test('settings organization does not let a late provider refresh replace wallpaper controls or the draft', async ({ page }) => {
  await open(page);
  await prompt(page).fill('Keep my task draft through settings refresh.');
  const retainedPrompt = await prompt(page).elementHandle();
  await settings(page);
  await tab(page, 'Agents').click();
  const refresh = page.getByRole('button', { name: 'Refresh agents', exact: true });
  await expect(refresh).toBeEnabled();
  await page.evaluate(() => { (window as any).__settingsProviders.hold = true; });
  await refresh.click();
  await expect.poll(() => page.evaluate(() => (window as any).__settingsProviders.pending)).toBe(true);
  await expect(refresh).toBeDisabled();
  await tab(page, 'Appearance').click();
  await page.getByRole('checkbox', { name: 'Wallpapers', exact: true }).check();
  const blur = page.getByRole('slider', { name: 'Wallpaper blur', exact: true });
  await expect(blur).toBeVisible();
  await blur.focus();
  await page.keyboard.press('End');
  const retainedBlur = await blur.elementHandle();
  await page.evaluate(() => { const request = (window as any).__settingsProviders; request.hold = false; request.release(); });
  await expect.poll(() => page.evaluate(() => (window as any).__settingsProviders.pending)).toBe(false);
  await expect(dialog(page).getByRole('heading', { name: 'Wallpapers', exact: true })).toBeVisible();
  await expect(blur).toHaveValue('24');
  expect(await retainedBlur!.evaluate(node => node.isConnected)).toBe(true);
  await expect(tab(page, 'Appearance')).toHaveAttribute('aria-selected', 'true');
  await back(page).click();
  await expect(dialog(page)).toBeHidden();
  await expect(prompt(page)).toHaveValue('Keep my task draft through settings refresh.');
  expect(await retainedPrompt!.evaluate(node => node === document.querySelector('#prompt'))).toBe(true);
});

test('settings organization lists groups in order, moves between them by keyboard, embeds Appearance and closes with Escape', async ({ page }) => {
  await open(page);
  await expect(page.locator('.sidebar')).toBeVisible();
  const opener = page.getByRole('button', { name: 'Settings', exact: true });
  await opener.focus();
  await page.keyboard.press('Enter');
  await expect(dialog(page)).toBeVisible();
  await expect(page.locator('.sidebar')).toBeHidden();
  const list = dialog(page).getByRole('tablist', { name: 'Settings', exact: true });
  await expect(list).toHaveAttribute('aria-orientation', 'vertical');
  await expect(list.getByRole('tab')).toHaveText(GROUPS);
  await expect(tab(page, 'Recommended')).toBeFocused();
  await expect(panel(page, 'Recommended').getByRole('heading', { name: 'Recommended', exact: true })).toBeVisible();
  await expect(dialog(page).getByRole('tabpanel')).toHaveCount(1);
  // Arrow keys move through the groups in order and wrap around.
  for (const name of GROUPS.slice(1)) {
    await page.keyboard.press('ArrowDown');
    await expect(tab(page, name)).toBeFocused();
    await expect(tab(page, name)).toHaveAttribute('aria-selected', 'true');
    await expect(panel(page, FIRST[name] ?? name)).toBeVisible();
    if (name === 'Git') {
      await expect(tab(page, 'Git')).toHaveAttribute('aria-controls', 'settings-panel-commits');
      await expect(panel(page, 'Git').getByRole('heading', { name: 'Commits', exact: true })).toBeVisible();
    }
  }
  await page.keyboard.press('ArrowDown');
  await expect(tab(page, 'Recommended')).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(tab(page, 'About')).toBeFocused();
  await page.keyboard.press('Home');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await expect(tab(page, 'Notifications')).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(tab(page, 'Appearance')).toHaveAttribute('aria-selected', 'true');
  await expect(tab(page, 'General')).toHaveAttribute('aria-selected', 'false');
  // Colors and wallpapers live inline in Appearance instead of separate dialogs.
  const appearance = panel(page, 'Appearance');
  await expect(appearance.getByRole('heading', { name: /^Colors/ })).toBeVisible();
  await expect(appearance.getByRole('radio', { name: 'Classic', exact: true })).toBeVisible();
  // Wallpapers is a switch, off by default; its scene controls appear once it is on.
  const wallpapers = appearance.getByRole('checkbox', { name: 'Wallpapers', exact: true });
  await expect(wallpapers).not.toBeChecked();
  await expect(appearance.getByRole('slider', { name: 'Wallpaper visibility', exact: true })).toBeHidden();
  await wallpapers.check();
  await expect(appearance.getByRole('heading', { name: 'Wallpapers', exact: true })).toBeVisible();
  await expect(appearance.getByRole('slider', { name: 'Wallpaper visibility', exact: true })).toBeVisible();
  await expect(page.locator('#dialog')).not.toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog(page)).toBeHidden();
  await expect(page.locator('.sidebar')).toBeVisible();
  await expect(opener).toBeFocused();
  await expect(prompt(page)).toBeEnabled();
});

for (const layout of [{ width: 860, scale: 1.4 }, { width: 540, scale: 1.6 }]) {
  test(`settings organization fits a ${layout.width}px window at ${layout.scale * 100}% text size without crowded controls`, async ({ page }, testInfo) => {
    await page.setViewportSize({ width: layout.width, height: 740 });
    await page.addInitScript(scale => { localStorage.setItem('pandacode.uiScale', String(scale)); }, layout.scale);
    await open(page);
    await settings(page);
    const size = (await dialog(page).boundingBox())!;
    expect(size.x).toBeGreaterThanOrEqual(0);
    expect(size.x + size.width).toBeLessThanOrEqual(layout.width);
    expect(await dialog(page).locator('.settings-content').evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    // Recommended is what opens first, so it has to fit too.
    for (const group of ['Recommended', 'General']) {
    await tab(page, group).click();
    const rows = panel(page, group).locator('.setting-row');
    const bounds = await rows.evaluateAll(nodes => nodes.map(node => {
      const row = node.getBoundingClientRect();
      const children = Array.from(node.children).map(child => {
        const rect = child.getBoundingClientRect();
        return { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom };
      });
      return { left: row.left, right: row.right, top: row.top, bottom: row.bottom, children };
    }));
    expect(bounds.length).toBeGreaterThanOrEqual(3);
    for (let index = 0; index < bounds.length; index++) {
      const row = bounds[index];
      // Sub-pixel layout units may report a hairline overlap between stacked rows.
      if (index) expect(row.top).toBeGreaterThanOrEqual(bounds[index - 1].bottom - 0.5);
      for (const child of row.children) {
        expect(child.left).toBeGreaterThanOrEqual(row.left - 1);
        expect(child.right).toBeLessThanOrEqual(row.right + 1);
      }
      for (let child = 1; child < row.children.length; child++) {
        const before = row.children[child - 1], current = row.children[child];
        const horizontalOverlap = Math.min(before.right, current.right) - Math.max(before.left, current.left);
        const verticalOverlap = Math.min(before.bottom, current.bottom) - Math.max(before.top, current.top);
        expect(horizontalOverlap <= 1 || verticalOverlap <= 1).toBe(true);
      }
    }
    }
    await page.screenshot({ path: testInfo.outputPath(`settings-${layout.width}-${layout.scale}.png`), animations: 'disabled' });
    await tab(page, 'Appearance').click();
    await page.getByRole('checkbox', { name: 'Wallpapers', exact: true }).check();
    await expect(page.getByRole('slider', { name: 'Wallpaper blur', exact: true })).toBeVisible();
    expect(await dialog(page).locator('.settings-content').evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    await back(page).click();
    await expect(dialog(page)).not.toBeVisible();
  });
}

// `providers.rs` reports "ACP" only for the standalone server binary; an `agy` CLI that answers no
// version reports "", so its row reads as any other installed agent.
for (const { path, version, installed, reported } of [
  { path: '/sample/bin/agy', version: '', installed: 'Installed', reported: 'Not reported' },
  { path: '/sample/bin/agy_acp_server.par', version: 'ACP', installed: 'ACP installed', reported: 'ACP' },
]) {
  test(`settings organization lists Antigravity at ${path} as "${installed}"`, async ({ page }) => {
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const marker = /switch\s*\(command\)\s*\{/;
      expect(source).toMatch(marker);
      // Model the real version-report event; this preview returns its provider list synchronously.
      await route.fulfill({ response, body: source.replace(marker, `
        if (command === 'list_providers') {
          window.__reportAntigravityVersion = () => listeners.get('provider-versions')?.forEach(callback => callback({ versions: {antigravity: ${JSON.stringify(version)}}, done: true }));
          const index = providers.findIndex(provider => provider.id === 'antigravity');
          providers[index] = {...providers[index], installed:true, path:${JSON.stringify(path)}, version:${JSON.stringify(version)}};
        }
        switch (command) {
      `) });
    });
    await page.goto('/');
    await page.getByRole('button', { name: 'Settings', exact: true }).click();
    await tab(page, 'Agents').click();
    const row = dialog(page).locator('.provider-diagnostic[data-provider="antigravity"]');
    await expect(row.locator('.settings-installed')).toHaveText(installed);
    await expect(row.locator('summary')).toHaveAttribute('aria-label', 'Antigravity details, Installed');
    await row.locator('summary').click();
    await page.evaluate(() => (window as any).__reportAntigravityVersion());
    await expect(row.locator('.settings-provider-version')).toHaveText(reported);
    await expect(row.locator('code')).toHaveText(path);
  });
}

test('Antigravity installation and connection readiness are distinct with explicit retry', async ({ page }) => {
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    await route.fulfill({response, body: (await response.text()).replace(/switch\s*\(command\)\s*\{/, `
      window.__readinessChecks ??= 0;
      if (command === 'provider_check_connection') {
        window.__readinessChecks++;
        return window.__readinessChecks === 1
          ? {installed:true,acpReady:true,sessionReady:false,state:'authenticationRequired',message:'Sign in to the ACP server, then check again.'}
          : {installed:true,acpReady:true,sessionReady:true,state:'ready',message:'ACP session is ready. No prompt was sent.'};
      }
      switch(command) {
    `)});
  });
  await page.goto('/');
  await page.getByRole('button', {name:'Settings',exact:true}).click();
  await tab(page, 'Agents').click();
  const row = page.locator('.provider-diagnostic[data-provider="antigravity"]');
  await row.locator('summary').click();
  const check = row.locator('.provider-readiness');
  await expect(check.getByRole('status')).toHaveText('Connection not checked');
  expect(await page.evaluate(() => (window as any).__readinessChecks)).toBe(0);
  await check.getByRole('button', {name:'Check connection',exact:true}).click();
  await expect(check.getByRole('status')).toHaveText('Sign-in required');
  await expect(check).toContainText('Sign in to the ACP server');
  await check.getByRole('button', {name:'Check again',exact:true}).click();
  await expect(check.getByRole('status')).toHaveText('Connection ready');
  await expect(check).toContainText('No prompt was sent');
});

test('resource usage lives in Settings → About, not in a bottom status bar', async ({ page }) => {
  await open(page);
  await expect(page.locator('.statusbar')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Resource usage', exact: true })).toHaveCount(0);
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+,' : 'Control+,');
  await tab(page, 'About').click();
  const usage = panel(page, 'About').locator('.settings-resources');
  await expect(usage).toContainText('Resource usage');
  await expect(usage.locator('[data-metric="activeAgents"]')).toHaveText('0');
  await expect(usage.locator('[data-metric="coreRssBytes"]')).toHaveText('—');
  await usage.getByRole('button', { name: 'Refresh', exact: true }).click();
  await expect(usage.getByRole('button', { name: 'Refresh', exact: true })).toBeEnabled();
});

test('the command palette opens Settings pages by name', async ({ page }) => {
  await page.goto('/');
  await page.locator('#prompt').waitFor();
  const shortcut = process.platform === 'darwin' ? 'Meta+K' : 'Control+K';
  await page.keyboard.press(shortcut);
  const query = page.getByRole('textbox', { name: 'Search tasks and commands' });
  await expect(page.locator('#command-results button', { hasText: 'Providers' })).toHaveCount(0);
  await query.fill('providers');
  await page.locator('#command-results button', { hasText: 'Settings › Agents › Providers' }).click();
  await expect(page.locator('#settings-panel-providers')).toBeVisible();
  await expect(page.getByRole('tab', { name: 'Providers', exact: true })).toHaveAttribute('aria-selected', 'true');
});

test('the command palette finds Settings pages by what they hold', async ({ page }) => {
  await page.goto('/');
  await page.locator('#prompt').waitFor();
  const shortcut = process.platform === 'darwin' ? 'Meta+K' : 'Control+K';
  for (const [words, label, panelId] of [['wallpaper', 'Settings › Appearance', 'appearance'], ['api key', 'Settings › Agents › Providers', 'providers'], ['github token', 'Settings › Connections › GitHub', 'github']] as const) {
    await page.keyboard.press('Escape');
    await page.keyboard.press(shortcut);
    await page.getByRole('textbox', { name: 'Search tasks and commands' }).fill(words);
    const hit = page.locator('#command-results button[data-action="settings-page"]');
    await expect(hit.first()).toHaveText(label);
    await hit.first().click();
    await expect(page.locator(`#settings-panel-${panelId}`)).toBeVisible();
  }
});

test('Model routing is its own Agents page and mounts only when shown', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await page.getByRole('tab', { name: 'Agents', exact: true }).click();
  await page.getByRole('tab', { name: 'Agent teams', exact: true }).click();
  await expect(page.locator('#settings-panel-teams #agent-teams-settings')).not.toBeEmpty();
  await expect(page.locator('#model-routing-settings')).toBeEmpty();
  await page.getByRole('tab', { name: 'Model routing', exact: true }).click();
  await expect(page.locator('#model-routing-settings .model-routing')).toBeVisible();
});

test('settings open on Recommended, which says what is set and opens the page that owns it', async ({ page }) => {
  await open(page);
  await settings(page);
  const recommended = panel(page, 'Recommended');
  await expect(tab(page, 'Recommended')).toHaveAttribute('aria-selected', 'true');
  await expect(dialog(page).locator('.settings-nav-list>[role="tab"]').first()).toHaveText('Recommended');
  const row = (id: string) => recommended.locator(`[data-recommendation="${id}"]`);
  await expect(row('agent').locator('.recommended-state')).toHaveText('Set');
  await expect(recommended.locator('.recommended-summary')).toHaveText(/^(All set|\d of \d set)$/);
  // Project checks run with the user's credentials, so they are offered apart and off until chosen.
  await expect(recommended.getByRole('heading', { name: 'When you need them', exact: true })).toBeVisible();
  await expect(row('checks').locator('.recommended-state')).toHaveText('Not set');
  // A status that must be asked for arrives.
  await expect(row('routing').locator('.recommended-state')).toHaveText(/^(Set|Not set)$/);

  // Going there lands on the page, focus included, with a setting in a closed fold revealed.
  await row('telemetry').getByRole('button').click();
  await expect(tab(page, 'Agents')).toHaveAttribute('aria-selected', 'true');
  await expect(panel(page, 'Harnesses')).toBeVisible();
  await expect(tab(page, 'Agents')).toBeFocused();
  await expect(panel(page, 'Harnesses').locator('details.settings-fold').first()).toHaveAttribute('open', '');
  await expect(page.getByRole('checkbox', { name: 'Turn off agent telemetry' })).toBeVisible();

  // Nothing was changed by recommending it; changing it reads correctly on the way back.
  const box = page.getByRole('checkbox', { name: 'Project checks after turns', exact: true });
  await expect(box).not.toBeChecked();
  await box.check();
  await tab(page, 'Recommended').click();
  await expect(row('checks').locator('.recommended-state')).toHaveText('Set');
});

test('settings deep links still land on their own page', async ({ page }) => {
  await open(page);
  await settings(page);
  await tab(page, 'General').click();
  await expect(page.getByRole('checkbox', { name: 'Compact conversation', exact: true })).toBeVisible();
  await tab(page, 'Recommended').click();
  await panel(page, 'Recommended').locator('[data-recommendation="routing"]').getByRole('button').click();
  await expect(panel(page, 'Model routing')).toBeVisible();
});

test('Extended Feature controls remain accessible in redesigned Settings', async ({ page }) => {
  await open(page);
  await settings(page);
  await tab(page, 'Feature controls').click();
  const controls = panel(page, 'Feature controls');
  await expect(controls).toBeVisible();
  for (const name of [
    'Check agent updates automatically',
    'Transfer local credentials to cloud agents',
    'Allow agent VM and cloud management',
    'Allow external MCP servers in Claude and Codex',
    'Pause all bots and external channels',
    'Use direct LAN / Tailscale routes',
  ]) {
    await expect(controls.getByRole('checkbox', { name, exact: true })).toBeVisible();
  }
});

test('settings organization stacks the navigation in a narrow window without clipping its labels', async ({ page }) => {
  await page.setViewportSize({ width: 540, height: 900 });
  await page.addInitScript(() => { localStorage.setItem('pandacode.uiScale', '1.6'); });
  await open(page);
  await settings(page);
  const nav = dialog(page).locator('.settings-nav');
  const content = dialog(page).locator('.settings-content');
  const [sidebar, body] = await Promise.all([nav.boundingBox(), content.boundingBox()]);
  expect(sidebar).not.toBeNull();
  expect(body).not.toBeNull();
  expect(body!.y).toBeGreaterThanOrEqual(sidebar!.y + sidebar!.height - 1);
  expect(Math.abs(body!.x - sidebar!.x)).toBeLessThanOrEqual(1);
  for (const group of ['Recommended', 'Feature controls', 'Connections']) {
    const label = tab(page, group).locator('span');
    await expect(label).toHaveText(group);
    expect(await label.evaluate(node => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
  }
  for (const selector of ['.settings-page-root', '.settings-nav', '.settings-nav-list', '.settings-content']) {
    expect(await page.locator(selector).evaluate(node => node.scrollWidth - node.clientWidth), selector).toBeLessThanOrEqual(1);
  }
  await tab(page, 'Feature controls').click();
  await expect(panel(page, 'Feature controls')).toBeVisible();
});

test('settings organization keeps selected navigation distinguishable in forced colors after focus moves', async ({ page }) => {
  await page.emulateMedia({ forcedColors: 'active' });
  await open(page);
  await settings(page);
  await tab(page, 'General').click();
  await back(page).focus();
  const selected = tab(page, 'General');
  const other = tab(page, 'Appearance');
  await expect(selected).toHaveAttribute('aria-selected', 'true');
  await expect(other).toHaveAttribute('aria-selected', 'false');
  if (await page.evaluate(() => matchMedia('(forced-colors: active)').matches)) {
    const appearance = (target: Locator) => target.evaluate(node => {
      const { outlineStyle, backgroundColor, color } = getComputedStyle(node);
      return { outlineStyle, backgroundColor, color };
    });
    expect(await appearance(selected)).not.toEqual(await appearance(other));
    await expect(selected).toHaveCSS('outline-style', 'solid');
  }
});

test('Tool health presents lifetime counts and a normalized last error', async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem('pandacode.tool-failure-stats.v1', JSON.stringify([{
      key: 'git', label: 'Shell · git', kind: 'shell', runs: 4, failures: 1, blocked: 1,
      lastError: 'Exit code 7', lastErrorAt: Date.now(), lastRunAt: Date.now(), days: [],
    }]));
  });
  await page.goto('/');
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await page.getByRole('tab', { name: 'Tools', exact: true }).click();
  await page.getByRole('tab', { name: 'Tool health', exact: true }).click();
  const health = page.getByRole('tabpanel', { name: 'Tool health' });
  await expect(health.getByText(/Totals cover all recorded runs since the last reset/)).toBeVisible();
  await expect(health.getByText(/Daily history is retained for 30 days/)).toBeVisible();
  await expect(health.getByRole('columnheader', { name: 'Last error' })).toHaveCSS('font-weight', '500');
  await expect(health.getByRole('row', { name: /Shell · git/ })).toContainText('Exit code 7');
  await expect(health.getByRole('cell', { name: '25%' })).toBeVisible();
});

test('Tool health counts one settled managed Worker event and requires reset confirmation', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByRole('button', { name: 'Settings', exact: true })).toBeVisible();
  await expect.poll(() => page.evaluate(() => typeof (window as unknown as { __previewEmit?: unknown }).__previewEmit)).toBe('function');
  await page.evaluate(() => {
    const preview = window as unknown as { __previewEmit: (name: string, data: unknown) => void };
    const tool = {
      id: 'managed-test-call', name: 'Bash', status: 'failed',
      input: JSON.stringify({ command: 'git status synthetic-fixture-argument' }),
      output: 'synthetic-fixture-output\nExit code 7',
    };
    const event = { sessionId: 'test-managed-worker-not-in-sidebar', kind: 'tool', text: '', tool };
    preview.__previewEmit('agent-event', { ...event, tool: { ...tool, status: 'running' } });
    preview.__previewEmit('agent-event', event);
    preview.__previewEmit('agent-event', event);
  });
  const stored = () => page.evaluate(() => localStorage.getItem('pandacode.tool-failure-stats.v1'));
  await expect.poll(async () => JSON.parse((await stored()) ?? '[]').map((entry: { runs: number }) => entry.runs)).toEqual([1]);
  expect(await stored()).not.toContain('synthetic-fixture');
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await tab(page, 'Tools').click();
  await tab(page, 'Tool health').click();
  const health = panel(page, 'Tool health');
  const reset = health.getByRole('button', { name: 'Reset stats' });
  await expect(health.getByRole('row', { name: /Shell · git/ })).toBeVisible();
  page.once('dialog', dialog => dialog.dismiss());
  await reset.click();
  await expect(health.getByRole('row', { name: /Shell · git/ })).toBeVisible();
  page.once('dialog', dialog => dialog.accept());
  await reset.click();
  await expect(health.getByText('No tool runs recorded yet', { exact: false })).toBeVisible();
  await expect.poll(stored).toBe('[]');
});

test('PandaOS is unavailable in desktop settings but ordinary Connect stays accessible', async ({ page }) => {
  await open(page);
  await settings(page);
  await tab(page, 'Feature controls').click();
  const controls = panel(page, 'Feature controls');
  const pandaos = controls.getByRole('checkbox', { name: 'PandaOS', exact: true });
  await expect(pandaos).toBeDisabled();
  await expect(pandaos).not.toBeChecked();
  await expect(pandaos).toHaveAccessibleDescription(/Unavailable in this desktop build/);
  await expect(controls.getByRole('checkbox', { name: 'Use direct LAN / Tailscale routes' })).toBeVisible();
  await tab(page, 'Connections').click();
  await expect(tab(page, 'Remote access')).toBeVisible();
  await expect(tab(page, 'PandaOS')).toHaveCount(0);
  const errors = await page.evaluate(async () => {
    const preview = await import('/src/preview.ts');
    return Promise.all(['pandaos_install_start', 'remote_relay_connect_start'].map(command =>
      preview.invoke(command, {}).then(() => 'unexpected success', error => String(error))));
  });
  for (const error of errors) expect(error).toContain('PandaOS is unavailable');
});
