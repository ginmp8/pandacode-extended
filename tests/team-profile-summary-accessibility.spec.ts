import { expect, test } from '@playwright/test';
import type { TeamLibrary, TeamSetup } from '../src/architect-types';

test('a mounted team profile summary describes its saved and modified state', async ({ page }, testInfo) => {
  const baseURL = String(testInfo.project.use.baseURL);
  const localOrigin = new URL(baseURL).origin;
  const fixturePath = '/team-profile-summary-fixture';
  const profileName = 'Local QA crew';
  const blockedRequests: string[] = [];

  await page.routeWebSocket('**/*', socket => socket.close());
  await page.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (route.request().method() === 'GET' && url.origin === localOrigin && url.pathname === fixturePath) {
      await route.fulfill({
        contentType: 'text/html',
        body: '<!doctype html><html><head></head><body><main id="fixture-host"></main></body></html>',
      });
      return;
    }

    const localModuleAsset = url.origin === localOrigin
      && /^\/(?:src|node_modules|@vite|@id|@fs)\//.test(url.pathname);
    const forbiddenModule = /(?:^|\/)(?:preview|web-bridge)(?:\.[^/]*)?$/.test(url.pathname)
      || /tauri/i.test(url.pathname);
    if (route.request().method() === 'GET' && localModuleAsset && !forbiddenModule) {
      await route.continue();
      return;
    }

    blockedRequests.push(`${route.request().method()} ${url.href}`);
    await route.abort();
  });

  await page.goto(fixturePath);
  await page.evaluate(async name => {
    const modulePath = '/src/team-profiles.ts';
    const { mountTeamProfiles } = await import(modulePath);
    const host = document.querySelector<HTMLElement>('#fixture-host')!;
    const setup: TeamSetup = {
      architect: { provider: 'claude', model: 'fixture-architect-model', reasoningEffort: null },
      config: {
        workers: [{
          id: 'fixture-worker-slot',
          name: 'Worker 1',
          provider: 'claude',
          model: 'fixture-worker-model',
          reasoningEffort: null,
        }],
        maxParallel: 1,
        maxRounds: 8,
        maxAssignments: 24,
        workspace: 'shared',
        summaryLimit: 3072,
      },
    };
    const library: TeamLibrary = {
      enabled: true,
      lastSetup: structuredClone(setup),
      activeProfileId: 'fixture-team-profile',
      profiles: [{ id: 'fixture-team-profile', name, setup: structuredClone(setup), updatedAt: 1 }],
    };
    let draft: TeamSetup = structuredClone(setup);
    const forbiddenCallbacks: string[] = [];
    const mounted = mountTeamProfiles(host, {
      library,
      read: () => structuredClone(draft),
      apply: () => {
        forbiddenCallbacks.push('apply');
        throw new Error('Unexpected apply in passive fixture');
      },
      busy: () => {
        forbiddenCallbacks.push('busy');
        throw new Error('Unexpected busy change in passive fixture');
      },
    });

    type FixtureWindow = Window & {
      __teamProfileAccessibilityFixture?: {
        forbiddenCallbacks: string[];
        markModified: () => void;
      };
    };
    (window as FixtureWindow).__teamProfileAccessibilityFixture = {
      forbiddenCallbacks,
      markModified: () => {
        draft.config.workers[0].model = 'fixture-modified-worker-model';
        mounted.changed();
      },
    };
  }, profileName);

  const picker = page.getByRole('button', { name: 'Choose team profile' });
  const profileLabel = page.locator('.team-library-picker > span');
  const status = page.getByRole('status');
  await expect(picker).toHaveAccessibleName('Choose team profile');
  await expect(profileLabel).toBeVisible();
  await expect(profileLabel).toHaveText(profileName);
  await expect(status).toBeVisible();
  await expect(status).toHaveText('Saved');
  await expect.soft(picker).toHaveAccessibleDescription(/Local QA crew[\s\S]*Saved/);

  await page.evaluate(() => {
    const fixture = (window as Window & {
      __teamProfileAccessibilityFixture?: { markModified: () => void };
    }).__teamProfileAccessibilityFixture!;
    fixture.markModified();
  });

  await expect(profileLabel).toHaveText(profileName);
  await expect(status).toHaveText('Modified');
  await expect.soft(picker).toHaveAccessibleDescription(/Local QA crew[\s\S]*Modified/);
  const forbiddenCallbacks = await page.evaluate(() => (window as Window & {
    __teamProfileAccessibilityFixture?: { forbiddenCallbacks: string[] };
  }).__teamProfileAccessibilityFixture!.forbiddenCallbacks);
  expect(forbiddenCallbacks).toEqual([]);
  expect(blockedRequests).toEqual([]);
});
