import { expect, test } from '@playwright/test';

test('approval text makes hidden Unicode visible without changing request identity', async ({ page }) => {
  await page.goto('/');
  const observed = await page.evaluate(async () => {
    const moduleUrl = '/src/approval-bar.ts';
    const { approvalBarHtml, approvalSummary } = await import(moduleUrl);
    const text = 'Allow read \u202Ename\u202C\nsecond \u200B line <script>\u{E0100}';
    const host = document.createElement('div');
    const options = { busy: () => false, expanded: true, details: new Set(['req']), reviewed: false };
    host.innerHTML = approvalBarHtml([{ id: 'req', text }], options);
    const single = {
      summary: approvalSummary(text),
      full: host.querySelector('.approval-full')?.textContent,
      request: host.querySelector('[data-approval]')?.getAttribute('data-approval'),
      injectedMarkup: Boolean(host.querySelector('script')),
    };
    host.innerHTML = approvalBarHtml([{ id: 'req', text: 'A\u202EB' }, { id: 'other', text: 'C' }], options);
    return {
      ...single,
      group: host.querySelector('.approval-group')?.textContent,
      ordinary: approvalSummary('  Read caf\u00e9\tfile\nnext '),
      invisibleFirstLine: approvalSummary('\uFEFF\nVisible'),
    };
  });
  expect(observed.summary).toBe('Allow read \u27e6U+202E\u27e7name\u27e6U+202C\u27e7');
  expect(observed.full).toContain('second \u27e6U+200B\u27e7 line <script>\u27e6U+E0100\u27e7');
  expect(observed.full).not.toMatch(/[\u202E\u202C\u200B\u{E0100}]/u);
  expect(observed.request).toBe('req');
  expect(observed.injectedMarkup).toBe(false);
  expect(observed.group).toContain('A\u27e6U+202E\u27e7B');
  expect(observed.ordinary).toBe('Read caf\u00e9\tfile');
  expect(observed.invisibleFirstLine).toBe('\u27e6U+FEFF\u27e7');
});
