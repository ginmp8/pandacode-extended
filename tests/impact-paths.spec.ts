import { expect, test, type Page } from '@playwright/test';

const FILES = [
  { path: 'src/features/search/index.ts', index: ' ', working: 'M' },
  { path: 'src/app/main.ts', index: ' ', working: 'M' },
];

const DIGEST = 'abcdef0123456789'.repeat(4);
const CANDIDATE = 'candidate0123456789';

const RESULT = {
  schema: 1 as const,
  source: 'local-working-tree' as const,
  label: 'Local working tree snapshot',
  candidate: CANDIDATE,
  snapshotDigest: DIGEST,
  evidenceId: `impact:${CANDIDATE}:${DIGEST}`,
  changed: [
    { path: 'src/features/search/index.ts', status: 'modified' as const, verifiedPaths: 1 },
    { path: 'src/legacy/gone.ts', status: 'deleted' as const, verifiedPaths: 0 },
    { path: 'src/legacy/new-name.ts', status: 'renamed' as const, origPath: 'src/legacy/old-name.ts', verifiedPaths: 0 },
  ],
  paths: [{
    changed: 'src/features/search/index.ts',
    status: 'modified' as const,
    importer: { path: 'src/app/main.ts', line: 2, text: "import { search } from '../features/search/index.ts';" },
    endpoint: { path: 'src/features/search/search.test.ts', line: 3, text: "import { search } from './index.ts';", kind: 'test' as const },
    verified: true as const,
  }],
  unresolved: [
    { from: 'src/components/Dynamic.ts', specifier: '../features/search/index.ts', line: 2, text: "const mod = await import('../features/search/index.ts');", kind: 'dynamic-import' as const, detail: 'Dynamic import; not verified' },
    { from: 'src/components/Expr.ts', specifier: '<dynamic>', line: 1, text: 'const mod = import(name);', kind: 'dynamic-expression' as const, detail: 'Dynamic import expression; not verified' },
    { from: 'src/legacy/missing-user.ts', specifier: './missing.ts', line: 1, text: "import { missing } from './missing.ts';", kind: 'missing' as const, detail: 'No file found for ./missing.ts' },
    { from: 'src/legacy/gone-user.ts', specifier: './gone.ts', line: 1, text: "import { gone } from './gone.ts';", kind: 'deleted' as const, detail: 'Deleted file' },
    { from: 'src/legacy/old-name-user.ts', specifier: './old-name.ts', line: 1, text: "import { old } from './old-name.ts';", kind: 'renamed' as const, detail: 'Renamed to src/legacy/new-name.ts' },
    { from: 'src/components/Outside.ts', specifier: '../../../outside.ts', line: 1, text: "import { outside } from '../../../outside.ts';", kind: 'outside-scope' as const, detail: 'Import escapes the workspace root' },
  ],
  skipped: [],
  filesScanned: 3,
  bytesRead: 120,
  truncated: false,
};

const calls = (page: Page) => page.evaluate(() => (window as any).harness.calls as unknown[][]);
const pick = (page: Page, id: string) => page.evaluate(id => (window as any).harness.lastMenu.onSelect(id), id);

async function mount(page: Page, impact: boolean, result: typeof RESULT | null = RESULT): Promise<void> {
  await page.goto(`/tests/fixtures/changes-view.html${impact ? '?impact' : ''}`);
  await page.waitForFunction(() => (window as any).harnessReady);
  await page.evaluate(({ files, result, impact }) => {
    const h = (window as any).harness;
    h.impactResult = result;
    h.diffs['src/features/search/index.ts'] = 'diff --git a/src/features/search/index.ts b/src/features/search/index.ts\n--- a/src/features/search/index.ts\n+++ b/src/features/search/index.ts\n@@ -1 +1 @@\n-a\n+b\n';
    h.diffs['src/app/main.ts'] = 'diff --git a/src/app/main.ts b/src/app/main.ts\n--- a/src/app/main.ts\n+++ b/src/app/main.ts\n@@ -1 +1 @@\n-a\n+b\n';
    h.mount();
    h.status = { branch: 'main', isRepo: true, files };
    h.view.update(h.status);
  }, { files: FILES, result, impact });
}

test('default changes view menu stays unchanged without an impact provider', async ({ page }) => {
  await mount(page, false, null);
  await page.getByRole('button', { name: 'More actions' }).click();
  const menu = await page.evaluate(() => (window as any).harness.lastMenu.items.map((item: any) => item.label));
  expect(menu).toEqual(['Stage all', 'Unstage all', 'Commit…', 'Refresh']);
  await expect(page.locator('.cv-impact')).toBeHidden();
});

