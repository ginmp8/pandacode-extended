import { expect, test } from '@playwright/test';

const savedModelId = 'fixture-neutral-model';

test('an unavailable saved worker model keeps its identity and accessible description', async ({ page }, testInfo) => {
  const baseURL = String(testInfo.project.use.baseURL);
  const localOrigin = new URL(baseURL).origin;
  const fixturePath = '/profile-accessibility-fixture';
  const blockedRequests: string[] = [];

  await page.routeWebSocket('**/*', socket => socket.close());
  await page.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin === localOrigin && url.pathname === fixturePath) {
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
  const mounted = await page.evaluate(async modelId => {
    const modulePath = '/src/architect.ts';
    const { mountArchitectSetup } = await import(modulePath);
    const host = document.querySelector<HTMLElement>('#fixture-host')!;
    const setup = {
      architect: { provider: 'claude', model: 'fixture-neutral-architect-model', reasoningEffort: null },
      config: {
        workers: [{ id: 'fixture-worker', name: 'Worker 1', provider: 'claude', model: modelId, reasoningEffort: null }],
        maxParallel: 1,
        maxRounds: 8,
        maxAssignments: 24,
        workspace: 'shared',
        summaryLimit: 3072,
      },
    };
    const task = {
      id: 'fixture-task',
      projectId: 'fixture-project',
      worktreePath: null,
      title: 'Fixture task',
      provider: 'claude',
      model: 'fixture-neutral-task-model',
      mode: 'ask',
      status: 'pending',
      createdAt: 1,
      updatedAt: 1,
      lastResponseAt: null,
      archived: false,
      resumeId: null,
    };
    const library = {
      enabled: true,
      lastSetup: setup,
      activeProfileId: 'fixture-profile',
      profiles: [{ id: 'fixture-profile', name: 'Saved fixture profile', setup, updatedAt: 1 }],
    };
    const providers = [{ id: 'claude', name: 'Claude', installed: false, path: null, version: '', models: [] }];
    const fixtureBefore = JSON.stringify({ task, library, providers });
    const callbacks = { loadModels: [] as string[], save: [] as unknown[] };
    const dispose = mountArchitectSetup(host, {
      task,
      team: null,
      library,
      providers,
      loadModels: async provider => {
        callbacks.loadModels.push(provider);
        throw new Error('Unexpected model discovery in passive fixture');
      },
      save: async (config, architect, profileId) => {
        callbacks.save.push({ config, architect, profileId });
        throw new Error('Unexpected save in passive fixture');
      },
    });
    await Promise.resolve();
    await Promise.resolve();
    const fixtureAfter = JSON.stringify({ task, library, providers });
    const workerButton = host.querySelector<HTMLButtonElement>('.architect-profile .architect-model');
    const result = {
      buttonCount: host.querySelectorAll('.architect-profile .architect-model').length,
      accessibleName: workerButton?.getAttribute('aria-label') ?? null,
      visibleText: workerButton?.innerText ?? '',
      callbacks,
      fixtureBefore,
      fixtureAfter,
      nativeApiPresent: '__TAURI_INTERNALS__' in window,
    };
    dispose();
    return result;
  }, savedModelId);

  const workerButton = page.getByRole('button', { name: 'Choose model for worker 1' });
  await expect(workerButton).toBeVisible();
  expect(mounted.buttonCount).toBe(1);
  expect(mounted.accessibleName).toBe('Choose model for worker 1');
  await expect(workerButton).toContainText(savedModelId);
  await expect(workerButton).toContainText('Harness not installed');
  expect(mounted.visibleText).toContain(savedModelId);
  expect(mounted.visibleText).toContain('Harness not installed');
  expect(mounted.callbacks).toEqual({ loadModels: [], save: [] });
  expect(blockedRequests).toEqual([]);
  expect(mounted.nativeApiPresent).toBe(false);
  expect(mounted.fixtureAfter).toBe(mounted.fixtureBefore);
  await expect(workerButton).toHaveAccessibleDescription(new RegExp(`${savedModelId}.*Harness not installed`));
});
