import { expect, test, type Page } from '@playwright/test';

// The 0.3.168 updater keeps a single action-dock prompt, not a duplicate sidebar notice.
// Wait for the same startup gate as the Settings suite before asserting the live composer.
const pill = (page: Page) => page.locator('#update-status');
const later = (page: Page) => page.locator('.update-later');
async function open(page: Page, update = ''): Promise<void> {
  await page.goto(update ? `/?update=${update}` : '/', { waitUntil: 'domcontentloaded' });
  await expect(page.locator('html[data-ready]')).toHaveCount(1, { timeout: 15_000 });
  await expect(page.getByRole('textbox', { name: 'Message your coding agent' })).toBeEnabled();
  await expect(page.locator('#sidebar-update-banner')).toHaveCount(0);
}

test('no update prompt while the updater is idle', async ({ page }) => {
  await open(page);
  await expect(pill(page)).toBeHidden();
  await expect(later(page)).toBeHidden();
});

test('a found update shows one action-dock prompt and Later dismisses it', async ({ page }) => {
  await open(page, 'available');
  await expect(pill(page)).toBeVisible();
  await expect(pill(page)).toHaveText('Install and restart');
  await expect(pill(page)).toHaveAttribute('data-dock-tip', /PandaCode 0\.4\.0 is available/);
  await expect(page.locator('.action-dock-group[data-group="status"] #update-status')).toHaveCount(1);
  await expect(later(page)).toBeVisible();
  await later(page).click();
  await expect(pill(page)).toBeHidden();
  await expect(later(page)).toBeHidden();
});

test('downloading does not advertise an install action or a duplicate banner', async ({ page }) => {
  await open(page, 'downloading');
  await expect(pill(page)).toBeHidden();
  await expect(later(page)).toBeHidden();
});

test('ready offers restart and About remains independently accessible', async ({ page }) => {
  await open(page, 'ready');
  await expect(pill(page)).toBeVisible();
  await expect(pill(page)).toHaveText('Restart to update');
  await expect(pill(page)).toHaveAttribute('data-dock-tip', /PandaCode 0\.4\.0 is ready/);
  await expect(later(page)).toBeHidden();
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  const settings = page.getByRole('region', { name: 'Settings', exact: true });
  await settings.getByRole('tab', { name: 'About', exact: true }).click();
  await expect(settings.locator('.settings-about')).toBeVisible();
});

// Upstream 0.3.168 intentionally removed the sidebar banner. Keep the single-prompt
// contract in CI and ensure the independent About route still works in every update state.
for (const state of ['available', 'downloading']) {
  test(`About remains accessible while an update is ${state}`, async ({ page }) => {
    await open(page, state);
    await page.getByRole('button', { name: 'Settings', exact: true }).click();
    const settings = page.getByRole('region', { name: 'Settings', exact: true });
    await settings.getByRole('tab', { name: 'About', exact: true }).click();
    await expect(settings.locator('.settings-about')).toBeVisible();
    await expect(page.locator('#sidebar-update-banner')).toHaveCount(0);
  });
}
