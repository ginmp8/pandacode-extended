import { expect, test } from '@playwright/test';

test('Worktree checks only previews the selected task and ignores a late refresh', async ({ page }) => {
  const binding = { projectId: 'project-1', sessionId: 'session-1', worktreePath: null, checkout: '/Users/you/Projects/orbit' };
  const proposal = {
    path: '.pandacode/checks.json', digest: 'b'.repeat(64), head: 'c'.repeat(40), status: 'edited',
    gates: [
      { id: 'web', runner: 'npm-test', cwd: 'frontend', timeoutSeconds: 60 },
      { id: 'api', runner: 'dotnet-test', cwd: 'backend', timeoutSeconds: 90 },
    ],
  };
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const body = (await response.text()).replace(/switch\s*\(command\)\s*\{/, `
      if (window.__checkCalls && /check|runner|^run_/.test(command)) {
        window.__checkCalls.push({ command, args: structuredClone(args) });
        if (command === 'preview_checks') {
          const proposal = ${JSON.stringify(proposal)};
          if (!window.__releaseChecks) {
            await new Promise(resolve => window.__releaseChecks = resolve);
            return { ...proposal, digest: 'a'.repeat(64), status: 'clean' };
          }
          return proposal;
        }
      }
      switch (command) {`);
    await route.fulfill({ response, body });
  });

  await page.goto('/');
  await page.getByRole('button', { name: /^Make search feel instant\b/ }).click();
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await page.getByRole('tab', { name: 'Agents', exact: true }).click();
  const row = page.locator('.setting-row').filter({ hasText: 'Worktree checks' });
  const preview = row.getByRole('button', { name: 'Preview checks' });
  const output = row.getByRole('status');
  await expect(preview).toBeVisible();
  await page.evaluate(() => { (window as any).__checkCalls = []; });
  await preview.click();
  await expect(output).toHaveText('Reading checks…');
  await preview.click();
  const expected = [
    'Available · Not run · Proposal only, no approval or test evidence',
    binding.checkout, proposal.path, `SHA-256 ${proposal.digest}`,
    `HEAD ${proposal.head} · Manifest edited`,
    'web · npm test · frontend · 60s', 'api · .NET test · backend · 90s',
  ].join('\n');
  await expect(output).toHaveText(expected);
  await page.evaluate(() => (window as any).__releaseChecks());
  await expect(output).toHaveText(expected);
  const request = { command: 'preview_checks', args: binding };
  expect(await page.evaluate(() => (window as any).__checkCalls)).toEqual([request, request]);
});