test('Impact paths renders verified anchors, unresolved distinctions, provenance and stale evidence', async ({ page }) => {
  await mount(page, true);
  await page.getByRole('button', { name: 'More actions' }).click();
  const menu = await page.evaluate(() => (window as any).harness.lastMenu.items.map((item: any) => item.label));
  expect(menu).toEqual(['Stage all', 'Unstage all', 'Commit…', 'Impact paths', 'Refresh']);
  await pick(page, 'impact');
  await expect.poll(async () => (await calls(page)).some(call => call[0] === 'impact')).toBe(true);

  const panel = page.locator('.cv-impact');
  await expect(panel).toBeVisible();
  await expect(panel).toHaveAttribute('data-stale', 'false');
  await expect(panel.locator('.cv-impact-title')).toHaveText('Impact paths');
  await expect(panel.locator('.cv-impact-provenance')).toContainText('Local working tree snapshot');
  await expect(panel.locator('.cv-impact-provenance')).toContainText('sha256 abcdef012345');
  await expect(panel.locator('.cv-impact-digest')).toHaveAttribute('title', DIGEST);
  await expect(panel.locator('.cv-impact-candidate')).toHaveText('Candidate candidate012');
  await expect(panel.locator('.cv-impact-change')).toContainText(['src/features/search/index.ts', 'src/legacy/gone.ts', 'src/legacy/new-name.ts']);
  await expect(panel.locator('.cv-impact-change[data-status="deleted"] .cv-impact-status')).toHaveText('Deleted');
  await expect(panel.locator('.cv-impact-change[data-status="renamed"]')).toContainText('renamed from src/legacy/old-name.ts');
  await expect(panel.locator('.cv-impact-anchor')).toHaveCount(2);
  await expect(panel.locator('.cv-impact-anchor').first()).toContainText('src/app/main.ts:2');
  await expect(panel.locator('.cv-impact-anchor').first()).toHaveAttribute('title', 'Open src/app/main.ts');
  await expect(panel.locator('.cv-impact-anchor').first()).toHaveAttribute('data-path', 'src/app/main.ts');
  await expect(panel.locator('.cv-impact-anchor').first()).toHaveAttribute('data-line', '2');
  await expect(panel).toContainText("import { search } from '../features/search/index.ts';");
  await expect(panel).toContainText("import { search } from './index.ts';");
  await expect(panel.locator('.cv-impact-kind')).toHaveText('test');
  await expect(panel.locator('.cv-impact-heading')).toContainText(['Verified paths', 'Unresolved (not verified)']);
  await expect(panel.locator('.cv-impact-unresolved-kind')).toHaveText([
    'Dynamic import',
    'Dynamic expression',
    'Missing import',
    'Deleted file',
    'Renamed origin',
    'Outside scope',
  ]);
  await expect(panel.locator('.cv-impact-unresolved')).toContainText('src/components/Dynamic.ts:2');
  await expect(panel.locator('.cv-impact-unresolved')).toContainText('Dynamic import; not verified');
  await expect(page.locator('.cv-file')).toHaveCount(2);
  await expect(page.locator('.cv-file[data-path="src/app/main.ts"]')).toBeVisible();

  await panel.locator('[data-cv-action="impact-open"][data-path="src/app/main.ts"]').click();
  expect((await calls(page)).some(call => call[0] === 'openFile' && call[1] === 'src/app/main.ts')).toBe(true);

  await panel.getByRole('button', { name: 'Close impact paths' }).click();
  await expect(panel).toBeHidden();
  await expect(page.locator('.cv-file')).toHaveCount(2);

  await page.getByRole('button', { name: 'More actions' }).click();
  await pick(page, 'impact');
  await expect(panel).toBeVisible();
  await expect(panel).toHaveAttribute('data-stale', 'false');
  await page.evaluate(files => {
    const h = (window as any).harness;
    h.view.update({ branch: 'main', isRepo: true, files });
  }, [...FILES, { path: 'src/extra.ts', index: ' ', working: 'M' }]);
  await expect(panel).toBeVisible();
  await expect(panel).toHaveAttribute('data-stale', 'true');
  await expect(panel.locator('.cv-impact-stale')).toHaveText('Stale: the candidate or working tree changed. Run Impact paths again.');
  await expect(page.locator('.cv-file')).toHaveCount(3);
  await expect(page.locator('.cv-file[data-path="src/features/search/index.ts"]')).toBeVisible();

  await page.getByRole('button', { name: 'More actions' }).click();
  await pick(page, 'impact');
  await expect(panel).toHaveAttribute('data-stale', 'false');
  await expect(panel.locator('.cv-impact-stale')).toHaveCount(0);
});
