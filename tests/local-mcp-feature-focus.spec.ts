import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';
import ts from 'typescript';

test.use({
  userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/153.0.8010.12 Safari/537.36',
});

test('restores focus to the exact Feature controls toggle after a Local MCP change', async ({ page }) => {
  // Exercise the real Windows Feature controls component's DOM and focus
  // behavior without issuing native feature or enrollment commands.
  const code = ts.transpileModule(
    readFileSync(new URL('../src/feature-controls.ts', import.meta.url), 'utf8'),
    { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } },
  ).outputText;
  await page.route('https://feature-focus.test/**', async route => {
    const { pathname } = new URL(route.request().url());
    const modules: Record<string, string> = {
      '/feature-controls': code,
      '/local-mcp-client-settings': 'export function mountLocalMcpClients(){return ()=>{};}',
      '/bridge': `
        export const preview = false;
        const flags = { agentUpdateChecks: false, cloudCredentialTransfer: false,
          agentCloudManagement: false, externalMcpServers: false,
          botsPaused: false, localMcpEnabled: false };
        let directRoutes = false;
        export async function call(command, args) {
          if (command === 'feature_controls_get') return { ...flags };
          if (command === 'remote_direct_routes_status') return { directRoutes };
          if (command === 'remote_set_direct_routes') {
            directRoutes = args.enabled; return { directRoutes };
          }
          if (command === 'feature_controls_set' && args.key === 'localMcpEnabled') {
            flags.localMcpEnabled = args.enabled; return { ...flags };
          }
          throw new Error('Unexpected fixture command');
        }`,
    };
    if (pathname === '/') {
      await route.fulfill({
        contentType: 'text/html',
        body: '<main></main><script type="module">import {mountFeatureControls} from "/feature-controls"; mountFeatureControls(document.querySelector("main"));</script>',
      });
    } else if (Object.hasOwn(modules, pathname)) {
      await route.fulfill({ contentType: 'text/javascript', body: modules[pathname] });
    } else {
      await route.abort();
    }
  });
  await page.goto('https://feature-focus.test/');
  const direct = page.getByRole('checkbox', { name: 'Use direct LAN / Tailscale routes', exact: true });
  const mcp = page.getByRole('checkbox', { name: 'Allow local desktop MCP clients', exact: true });

  await expect(direct).toBeEnabled();
  await direct.click();
  await expect(direct).toBeEnabled();
  await expect(direct).toBeChecked();
  await expect(direct).toBeFocused();

  await expect(mcp).toBeEnabled();
  await mcp.click();
  await expect(mcp).toBeEnabled();
  await expect(mcp).toBeChecked();
  await expect(mcp).toBeFocused();
});

