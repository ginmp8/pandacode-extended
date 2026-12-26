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
