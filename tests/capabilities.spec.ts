import { expect, test, type Page } from '@playwright/test';

const prompt = (page: Page) => page.getByRole('textbox', { name: 'Message your coding agent' });
const settings = (page: Page) => page.getByRole('region', { name: 'Settings', exact: true });

test('capability and cache alignment tables show safe local metadata', async ({ page }) => {
  await page.goto('/');
  await expect(prompt(page)).toBeEnabled();
  await page.keyboard.press('Meta+,');
  const panel = settings(page);
  await expect(panel.getByRole('heading', { name: 'Settings', exact: true })).toBeVisible();
  await panel.getByRole('tab', { name: 'Tools', exact: true }).click();
  await panel.getByText('Capabilities and cache', { exact: true }).click();

  const capabilities = panel.getByRole('table', { name: 'Capability alignment', exact: true });
  const cache = panel.getByRole('table', { name: 'Cache alignment', exact: true });
  await expect(capabilities).toBeVisible();
  await expect(capabilities).toContainText('Preview documentation');
  await expect(capabilities).toContainText(/discovered/i);
  await expect(cache).toBeVisible();
  await expect(cache).toContainText('Claude Code');
  await expect(cache).toContainText(/cached system prompt/i);
  await expect(cache).toContainText(/not exposed/i);
  await expect(panel).not.toContainText('preview-secret');
});

test('MCP catalog preview compares local snapshots without network or cursors', async ({ page }) => {
  await page.goto('/');
  await expect(prompt(page)).toBeEnabled();
  await page.keyboard.press('Meta+,');
  const panel = settings(page);
  await expect(panel.getByRole('heading', { name: 'Settings', exact: true })).toBeVisible();
  await panel.getByRole('tab', { name: 'Tools', exact: true }).click();
  await panel.getByText('Capabilities and cache', { exact: true }).click();

  await panel.getByRole('button', { name: 'Preview tool changes for Preview documentation', exact: true }).click();
  await expect(panel.getByText('Not compared.', { exact: true })).toBeVisible();

  const baseline = {
    version: 1,
    harness: 'claude',
    scope: 'user',
    server: 'docs',
    tools: [
      {
        name: 'alpha',
        description: 'Alpha documentation tool',
        inputSchema: { type: 'object', properties: { q: { type: 'string' } } },
        annotations: { readOnlyHint: false },
      },
      {
        name: 'beta',
        description: 'Beta documentation tool',
        inputSchema: { type: 'object', properties: {} },
      },
    ],
  };
  const candidate = {
    version: 1,
    harness: 'claude',
    scope: 'user',
    server: 'docs',
    ignoredCursorSentinel: 'cursor-sentinel-never-display',
    tools: [
      {
        name: 'alpha',
        description: 'Alpha documentation tool',
        inputSchema: { type: 'object', properties: { q: { type: 'string' } } },
        annotations: { readOnlyHint: true },
        headers: { 'x-cursor': 'cursor-sentinel-tool-header' },
      },
      {
        name: 'gamma',
        description: 'Gamma documentation tool',
        inputSchema: { type: 'object', properties: {} },
      },
    ],
  };

  await panel.getByLabel('Baseline tools/list snapshot', { exact: true }).setInputFiles({
    name: 'baseline.json',
    mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify(baseline), 'utf8'),
  });
  await panel.getByLabel('Candidate tools/list snapshot', { exact: true }).setInputFiles({
    name: 'candidate.json',
    mimeType: 'application/json',
    buffer: Buffer.from(JSON.stringify(candidate), 'utf8'),
  });
  await expect(panel).toContainText('Selected: baseline.json · reviewed');
  await expect(panel).toContainText('Selected: candidate.json · reviewed');

  await panel.getByRole('button', { name: 'Compare snapshots', exact: true }).click();
  await expect(panel).toContainText(/Candidate: candidate\.json · reviewed \d{4}-\d{2}-\d{2}T/);
  await expect(panel).toContainText('Added tools');
  await expect(panel.getByText('gamma', { exact: true })).toBeVisible();
  await expect(panel).toContainText('Removed tools');
  await expect(panel.getByText('beta', { exact: true })).toBeVisible();
  await expect(panel).toContainText('Changed tools');
  await expect(panel).toContainText('alpha');
  await expect(panel).toContainText('Advertised metadata (not effective permissions)');
  await expect(panel).not.toContainText('cursor-sentinel');
  await expect(panel).not.toContainText('ignoredCursorSentinel');
});