test('duplicate Local MCP display notifications show one finished task without stealing the open draft', async ({ page, baseURL }) => {
  // This full preview fixture has a cold-start cost; keep all assertion deadlines unchanged.
  // Hosted CI reached the final assertions at the 20-second global test budget.
  test.setTimeout(35_000);
  const origin = new URL(baseURL!).origin;
  // The real application preview is local-only. No request may leave this fixture.
  await page.route('**/*', route =>
    new URL(route.request().url()).origin === origin ? route.continue() : route.abort());
  await page.routeWebSocket('**/*', socket => {
    const url = new URL(socket.url());
    const local = new URL(origin);
    if (url.hostname === local.hostname && url.port === local.port) socket.connectToServer();
    else socket.close();
  });
  await page.route('**/src/preview.ts*', async route => {
    const response = await route.fetch();
    const source = await response.text();
    const commandSwitch = /switch\s*\(command\)\s*\{/;
    expect(source).toMatch(commandSwitch);
    // Add inert display records to the preview's own fixture collections, not
    // a real creation, submission, pairing or native IPC operation.
    const observedReads = source.replace(commandSwitch, `
      if (['list_projects', 'list_sessions'].includes(command)) {
        (window.__mcpDisplayReads ??= []).push(command);
      }
      if (['create_session', 'send_message'].includes(command)) {
        (window.__mcpDisplayUnexpected ??= []).push(command);
      }
      switch (command) {
    `);
    const fixture = `
      window.__seedMcpDisplayFixture = () => {
        const projectId = 'mcp-display-project';
        const taskId = 'mcp-display-task';
        if (projects.some(p => p.id === projectId) || sessions.some(s => s.id === taskId)) {
          throw new Error('Display fixture already seeded');
        }
        const at = Date.now();
        projects.push({ id: projectId, name: 'MCP display fixture project', path: '/synthetic/mcp-display' });
        sessions.push({
          id: taskId, projectId, title: 'MCP display fixture finished task',
          provider: 'claude', model: 'sonnet', mode: 'ask', status: 'idle', taskStage: 'review',
          createdAt: at - 1000, updatedAt: at, archived: false, worktreePath: null,
          resumeId: null, lastResponseAt: at, lastPromptAt: at - 500, draft: false,
        });
        messages[taskId] = [
          { id: 900001, sessionId: taskId, role: 'user', content: 'Inert display fixture prompt', createdAt: at - 500 },
          { id: 900002, sessionId: taskId, role: 'assistant', content: 'MCP display fixture completed result.', createdAt: at },
        ];
      };
    `;
    await route.fulfill({ response, body: observedReads + '\n' + fixture });
  });
  await page.goto('/');
  await page.waitForFunction(() => {
    const preview = window as any;
    return typeof preview.__seedMcpDisplayFixture === 'function' &&
      preview.__previewListenerCount?.('local-mcp-projects-changed') > 0 &&
      preview.__previewListenerCount?.('sessions-changed') > 0;
  });
  const selected = page.locator('#navigation .task-item.selected');
  const task = page.locator('#navigation .task-item[data-id="mcp-display-task"]');
  const prompt = page.locator('#prompt');
  await expect(selected).toHaveAttribute('data-id', 'session-1');
  await expect(task).toHaveCount(0);
  const draft = 'Unsent local display-fixture draft';
  await prompt.fill(draft);
  await prompt.focus();
  await expect(prompt).toBeFocused();
  const before = await page.evaluate(() => {
    const preview = window as any;
    const reads = preview.__mcpDisplayReads ?? [];
    preview.__seedMcpDisplayFixture();
    const counts = {
      projects: reads.filter((command: string) => command === 'list_projects').length,
      sessions: reads.filter((command: string) => command === 'list_sessions').length,
    };
    for (let i = 0; i < 2; i++) {
      preview.__previewEmit('local-mcp-projects-changed', {});
      preview.__previewEmit('sessions-changed', {});
    }
    return counts;
  });
  const refreshCounts = () => page.evaluate(() => {
    const reads: string[] = (window as any).__mcpDisplayReads ?? [];
    return {
      projects: reads.filter(command => command === 'list_projects').length,
      sessions: reads.filter(command => command === 'list_sessions').length,
    };
  });
  await expect.poll(async () => (await refreshCounts()).projects).toBeGreaterThanOrEqual(before.projects + 2);
  // Session refreshes can coalesce while their current read is in flight.
  await expect.poll(async () => (await refreshCounts()).sessions).toBeGreaterThan(before.sessions);
  await expect(task).toHaveCount(1);
  await expect(page.locator('#navigation [data-thread-group="review"] .task-item[data-id="mcp-display-task"]')).toBeVisible();
  await expect(task).toContainText('MCP display fixture finished task');
  // Confirm before any intentional navigation: the open conversation, its
  // unsent text and keyboard focus have not been replaced by the refresh.
  await expect(selected).toHaveAttribute('data-id', 'session-1');
  await expect(prompt).toHaveValue(draft);
  await expect(prompt).toBeFocused();
  await page.getByRole('button', { name: 'Filter projects', exact: true }).click();
  const projects = page.getByRole('dialog', { name: 'Filter projects', exact: true });
  await expect(projects.getByText('MCP display fixture project', { exact: true })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(projects).toHaveCount(0);
  await expect(task).toHaveCount(1);
  await task.click();
  await expect(selected).toHaveAttribute('data-id', 'mcp-display-task');
  await expect(page.locator('#transcript').getByText('MCP display fixture completed result.', { exact: true })).toBeVisible();
  expect(await page.evaluate(() => (window as any).__mcpDisplayUnexpected ?? [])).toEqual([]);
  console.log('Local MCP inert display refresh reads:', JSON.stringify({ before, after: await refreshCounts() }));
});
