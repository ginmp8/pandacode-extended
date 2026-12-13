import { expect, test, type Page } from '@playwright/test';
import { capturePreviewBoot } from './preview-boot-diagnostics.mjs';

const sidebar = (page: Page) => page.getByRole('region', { name: 'Bots', exact: true });

// Keep diagnostics out of native code; record only synthetic preview identities.
function installChannelStageTrace(): void {
  const w = window as Window & { __previewChannelTrace?: (event: Record<string, unknown>) => void };
  let receipt = 0, receiptCommand: unknown = null;
  const trace = (event: Record<string, unknown>) => {
    if (event.stage === 'response') { receipt++; receiptCommand = event.command; }
    console.info('[channel-stage] ' + JSON.stringify({ ...event, receipt, receiptCommand,
      at: Math.round(performance.now()) }));
  };
  w.__previewChannelTrace = trace;
  const identities = new WeakMap<Element, number>();
  let sequence = 0, previous = '';
  const identity = (element: Element | null) => {
    if (!element) return null;
    if (!identities.has(element)) identities.set(element, ++sequence);
    return identities.get(element);
  };
  const snapshot = () => {
    const inspector = document.querySelector<HTMLElement>('#inspector');
    const dialog = document.querySelector<HTMLDialogElement>('#dialog');
    const content = inspector?.querySelector<HTMLElement>('#inspector-content');
    const body = dialog?.querySelector<HTMLElement>('.council-inspection-body');
    const refresh = dialog?.querySelector<HTMLButtonElement>('.council-inspection-refresh') ?? null;
    const bodyText = body?.textContent ?? '';
    const state = {
      stage: 'render', receipt, receiptCommand, inspector: identity(inspector), dialog: identity(dialog),
      changes: Boolean(content?.querySelector('.changes-view')), changesHidden: content?.hidden,
      inspectorHidden: inspector?.hidden, dialogOpen: dialog?.open,
      body: identity(body ?? null), refresh: identity(refresh), disabled: refresh?.disabled,
      ariaDisabled: refresh?.getAttribute('aria-disabled'), busy: refresh?.getAttribute('aria-busy'),
      mismatch: Boolean(body?.querySelector('[role="alert"]')),
      unverified: bodyText.includes('Native pass not verified'),
      verified: bodyText.includes('Verified native pass'),
      foreignFinding: bodyText.includes('Other Channel secret finding'),
    };
    const serialized = JSON.stringify(state);
    if (serialized !== previous) { previous = serialized; trace(state); }
  };
  const observer = new MutationObserver(snapshot);
  const attach = (): boolean => {
    const inspector = document.querySelector('#inspector');
    const dialog = document.querySelector('#dialog');
    if (!inspector || !dialog) return false;
    for (const target of [inspector, dialog]) observer.observe(target, { subtree: true, childList: true,
      characterData: true, attributes: true,
      attributeFilter: ['hidden', 'open', 'disabled', 'aria-disabled', 'aria-busy'] });
    snapshot();
    return true;
  };
  // The asynchronous application module can mount both roots after DOMContentLoaded.
  // Observe document mounting until the real targets exist, then narrow the observer.
  if (!attach()) {
    const mount = new MutationObserver(() => { if (attach()) mount.disconnect(); });
    mount.observe(document, { subtree: true, childList: true });
  }
  for (const event of ['pointerdown', 'click']) document.addEventListener(event, input => {
    const target = input.target instanceof Element ? input.target.closest('.council-inspection-refresh') : null;
    if (target) trace({ stage: event, refresh: identity(target) });
    const navigation = input.target instanceof Element
      ? input.target.closest<HTMLButtonElement>('[data-action="open-shared-channel"], [data-action="close-shared-channel"]') : null;
    if (navigation) trace({ stage: event, navigation: navigation.dataset.action,
      channelId: navigation.dataset.channel ?? navigation.dataset.breadcrumbChannelId,
      target: identity(navigation), sessionId: document.querySelector('#prompt')?.getAttribute('data-session-id') });
  }, true);
}

async function traceChannelStages(page: Page): Promise<void> {
  page.on('console', message => {
    const value = message.text();
    if (value.startsWith('[channel-stage] ')) console.log(value);
  });
  await page.addInitScript(installChannelStageTrace);
}

async function traceChannelExpectation(name: string, startedAt: number, check: () => Promise<void>): Promise<void> {
  const log = (stage: string) => console.log('[channel-stage] ' + JSON.stringify({ stage, name, elapsed: Date.now() - startedAt }));
  log('expectation-start');
  await check();
  log('expectation-passed');
}

function inspectS2Draft(form: Element, { stage, submit }: { stage: string; submit: boolean }): void {
  const target = form as HTMLFormElement;
  const w = window as Window & { __channelS2DraftTrace?: { identities: WeakMap<Element, number>; sequence: number } };
  const trace = w.__channelS2DraftTrace ??= { identities: new WeakMap(), sequence: 0 };
  const identity = (node: Element | null | undefined): number | null => {
    if (!node) return null;
    if (!trace.identities.has(node)) trace.identities.set(node, ++trace.sequence);
    return trace.identities.get(node)!;
  };
  const read = () => {
    const live = document.querySelector<HTMLFormElement>('#shared-channel-composer');
    const input = live?.querySelector<HTMLInputElement>('input[name="councilForceEscalation"]');
    const enabled = live?.querySelector<HTMLInputElement>('input[name="councilEnabled"]');
    const trigger = live?.querySelector<HTMLButtonElement>('.bc-council-trigger');
    const panel = live?.querySelector('.bc-council-panel');
    const data = live ? new FormData(live) : null;
    return { owner: live?.dataset.channelId ?? null, sameForm: live === target,
      at: Math.round(performance.now()), formId: identity(live), triggerId: identity(trigger), panelId: identity(panel),
      enabled: enabled?.checked ?? null, enabledSubmitted: data?.get('councilEnabled') ?? null,
      triggerLabel: trigger?.getAttribute('aria-label') ?? null, triggerDisabled: trigger?.disabled ?? null,
      triggerExpanded: trigger?.getAttribute('aria-expanded') ?? null,
      checked: input?.checked ?? null, disabled: input?.disabled ?? null,
      submitted: data?.get('councilForceEscalation') ?? null,
      open: panel?.matches(':popover-open') ?? false };
  };
  const before = read();
  if (submit) target.requestSubmit();
  console.info('[channel-s2-draft] ' + JSON.stringify({ stage, before, after: read() }));
}

function installLateChannelPostTrace(): void {
  const w = window as Window & { __traceLateChannelPost?: (stage: string, event?: Event) => void; __releaseLaunchPost?: () => void };
  const identities = new WeakMap<Element, number>();
  let sequence = 0;
  const identity = (element: Element | null): number | null => {
    if (!element) return null;
    if (!identities.has(element)) identities.set(element, ++sequence);
    return identities.get(element)!;
  };
  const trace = (stage: string, event?: Event): void => {
    const form = document.querySelector<HTMLFormElement>('#shared-channel-composer');
    const send = form?.querySelector<HTMLButtonElement>('button[type=submit]') ?? null;
    const prompt = form?.querySelector<HTMLTextAreaElement>('#shared-channel-prompt');
    const target = event?.target instanceof Element ? event.target : null;
    const targetButton = target?.closest('button[type=submit]') ?? null;
    const hit = event instanceof MouseEvent ? document.elementFromPoint(event.clientX, event.clientY)?.closest('button[type=submit]') ?? null : null;
    console.info('[late-channel-post] ' + JSON.stringify({ stage, at: Math.round(performance.now()),
      owner: form?.dataset.channelId ?? null,
      form: identity(form), send: identity(send), targetForm: identity(target?.closest('form') ?? null),
      targetButton: identity(targetButton), hit: identity(hit), draftLength: prompt?.value.length ?? null,
      disabled: send?.disabled ?? null, installed: typeof w.__releaseLaunchPost === 'function' }));
  };
  w.__traceLateChannelPost = trace;
  for (const type of ['input', 'pointerdown', 'pointerup', 'click', 'submit']) {
    document.addEventListener(type, event => {
      const target = event.target instanceof Element ? event.target : null;
      if (target?.closest('#shared-channel-composer')) trace(type, event);
    }, true);
  }
  document.addEventListener('DOMContentLoaded', () => {
    const area = document.querySelector('#composer-area');
    if (!area) return;
    let last = '';
    const observe = (): void => {
      const form = area.querySelector('#shared-channel-composer');
      const send = form?.querySelector('button[type=submit]') ?? null;
      const next = `${identity(form)}:${identity(send)}`;
      if (next !== last) { last = next; trace('composer-identity'); }
    };
    new MutationObserver(observe).observe(area, { childList: true, subtree: true });
    observe();
  }, { once: true });
}

// Wait for a real detail refresh, not just the notification. With unchanged
// controls the form must retain its identity, including its live event targets.
async function refreshUnchangedChannel(page: Page, channelId?: string): Promise<void> {
  const form = await page.locator('#shared-channel-composer').elementHandle();
  expect(form).not.toBeNull();
  // The history container may now survive a native refresh. A transient
  // non-delivery marker is removed only when the history is reconciled.
  const activeChannelId = await page.evaluate(id => {
    const history = document.querySelector('.bc-history');
    const active = history?.closest<HTMLElement>('.bc-channel')?.dataset.channelId;
    if (!history || !active || (id && id !== active)) throw new Error('Expected the active Channel history.');
    (window as any).__traceLateChannelPost?.('refresh-start');
    const marker = document.createElement('span');
    marker.hidden = true;
    marker.dataset.channelRefreshMarker = 'true';
    history.append(marker);
    (window as any).__previewEmit('bot-shared-channel-changed', id ? { channelId: id } : {});
    return active;
  }, channelId);
  await expect(page.locator('[data-channel-refresh-marker]')).toHaveCount(0);
  await expect(page.locator('.bc-channel')).toHaveAttribute('data-channel-id', activeChannelId);
  await expect(page.locator('.bc-history')).toBeVisible();
  expect(await page.evaluate(old => {
    (window as any).__traceLateChannelPost?.('refresh-end');
    return document.querySelector('#shared-channel-composer') === old && old?.isConnected;
  }, form)).toBe(true);
}

// Evidence-only scenarios do not exercise the project Changes view. Start with
// a supported persisted Files preference to avoid warming unrelated diff grammars.
// Leave the explicit boot/Changes restoration scenarios on the normal default.
async function preferFilesForChannelEvidence(page: Page): Promise<void> {
  await page.addInitScript(() => {
    if (localStorage.getItem('pandacode.inspector.tabs') === null) {
      localStorage.setItem('pandacode.inspector.tabs', JSON.stringify({ open: ['files'], selected: 'files' }));
    }
  });
}

async function showBots(page: Page): Promise<void> {
  // Channel scenarios exercise the real Channel controls, not the sidebar toggle.
  // Start in the persisted Bots view to avoid spending their timeout on unrelated
  // navigation; never overwrite an explicit preference on a later reload.
  await page.addInitScript(() => {
    if (localStorage.getItem('pandacode.sidebarView') === null) {
      localStorage.setItem('pandacode.sidebarView', 'bots');
    }
  });
  await page.goto('/?bots=sample');
  const bar = page.locator('.sidebar-bots-bar');
  if (await bar.getAttribute('aria-pressed') !== 'true') await bar.click();
  await expect(sidebar(page)).toBeVisible();
}

// Seed the real preview Channel, not a detached DOM-only assignment: native
// reads and Channel refresh notifications must use the same delivery identity.
async function seedCouncilDelivery(page: Page, state: 'Passed' | 'Reviewing' | 'Needs correction', lowest: number | null, acceptanceRevision?: string, sessionId = 'channel-root'): Promise<void> {
  const delivery = {
    id: 'delivery-one', kind: 'assigned', authorBotId: null, text: '', status: state === 'Needs correction' ? 'In progress' : 'Completed', createdAt: 1,
    council: { cycleId: 'cycle-one', sessionId, state,
      round: 1, target: 9, lowest, artifactRevision: 'artifact', acceptanceRevision, reviewers: [] },
  };
  await seedPreviewChannelDelivery(page, delivery);
}

async function seedPreviewChannelDelivery(page: Page, delivery: object): Promise<void> {
  // Inject fixture data before the module boots. Rewriting a Vite module with
  // page.route is unnecessary and disables the browser's HTTP cache.
  await page.addInitScript(message => {
    (window as Window & { __previewSampleChannelMessages?: object[] }).__previewSampleChannelMessages = [message];
  }, delivery);
}
test.describe('shared bot channels', () => {

  test('loads actual file icons without importing the entire icon catalog in Channel preview', async ({ page }) => {
    const iconModules: string[] = [];
    page.on('request', request => {
      const url = new URL(request.url());
      if (url.pathname.includes('/material-icon-theme/icons/') &&
          url.searchParams.has('import') && url.searchParams.has('url')) iconModules.push(url.pathname);
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
    // This suite uses the actual Vite preview modules (including preview-bots
    // fixture routes), so exercise the same dev asset resolver as the application.
    const urls = await page.evaluate(async moduleUrl => {
      const { fileIconUrl } = await import(moduleUrl);
      const urls: string[] = [fileIconUrl('example.unknown', false), fileIconUrl('README.md', false)];
      await Promise.all(urls.map(async url => {
        const image = new Image();
        image.src = url;
        await image.decode();
      }));
      return urls;
    }, '/src/file-icons.ts');
    expect(urls.map(url => new URL(url).pathname.split('/').at(-1))).toEqual(['file.svg', 'markdown.svg']);
    expect(iconModules, 'unused SVG URL modules must not compete with Channel rendering').toEqual([]);
  });

  // Freeze only the unscoped startup queue read. The real preview still serves
  // all sidebar, Channel, task, and inspector requests normally.
  async function holdBootQueue(page: Page, startedAt: number): Promise<() => void> {
    await traceChannelStages(page);
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    const ingress: Record<string, unknown>[] = [];
    let acknowledgeIngress!: () => void;
    const ingressReady = new Promise<void>(resolve => { acknowledgeIngress = resolve; });
    // Browser invocation acknowledges the actual preview command on the test
    // runner, before waiting for release. Do not poll a page-local marker.
    await page.exposeFunction('__previewBootQueueGate', (args: Record<string, unknown>) => {
      ingress.push(args);
      console.log('[channel-stage] ' + JSON.stringify({ stage: 'request', command: 'queue_list',
        scoped: Boolean(args.sessionId), elapsed: Date.now() - startedAt }));
      acknowledgeIngress();
      return held;
    });
    page.once('close', release);
    await page.addInitScript(() => {
      localStorage.setItem('pandacode.project', 'project-1');
      const w = window as Window & {
        __previewBootQueueGate?: unknown;
        __previewBootQueueTrace?: (event: Record<string, unknown>) => void;
      };
      w.__previewBootQueueTrace = event => console.info('[channel-stage] ' + JSON.stringify({
        ...event, at: Math.round(performance.now()), readyState: document.readyState,
      }));
      w.__previewBootQueueTrace({ stage: 'boot-fixture-installed',
        gateInstalled: typeof w.__previewBootQueueGate === 'function' });
    });
    await showBots(page);
    // Startup can be cold before the queue command even exists. The boot-only
    // fixture owns a bounded setup budget; actual ingress, not a timer or a
    // page-local marker, must acknowledge the held command before navigation.
    // The sidebar witness describes the held-queue state, not the cold module
    // import before that state exists. Keep its five-second assertion and the
    // fixture's twenty-second setup deadline, and require both before release.
    await ingressReady;
    await expect(sidebar(page).getByRole('button', { name: '#launch' })).toBeVisible();
    expect(ingress[0]?.sessionId).toBeUndefined();
    await expect(page.locator('html')).not.toHaveAttribute('data-preview-boot-complete', 'true');
    console.log('[channel-stage] ' + JSON.stringify({ stage: 'boot-setup-ready', elapsed: Date.now() - startedAt }));
    return release;
  }

  async function releaseBootQueue(page: Page, release: () => void): Promise<void> {
    // The host's release resolves the exposed binding, not the browser's
    // awaited queue read. Arm the acknowledgement before releasing it so the
    // existing readiness budget measures restoration after browser ingress.
    const acknowledged = page.waitForEvent('console', {
      timeout: 5_000,
      predicate: message => {
        const value = message.text();
        const prefix = '[channel-stage] ';
        if (!value.startsWith(prefix)) return false;
        try {
          const event = JSON.parse(value.slice(prefix.length));
          return event?.stage === 'boot-gate-released' && event.command === 'queue_list'
            && event.scoped === false && event.gateInstalled === true;
        } catch { return false; }
      },
    });
    release();
    await acknowledged;
    // Positive completion barrier: assertions cannot pass simply because the
    // delayed default openThread has not run yet.
    await expect(page.locator('html')).toHaveAttribute('data-preview-boot-complete', 'true');
  }

  // Playwright gives an explicitly timed fixture its own setup deadline. Keep
  // the existing 20s test body and 5s DOM expectations unchanged; report cold
  // startup separately instead of spending the navigation budget before ingress.
  const bootTest = test.extend<{ heldBoot: { release: () => void; startedAt: number } }>({
    heldBoot: [async ({ page }, use) => {
      const startedAt = Date.now();
      const release = await holdBootQueue(page, startedAt);
      try { await use({ release, startedAt }); }
      finally { release(); }
    }, { timeout: 20_000 }],
  });

  bootTest('a Channel selected during the boot queue read survives default task restoration', async ({ page, heldBoot }) => {
    const { startedAt, release } = heldBoot;
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    const changes = page.locator('#inspector-content .changes-view');
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    // The two positive assertions describe the same Channel, with no intervening
    // mutation. Keep the negative inspector check after its identity is proven.
    await Promise.all([
      expect(channel).toHaveAttribute('data-channel-id', 'sample-launch'),
      expect(channel.locator('.bc-history')).toBeVisible(),
    ]);
    await expect(changes).toHaveCount(0);
    await releaseBootQueue(page, release);
    await traceChannelExpectation('boot-intent-after-release', startedAt, async () => {
      await Promise.all([
        expect(channel).toHaveAttribute('data-channel-id', 'sample-launch'),
        expect(channel.locator('.bc-history')).toBeVisible(),
      ]);
      await Promise.all([
        expect(changes).toHaveCount(0),
        expect(page.locator('#inspector-toggle')).not.toHaveClass(/\bactive\b/),
      ]);
    });
    // Leaving the Channel must still restore the ordinary project task and its
    // inspector; merely skipping default task initialization is not sufficient.
    await page.getByRole('button', { name: 'Back to conversation' }).click();
    await traceChannelExpectation('boot-intent-restored-changes', startedAt, async () => {
      await Promise.all([
        expect(channel).toHaveCount(0),
        expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-1'),
      ]);
      // Changes must still be visible for the restored task, not merely any task.
      await expect(changes).toBeVisible();
    });
  });

  bootTest('the boot queue read restores the ordinary default without Channel intent', async ({ page, heldBoot }) => {
    const { startedAt, release } = heldBoot;
    await releaseBootQueue(page, release);
    await traceChannelExpectation('boot-no-intent-restored-changes', startedAt, async () => {
      await expect(page.locator('.conversation-pane.channel-thread .bc-channel')).toHaveCount(0);
      await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-1');
      await expect(page.locator('#inspector-content .changes-view')).toBeVisible();
    });
  });

  test('does not mount project Changes behind a Channel and restores Changes on return', async ({ page }) => {
    test.setTimeout(60_000);
    await traceChannelStages(page);
    // Sample bot conversations can become the most recent tasks before boot
    // chooses its default. This test requires the ordinary project, not a bot.
    await page.addInitScript(() => localStorage.setItem('pandacode.project', 'project-1'));
    await showBots(page);
    // Sidebar readiness is independent of task/inspector restoration. Await
    // the real boot completion within the existing test deadline; keep the
    // original Changes assertions and their own assertion deadlines intact.
    await page.locator('html[data-preview-boot-complete="true"]').waitFor({ state: 'attached' });
    await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-1');
    const changes = page.locator('#inspector-content .changes-view');
    await expect(changes).toBeVisible();
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.bc-channel')).toHaveAttribute('data-channel-id', 'sample-launch');
    await expect(changes).toHaveCount(0);
    await refreshUnchangedChannel(page, 'sample-launch');
    await expect(changes).toHaveCount(0);
    await page.getByRole('button', { name: 'Back to conversation' }).click();
    await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-1');
    await expect(changes).toBeVisible();
  });

  test('Channel navigation does not start a cold diff engine until Changes is requested', async ({ page }) => {
    test.setTimeout(60_000);
    await page.addInitScript(() => {
      localStorage.setItem('pandacode.inspector.tabs', JSON.stringify({ open: ['changes', 'files'], selected: 'files' }));
    });
    const diffRequests: string[] = [];
    page.on('request', request => {
      const url = new URL(request.url());
      if (url.pathname === '/src/diff-viewer.ts') diffRequests.push(url.pathname);
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.bc-channel')).toHaveAttribute('data-channel-id', 'sample-launch');
    await refreshUnchangedChannel(page, 'sample-launch');
    expect(diffRequests, 'unrelated Channel work must not warm a cold diff viewer').toEqual([]);
    await page.getByRole('button', { name: 'Back to conversation' }).click();
    await page.locator('#inspector .inspector-tab[data-view="changes"] .inspector-tab-button').click();
    await expect(page.locator('#inspector-content .changes-view')).toBeVisible();
    await expect(page.locator('#inspector-content .diff-viewer[data-diff-state="ready"]').first()).toBeVisible();
    expect(diffRequests.length).toBeGreaterThan(0);
  });

  test('retains the Channel Back control through a native detail refresh', async ({ page }) => {
    test.setTimeout(60_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: /^Chat with Scout/ }).click();
    await expect(page.locator('#composer #prompt')).toBeVisible();
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('#breadcrumb')).toContainText('#launch');
    const back = page.getByRole('button', { name: 'Back to conversation' });
    await expect(back).toBeVisible();
    const original = await back.elementHandle();
    expect(original).not.toBeNull();
    await back.focus();
    await back.hover();
    await page.mouse.down();
    try {
      await refreshUnchangedChannel(page, 'sample-launch');
      expect(await page.evaluate(old => old === document.querySelector('#breadcrumb .channel-back') && old === document.activeElement && old?.isConnected, original)).toBe(true);
    } finally {
      await page.mouse.up();
    }
    await expect(page.locator('#breadcrumb .bot-crumb')).toContainText('Scout');
    await expect(page.locator('.conversation-pane')).not.toHaveClass(/channel-thread/);
    await expect(page.locator('#composer #prompt')).toBeVisible();
  });

  test('keeps the Channel settings button connected through a native detail refresh', async ({ page }) => {
    test.setTimeout(60_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const settings = page.locator('.bc-channel').getByRole('button', { name: 'Channel settings' });
    await expect(settings).toBeVisible();
    const original = await settings.elementHandle();
    expect(original).not.toBeNull();
    await settings.focus();
    await settings.hover();
    await page.mouse.down();
    await refreshUnchangedChannel(page, 'sample-launch');
    const retained = await page.evaluate(old => document.querySelector('.bc-channel .bc-settings') === old, original);
    await page.mouse.up();
    expect(retained).toBe(true);
    await expect(page.getByRole('dialog', { name: 'Channel settings' })).toBeVisible();
  });

  test('keeps a focused Channel Council acceptance action connected through a native refresh', async ({ page }) => {
    test.setTimeout(60_000);
    await seedCouncilDelivery(page, 'Needs correction', 7, 'revision-one');
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const acceptance = page.locator('.bc-history [data-delivery-id="delivery-one"]')
      .and(page.getByRole('button', { name: 'Accept with reason' }));
    await expect(acceptance).toBeVisible();
    const original = await acceptance.elementHandle();
    expect(original).not.toBeNull();
    await acceptance.focus();
    await acceptance.hover();
    // Use a removable marker rather than requiring the entire history node to
    // be replaced. Its removal proves the real refresh reached the thread.
    await page.evaluate(() => {
      const marker = document.createElement('span');
      marker.dataset.councilRefreshMarker = 'true';
      marker.hidden = true;
      document.querySelector('.bc-history')!.append(marker);
    });
    await page.mouse.down();
    try {
      await page.evaluate(() => (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' }));
      await expect(page.locator('[data-council-refresh-marker]')).toHaveCount(0);
      expect(await page.evaluate(old => old === document.activeElement && old?.isConnected, original)).toBe(true);
    } finally {
      await page.mouse.up();
    }
    await expect(page.getByRole('dialog', { name: 'Accept Council exception' })).toBeVisible();
  });

  test('retains all unchanged native Council delivery actions without requiring focus', async ({ page }) => {
    await page.goto('/?bots=sample');
    const result = await page.evaluate(async () => {
      const modulePath = '/src/bot-shared-channels.ts';
      const { replaceSharedChannelThread, sharedChannelThreadHtml } = await import(modulePath);
      const wrapper = document.createElement('div');
      const outside = document.createElement('button');
      document.body.append(wrapper, outside);
      const delivery = {
        id: 'delivery-one', kind: 'assigned', authorBotId: null, text: '', status: 'In progress', createdAt: 1,
        council: { cycleId: 'cycle-one', sessionId: 'channel-root', state: 'Needs correction',
          round: 1, target: 9, lowest: 7, artifactRevision: 'artifact', acceptanceRevision: 'revision-one', reviewers: [] },
      };
      const second = { ...delivery, id: 'delivery-two' };
      const detail = { id: 'channel-one', name: 'launch', memberIds: [], leadBotId: null,
        archived: false, updatedAt: 1, activeBotIds: [], messages: [delivery, second] };
      const selector = '[data-action="channel-council-accept"]';
      const render = (channel: typeof detail) => replaceSharedChannelThread(wrapper, sharedChannelThreadHtml(channel, []));
      const reset = () => {
        wrapper.innerHTML = sharedChannelThreadHtml(detail, []);
        outside.focus();
        return [...wrapper.querySelectorAll<HTMLButtonElement>(selector)];
      };
      try {
        let [first, other] = reset();
        render(detail);
        const unfocused = first.isConnected && other.isConnected;
        [first, other] = reset();
        first.focus();
        render(detail);
        const focused = first.isConnected && other.isConnected && document.activeElement === first;
        [first, other] = reset();
        render({ ...detail, messages: [delivery, { ...second, council: { ...second.council, acceptanceRevision: 'revision-two' } }] });
        const revision = first.isConnected && !other.isConnected
          && wrapper.querySelector<HTMLButtonElement>('[data-delivery-id="delivery-two"]' + selector)?.dataset.acceptanceRevision === 'revision-two';
        [first, other] = reset();
        render({ ...detail, messages: [delivery, { ...second, council: { ...second.council, artifactRevision: 'artifact-two' } }] });
        const artifact = first.isConnected && !other.isConnected
          && wrapper.querySelector<HTMLElement>('.bc-assigned[data-message-id="delivery-two"]')?.dataset.councilArtifactRevision === 'artifact-two';
        [first, other] = reset();
        render({ ...detail, messages: [delivery, { ...second, council: { ...second.council, cycleId: 'cycle-two' } }] });
        const cycle = first.isConnected && !other.isConnected
          && wrapper.querySelector<HTMLElement>('.bc-assigned[data-message-id="delivery-two"]')?.dataset.councilCycleId === 'cycle-two';
        [first, other] = reset();
        render({ ...detail, messages: [second] });
        const removed = !first.isConnected && other.isConnected;
        [first, other] = reset();
        render({ ...detail, messages: [delivery, delivery, second] });
        const duplicate = !first.isConnected && other.isConnected
          && wrapper.querySelectorAll('[data-message-id="delivery-one"] [data-action]').length === 0
          && wrapper.querySelectorAll('[data-message-id="delivery-one"] [role="status"]').length === 2
          && wrapper.querySelectorAll('[data-message-id="delivery-one"] .bc-council-summary').length === 0;
        render(detail);
        const recovered = other.isConnected
          && wrapper.querySelectorAll('[data-delivery-id="delivery-one"]' + selector).length === 1;
        [first, other] = reset();
        render({ ...detail, id: 'other-channel' });
        const switched = !first.isConnected && !other.isConnected;
        [first, other] = reset();
        render({ ...detail, messages: [second, delivery] });
        const reordered = first.isConnected && other.isConnected
          && [...wrapper.querySelectorAll<HTMLButtonElement>(selector)].map(button => button.dataset.deliveryId).join(',') === 'delivery-two,delivery-one';
        return { unfocused, focused, revision, artifact, cycle, removed, duplicate, recovered, switched, reordered };
      } finally {
        wrapper.remove();
        outside.remove();
      }
    });
    expect(result).toEqual({ unfocused: true, focused: true, revision: true, artifact: true, cycle: true, removed: true, duplicate: true, recovered: true, switched: true, reordered: true });
  });

  test('retains rendered Channel messages only for an unchanged native message and scope', async ({ page }) => {
    await page.goto('/?bots=sample');
    const result = await page.evaluate(async () => {
      const modulePath = '/src/bot-shared-channels.ts', domPath = '/src/dom.ts';
      const { renderSharedChannelThread } = await import(modulePath);
      const { markdownHtml } = await import(domPath);
      // Exercise the actual formatted Markdown path without depending on parser timing.
      await markdownHtml('**Original**');
      await markdownHtml('**Changed**');
      const wrapper = document.createElement('div');
      document.body.append(wrapper);
      const message = { id: 'message-one', kind: 'reply', authorBotId: 'scout',
        text: '**Original**', status: 'Completed', createdAt: 1 };
      const detail = { id: 'channel-one', name: 'launch', memberIds: ['scout'], leadBotId: 'scout',
        archived: false, updatedAt: 1, activeBotIds: [], messages: [message] };
      const errors: unknown[] = [];
      const render = (channel: typeof detail, context?: { projectId: string; sessionId?: string }) =>
        renderSharedChannelThread(wrapper, channel, [], context, (error: unknown) => errors.push(error));
      const row = () => wrapper.querySelector<HTMLElement>('.bc-message')!;
      try {
        render(detail);
        let original = row();
        const body = original.querySelector('.bc-message-text strong');
        render({ ...detail, updatedAt: 2, activeBotIds: ['scout'] });
        const retained = original === row() && !!body && body.isConnected && body.textContent === 'Original';
        const changedDetail = { ...detail, messages: [{ ...message, text: '**Changed**' }] };
        render(changedDetail);
        const changed = !original.isConnected && row().querySelector('.bc-message-text strong')?.textContent === 'Changed';
        original = row();
        const context = { projectId: 'project-one', sessionId: 'session-one' };
        render(changedDetail, context);
        const contextChanged = !original.isConnected;
        original = row();
        render({ ...changedDetail, memberIds: ['scout', 'writer'] }, context);
        const membersChanged = !original.isConnected;
        original = row();
        const other = { ...changedDetail, id: 'channel-two', memberIds: ['scout', 'writer'] };
        render(other, context);
        const channelChanged = !original.isConnected;
        original = row();
        render({ ...other, messages: [other.messages[0], { ...other.messages[0], text: '**Foreign duplicate payload**' }] }, context);
        const duplicate = !original.isConnected && wrapper.querySelectorAll('.bc-message').length === 2
          && wrapper.querySelectorAll('.bc-message-text').length === 0
          && wrapper.querySelectorAll('.bc-message [role="status"]').length === 2
          && !wrapper.textContent?.includes('Foreign duplicate payload')
          && !wrapper.textContent?.includes('Changed');
        render(other, context);
        const recovered = wrapper.querySelectorAll('.bc-message').length === 1
          && row().querySelector('.bc-message-text strong')?.textContent === 'Changed';
        render({ ...other, messages: [] }, context);
        const removed = !wrapper.querySelector('.bc-message');
        return { retained, changed, contextChanged, membersChanged, channelChanged, duplicate, recovered, removed, errors: errors.length };
      } finally { wrapper.remove(); }
    });
    expect(result).toEqual({ retained: true, changed: true, contextChanged: true, membersChanged: true, channelChanged: true, duplicate: true, recovered: true, removed: true, errors: 0 });
  });

  test('replaces focused Council actions when the native delivery identity or acceptance revision changes', async ({ page }) => {
    await page.goto('/?bots=sample');
    const result = await page.evaluate(async () => {
      const modulePath = '/src/bot-shared-channels.ts';
      const { replaceSharedChannelThread, sharedChannelThreadHtml } = await import(modulePath);
      const wrapper = document.createElement('div');
      document.body.append(wrapper);
      const delivery = {
        id: 'delivery-one', kind: 'assigned', authorBotId: null, text: '', status: 'In progress', createdAt: 1,
        council: { cycleId: 'cycle-one', sessionId: 'channel-root', state: 'Needs correction',
          round: 1, target: 9, lowest: 7, artifactRevision: 'artifact', acceptanceRevision: 'revision-one', reviewers: [] },
      };
      const detail = { id: 'channel-one', name: 'launch', memberIds: [], leadBotId: null,
        archived: false, updatedAt: 1, activeBotIds: [], messages: [delivery] };
      const selector = '[data-action="channel-council-accept"]';
      const render = (channel: typeof detail) => replaceSharedChannelThread(wrapper, sharedChannelThreadHtml(channel, []));
      const reset = () => {
        wrapper.innerHTML = sharedChannelThreadHtml(detail, []);
        const button = wrapper.querySelector<HTMLButtonElement>(selector)!;
        button.focus();
        return button;
      };
      try {
        const oldRevision = reset();
        render({ ...detail, messages: [{ ...delivery, council: { ...delivery.council, acceptanceRevision: 'revision-two' } }] });
        const revision = !oldRevision.isConnected
          && wrapper.querySelector<HTMLButtonElement>(selector)?.dataset.acceptanceRevision === 'revision-two';
        const oldDelivery = reset();
        render({ ...detail, messages: [] });
        const removed = !oldDelivery.isConnected && !wrapper.querySelector(selector);
        const oldChannel = reset();
        render({ ...detail, id: 'other-channel' });
        const switched = !oldChannel.isConnected;
        const oldDuplicate = reset();
        render({ ...detail, messages: [delivery, delivery] });
        const ambiguous = !oldDuplicate.isConnected;
        return { revision, removed, switched, ambiguous };
      } finally {
        wrapper.remove();
      }
    });
    expect(result).toEqual({ revision: true, removed: true, switched: true, ambiguous: true });
  });

  test('preserves the live Reassign target across independent Stop changes, but not changed message or roster', async ({ page }) => {
    test.setTimeout(60_000);
    await page.goto('/?bots=sample');
    const result = await page.evaluate(async () => {
      const modulePath = '/src/bot-shared-channels.ts';
      const { replaceSharedChannelActions, sharedChannelActionsHtml } = await import(modulePath);
      const wrapper = document.createElement('div');
      const form = document.createElement('form');
      wrapper.append(form);
      document.body.append(wrapper);
      const bots = [
        { id: 'scout', name: 'Scout', avatar: 'S' },
        { id: 'writer', name: 'Writer', avatar: 'W' },
      ];
      const detail = {
        id: 'channel-one', name: 'launch', memberIds: ['scout', 'writer'],
        leadBotId: 'scout', archived: false, updatedAt: 1, activeBotIds: ['scout'],
        messages: [{ id: 'message-one', kind: 'user', status: 'Stopped', authorBotId: null, text: '', createdAt: 1 }],
      };
      const render = (channel: typeof detail) => sharedChannelActionsHtml(channel, bots);
      const run = (next: typeof detail, prior = detail) => {
        wrapper.querySelector('.bc-channel-actions')?.remove();
        const previousMarkup = render(prior);
        form.insertAdjacentHTML('beforebegin', previousMarkup);
        const menu = wrapper.querySelector<HTMLElement>('.bc-reassign-menu')!;
        menu.hidden = false;
        menu.previousElementSibling!.setAttribute('aria-expanded', 'true');
        const target = menu.querySelector<HTMLButtonElement>('[data-bot="scout"]')!;
        target.focus();
        replaceSharedChannelActions(wrapper, form, previousMarkup, render(next));
        const liveMenu = wrapper.querySelector<HTMLElement>('.bc-reassign-menu');
        return {
          retained: menu.isConnected && target.isConnected && document.activeElement === target,
          open: liveMenu ? !liveMenu.hidden : false,
          stop: wrapper.querySelector('[data-shared-action="stop"]')?.textContent ?? null,
          recipients: [...wrapper.querySelectorAll<HTMLElement>('[data-shared-action="reassign"]')].map(button => button.dataset.bot),
          message: wrapper.querySelector<HTMLElement>('[data-shared-action="reassign"]')?.dataset.message ?? null,
        };
      };
      try {
        return {
          changedStop: run({ ...detail, activeBotIds: ['writer'] }),
          removedStop: run({ ...detail, activeBotIds: [] }),
          addedStop: run({ ...detail, activeBotIds: ['writer'] }, { ...detail, activeBotIds: [] }),
          changedRoster: run({ ...detail, memberIds: ['writer'], leadBotId: 'writer' }),
          changedMessage: run({ ...detail, messages: [{ ...detail.messages[0], id: 'message-two' }] }),
          removedActivity: run({ ...detail, activeBotIds: [], messages: [] }),
        };
      } finally {
        wrapper.remove();
      }
    });
    const unchanged = { retained: true, open: true, recipients: ['scout', 'writer'], message: 'message-one' };
    expect(result).toEqual({
      changedStop: { ...unchanged, stop: 'Stop Writer' },
      removedStop: { ...unchanged, stop: null },
      addedStop: { ...unchanged, stop: 'Stop Writer' },
      changedRoster: { retained: false, open: false, stop: 'Stop Scout', recipients: ['writer'], message: 'message-one' },
      changedMessage: { retained: false, open: false, stop: 'Stop Scout', recipients: ['scout', 'writer'], message: 'message-two' },
      removedActivity: { retained: false, open: false, stop: null, recipients: [], message: null },
    });
  });

  test('retains Stop through independent delivery changes but replaces changed bot identities', async ({ page }) => {
    test.setTimeout(60_000);
    await page.goto('/?bots=sample');
    const result = await page.evaluate(async () => {
      const modulePath = '/src/bot-shared-channels.ts';
      const { replaceSharedChannelActions, sharedChannelActionsHtml } = await import(modulePath);
      const wrapper = document.createElement('div');
      document.body.append(wrapper);
      const bots = [{ id: 'scout', name: 'Scout', avatar: 'S' }, { id: 'other-scout', name: 'Scout', avatar: 'S' }];
      const detail = {
        id: 'channel-one', name: 'launch', memberIds: ['scout', 'other-scout'],
        leadBotId: 'scout', archived: false, updatedAt: 1, activeBotIds: ['scout'],
        messages: [{ id: 'message-one', kind: 'user', status: 'Stopped', authorBotId: null, text: '', createdAt: 1 }],
      };
      const render = (channel: typeof detail) => sharedChannelActionsHtml(channel, bots);
      const run = (before: typeof detail, after: typeof detail) => {
        const previousMarkup = render(before);
        wrapper.innerHTML = previousMarkup + '<form></form>';
        const stop = wrapper.querySelector<HTMLButtonElement>('[data-shared-action="stop"]')!;
        stop.focus();
        const menu = wrapper.querySelector<HTMLElement>('.bc-reassign-menu');
        if (menu) {
          menu.hidden = false;
          menu.previousElementSibling!.setAttribute('aria-expanded', 'true');
        }
        replaceSharedChannelActions(wrapper, wrapper.querySelector('form')!, previousMarkup, render(after));
        const next = wrapper.querySelector<HTMLButtonElement>('[data-shared-action="stop"]')!;
        return {
          retained: next === stop && stop.isConnected,
          focused: document.activeElement === next,
          targets: JSON.parse(next.dataset.stopBots ?? 'null'),
          label: next.textContent,
          menuOpen: wrapper.querySelector<HTMLElement>('.bc-reassign-menu')?.hidden === false,
          message: wrapper.querySelector<HTMLElement>('[data-shared-action="continue"]')?.dataset.message ?? null,
        };
      };
      const changedMessage = { ...detail, messages: [{ ...detail.messages[0], id: 'message-two' }] };
      try {
        return {
          newMessage: run(detail, changedMessage),
          removedMessage: run(detail, { ...detail, messages: [] }),
          addedMessage: run({ ...detail, messages: [] }, changedMessage),
          changedIdentity: run(detail, { ...changedMessage, activeBotIds: ['other-scout'] }),
          unchangedMenu: run(detail, { ...detail, activeBotIds: ['other-scout'] }),
        };
      } finally {
        wrapper.remove();
      }
    });
    const retained = { retained: true, focused: true, targets: ['scout'], label: 'Stop Scout', menuOpen: false };
    const replaced = { ...retained, retained: false, focused: false, targets: ['other-scout'] };
    expect(result).toEqual({
      newMessage: { ...retained, message: 'message-two' },
      removedMessage: { ...retained, message: null },
      addedMessage: { ...retained, message: 'message-two' },
      changedIdentity: { ...replaced, message: 'message-two' },
      unchangedMenu: { ...replaced, menuOpen: true, message: 'message-one' },
    });
  });

  test('Council form rebuild retains only unchanged same-Channel Reassign controls', async ({ page }) => {
    test.setTimeout(60_000);
    await page.goto('/?bots=sample');
    const result = await page.evaluate(async () => {
      const modulePath = '/src/bot-shared-channels.ts';
      const { replaceSharedChannelComposer, sharedChannelActionsHtml } = await import(modulePath);
      const wrapper = document.createElement('div');
      document.body.append(wrapper);
      const bots = [{ id: 'scout', name: 'Scout', avatar: 'S' }, { id: 'writer', name: 'Writer', avatar: 'W' }];
      const detail = {
        id: 'channel-one', name: 'launch', memberIds: ['scout', 'writer'],
        leadBotId: 'scout', archived: false, updatedAt: 1, activeBotIds: ['scout'],
        messages: [{ id: 'message-one', kind: 'user', status: 'Stopped', authorBotId: null, text: '', createdAt: 1 }],
      };
      const render = (channel: typeof detail) => sharedChannelActionsHtml(channel, bots);
      const formMarkup = (id: string) => '<form data-channel-id="' + id + '"><textarea></textarea></form>';
      const run = (next: typeof detail) => {
        const prior = render(detail);
        wrapper.innerHTML = prior + formMarkup(detail.id);
        const oldForm = wrapper.querySelector('form')!;
        const oldMenu = wrapper.querySelector<HTMLElement>('.bc-reassign-menu')!;
        const target = oldMenu.querySelector<HTMLButtonElement>('[data-bot="scout"]')!;
        oldMenu.hidden = false;
        oldMenu.previousElementSibling!.setAttribute('aria-expanded', 'true');
        target.focus();
        replaceSharedChannelComposer(wrapper, oldForm, next.id, prior, render(next),
          next.archived ? '' : formMarkup(next.id));
        const menu = wrapper.querySelector<HTMLElement>('.bc-reassign-menu');
        return {
          retained: menu === oldMenu && target.isConnected && document.activeElement === target,
          open: menu ? !menu.hidden : false,
          replacedForm: !oldForm.isConnected,
          channel: wrapper.querySelector('form')?.dataset.channelId ?? null,
          stop: wrapper.querySelector('[data-shared-action="stop"]')?.textContent ?? null,
        };
      };
      try {
        return {
          unchanged: run({ ...detail }),
          changedStop: run({ ...detail, activeBotIds: ['writer'] }),
          changedRoster: run({ ...detail, memberIds: ['writer'], leadBotId: 'writer' }),
          changedStatus: run({ ...detail, messages: [{ ...detail.messages[0], status: 'Failed' }] }),
          changedChannel: run({ ...detail, id: 'channel-two' }),
          archived: run({ ...detail, archived: true }),
        };
      } finally {
        wrapper.remove();
      }
    });
    const retained = { retained: true, open: true, replacedForm: true, channel: 'channel-one', stop: 'Stop Scout' };
    const closed = { ...retained, retained: false, open: false };
    expect(result).toEqual({
      unchanged: retained,
      changedStop: { ...retained, stop: 'Stop Writer' },
      changedRoster: closed,
      changedStatus: closed,
      changedChannel: { ...closed, channel: 'channel-two' },
      archived: { ...closed, channel: null, stop: null },
    });
  });

  test('bot collaboration: Council opens from the channel footer, keeps settings in the form and closes with Escape', async ({ page }) => {
    // The full preview initializes channel state before exercising the Council controls.
    test.setTimeout(60_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    const trigger = composer.locator('.bc-council-trigger');
    const panel = composer.getByRole('dialog', { name: 'Council' });

    await expect(trigger).toBeVisible({ timeout: 15_000 });
    await expect(panel).toBeHidden();
    await expect(composer.locator('.bc-council-controls')).toBeHidden();
    await trigger.click();
    await expect(panel).toBeVisible();
    await expect(trigger).toHaveAttribute('aria-expanded', 'true');
    const enabled = panel.getByRole('switch', { name: 'Council' });
    await expect(enabled).toBeFocused();
    await enabled.check();
    await panel.getByRole('button', { name: '8.5', exact: true }).click();
    await panel.getByRole('button', { name: '5', exact: true }).click();
    await expect(trigger).toHaveAttribute('aria-label', 'Council: on');
    await expect(panel.getByRole('button', { name: '8.5', exact: true })).toHaveAttribute('aria-pressed', 'true');
    const values = await composer.evaluate(form => {
      const data = new FormData(form as HTMLFormElement);
      return { enabled: data.get('councilEnabled'), target: data.get('councilTarget'), rounds: data.get('councilMaxRounds') };
    });
    expect(values).toEqual({ enabled: 'on', target: '8.5', rounds: '5' });

    // The number fields still permit values outside the presets.
    await panel.getByRole('spinbutton', { name: 'Custom target score' }).fill('6.5');
    await expect(panel.getByRole('button', { name: '8.5', exact: true })).toHaveAttribute('aria-pressed', 'false');
    await page.keyboard.press('Escape');
    await expect(panel).toBeHidden();
    await expect(trigger).toBeFocused();
    await expect(trigger).toHaveAttribute('aria-expanded', 'false');
    await expect(trigger).toHaveAttribute('aria-label', 'Council: on');
    await prompt.fill('Keep the message composer independent');
    await expect(prompt).toHaveValue('Keep the message composer independent');
    await expect(composer.locator('.bc-council-controls')).toBeHidden();

    await prompt.focus();
    await prompt.evaluate(element => (element as HTMLTextAreaElement).setSelectionRange(9, 16, 'backward'));
    await refreshUnchangedChannel(page, 'sample-launch');
    await expect(prompt).toBeFocused();
    await expect.poll(() => prompt.evaluate(element => {
      const input = element as HTMLTextAreaElement;
      return [input.selectionStart, input.selectionEnd, input.selectionDirection];
    })).toEqual([9, 16, 'backward']);
    await page.keyboard.insertText('draft');
    await expect(prompt).toHaveValue('Keep the draft composer independent');
    await expect(trigger).toHaveAttribute('aria-label', 'Council: on');
  });

  test('a late post from another Channel cannot invalidate the active Channel detail read', async ({ page }) => {
    test.setTimeout(60_000);
    page.on('console', message => {
      if (message.text().startsWith('[late-channel-post] ')) console.log(message.text());
    });
    await page.addInitScript(installLateChannelPostTrace);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_post' && args.channelId === 'sample-launch') {" +
          "window.__traceLateChannelPost?.('post-ingress'); " +
          "await new Promise(resolve => { window.__releaseLaunchPost = resolve; window.__traceLateChannelPost?.('post-held'); }); }\n" +
          "if (command === 'bot_shared_channel_detail' && window.__otherChannelGate) {" +
          " if (args.channelId === 'sample-launch') window.__lateLaunchReads = (window.__lateLaunchReads ?? 0) + 1;" +
          " else { window.__otherChannelReadStarted = true; await window.__otherChannelGate; } }\n" + match,
      );
      if (body === source) throw new Error('Delayed Channel command interceptor was not installed.');
      await route.fulfill({ response, body: body + "\nwindow.__traceLateChannelPost?.('fixture-evaluated');\n" });
      console.log('[late-channel-post] {"stage":"fixture-route-fulfilled"}');
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: 'Bot actions', exact: true }).click();
    await sidebar(page).getByRole('menu', { name: 'Bot actions', exact: true }).getByRole('menuitem', { name: 'New channel' }).click();
    const create = page.getByRole('dialog', { name: 'New channel' });
    await create.getByRole('textbox', { name: 'Channel name' }).fill('followup');
    await create.getByRole('checkbox', { name: 'Scout' }).check();
    await create.getByRole('button', { name: 'Create channel' }).click();
    await expect(sidebar(page).getByRole('button', { name: '#followup' })).toBeVisible();
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    // The previous Channel can still own the composer while navigation settles.
    // Bind the real fill and pointer press to the intended native Channel.
    const launchComposer = page.locator('#shared-channel-composer[data-channel-id="sample-launch"]');
    await launchComposer.getByRole('textbox', { name: 'Message channel' }).fill('Review the first Channel only.');
    // Hold a real pointer press across a detail refresh. Replacing the form
    // between mouse-down and mouse-up loses the click instead of posting.
    const send = launchComposer.locator('button[type=submit]');
    await expect(send).toBeEnabled();
    await send.hover();
    await page.mouse.down();
    await refreshUnchangedChannel(page, 'sample-launch');
    await page.mouse.up();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseLaunchPost)).toBe('function');

    await page.evaluate(() => {
      const w = window as any;
      w.__otherChannelGate = new Promise<void>(resolve => { w.__releaseOtherChannel = resolve; });
    });
    await sidebar(page).getByRole('button', { name: '#followup' }).click();
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__otherChannelReadStarted))).toBe(true);
    // Complete the old post while the active detail read is outstanding.
    // The task boundary drains the completed post's promise continuations
    // before releasing the active read; no arbitrary network delay is needed.
    await page.evaluate(async () => {
      const w = window as any;
      w.__releaseLaunchPost();
      await new Promise(resolve => setTimeout(resolve, 0));
      w.__releaseOtherChannel();
    });
    await expect(page.locator('#breadcrumb')).toContainText('#followup');
    const composer = page.locator('#shared-channel-composer');
    await expect(composer.getByRole('textbox', { name: 'Message channel' })).toBeVisible();
    await expect(page.locator('.bc-channel')).not.toContainText('Review the first Channel only.');
    expect(await page.evaluate(() => (window as any).__lateLaunchReads ?? 0)).toBe(0);
  });

  test('reselecting the active Channel preserves its unsubmitted Council roster and draft', async ({ page }) => {
    test.setTimeout(60_000);
    await showBots(page);
    const launch = sidebar(page).getByRole('button', { name: '#launch' });
    await launch.click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = composer.getByRole('textbox', { name: 'Message channel' });
    await prompt.fill('Keep this task-scoped Council draft.');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    await panel.getByRole('checkbox', { name: 'Writer', exact: true }).check();
    await panel.getByRole('checkbox', { name: 'Ledger', exact: true }).check();
    await panel.getByRole('combobox', { name: 'Review strategy' }).selectOption('two_phase');
    await page.keyboard.press('Escape');
    const original = await composer.elementHandle();
    expect(original).not.toBeNull();
    await page.evaluate(() => {
      const marker = document.createElement('span');
      marker.hidden = true;
      marker.dataset.channelRefreshMarker = 'true';
      document.querySelector('.bc-history')!.append(marker);
    });
    await launch.click();
    await expect(page.locator('[data-channel-refresh-marker]')).toHaveCount(0);
    await expect(composer).toBeVisible();
    expect(await page.evaluate(old => document.querySelector('#shared-channel-composer') === old && old?.isConnected, original)).toBe(true);
    await expect(prompt).toHaveValue('Keep this task-scoped Council draft.');
    await composer.getByRole('button', { name: 'Council: on' }).click();
    await expect(panel.getByRole('checkbox', { name: 'Writer', exact: true })).toBeChecked();
    await expect(panel.getByRole('checkbox', { name: 'Ledger', exact: true })).toBeChecked();
    await expect(panel.getByRole('combobox', { name: 'Review strategy' })).toHaveValue('two_phase');
  });

  test('Channel activity controls cannot act on a different native Channel scope', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_stop') window.__scopeStopCalls = (window.__scopeStopCalls ?? 0) + 1;\n" + match,
      );
      if (body === source) throw new Error('Channel Stop interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    await prompt.fill('@Writer draft the post.');
    await prompt.press('Enter');
    const actions = page.locator('#composer-area .bc-channel-actions');
    const stop = actions.getByRole('button', { name: 'Stop Writer' });
    await expect(stop).toBeVisible();
    // Simulate an obsolete activity control left in the DOM by a different
    // Channel. The active Channel must not become the implicit Stop target.
    await actions.evaluate(element => { element.setAttribute('data-channel-id', 'foreign-channel'); });
    await stop.click();
    expect(await page.evaluate(() => (window as any).__scopeStopCalls ?? 0)).toBe(0);
    await expect(page.locator('.bc-working-status')).toHaveText('Writer is working');
    await actions.evaluate(element => { element.setAttribute('data-channel-id', 'sample-launch'); });
    await stop.click();
    await expect.poll(() => page.evaluate(() => (window as any).__scopeStopCalls ?? 0)).toBe(1);
    await expect(actions).toContainText('This message stopped.');
  });

  test('channel Council keeps keyboard focus within the popover at narrow widths', async ({ page }) => {
    test.setTimeout(60_000);
    await page.setViewportSize({ width: 320, height: 460 });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const trigger = composer.locator('.bc-council-trigger');
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await trigger.click();
    await expect(panel).toBeVisible();

    const first = panel.getByRole('switch', { name: 'Council' });
    // The final file-scope input is conditional on selecting configured bots.
    await panel.locator('input[name="councilMode"][value="selected"]').check();
    const last = panel.locator('input[name="councilFilePath"]');
    await expect(last).toBeVisible();
    await first.focus();
    await page.keyboard.press('Shift+Tab');
    await expect(last).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(first).toBeFocused();

    // Conditional user-defined criteria participate in the same dialog focus
    // order rather than trapping the keyboard on a hidden field.
    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
    const criterionId = panel.locator('input[name="councilCriterionId"]').first();
    await expect(criterionId).toBeVisible();
    await criterionId.focus();
    await page.keyboard.press('Tab');
    await expect(panel.locator('input[name="councilCriterionLens"]').first()).toBeFocused();

    await page.keyboard.press('Escape');
    await expect(panel).toBeHidden();
    await expect(trigger).toBeFocused();
    await expect(trigger).toHaveAttribute('aria-expanded', 'false');
  });

  test('channel Council retains the open popover, keyboard focus and scroll during an unrelated channel update', async ({ page }) => {
    test.setTimeout(60_000);
    await page.setViewportSize({ width: 320, height: 460 });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
    const lens = panel.locator('input[name="councilCriterionLens"]').first();
    await lens.fill('Project privacy boundary');
    await lens.focus();
    await lens.evaluate(element => (element as HTMLInputElement).setSelectionRange(2, 9));
    const scrollTop = await panel.evaluate(element => {
      element.scrollTop = Math.min(80, element.scrollHeight - element.clientHeight);
      return element.scrollTop;
    });
    expect(scrollTop).toBeGreaterThan(0);

    await refreshUnchangedChannel(page);

    const restored = page.locator('#shared-channel-composer');
    const restoredPanel = restored.getByRole('dialog', { name: 'Council' });
    await expect(restoredPanel).toBeVisible();
    await expect(restored.getByRole('button', { name: 'Council: on' })).toHaveAttribute('aria-expanded', 'true');
    await expect(restoredPanel.locator('input[name="councilCriterionLens"]').first()).toHaveValue('Project privacy boundary');
    await expect(restoredPanel.locator('input[name="councilCriterionLens"]').first()).toBeFocused();
    // An unrelated channel refresh must not move the caret or overwrite a
    // partially edited required review criterion.
    await expect.poll(() => restoredPanel.locator('input[name="councilCriterionLens"]').first()
      .evaluate(element => [(element as HTMLInputElement).selectionStart, (element as HTMLInputElement).selectionEnd]))
      .toEqual([2, 9]);
    await expect.poll(() => restoredPanel.evaluate(element => element.scrollTop)).toBe(scrollTop);
    await page.keyboard.press('Escape');
    await expect(restoredPanel).toBeHidden();
    await expect(restored.getByRole('button', { name: 'Council: on' })).toBeFocused();
  });

  test('Channel activity changes do not replace an open Council criterion or its pointer targets', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview-bots.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /(\.\.\.structuredClone\(channel\),\s*)(messages:\s*structuredClone\(channel\.messages\.slice\(-limit\)\))/,
        (_match, before, messages) => before +
          "activeBotIds: window.__channelCouncilActivity && channel.id === 'sample-launch' ? [channel.memberIds[0]] : channel.activeBotIds, " +
          messages,
      );
      if (body === source) throw new Error('Channel activity fixture was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
    const lens = panel.getByRole('textbox', { name: 'Review lens' });
    await lens.fill('Permission boundary');
    await lens.focus();
    await lens.evaluate(element => (element as HTMLInputElement).setSelectionRange(2, 7));
    const oldLens = await lens.elementHandle();
    expect(oldLens).not.toBeNull();
    const actions = page.locator('#composer-area .bc-channel-actions');
    await expect(actions).toHaveCount(0);

    // Native detail changes only the activity sibling, not the membership or
    // the Council configuration. The same live field must survive both edges.
    await page.evaluate(() => { (window as any).__channelCouncilActivity = true; });
    await refreshUnchangedChannel(page, 'sample-launch');
    await expect(actions.getByRole('button', { name: /^Stop / })).toBeVisible();
    await expect(panel).toBeVisible();
    await expect(lens).toBeFocused();
    expect(await page.evaluate(old => document.activeElement === old, oldLens)).toBe(true);
    await expect(lens).toHaveValue('Permission boundary');

    await page.evaluate(() => { (window as any).__channelCouncilActivity = false; });
    await refreshUnchangedChannel(page, 'sample-launch');
    await expect(actions).toHaveCount(0);
    await expect(lens).toBeFocused();
    expect(await lens.evaluate(element => {
      const field = element as HTMLInputElement;
      return [field.selectionStart, field.selectionEnd];
    })).toEqual([2, 7]);
    await page.keyboard.press('Escape');
    await expect(panel).toBeHidden();
  });

  test('Channel roster changes preserve criterion focus without transferring a removed reviewer focus', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview-bots.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /(\.\.\.structuredClone\(channel\),\s*)(messages:\s*structuredClone\(channel\.messages\.slice\(-limit\)\))/,
        (_match, before, messages) => before +
          "memberIds: channel.id === 'sample-launch' ? channel.memberIds.filter((_, index) => !(window.__channelRemovedRosterIndexes ?? []).includes(index)) : channel.memberIds, " +
          messages,
      );
      if (body === source) throw new Error('Channel roster fixture was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const draft = composer.getByRole('textbox', { name: 'Message channel' });
    await draft.fill('Keep the unsent message through the roster rebuild.');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    const reviewers = panel.locator('input[name="councilReviewer"]');
    await expect(reviewers).toHaveCount(4);
    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
    const lens = panel.getByRole('textbox', { name: 'Review lens' });
    await lens.fill('Permission boundary');
    await lens.focus();
    await lens.evaluate(element => (element as HTMLInputElement).setSelectionRange(2, 7));

    await page.evaluate(() => {
      (window as any).__channelRemovedRosterIndexes = [1];
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    await expect(reviewers).toHaveCount(3);
    await expect(draft).toHaveValue('Keep the unsent message through the roster rebuild.');
    await expect(panel).toBeVisible();
    await expect(lens).toBeFocused();
    await expect(lens).toHaveValue('Permission boundary');
    expect(await lens.evaluate(element => {
      const input = element as HTMLInputElement;
      return [input.selectionStart, input.selectionEnd];
    })).toEqual([2, 7]);

    await reviewers.nth(1).check();
    await reviewers.nth(1).focus();
    await page.evaluate(() => {
      (window as any).__channelRemovedRosterIndexes = [1, 2];
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    await expect(reviewers).toHaveCount(2);
    await expect(draft).toHaveValue('Keep the unsent message through the roster rebuild.');
    await expect(panel).toBeVisible();
    await expect(panel.getByRole('switch', { name: 'Council' })).toBeFocused();
    await expect(panel.getByRole('alert')).toContainText('A selected Council reviewer is no longer available');
    await expect(panel.locator('input[name="councilReviewer"]:checked')).toHaveCount(0);
  });

  test('bot collaboration: Council restores selection after a channel refresh without showing settings inline', async ({ page }) => {
    // The full preview initializes channel state before exercising the Council controls.
    test.setTimeout(60_000);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('button', { name: '9.5', exact: true }).click();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    const reviewers = panel.locator('input[name="councilReviewer"]');
    await expect(reviewers.first()).toBeVisible();
    await reviewers.first().check();
    await page.keyboard.press('Escape');

    await refreshUnchangedChannel(page);
    const restored = page.locator('#shared-channel-composer');
    await expect(restored.getByRole('button', { name: 'Council: on' })).toBeVisible();
    await expect(restored.locator('.bc-council-panel')).toBeHidden();
    await restored.getByRole('button', { name: 'Council: on' }).click();
    const restoredPanel = restored.getByRole('dialog', { name: 'Council' });
    await expect(restoredPanel.getByRole('switch', { name: 'Council' })).toBeChecked();
    await expect(restoredPanel.getByRole('button', { name: '9.5', exact: true })).toHaveAttribute('aria-pressed', 'true');
    await expect(restoredPanel.getByRole('radio', { name: 'Bots' })).toBeChecked();
    await expect(restoredPanel.locator('input[name="councilReviewer"]').first()).toBeChecked();
  });




  // Rotate the three criteria origins across the strategies for each mode.
  // These tests exercise the actual composer submit path with an intercepted
  // preview command; native callback and permission tests remain separate.
  const channelModes = [
    { mode: 'M1', roles: [], automatic: 0 },
    { mode: 'M2', roles: ['direct', 'direct'], automatic: 0 },
    { mode: 'M3', roles: ['direct'], automatic: 1 },
    { mode: 'M4', roles: ['nested', 'nested'], automatic: 0 },
    { mode: 'M5', roles: ['nested'], automatic: 1 },
    { mode: 'M6', roles: ['direct', 'nested'], automatic: 0 },
    { mode: 'M7', roles: ['direct', 'nested'], automatic: 1 },
  ] as const;
  const origins = ['architect', 'user', 'hybrid'] as const;
  const strategies = ['parallel', 'escalated', 'two_phase'] as const;
  for (const [modeIndex, mode] of channelModes.entries()) for (const [strategyIndex, strategy] of strategies.entries()) {
    const origin = origins[(modeIndex + strategyIndex) % origins.length];
    test(`shared Channel Council matrix ${mode.mode}/${strategy}/${origin} submits explicit sources`, async ({ page }) => {
      test.setTimeout(60_000);
      const traceS2 = mode.mode === 'M7' && strategy === 'escalated';
      if (traceS2) page.on('console', message => {
        if (message.text().startsWith('[channel-s2-draft] ')) console.log(message.text());
      });
      // Observe the same command ingress through the existing preview fixture.
      await page.addInitScript(() => {
        const w = window as Window & { __previewChannelPostTrace?: (args: Record<string, unknown>) => void;
          __channelCouncilPosts?: Record<string, unknown>[] };
        const posts: Record<string, unknown>[] = [];
        w.__channelCouncilPosts = posts;
        w.__previewChannelPostTrace = args => { posts.push(args); };
      });
      await showBots(page);
      await sidebar(page).getByRole('button', { name: '#launch' }).click();
      let composer = page.locator('#shared-channel-composer');
      await composer.getByRole('button', { name: 'Council: off' }).click();
      let panel = composer.getByRole('dialog', { name: 'Council' });
      await panel.getByRole('switch', { name: 'Council' }).check();
      const selectedIds: string[] = [];
      if (mode.roles.length) {
        await panel.getByRole('radio', { name: 'Bots' }).check();
        const bots = panel.locator('input[name="councilReviewer"]');
        for (const [index, role] of mode.roles.entries()) {
          // The first fixture channel member is its lead/executor.
          const bot = bots.nth(index + 1);
          await bot.check();
          selectedIds.push(await bot.inputValue());
          if (role === 'nested') await panel.locator('select[name="councilReviewerRole"]').nth(index + 1).selectOption('nested');
        }
        if (mode.automatic) await panel.getByRole('spinbutton', { name: 'Additional automatic reviewers' }).fill(String(mode.automatic));
      }
      if (mode.mode === 'M3' && strategy === 'parallel') {
        const role = panel.locator('select[name="councilReviewerRole"]').nth(1);
        const leaves = panel.locator('input[name="councilChildReviewers"]').nth(1);
        await role.selectOption('nested');
        await leaves.fill('1');
        expect(await composer.evaluate(form => (form as HTMLFormElement).checkValidity())).toBe(false);
        await role.selectOption('direct');
        await expect(leaves).toBeDisabled();
        await expect(leaves).toHaveValue('1');
        expect(await composer.evaluate(form => (form as HTMLFormElement).checkValidity())).toBe(true);
        await role.selectOption('nested');
        await expect(leaves).toBeEnabled();
        expect(await composer.evaluate(form => (form as HTMLFormElement).checkValidity())).toBe(false);
        await role.selectOption('direct');
      }
      await panel.getByRole('combobox', { name: 'Review strategy' }).selectOption(strategy);
      const immediate = panel.getByRole('checkbox', { name: 'Require immediate S2 escalation' });
      if (strategy === 'escalated') {
        await expect(immediate).not.toBeChecked();
        await immediate.focus();
        await page.keyboard.press('Space');
        await expect(immediate).toBeChecked();
        await page.keyboard.press('Space');
        await expect(immediate).not.toBeChecked();
      } else await expect(immediate).toBeHidden();
      const source = panel.getByRole('combobox', { name: 'Criteria source' });
      if (mode.mode === 'M1' && strategy === 'parallel') {
        await source.selectOption('user');
        const target = panel.locator('input[name="councilCriterionTarget"]').first();
        await target.fill('0');
        expect(await composer.evaluate(form => (form as HTMLFormElement).checkValidity())).toBe(false);
        await source.selectOption('architect');
        await expect(target).toBeDisabled();
        await expect(target).toHaveValue('0');
        expect(await composer.evaluate(form => (form as HTMLFormElement).checkValidity())).toBe(true);
      }
      await source.selectOption(origin);
      if (origin !== 'architect') {
        await panel.getByRole('textbox', { name: 'Criterion ID' }).fill('security');
        await panel.getByRole('textbox', { name: 'Review lens' }).fill('Permission boundary');
        await panel.getByRole('checkbox', { name: 'Require independently verified native evidence' }).check();
      }
      await composer.getByRole('textbox', { name: 'Message channel' }).fill('Review this task.');
      if (mode.mode === 'M5' && strategy === 'parallel') {
        const policy = panel.locator('select[name="councilChildEscalation"]').nth(1);
        await policy.selectOption('on_trigger');
        await panel.getByRole('combobox', { name: 'Review strategy' }).selectOption('escalated');
        await expect(policy).toHaveValue('on_trigger');
        await composer.evaluate(form => (form as HTMLFormElement).requestSubmit());
        expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);
        await panel.getByRole('combobox', { name: 'Review strategy' }).selectOption('parallel');
        await expect(policy).toHaveValue('on_trigger');
      }
      if (traceS2) {
        await composer.evaluate(inspectS2Draft, { stage: 'before-rejected-submits', submit: false });
        // A native trigger may need a second round even with immediate escalation off.
        const rounds = panel.getByRole('spinbutton', { name: 'Custom max rounds' });
        await rounds.fill('1');
        await composer.evaluate(inspectS2Draft, { stage: 'reject-root-rounds', submit: true });
        expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);
        await rounds.fill('10');
        const childRounds = panel.locator('input[name="councilChildMaxRounds"]').nth(2);
        await childRounds.fill('1');
        await composer.evaluate(inspectS2Draft, { stage: 'reject-child-rounds', submit: true });
        expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);
        await childRounds.fill('10');
        // Three required criteria fit the three root seats, but not the two child leaves.
        for (const id of ['integrity', 'reliability']) {
          await panel.getByRole('button', { name: 'Add criterion' }).click();
          await panel.getByRole('textbox', { name: 'Criterion ID' }).last().fill(id);
          await panel.getByRole('textbox', { name: 'Review lens' }).last().fill(id);
        }
        await composer.evaluate(inspectS2Draft, { stage: 'reject-criteria-capacity', submit: true });
        expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);
        await panel.getByRole('button', { name: 'Remove criterion' }).last().click();
        await panel.getByRole('button', { name: 'Remove criterion' }).last().click();
        await composer.evaluate(inspectS2Draft, { stage: 'before-escape', submit: false });
        await page.keyboard.press('Escape');
        await composer.evaluate(inspectS2Draft, { stage: 'after-escape', submit: false });
        await refreshUnchangedChannel(page);
        composer = page.locator('#shared-channel-composer');
        await composer.evaluate(inspectS2Draft, { stage: 'after-refresh', submit: false });
        await composer.getByRole('button', { name: 'Council: on' }).click();
        panel = composer.getByRole('dialog', { name: 'Council' });
        await composer.evaluate(inspectS2Draft, { stage: 'after-reopen', submit: false });
        await expect(panel.getByRole('checkbox', { name: 'Require immediate S2 escalation' })).not.toBeChecked();
      }
      await composer.locator('button[type=submit]').click();
      await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
      const posted = await page.evaluate(() => (window as any).__channelCouncilPosts[0].council);
      expect(posted.strategy ?? 'parallel').toBe(strategy);
      expect(posted.forceEscalation ?? false).toBe(false);
      expect(posted.automaticReviewers ?? 0).toBe(mode.automatic);
      expect(posted.reviewers).toBe(0);
      expect(posted.reviewerBotIds ?? []).toEqual(mode.roles.flatMap((role, index) => role === 'direct' ? [selectedIds[index]] : []));
      expect(posted.nestedBotReviewers ?? []).toEqual(mode.roles.flatMap((role, index) => role === 'nested'
        ? [{ botId: selectedIds[index], childReviewers: 2, childTarget: 9, childMaxRounds: 10,
          ...(mode.mode === 'M5' && strategy === 'parallel' ? { escalationPolicy: 'on_trigger' } : {}) }] : []));
      expect(posted.criteriaSource ?? 'architect').toBe(origin);
      expect(posted.criteria ?? []).toEqual(origin === 'architect' ? [] : [
        { id: 'security', lens: 'Permission boundary', target: 9, required: true, evidenceRequired: true },
      ]);
    });
  }

  test('M7/escalated/user Channel draft survives refresh and reopen before one post', async ({ page }) => {
    // This independent fixture has the same deadline as the matrix, but skips
    // the matrix's negative-validation journey. That journey remains unchanged.
    test.setTimeout(60_000);
    await preferFilesForChannelEvidence(page);
    await page.addInitScript(() => {
      const w = window as Window & { __previewChannelPostTrace?: (args: Record<string, unknown>) => void;
        __channelCouncilPosts?: Record<string, unknown>[] };
      const posts: Record<string, unknown>[] = [];
      w.__channelCouncilPosts = posts;
      w.__previewChannelPostTrace = args => { posts.push(args); };
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const trigger = composer.locator('.bc-council-trigger');
    await trigger.click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await expect(panel).toBeVisible();
    // Seed through the actual form's input/change listeners, not its internal
    // state or a detached DOM. Real Escape, refresh, reopen and send follow.
    const selectedIds = await composer.evaluate(element => {
      const form = element as HTMLFormElement;
      const set = (control: HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement, value: string | boolean) => {
        if (!control || control.matches(':disabled')) throw new Error(`Inactive draft control: ${control?.name}`);
        if (typeof value === 'boolean') {
          if (!(control instanceof HTMLInputElement)) throw new Error('Expected an input');
          control.checked = value;
        } else control.value = value;
        control.dispatchEvent(new Event('input', { bubbles: true }));
        control.dispatchEvent(new Event('change', { bubbles: true }));
      };
      const input = (name: string) => form.querySelector<HTMLInputElement>(`input[name="${name}"]`)!;
      const select = (name: string) => form.querySelector<HTMLSelectElement>(`select[name="${name}"]`)!;
      set(input('councilEnabled'), true);
      set(form.querySelector<HTMLInputElement>('input[name="councilMode"][value="selected"]')!, true);
      const bots = form.querySelectorAll<HTMLInputElement>('input[name="councilReviewer"]');
      const roles = form.querySelectorAll<HTMLSelectElement>('select[name="councilReviewerRole"]');
      set(bots[1], true); set(bots[2], true);
      set(roles[1], 'direct'); set(roles[2], 'nested');
      set(input('councilAutomaticReviewers'), '1');
      set(select('councilStrategy'), 'escalated');
      set(input('councilForceEscalation'), false);
      set(select('councilCriteriaSource'), 'user');
      set(input('councilCriterionId'), 'security');
      set(input('councilCriterionLens'), 'Permission boundary');
      set(input('councilCriterionEvidence'), true);
      set(form.querySelector<HTMLTextAreaElement>('#shared-channel-prompt')!, 'Review this task.');
      if (!form.checkValidity()) throw new Error('The seeded M7 draft must be valid.');
      input('councilCriterionLens').focus();
      return [bots[1].value, bots[2].value];
    });
    const refs = await composer.evaluateHandle(form => ({ form,
      trigger: form.querySelector('.bc-council-trigger'), panel: form.querySelector('.bc-council-panel') }));
    const assertDraft = async (open: boolean) => {
      expect(await page.evaluate(old => {
        const form = document.querySelector<HTMLFormElement>('#shared-channel-composer');
        const trigger = form?.querySelector<HTMLButtonElement>('.bc-council-trigger');
        const panel = form?.querySelector('.bc-council-panel');
        const data = form ? new FormData(form) : null;
        return { owner: form?.dataset.channelId, active: document.querySelector<HTMLElement>('.bc-channel')?.dataset.channelId, sameForm: form === old.form,
          sameTrigger: Boolean(trigger && trigger === old.trigger), samePanel: Boolean(panel && panel === old.panel),
          enabled: form?.querySelector<HTMLInputElement>('input[name="councilEnabled"]')?.checked,
          enabledSubmitted: data?.get('councilEnabled'), force: form?.querySelector<HTMLInputElement>('input[name="councilForceEscalation"]')?.checked,
          label: trigger?.getAttribute('aria-label'), disabled: trigger?.disabled,
          expanded: trigger?.getAttribute('aria-expanded'), open: panel?.matches(':popover-open'),
          text: data?.get('text'), strategy: data?.get('councilStrategy'), origin: data?.get('councilCriteriaSource'),
          selected: data?.getAll('councilReviewer'), posts: (window as any).__channelCouncilPosts?.length ?? 0 };
      }, refs)).toEqual({ owner: 'sample-launch', active: 'sample-launch', sameForm: true, sameTrigger: true, samePanel: true,
        enabled: true, enabledSubmitted: 'on', force: false, label: 'Council: on', disabled: false,
        expanded: String(open), open, text: 'Review this task.', strategy: 'escalated', origin: 'user', selected: selectedIds, posts: 0 });
    };
    await assertDraft(true);
    await page.keyboard.press('Escape');
    await expect(trigger).toHaveAttribute('aria-expanded', 'false');
    await assertDraft(false);
    await refreshUnchangedChannel(page, 'sample-launch');
    await assertDraft(false);
    await composer.getByRole('button', { name: 'Council: on' }).click();
    await expect(panel).toBeVisible();
    await expect(trigger).toHaveAttribute('aria-expanded', 'true');
    await assertDraft(true);
    await composer.locator('button[type=submit]').click();
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
    // Also witness the actual preview history update before the final count.
    await expect(page.locator('.bc-history').getByText('Review this task.', { exact: true })).toBeVisible();
    const posts = await page.evaluate(() => (window as any).__channelCouncilPosts);
    expect(posts).toHaveLength(1);
    expect(posts[0].channelId).toBe('sample-launch');
    expect(posts[0].text).toBe('Review this task.');
    const posted = posts[0].council;
    expect(posted.strategy).toBe('escalated');
    expect(posted.forceEscalation ?? false).toBe(false);
    expect(posted.automaticReviewers).toBe(1);
    expect(posted.reviewers).toBe(0);
    expect(posted.reviewerBotIds).toEqual([selectedIds[0]]);
    expect(posted.nestedBotReviewers).toEqual([{ botId: selectedIds[1], childReviewers: 2, childTarget: 9, childMaxRounds: 10 }]);
    expect(posted.criteriaSource).toBe('user');
    expect(posted.criteria).toEqual([{ id: 'security', lens: 'Permission boundary', target: 9, required: true, evidenceRequired: true }]);
  });

  test('Channel Council authors mandatory native file criteria and retains drafts across refresh', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        "if (command === 'bot_shared_channel_post') (window.__channelCouncilPosts ??= []).push(structuredClone(args));\n  if (command === 'bots_list' || command.startsWith('bot_'))",
      );
      if (body === source) throw new Error('Channel Council preview command interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const trigger = composer.locator('.bc-council-trigger');
    await trigger.click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByLabel('Criteria source').selectOption('user');
    const row = panel.locator('[data-council-criterion-row]').first();
    await row.getByLabel('Criterion ID').fill('policy');
    await row.getByLabel('Review lens').fill('Manual lens');
    await row.getByLabel('Native file check').selectOption('reviewed_file_text_contains');
    await expect(row.getByLabel('Review lens')).toBeHidden();
    await row.getByLabel('Repository-relative file').fill('../policy.txt');
    await row.getByLabel('Expected text').fill('line one\nline two');
    await composer.getByLabel('Message channel').fill('Review this policy.');
    await composer.evaluate(form => (form as HTMLFormElement).requestSubmit());
    expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);
    await expect(page.getByText('Choose one repository-relative file with a valid review lens (at most 80 characters).', { exact: true })).toBeVisible();
    await row.getByLabel('Repository-relative file').fill('policy.txt');
    await panel.getByRole('button', { name: 'Add criterion' }).click();
    const second = panel.locator('[data-council-criterion-row]').last();
    await expect(second.getByLabel('Native file check')).toHaveValue('');
    await expect(second.locator('[data-file-check-text]')).toHaveValue('');
    await second.getByRole('button', { name: 'Remove criterion' }).click();
    await page.keyboard.press('Escape');
    await refreshUnchangedChannel(page);
    await trigger.click();
    await expect(row.getByLabel('Native file check')).toHaveValue('reviewed_file_text_contains');
    await expect(row.getByLabel('Repository-relative file')).toHaveValue('policy.txt');
    await expect(row.getByLabel('Expected text')).toHaveValue('line one\nline two');
    await row.getByLabel('Native file check').selectOption('');
    await expect(row.getByLabel('Review lens')).toHaveValue('Manual lens');
    await row.getByLabel('Native file check').selectOption('reviewed_file_text_contains');
    await composer.evaluate(form => (form as HTMLFormElement).requestSubmit());
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
    const posted = await page.evaluate(() => (window as any).__channelCouncilPosts[0].council);
    expect(posted.criteria).toEqual([{
      id: 'policy', lens: 'File contains: policy.txt', target: 9, required: true, evidenceRequired: true,
      nativeEvidence: { kind: 'reviewed_file_text_contains', path: 'policy.txt', expectedText: 'line one\nline two' },
    }]);
    expect(posted.reviewPermissions).toBeUndefined();
  });

  test('Channel Council denies the implicit lead executor before dispatch but permits explicit other executors', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        "if (command === 'bot_shared_channel_post') (window.__channelCouncilPosts ??= []).push(structuredClone(args));\n  if (command === 'bots_list' || command.startsWith('bot_'))",
      );
      if (body === source) throw new Error('Channel Council preview command interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    await panel.getByRole('checkbox', { name: 'Scout', exact: true }).check();
    await panel.getByRole('checkbox', { name: 'Writer', exact: true }).check();
    const prompt = composer.getByRole('textbox', { name: 'Message channel' });
    await prompt.fill('Review this task.');
    await composer.evaluate(form => (form as HTMLFormElement).requestSubmit());
    await expect(page.getByText('A message executor cannot also be one of its Council reviewers.', { exact: true })).toBeVisible();
    expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);
    await expect(prompt).toHaveValue('Review this task.');
    await prompt.fill('@Ledger Review this task.');
    await composer.evaluate(form => (form as HTMLFormElement).requestSubmit());
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
    const posted = await page.evaluate(() => (window as any).__channelCouncilPosts[0]);
    expect(posted.recipients).toHaveLength(1);
    expect(posted.council.reviewerBotIds).toHaveLength(2);
    expect(posted.council.reviewerBotIds).not.toContain(posted.recipients[0]);
  });

  test('Channel Council opt-out sends an ordinary message despite an invalid inactive draft', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        "if (command === 'bot_shared_channel_post') (window.__channelCouncilPosts ??= []).push(structuredClone(args));\n  if (command === 'bots_list' || command.startsWith('bot_'))",
      );
      if (body === source) throw new Error('Channel Council preview command interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('textbox', { name: 'Message channel' }).fill('Send without Council.');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    const enabled = panel.getByRole('switch', { name: 'Council' });
    await enabled.check();
    const target = panel.getByRole('spinbutton', { name: 'Custom target score' });
    await target.fill('0');
    expect(await composer.evaluate(form => (form as HTMLFormElement).checkValidity())).toBe(false);
    await composer.evaluate(form => (form as HTMLFormElement).requestSubmit());
    expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);
    await enabled.uncheck();
    await expect(target).toHaveValue('0');
    await composer.evaluate(form => (form as HTMLFormElement).requestSubmit());
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
    const posted = await page.evaluate(() => (window as any).__channelCouncilPosts[0]);
    expect(posted.text).toBe('Send without Council.');
    expect(posted.council).toBeUndefined();
  });

  test('shared Channel submits M3 hybrid seats, S2 and frozen user criteria through the existing native request', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const body = (await response.text()).replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        "if (command === 'bot_shared_channel_post') (window.__channelCouncilPosts ??= []).push(structuredClone(args));\n  if (command === 'bots_list' || command.startsWith('bot_'))",
      );
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    const bots = panel.locator('input[name="councilReviewer"]');
    await bots.nth(1).check();
    await panel.getByRole('spinbutton', { name: 'Additional automatic reviewers' }).fill('1');
    await expect(panel.getByRole('status')).toContainText('2 root seats (1 selected bots + 1 automatic)');
    await panel.getByRole('combobox', { name: 'Review strategy' }).selectOption('escalated');
    const immediate = panel.getByRole('checkbox', { name: 'Require immediate S2 escalation' });
    await expect(immediate).not.toBeChecked();
    await immediate.check();
    await page.keyboard.press('Escape');
    await refreshUnchangedChannel(page);
    await composer.getByRole('button', { name: 'Council: on' }).click();
    await expect(immediate).toBeChecked();
    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
    await panel.getByRole('textbox', { name: 'Criterion ID' }).fill('security');
    await panel.getByRole('textbox', { name: 'Review lens' }).fill('Permission boundary');
    await panel.getByRole('checkbox', { name: 'Require independently verified native evidence' }).check();
    const selectedId = await bots.nth(1).inputValue();
    await composer.getByRole('textbox', { name: 'Message channel' }).fill('Review this artifact.');
    await composer.locator('button[type=submit]').click();
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
    const posted = await page.evaluate(() => (window as any).__channelCouncilPosts[0].council);
    expect(posted).toMatchObject({
      target: 9, maxRounds: 10, reviewers: 0,
      reviewerBotIds: [selectedId], automaticReviewers: 1,
      strategy: 'escalated', forceEscalation: true,
      criteriaSource: 'user', criteria: [{ id: 'security', lens: 'Permission boundary',
        target: 9, required: true, evidenceRequired: true }],
    });
    expect(posted.nestedBotReviewers).toBeUndefined();
  });

  test('an acknowledged Council post unlocks its composer even if the next detail read fails', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_post') { (window.__acknowledgedPosts ??= []).push(structuredClone(args)); window.__failAfterPost = true; }\n"
          + "if (command === 'bot_shared_channel_detail' && window.__failAfterPost) throw new Error('Channel detail unavailable after post');\n" + match,
      );
      if (body === source) throw new Error('Channel post/detail interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await page.keyboard.press('Escape');
    const prompt = composer.getByRole('textbox', { name: 'Message channel' });
    await prompt.fill('Review this acknowledged task.');
    const send = composer.locator('button[type=submit]');
    await send.click();
    await expect(page.getByText('Channel detail unavailable after post', { exact: true })).toBeVisible();
    await expect.poll(() => page.evaluate(() => (window as any).__acknowledgedPosts?.length ?? 0)).toBe(1);
    expect(await page.evaluate(() => (window as any).__acknowledgedPosts[0].council)).toBeTruthy();
    await expect(prompt).toBeEnabled();
    await expect(send).toBeEnabled();
    await expect(prompt).toHaveValue('');
    await expect(composer.getByRole('button', { name: 'Council: off' })).toBeVisible();
    await prompt.fill('A separate unsent draft.');
    await page.evaluate(() => { (window as any).__failAfterPost = false; });
    await refreshUnchangedChannel(page, 'sample-launch');
    await expect(prompt).toHaveValue('A separate unsent draft.');
    await expect(page.locator('.bc-history')).toContainText('Review this acknowledged task.');
    expect(await page.evaluate(() => (window as any).__acknowledgedPosts.length)).toBe(1);
  });

  test('Channel restores the rejected Council request before an explicit retry', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        "if (command === 'bot_shared_channel_post') { const posts = (window.__channelCouncilPosts ??= []); posts.push(structuredClone(args)); if (posts.length === 1) throw new Error('Council admission rejected by test host'); }\n  if (command === 'bots_list' || command.startsWith('bot_'))",
      );
      if (body === source) throw new Error('Channel Council preview command interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    await panel.getByRole('checkbox', { name: 'Writer', exact: true }).check();
    await panel.getByRole('spinbutton', { name: 'Additional automatic reviewers' }).fill('1');
    await panel.getByRole('combobox', { name: 'Review strategy' }).selectOption('escalated');
    const immediate = panel.getByRole('checkbox', { name: 'Require immediate S2 escalation' });
    await expect(immediate).not.toBeChecked();
    await immediate.check();
    await immediate.uncheck();
    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('user');
    await panel.getByRole('textbox', { name: 'Criterion ID' }).fill('security');
    await panel.getByRole('textbox', { name: 'Review lens' }).fill('Permission boundary');
    await panel.getByRole('textbox', { name: 'Criterion description (optional)' }).fill('Check unauthorized channel access.');
    await panel.getByRole('checkbox', { name: 'Require independently verified native evidence' }).check();
    await page.keyboard.press('Escape');
    const prompt = composer.getByRole('textbox', { name: 'Message channel' });
    await prompt.fill('@Ledger Review this artifact.');
    await composer.locator('button[type=submit]').click();
    await expect(page.getByText('Council admission rejected by test host', { exact: true })).toBeVisible();
    await expect(prompt).toHaveValue('@Ledger Review this artifact.');
    await expect(composer.getByRole('button', { name: 'Council: on' })).toBeVisible();
    expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);

    // A same-Channel refresh cannot discard the restored draft.
    await refreshUnchangedChannel(page);
    await composer.getByRole('button', { name: 'Council: on' }).click();
    await expect(panel.getByRole('checkbox', { name: 'Writer', exact: true })).toBeChecked();
    await expect(panel.getByRole('checkbox', { name: 'Require immediate S2 escalation' })).not.toBeChecked();
    await expect(panel.getByRole('textbox', { name: 'Criterion ID' })).toHaveValue('security');
    await expect(panel.getByRole('textbox', { name: 'Criterion description (optional)' })).toHaveValue('Check unauthorized channel access.');
    await expect(panel.getByRole('checkbox', { name: 'Require independently verified native evidence' })).toBeChecked();
    await page.keyboard.press('Escape');
    await composer.locator('button[type=submit]').click();
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(2);
    const posts = await page.evaluate(() => (window as any).__channelCouncilPosts);
    expect(posts[0].council).toMatchObject({ strategy: 'escalated', forceEscalation: false, criteriaSource: 'user' });
    expect(posts[0].council.criteria[0].description).toBe('Check unauthorized channel access.');
    expect(posts[1]).toEqual(posts[0]);
    await expect(composer.getByRole('button', { name: 'Council: off' })).toBeVisible();
    await expect(prompt).toHaveValue('');
  });

  for (const dormantRoster of [false, true]) test(`Channel membership removal requires explicit confirmation before sending a reduced Council roster (${dormantRoster ? 'dormant' : 'active'})`, async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        "if (command === 'bot_shared_channel_post') (window.__channelCouncilPosts ??= []).push(structuredClone(args));\n  if (command === 'bots_list' || command.startsWith('bot_'))",
      );
      if (body === source) throw new Error('Channel Council preview command interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await composer.getByRole('button', { name: 'Council: off' }).click();
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    const writer = panel.getByRole('checkbox', { name: 'Writer', exact: true });
    await writer.check();
    const writerId = await writer.inputValue();
    await panel.getByRole('checkbox', { name: 'Ledger', exact: true }).check();
    await panel.getByRole('spinbutton', { name: 'Additional automatic reviewers' }).fill('1');
    if (dormantRoster) await panel.getByRole('radio', { name: 'Auto' }).check();
    await page.keyboard.press('Escape');
    const prompt = composer.getByRole('textbox', { name: 'Message channel' });
    await prompt.fill('Review this artifact.');
    await page.locator('.bc-channel').getByRole('button', { name: 'Channel settings' }).click();
    const settings = page.getByRole('dialog', { name: 'Channel settings' });
    await settings.getByRole('checkbox', { name: 'Ledger', exact: true }).uncheck();
    await settings.getByRole('button', { name: 'Save' }).click();
    await expect(settings).not.toBeVisible();
    await expect(composer.locator('input[name="councilReviewer"]')).toHaveCount(3);
    if (dormantRoster) {
      await composer.getByRole('button', { name: 'Council: on' }).click();
      await expect(panel.getByRole('radio', { name: 'Auto' })).toBeChecked();
      await expect(panel.getByRole('alert')).not.toBeVisible();
      await panel.getByRole('radio', { name: 'Bots' }).check();
      await expect(panel.getByRole('alert')).toBeVisible();
      await page.keyboard.press('Escape');
    }
    await composer.locator('button[type=submit]').click();
    await expect(page.locator('#toast')).toHaveText('Confirm the updated Council reviewer roster before sending.');
    await expect(page.locator('#toast')).toHaveCSS('pointer-events', 'none');
    await expect(panel.getByRole('alert')).toContainText('A selected Council reviewer is no longer available');
    await expect(writer).toBeChecked();
    expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);

    await refreshUnchangedChannel(page);
    await expect(panel.getByRole('alert')).toBeVisible();
    await panel.getByRole('button', { name: 'Confirm updated reviewer roster' }).click();
    await expect(panel.getByRole('alert')).not.toBeVisible();
    await page.keyboard.press('Escape');
    await composer.locator('button[type=submit]').click();
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
    expect(await page.evaluate(() => (window as any).__channelCouncilPosts[0].council)).toMatchObject({
      reviewerBotIds: [writerId], automaticReviewers: 1,
    });
  });

  test('shared Channel preserves and validates multiple user-required criteria across refresh', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const body = (await response.text()).replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        "if (command === 'bot_shared_channel_post') (window.__channelCouncilPosts ??= []).push(structuredClone(args));\n  if (command === 'bots_list' || command.startsWith('bot_'))",
      );
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    let composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    let panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    await panel.locator('input[name="councilReviewer"]').nth(1).check();
    await panel.getByRole('spinbutton', { name: 'Additional automatic reviewers' }).fill('1');
    await panel.getByRole('combobox', { name: 'Criteria source' }).selectOption('hybrid');

    await panel.getByRole('textbox', { name: 'Criterion ID' }).fill('security');
    await panel.getByRole('textbox', { name: 'Review lens' }).fill('Authorization boundary');
    await panel.getByRole('checkbox', { name: 'Require independently verified native evidence' }).check();
    await expect(panel.getByRole('status')).toContainText('1 required criterion (not yet verified)');
    await panel.getByRole('button', { name: 'Add criterion' }).click();
    await expect(panel.locator('[data-council-criterion-row]')).toHaveCount(2);
    await panel.getByRole('textbox', { name: 'Criterion ID' }).nth(1).fill('security');
    await panel.getByRole('textbox', { name: 'Review lens' }).nth(1).fill('Data integrity');
    await composer.getByRole('textbox', { name: 'Message channel' }).fill('Review both required gates');
    await composer.locator('button[type=submit]').click();
    expect(await page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(0);
    await expect(panel).toBeVisible();

    await panel.getByRole('textbox', { name: 'Criterion ID' }).nth(1).fill('data_integrity');
    await page.keyboard.press('Escape');
    await refreshUnchangedChannel(page);
    composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: on' }).click();
    panel = composer.getByRole('dialog', { name: 'Council' });
    await expect(panel.locator('[data-council-criterion-row]')).toHaveCount(2);
    await expect(panel.getByRole('textbox', { name: 'Criterion ID' }).nth(0)).toHaveValue('security');
    await expect(panel.getByRole('textbox', { name: 'Criterion ID' }).nth(1)).toHaveValue('data_integrity');
    await expect(panel.getByRole('checkbox', { name: 'Require independently verified native evidence' }).nth(0)).toBeChecked();
    await expect(panel.getByRole('checkbox', { name: 'Require independently verified native evidence' }).nth(1)).not.toBeChecked();
    await expect(panel.getByRole('status')).toContainText('2 required criteria (not yet verified)');
    await composer.locator('button[type=submit]').click();
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
    const posted = await page.evaluate(() => (window as any).__channelCouncilPosts[0].council);
    expect(posted.criteriaSource).toBe('hybrid');
    expect(posted.criteria).toEqual([
      { id: 'security', lens: 'Authorization boundary', target: 9, required: true, evidenceRequired: true },
      { id: 'data_integrity', lens: 'Data integrity', target: 9, required: true, evidenceRequired: false },
    ]);
  });

  test('shared Channel preserves nested reviewer settings on refresh and serializes a single child seat', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const body = (await response.text()).replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        "if (command === 'bot_shared_channel_post') (window.__channelCouncilPosts ??= []).push(structuredClone(args));\n  if (command === 'bots_list' || command.startsWith('bot_'))",
      );
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    let composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    let panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    const bots = panel.locator('input[name="councilReviewer"]');
    await bots.nth(1).check();
    await bots.nth(2).check();
    const childId = await bots.nth(2).inputValue();
    await panel.locator('select[name="councilReviewerRole"]').nth(2).selectOption('nested');
    await panel.locator('input[name="councilChildReviewers"]').nth(2).fill('3');
    await panel.getByRole('combobox', { name: 'Review strategy' }).selectOption('two_phase');
    await page.keyboard.press('Escape');
    await refreshUnchangedChannel(page);
    composer = page.locator('#shared-channel-composer');
    await composer.getByRole('button', { name: 'Council: on' }).click();
    panel = composer.getByRole('dialog', { name: 'Council' });
    await expect(panel.locator('select[name="councilReviewerRole"]').nth(2)).toHaveValue('nested');
    await expect(panel.locator('input[name="councilChildReviewers"]').nth(2)).toHaveValue('3');
    await expect(panel.getByRole('combobox', { name: 'Review strategy' })).toHaveValue('two_phase');
    await expect(panel.getByRole('status')).toContainText('2 root seats (2 selected bots + 0 automatic)');
    await composer.getByRole('textbox', { name: 'Message channel' }).fill('Check isolation.');
    await composer.locator('button[type=submit]').click();
    await expect.poll(() => page.evaluate(() => (window as any).__channelCouncilPosts?.length ?? 0)).toBe(1);
    const posted = await page.evaluate(() => (window as any).__channelCouncilPosts[0].council);
    expect(posted.strategy).toBe('two_phase');
    expect(posted.automaticReviewers).toBeUndefined();
    expect(posted.reviewerBotIds).toHaveLength(1);
    expect(posted.nestedBotReviewers).toEqual([{ botId: childId, childReviewers: 3, childTarget: 9, childMaxRounds: 10 }]);
  });

  test('channel Council opens the shared native inspector without navigating or granting a pass', async ({ page }) => {
    test.setTimeout(60_000);
    await page.setViewportSize({ width: 360, height: 640 });
    const inspection = {
      sessionId: 'channel-root', cycleStartedAt: 1000, teamRevision: 9,
      status: { state: 'passed', round: 1, lowest: 9.7, target: 9, stale: false },
      verifiedPass: false, criteria: [],
      reportedFindings: [{
        schemaVersion: 1, id: 'channel:report:1', cycleId: 'channel-root:1000',
        round: 1, workerId: 'a', reportMessageId: 11, lens: 'Security',
        severity: 'high', category: 'authorization', title: 'Channel finding',
        explanation: 'Unverified reviewer report', artifactRevision: 'revision-9',
        verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false,
      }],
      composedUsage: { uniqueAttempts: 3, queueMeasuredAttempts: 0, spanMeasuredAttempts: 0,
        cumulativeQueueWaitMs: null, cumulativeObservedSpanMs: null,
        tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown' },
      retiredChildAttempts: 2,
      reservedChildren: [{ botId: 'security-child', childSessionId: 'channel-child-one',
        rootCycleId: 'channel-root:1000', requiredLeafReviewers: 2, status: 'reviewing' }],
      attempts: [{
        workerId: 'a', round: 1, lens: '<script>alert(1)</script>',
        reviewerSource: 'direct_bot', name: 'Review', status: 'completed',
        score: 9.7, abandoned: false, provider: 'codex', model: 'native',
        attempt: 1, createdAt: 1000, startedAt: 1001, lastUpdatedAt: 1020,
        tokenCount: null, costAmount: null, costCurrency: null, usageProvenance: 'unknown',
      }],
    };
    await seedCouncilDelivery(page, 'Passed', 9.7);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(/if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        'if (command === "bot_shared_channel_council_inspect" && args.channelId === "sample-launch" && args.deliveryId === "delivery-one") { ' +
        'if (window.__channelCouncilInspectionError) throw new Error(window.__channelCouncilInspectionError); return ' +
        '(window.__channelCouncilInspectorOverride ?? ' + JSON.stringify(inspection) + '); } if (command === "bots_list" || command.startsWith("bot_"))');
      if (body === source) throw new Error('Channel Council inspector interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    // Channel rendering is async at narrow widths; fixture insertion must
    // target the real, visible thread rather than racing the navigation.
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
    await expect(page.getByRole('button', { name: 'View Council report' })).toBeVisible();
    await page.getByRole('button', { name: 'Inspect Council evidence' }).click();
    const dialog = page.getByRole('dialog', { name: 'Council inspection' });
    await expect(dialog).toBeVisible();
    const details = dialog.locator('.council-inspection');
    await expect(details).toHaveAttribute('open', '');
    await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
    await expect(dialog.getByRole('region', { name: 'Review round 1' })
      .getByText('Tokens unknown', { exact: false })).toBeVisible();
    await expect(dialog.locator('.council-composed-usage-breakdown'))
      .toContainText('Current root and child reservation attempts: 1');
    await expect(dialog.locator('.council-composed-usage-breakdown'))
      .toContainText('Retired child attempts (included in total): 2');
    await expect(dialog.getByText('<script>alert(1)</script>', { exact: false })).toBeVisible();
    await expect(dialog.locator('script')).toHaveCount(0);
    const child = dialog.locator('.council-child-reservations details[data-council-child-key="channel-root:1000:channel-child-one"]');
    await child.locator('summary').click();
    await expect(child).toHaveAttribute('open', '');
    const refresh = dialog.getByRole('button', { name: 'Refresh native evidence' });
    await refresh.click();
    await expect(refresh).toBeEnabled();
    await expect(child).toHaveAttribute('open', '');
    // The Channel and direct chat use the same task-scoped reviewer findings
    // disclosure: a native update must not lose keyboard focus on the same revision.
    const reviewer = dialog.locator('.council-reviewer-findings[data-council-reviewer-key]');
    const reviewerSummary = reviewer.locator(':scope > summary');
    await reviewerSummary.focus();
    await page.keyboard.press('Enter');
    await reviewerSummary.focus();
    await details.evaluate(node => node.dispatchEvent(new Event('council-evidence-invalidated')));
    await expect(reviewerSummary).toBeFocused();
    await expect(reviewer).toHaveAttribute('open', '');
    await expect(reviewer).toContainText('Channel finding');

    // Even with the same channel delivery and child reservation, a newer native
    // artifact revision must not reopen the earlier revision's drill-down.
    await page.evaluate(next => { (window as any).__channelCouncilInspectorOverride = next; }, {
      ...inspection, teamRevision: 10,
    });
    await refresh.click();
    await expect(refresh).toBeEnabled();
    await expect(child).not.toHaveAttribute('open', '');
    await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
    // A Channel notification invalidates the read-only native approval display
    // without relying on a user clicking Refresh. Other Channels cannot trigger
    // a read of this delivery or silently replace the inspected native scope.
    const accepted = { ...inspection, teamRevision: 10, verifiedPass: true,
      verifiedCompletion: { sessionId: 'channel-root', cycleId: 'channel-root:1000',
        teamRevision: 10, round: 1, lowest: 9.7 },
      reservedChildren: [{
        ...inspection.reservedChildren[0], status: 'parent_composite_ready_root_pending',
        verifiedChildReceipt: { rootCycleId: 'channel-root:1000',
          childSessionId: 'channel-child-one', botId: 'security-child',
          objectiveSha256: 'objective', policySha256: 'policy', childConfigSha256: 'config',
          lowestScore: 9.7, leafWorkerIds: ['leaf-a', 'leaf-b'] },
        authenticatedParentSeat: {
          rootSessionId: 'channel-root', rootCycleId: 'channel-root:1000',
          childSessionId: 'channel-child-one', botId: 'security-child',
          parentWorkerId: 'channel-composite-security', objectiveSha256: 'objective',
          policySha256: 'policy', childReceiptSha256: 'a'.repeat(64), lowestScore: 9.7,
        },
      }] };
    await page.evaluate(snapshot => { (window as any).__channelCouncilInspectorOverride = snapshot; }, accepted);
    await refresh.click();
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    // A conflicting first-wave receipt must revoke the displayed root verdict
    // without navigating away, even when its root completion still matches.
    await page.evaluate(snapshot => {
      (window as any).__channelCouncilInspectorOverride = snapshot;
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    }, { ...accepted, reservedChildren: [{
      ...accepted.reservedChildren[0],
      verifiedChildReceipt: { rootCycleId: 'channel-root:1000', childSessionId: 'channel-child-one',
        botId: 'foreign-owner', objectiveSha256: 'objective', policySha256: 'policy',
        childConfigSha256: 'config', lowestScore: 9.7, leafWorkerIds: ['leaf-a', 'leaf-b'] },
    }] });
    await expect(dialog).toContainText('Conflicting child receipts in this inspection');
    await expect(dialog).not.toContainText('Verified native pass');
    await expect(dialog.locator('.council-verified-completion')).toHaveCount(0);
    await page.evaluate(snapshot => { (window as any).__channelCouncilInspectorOverride = snapshot; }, accepted);
    await refresh.click();
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    // A native cycle-wide S2 conflict may reject the entire inspection rather
    // than returning a child projection. The shared view must fail closed.
    await page.evaluate(() => {
      (window as any).__channelCouncilInspectionError =
        'child_council_stale: unexpected triggered S2 receipt /private/channel-child';
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    await expect(dialog.getByRole('alert')).toHaveText(
      'Council child evidence is stale or conflicting. Native approval is blocked; refresh after recovery.');
    await expect(dialog).not.toContainText('/private/channel-child');
    await expect(dialog).not.toContainText('Verified native pass');
    await expect(dialog.locator('.council-verified-completion')).toHaveCount(0);
    await page.evaluate(() => { delete (window as any).__channelCouncilInspectionError; });
    await refresh.click();
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    // Missing required phase evidence is pending, not a conflicting receipt.
    await page.evaluate(snapshot => {
      (window as any).__channelCouncilInspectorOverride = snapshot;
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    }, { ...accepted, strategy: 'escalated', forceEscalation: true });
    await expect(dialog).toContainText('Required child phase receipts are pending');
    await expect(dialog).not.toContainText('Conflicting child receipts in this inspection');
    await expect(dialog).not.toContainText('Verified native pass');
    await page.evaluate(snapshot => { (window as any).__channelCouncilInspectorOverride = snapshot; }, accepted);
    await refresh.click();
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    await page.evaluate(() => (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'other-channel' }));
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    await refresh.focus();
    await page.evaluate(snapshot => {
      (window as any).__channelCouncilInspectorOverride = snapshot;
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    }, { ...inspection, teamRevision: 11, status: { ...inspection.status, state: 'reviewing', stale: true } });
    await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
    await expect(dialog.getByText('Stale revision', { exact: false })).toBeVisible();
    await expect(dialog.getByText('Verified native pass', { exact: false })).toHaveCount(0);
    await expect(refresh).toBeFocused();
    // A collapsed inspector must not retain a private snapshot in the DOM.
    await details.locator(':scope > summary').click();
    await expect(details.locator('.council-inspection-body')).toBeEmpty();
    await page.evaluate(snapshot => {
      (window as any).__channelCouncilInspectorOverride = snapshot;
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    }, { ...inspection, reportedFindings: [], reservedChildren: [{ botId: 'Foreign child bot',
      childSessionId: 'foreign-child', rootCycleId: 'other-channel:1000', requiredLeafReviewers: 2, status: 'reviewing' }] });
    await expect(details.locator('.council-inspection-body')).toBeEmpty();
    await details.locator(':scope > summary').click();
    await expect(dialog.getByRole('alert')).toContainText('1 foreign-cycle or malformed child Council reservation(s) omitted');
    await expect(dialog).not.toContainText('Foreign child bot');
    await expect(dialog).not.toContainText('Channel finding');
    await expect(dialog).not.toContainText('Verified native pass');
    // The browser must use the channel's delivery identity rather than allowing
    // an arbitrary DOM session id to select an unrelated Council.
    await expect(page.getByRole('button', { name: 'Inspect Council evidence' }))
      .toHaveAttribute('data-delivery-id', 'delivery-one');
    await expect(page.getByRole('button', { name: 'Inspect Council evidence' }))
      .not.toHaveAttribute('data-session-id', /.+/);
    // While the owning Channel is active, its notification must revoke a
    // cached pass; a foreign Channel notification must not. Navigation cleanup
    // is exercised separately with a pending native read.
    await page.evaluate(snapshot => { (window as any).__channelCouncilInspectorOverride = snapshot; }, accepted);
    await refresh.click();
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    await expect(dialog).toBeVisible();
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveCount(1);
    await page.evaluate(() => (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'other-channel' }));
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    await page.evaluate(next => {
      (window as any).__channelCouncilInspectorOverride = next;
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    }, { ...inspection, teamRevision: 12, status: { ...inspection.status, state: 'reviewing', stale: true } });
    await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
    await expect(dialog.getByText('Verified native pass', { exact: false })).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveCount(1);
  });


  test('Channel detail and settings reject foreign or ambiguous native responses', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_detail' && window.__foreignChannelDetail) return structuredClone(window.__foreignChannelDetail);\n" + match,
      );
      if (body === source) throw new Error('Channel detail response interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = composer.getByRole('textbox', { name: 'Message channel' });
    await prompt.fill('Keep this Channel draft.');
    const channel = page.locator('.bc-channel');
    await expect(channel).toHaveAttribute('data-channel-id', 'sample-launch');
    await page.evaluate(() => {
      const w = window as any;
      w.__foreignChannelDetail = {
        id: 'foreign-channel', name: 'Foreign private channel', memberIds: [],
        leadBotId: null, archived: false, updatedAt: 1, activeBotIds: [], hasMore: false,
        messages: [{ id: 'foreign-message', kind: 'user', text: 'Foreign private message',
          authorBotId: null, status: 'Completed', createdAt: 1 }],
      };
      w.__channelDetailDenials = 0;
      w.__ambiguousChannelDenials = 0;
      const toast = document.querySelector('#toast')!;
      new MutationObserver(() => {
        if (toast.textContent === 'Channel details do not match the requested channel.')
          w.__channelDetailDenials++;
        if (toast.textContent === 'Channel details contain invalid or duplicate message identities.')
          w.__ambiguousChannelDenials++;
      }).observe(toast, { childList: true });
    });

    const settings = page.getByRole('dialog', { name: 'Channel settings' });
    await channel.getByRole('button', { name: 'Channel settings' }).click();
    await expect.poll(() => page.evaluate(() => (window as any).__channelDetailDenials)).toBe(1);
    await expect(settings).not.toBeVisible();
    await expect(page.locator('#dialog')).not.toContainText('Foreign private channel');

    await page.evaluate(() => (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' }));
    await expect.poll(() => page.evaluate(() => (window as any).__channelDetailDenials)).toBe(2);
    await expect(channel).toHaveAttribute('data-channel-id', 'sample-launch');
    await expect(channel).not.toContainText('Foreign private message');
    await expect(page.locator('#breadcrumb')).toContainText('#launch');
    await expect(prompt).toHaveValue('Keep this Channel draft.');

    // A matching Channel ID is insufficient when two native records share
    // one identity. Do not relabel messages or bind inspection to either row.
    await page.evaluate(() => {
      const w = window as any;
      w.__foreignChannelDetail = {
        ...w.__foreignChannelDetail, id: 'sample-launch', name: 'Ambiguous replacement',
        messages: [
          { id: 'collision', kind: 'user', text: 'Ambiguous private message',
            authorBotId: null, status: 'Completed', createdAt: 1 },
          { id: 'collision', kind: 'assigned', text: 'Ambiguous delivery',
            authorBotId: null, status: 'Completed', createdAt: 2 },
        ],
      };
    });
    await page.evaluate(() => (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' }));
    await expect.poll(() => page.evaluate(() => (window as any).__ambiguousChannelDenials)).toBe(1);
    await expect(channel).not.toContainText('Ambiguous private message');
    await expect(channel).not.toContainText('Ambiguous delivery');
    await expect(prompt).toHaveValue('Keep this Channel draft.');
    await channel.getByRole('button', { name: 'Channel settings' }).click();
    await expect.poll(() => page.evaluate(() => (window as any).__ambiguousChannelDenials)).toBe(2);
    await expect(settings).not.toBeVisible();

    await page.evaluate(() => { delete (window as any).__foreignChannelDetail; });
    await refreshUnchangedChannel(page, 'sample-launch');
    await channel.getByRole('button', { name: 'Channel settings' }).click();
    await expect(settings.getByRole('textbox', { name: 'Name', exact: true })).toHaveValue('launch');
    await settings.getByRole('button', { name: 'Cancel' }).click();
    await expect(prompt).toHaveValue('Keep this Channel draft.');
  });

  for (const failure of ['identity', 'transport'] as const) test(failure === 'identity'
    ? 'rejected native Channel identities revoke displayed Council evidence and open review controls'
    : 'failed native Channel refresh revokes Council evidence and open review controls', async ({ page }) => {
    test.setTimeout(60_000);
    await seedCouncilDelivery(page, 'Needs correction', 7, 'revision-one');
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_detail' && window.__channelDetailTransportFailure) throw new Error('Channel transport failed');\n"
          + "if (command === 'bot_shared_channel_detail' && window.__invalidCouncilDetail) return structuredClone(window.__invalidCouncilDetail);\n"
          + "if (command === 'bot_shared_channel_council_accept') { window.__unexpectedCouncilAccept = true; return; }\n" + match,
      );
      if (body === source) throw new Error('Channel detail interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.bc-channel');
    const inspect = channel.getByRole('button', { name: 'Inspect Council evidence' });
    const accept = channel.getByRole('button', { name: 'Accept with reason' });
    const prompt = page.getByRole('textbox', { name: 'Message channel' });
    const notice = channel.getByText('Council evidence unavailable:', { exact: false });
    await prompt.fill('Keep this unsent message.');
    await expect(inspect).toBeVisible();
    await expect(accept).toBeVisible();
    const reject = async (id: string) => {
      await page.evaluate(({ channelId, failure }) => {
        const w = window as any;
        if (failure === 'transport') w.__channelDetailTransportFailure = true;
        const message = { id: 'collision', kind: 'user', text: 'Untrusted native payload',
          authorBotId: null, status: 'Completed', createdAt: 1 };
        w.__invalidCouncilDetail = { id: channelId, name: 'untrusted', memberIds: [],
          leadBotId: null, archived: false, updatedAt: 1, activeBotIds: [], messages: [message, message] };
        w.__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
      }, { channelId: id, failure });
      await expect(notice).toBeVisible();
      await expect(inspect).toHaveCount(0);
      await expect(accept).toHaveCount(0);
      await expect(channel.getByLabel('Delivery Council status')).toHaveCount(0);
      await expect(channel).not.toContainText('Untrusted native payload');
      await expect(prompt).toHaveValue('Keep this unsent message.');
    };
    const recover = async () => {
      await page.evaluate(() => {
        delete (window as any).__invalidCouncilDetail;
        delete (window as any).__channelDetailTransportFailure;
        (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
      });
      await expect(notice).toHaveCount(0);
      await expect(inspect).toBeVisible();
      await expect(accept).toBeVisible();
    };
    await inspect.click();
    const inspector = page.getByRole('dialog', { name: 'Council inspection' });
    await expect(inspector).toBeVisible();
    await reject('foreign-channel');
    await expect(inspector).toBeHidden();
    await expect(page.locator('#dialog .bc-council-inspector-host .council-inspection')).toHaveCount(0);
    await recover();

    await accept.click();
    const exception = page.getByRole('dialog', { name: 'Accept Council exception' });
    await expect(exception).toBeVisible();
    await exception.getByRole('textbox', { name: 'Acceptance reason' }).fill('For the previously displayed revision.');
    const oldForm = await exception.locator('form').elementHandle();
    expect(oldForm).not.toBeNull();
    await reject('sample-launch');
    await expect(exception).toBeHidden();
    await recover();
    await accept.click();
    await expect(exception).toBeVisible();
    expect(await page.evaluate(form => {
      form?.dispatchEvent(new Event('submit', { cancelable: true, bubbles: true }));
      return !form?.isConnected && !(window as any).__unexpectedCouncilAccept;
    }, oldForm)).toBe(true);
    await exception.getByRole('button', { name: 'Cancel' }).click();
    await expect(prompt).toHaveValue('Keep this unsent message.');
  });

  test('valid Channel refresh revokes a superseded Council inspection and fences late evidence', async ({ page }) => {
    test.setTimeout(60_000);
    await seedCouncilDelivery(page, 'Reviewing', null);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_detail' && window.__replacementInspectionDetail) return structuredClone(window.__replacementInspectionDetail);\n"
          + "if (command === 'bot_shared_channel_council_inspect') { window.__inspectionProjectionPin = [args.channelId, args.deliveryId, args.expectedCycleId, args.expectedArtifactRevision]; return await new Promise(resolve => { (window.__inspectionResolvers ??= []).push(resolve); window.__releaseOldInspection = value => window.__inspectionResolvers.splice(0).forEach(release => release(value)); }); }\n" + match,
      );
      if (body === source) throw new Error('Channel inspection replacement interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.bc-channel');
    await channel.getByRole('button', { name: 'Inspect Council evidence' }).click();
    const dialog = page.getByRole('dialog', { name: 'Council inspection' });
    await expect(dialog).toBeVisible();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseOldInspection)).toBe('function');
    expect(await page.evaluate(() => (window as any).__inspectionProjectionPin)).toEqual([
      'sample-launch', 'delivery-one', 'cycle-one', 'artifact',
    ]);
    // The same root session is no longer the same frozen delivery revision.
    // Return a valid detail while the previous inspection remains pending.
    await page.evaluate(() => {
      const w = window as any;
      w.__replacementInspectionDetail = { id: 'sample-launch', name: 'launch', memberIds: [],
        leadBotId: null, archived: false, updatedAt: 2, activeBotIds: [], messages: [{
          id: 'delivery-one', kind: 'assigned', authorBotId: null, text: '', status: 'In progress', createdAt: 1,
          council: { cycleId: 'cycle-one', sessionId: 'channel-root', state: 'Reviewing', round: 2,
            target: 9, lowest: null, artifactRevision: 'artifact-two', reviewers: [] },
        }] };
      w.__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    await expect(channel.locator('.bc-assigned')).toHaveAttribute('data-council-artifact-revision', 'artifact-two');
    await expect(dialog).toBeHidden();
    await page.evaluate(() => {
      (window as any).__releaseOldInspection({ sessionId: 'channel-root', cycleStartedAt: 1000, teamRevision: 7,
        status: { state: 'passed', round: 1, lowest: 9.9, target: 9, stale: false },
        verifiedPass: true, criteria: [], attempts: [], reservedChildren: [] });
    });
    await expect(page.locator('#dialog .bc-council-inspector-host .council-inspection')).toHaveCount(0);
    await expect(channel.getByRole('button', { name: 'Inspect Council evidence' })).toBeVisible();
  });

  test('same-revision Channel refresh invalidates a previously verified native pass', async ({ page }) => {
    test.setTimeout(60_000);
    const passed = {
      mode: 'm1', sessionId: 'channel-root', cycleStartedAt: 1000, teamRevision: 7,
      status: { state: 'passed', round: 1, lowest: 9.9, target: 9, stale: false },
      verifiedPass: true, verifiedCompletion: { sessionId: 'channel-root', cycleId: 'channel-root:1000',
        teamRevision: 7, round: 1, lowest: 9.9 },
      criteria: [], attempts: [], reservedChildren: [],
    };
    await seedCouncilDelivery(page, 'Passed', 9.9);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_detail' && args.channelId === 'sample-launch' && window.__sameRevisionDetail) return structuredClone(window.__sameRevisionDetail);\n"
          + "if (command === 'bot_shared_channel_council_inspect') return window.__sameRevisionInspection ?? " + JSON.stringify(passed) + ";\n" + match,
      );
      if (body === source) throw new Error('Same-revision inspection interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    const launch = sidebar(page).getByRole('button', { name: '#launch' });
    await launch.click();
    const channel = page.locator('.bc-channel');
    await channel.getByRole('button', { name: 'Inspect Council evidence' }).click();
    const dialog = page.getByRole('dialog', { name: 'Council inspection' });
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    // A detail refresh without a native notification must also revoke stale
    // approval, even when delivery, cycle and artifact identity stay the same.
    await page.evaluate(snapshot => {
      const w = window as any;
      w.__sameRevisionDetail = { id: 'sample-launch', name: 'launch', memberIds: [],
        leadBotId: null, archived: false, updatedAt: 2, activeBotIds: [], messages: [{
          id: 'delivery-one', kind: 'assigned', authorBotId: null, text: '', status: 'In progress', createdAt: 1,
          council: { cycleId: 'cycle-one', sessionId: 'channel-root', state: 'Reviewing', round: 1,
            target: 9, lowest: null, artifactRevision: 'artifact', reviewers: [] },
        }] };
      w.__sameRevisionInspection = { ...snapshot, verifiedPass: false, verifiedCompletion: null,
        status: { ...snapshot.status, state: 'reviewing', lowest: null } };
    }, passed);
    // Programmatic reselection exercises the existing Channel refresh action
    // while the modal is open; no inspector refresh or native event is emitted.
    await launch.evaluate(button => (button as HTMLButtonElement).click());
    await expect(channel.getByLabel('Delivery Council status')).toContainText('Council: Reviewing');
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
    await expect(dialog.getByText('Verified native pass', { exact: false })).toHaveCount(0);
    await expect(channel.locator('.bc-assigned')).toHaveAttribute('data-council-artifact-revision', 'artifact');
  });

  test('valid Channel refresh revokes a superseded Council exception without accepting it', async ({ page }) => {
    test.setTimeout(60_000);
    await seedCouncilDelivery(page, 'Needs correction', 7, 'revision-one');
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_detail' && window.__replacementCouncilDetail) return structuredClone(window.__replacementCouncilDetail);\n"
          + "if (command === 'bot_shared_channel_council_accept') { window.__unexpectedCouncilAccept = true; return; }\n" + match,
      );
      if (body === source) throw new Error('Channel replacement interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const accept = page.locator('.bc-channel').getByRole('button', { name: 'Accept with reason' });
    await accept.click();
    const dialog = page.getByRole('dialog', { name: 'Accept Council exception' });
    await dialog.getByRole('textbox', { name: 'Acceptance reason' }).fill('Only for the original revision.');
    const original = await dialog.locator('form').elementHandle();
    expect(original).not.toBeNull();
    await refreshUnchangedChannel(page, 'sample-launch');
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole('textbox', { name: 'Acceptance reason' })).toHaveValue('Only for the original revision.');
    await page.evaluate(() => {
      const w = window as any;
      w.__replacementCouncilDetail = { id: 'sample-launch', name: 'launch', memberIds: [],
        leadBotId: null, archived: false, updatedAt: 2, activeBotIds: [], messages: [{
          id: 'delivery-one', kind: 'assigned', authorBotId: null, text: '', status: 'In progress', createdAt: 1,
          council: { cycleId: 'cycle-one', sessionId: 'channel-root', state: 'Needs correction', round: 2,
            target: 9, lowest: 8, artifactRevision: 'artifact-two', acceptanceRevision: 'revision-two', reviewers: [] },
        }] };
      w.__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    await expect(dialog).toBeHidden();
    await expect(accept).toHaveAttribute('data-acceptance-revision', 'revision-two');
    expect(await page.evaluate(form => {
      form?.dispatchEvent(new Event('submit', { cancelable: true, bubbles: true }));
      return !form?.isConnected && !(window as any).__unexpectedCouncilAccept;
    }, original)).toBe(true);
    await accept.click();
    await expect(dialog.getByRole('textbox', { name: 'Acceptance reason' })).toHaveValue('');
    await page.evaluate(() => {
      const w = window as any;
      w.__replacementCouncilDetail.archived = true;
      w.__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    await expect(dialog).toBeHidden();
    await expect(accept).toHaveCount(0);
    expect(await page.evaluate(() => Boolean((window as any).__unexpectedCouncilAccept))).toBe(false);
  });

  test('Channel creation submits once and cannot close a newer draft after native completion', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => "if (command === 'bot_shared_channel_create' && window.__holdCreateWrite) {" +
          " window.__createWriteCount = (window.__createWriteCount ?? 0) + 1;" +
          " await new Promise(resolve => { window.__releaseCreateWrite ??= resolve; });" +
          " window.__holdCreateWrite = false; return invoke(command, args); } " + match,
      );
      if (body === source) throw new Error('Channel creation delay interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    const openCreate = async () => {
      await sidebar(page).getByRole('button', { name: 'Bot actions', exact: true }).click();
      await sidebar(page).getByRole('menu', { name: 'Bot actions', exact: true }).getByRole('menuitem', { name: 'New channel' }).click();
    };
    await openCreate();
    const create = page.getByRole('dialog', { name: 'New channel' });
    await create.getByRole('textbox', { name: 'Channel name' }).fill('created-once');
    await create.getByRole('checkbox', { name: 'Scout' }).check();
    await page.evaluate(() => { (window as any).__holdCreateWrite = true; });
    await create.getByRole('button', { name: 'Create channel' }).click();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseCreateWrite)).toBe('function');
    await expect(create.getByRole('button', { name: 'Create channel' })).toBeDisabled();
    await create.locator('form').evaluate(form => (form as HTMLFormElement).requestSubmit());
    expect(await page.evaluate(() => (window as any).__createWriteCount)).toBe(1);
    await create.getByRole('button', { name: 'Cancel' }).click();

    await openCreate();
    const draft = create.getByRole('textbox', { name: 'Channel name' });
    await draft.fill('new unsaved draft');
    await page.evaluate(() => (window as any).__releaseCreateWrite());
    await expect(sidebar(page).getByRole('button', { name: '#created-once' })).toBeVisible();
    await expect(create).toBeVisible();
    await expect(draft).toHaveValue('new unsaved draft');
    await expect(page.locator('#breadcrumb')).not.toContainText('#created-once');
    await create.getByRole('button', { name: 'Cancel' }).click();
  });

  test('Channel settings ignores departed reads and a completed save cannot close a newer dialog', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => `if (command === 'bot_shared_channel_detail' && args.limit === undefined && window.__holdSettingsRead) {
          window.__holdSettingsRead = false;
          const detail = await invoke(command, args);
          await new Promise(resolve => { window.__releaseSettingsRead = resolve; });
          window.__settingsReadReturned = true;
          return detail;
        }
        if (command === 'bot_shared_channel_update' && window.__holdSettingsWrite) {
          window.__settingsWriteCount = (window.__settingsWriteCount ?? 0) + 1;
          await new Promise(resolve => { window.__releaseSettingsWrite ??= resolve; });
          window.__holdSettingsWrite = false;
          const result = await invoke(command, args);
          window.__settingsWriteReturned = true;
          return result;
        }
        ${match} `,
      );
      if (body === source) throw new Error('Channel settings delay interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    const launch = sidebar(page).getByRole('button', { name: '#launch' });
    await launch.click();
    const channel = page.locator('.bc-channel');
    const settingsButton = channel.getByRole('button', { name: 'Channel settings' });
    const settings = page.getByRole('dialog', { name: 'Channel settings' });
    await expect(settingsButton).toBeVisible();
    await page.evaluate(() => { (window as any).__holdSettingsRead = true; });
    await settingsButton.click();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseSettingsRead)).toBe('function');
    await page.getByRole('button', { name: 'Back to conversation' }).click();
    await launch.click();
    await expect(settingsButton).toBeVisible();
    await page.evaluate(() => (window as any).__releaseSettingsRead());
    await expect.poll(() => page.evaluate(() => (window as any).__settingsReadReturned)).toBe(true);
    await expect(settings).not.toBeVisible();

    await settingsButton.click();
    await expect(settings.getByRole('textbox', { name: 'Name', exact: true })).toHaveValue('launch');
    await page.evaluate(() => { (window as any).__holdSettingsWrite = true; });
    await settings.getByRole('textbox', { name: 'Name', exact: true }).fill('launch-renamed');
    await settings.getByRole('button', { name: 'Save' }).click();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseSettingsWrite)).toBe('function');
    await expect(settings.getByRole('button', { name: 'Save' })).toBeDisabled();
    await settings.locator('form').evaluate(form => (form as HTMLFormElement).requestSubmit());
    expect(await page.evaluate(() => (window as any).__settingsWriteCount)).toBe(1);
    await settings.getByRole('button', { name: 'Cancel' }).click();
    await settingsButton.click();
    const name = settings.getByRole('textbox', { name: 'Name', exact: true });
    await expect(name).toHaveValue('launch');
    await name.fill('New unsaved draft');
    await page.evaluate(() => (window as any).__releaseSettingsWrite());
    await expect.poll(() => page.evaluate(() => (window as any).__settingsWriteReturned)).toBe(true);
    await expect(sidebar(page).getByRole('button', { name: '#launch-renamed' })).toBeVisible();
    await expect(settings).toBeVisible();
    await expect(name).toHaveValue('New unsaved draft');
    await settings.getByRole('button', { name: 'Cancel' }).click();
  });

  test('Channel exception binds the displayed review and cannot close a newer dialog', async ({ page }) => {
    test.setTimeout(60_000);
    const revision = 'cycle-one:channel-root:17';
    await seedCouncilDelivery(page, 'Needs correction', 8, revision);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(
        /if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => `if (command === 'bot_shared_channel_council_accept') {
          (window.__acceptanceCalls ??= []).push(args);
          await new Promise(resolve => { window.__releaseAcceptance = resolve; });
          window.__acceptanceReturned = true;
          return;
        }
        ${match}`,
      );
      if (body === source) throw new Error('Channel acceptance interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const acceptButton = page.locator('.bc-assigned').getByRole('button', { name: 'Accept with reason' });
    // Opening must commit to the current click, not resume later and replace
    // a newer modal. The native acceptance itself still requires a reason.
    expect(await acceptButton.evaluate(button => {
      (button as HTMLButtonElement).click();
      return !!document.querySelector('#dialog[open][aria-label="Accept Council exception"]');
    })).toBe(true);
    const acceptance = page.getByRole('dialog', { name: 'Accept Council exception' });
    await acceptance.getByRole('textbox', { name: 'Acceptance reason' }).fill('Accept this reviewed result.');
    await acceptance.getByRole('button', { name: 'Accept with reason' }).click();
    await expect.poll(() => page.evaluate(() => (window as any).__acceptanceCalls)).toEqual([
      { deliveryId: 'delivery-one', acceptanceRevision: revision, reason: 'Accept this reviewed result.' },
    ]);
    await expect(acceptance.getByRole('button', { name: 'Accept with reason' })).toBeDisabled();
    await acceptance.locator('form').evaluate(form => form.dispatchEvent(new Event('submit', { cancelable: true, bubbles: true })));
    expect(await page.evaluate(() => (window as any).__acceptanceCalls.length)).toBe(1);
    await acceptance.getByRole('button', { name: 'Cancel' }).click();
    // Reopening the same delivery must not admit another native request.
    await page.locator('.bc-assigned').getByRole('button', { name: 'Accept with reason' }).click();
    await acceptance.getByRole('textbox', { name: 'Acceptance reason' }).fill('Accept this reviewed result again.');
    await acceptance.getByRole('button', { name: 'Accept with reason' }).click();
    expect(await page.evaluate(() => (window as any).__acceptanceCalls.length)).toBe(1);
    await acceptance.getByRole('button', { name: 'Cancel' }).click();
    await page.getByRole('button', { name: 'Channel settings' }).click();
    const settings = page.getByRole('dialog', { name: 'Channel settings' });
    const name = settings.getByRole('textbox', { name: 'Name', exact: true });
    await name.fill('Keep this unsaved draft');
    await page.evaluate(() => (window as any).__releaseAcceptance());
    await expect.poll(() => page.evaluate(() => (window as any).__acceptanceReturned)).toBe(true);
    await expect(settings).toBeVisible();
    await expect(name).toHaveValue('Keep this unsaved draft');
  });

  test('Channel Council report navigation requires the current native delivery, not a DOM session ID', async ({ page }) => {
    await seedCouncilDelivery(page, 'Reviewing', null, undefined, 'session-1');
    // Keep the actual preview dispatcher and its cache; deny only the
    // requested synthetic Channel detail at command ingress.
    page.on('console', message => {
      if (message.text().startsWith('[channel-report-detail] ')) console.log(message.text());
    });
    await page.addInitScript(() => {
      const w = window as Window & {
        __denyReportDetail?: boolean;
        __reportDetailDenials?: number;
        __previewChannelDetailGate?: (args: Record<string, unknown>) => void;
      };
      w.__reportDetailDenials = 0;
      w.__previewChannelDetailGate = args => {
        if (args.channelId !== 'sample-launch') return;
        const denied = w.__denyReportDetail === true;
        console.info('[channel-report-detail] ' + JSON.stringify({ denied, at: Math.round(performance.now()) }));
        if (denied) {
          w.__reportDetailDenials!++;
          throw new Error('Native delivery no longer available');
        }
      };
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.bc-channel');
    const report = channel.getByRole('button', { name: 'View Council report' });
    await expect(report).toHaveAttribute('data-session-id', 'session-1');
    // Both sessions exist in the preview. A substituted DOM target must never
    // select the unrelated task, even before the native refresh begins.
    await report.evaluate(button => {
      button.setAttribute('data-session-id', 'session-2');
      (button as HTMLButtonElement).click();
    });
    await expect(channel).toHaveAttribute('data-channel-id', 'sample-launch');
    await report.evaluate(button => button.setAttribute('data-session-id', 'session-1'));
    // Even an unchanged rendered delivery cannot authorize navigation after a
    // fresh native read fails. Preserve the Channel and permit an explicit retry.
    await page.evaluate(() => { (window as any).__denyReportDetail = true; });
    await report.click();
    await expect(page.locator('#toast')).toHaveText('This Council delivery report is unavailable.');
    expect(await page.evaluate(() => (window as any).__reportDetailDenials)).toBeGreaterThan(0);
    await expect(channel).toHaveAttribute('data-channel-id', 'sample-launch');
    await page.evaluate(() => { (window as any).__denyReportDetail = false; });
    // A valid click owns a frozen delivery intent. Replace the rendered row
    // synchronously while its asynchronous native authority read is pending,
    // as an ordinary Channel refresh can do.
    await report.evaluate(button => {
      const row = button.closest('.bc-assigned')!;
      (button as HTMLButtonElement).click();
      row.replaceWith(row.cloneNode(true));
    });
    await expect(channel).toHaveCount(0);
    await expect(page.locator('#prompt')).toHaveAttribute('data-session-id', 'session-1');
  });

  test('Channel native inspection never replaces its bound delivery with a foreign root result: tampered DOM cannot dispatch inspection', async ({ page }) => {
    await preferFilesForChannelEvidence(page);
    await seedCouncilDelivery(page, 'Reviewing', null);
    await page.addInitScript(() => {
      const w = window as Window & {
        __channelInvalidIntentReads?: number;
        __previewChannelCouncilInspect?: (args: Record<string, unknown>) => unknown;
      };
      w.__channelInvalidIntentReads = 0;
      w.__previewChannelCouncilInspect = () => {
        w.__channelInvalidIntentReads = (w.__channelInvalidIntentReads ?? 0) + 1;
        throw new Error('Tampered DOM intent must not dispatch a native evidence read.');
      };
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
    const inspect = page.getByRole('button', { name: 'Inspect Council evidence' });
    const dialogLocator = page.getByRole('dialog', { name: 'Council inspection' });
    // A stale or altered DOM row must not initiate a native evidence request.
    // Each identity field is tested independently from the receipt sequence.
    for (const [attribute, replacement] of [
      ['data-delivery-id', 'other-delivery'],
      ['data-council-cycle-id', 'other-cycle'],
      ['data-council-artifact-revision', 'other-revision'],
      ['data-session-id', 'other-channel-root'],
    ]) {
      const opened = await inspect.evaluate((button, [key, value]) => {
        const row = button.closest('.bc-assigned')!;
        const target = key === 'data-delivery-id' ? button : key === 'data-session-id'
          ? row.querySelector('[data-action="channel-council-report"]')! : row;
        const original = target.getAttribute(key)!;
        target.setAttribute(key, value);
        (button as HTMLButtonElement).click();
        const visible = !!document.querySelector('#dialog[open][aria-label="Council inspection"]');
        target.setAttribute(key, original);
        return visible;
      }, [attribute, replacement]);
      expect(opened, attribute).toBe(false);
      await expect(dialogLocator).toBeHidden();
    }
    expect(await page.evaluate(() => (window as Window & { __channelInvalidIntentReads?: number }).__channelInvalidIntentReads)).toBe(0);
  });

  // Evidence isolation starts at inspection, not cold preview navigation.
  // Keep setup bounded and visible without spending the existing test budget
  // before the first evidence request. Every original assertion remains strict.
  const foreignRootTest = test.extend<{ foreignRootReady: { startedAt: number } }>({
    foreignRootReady: [async ({ page }, use) => {
      await preferFilesForChannelEvidence(page);
      const startedAt = Date.now();
      const own = {
        sessionId: 'channel-root', cycleStartedAt: 1000, teamRevision: 7,
        status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
        verifiedPass: false, criteria: [], attempts: [], reservedChildren: [],
      };
      const foreign = {
        ...own, sessionId: 'other-channel-root', cycleStartedAt: 2000,
        status: { state: 'passed', round: 1, lowest: 9.9, target: 9, stale: false },
        verifiedPass: true,
        verifiedCompletion: { sessionId: 'other-channel-root', cycleId: 'other-channel-root:2000',
          teamRevision: 7, round: 1, lowest: 9.9 },
        reportedFindings: [{ schemaVersion: 1, id: 'private:1', cycleId: 'other-channel-root:2000',
          round: 1, workerId: 'private', reportMessageId: 4, lens: 'Security',
          severity: 'high', category: 'privacy', title: 'Other Channel secret finding',
          explanation: 'Another delivery', artifactRevision: 'other-revision',
          verifiedEvidenceRefs: [], evidenceVerified: false, locationVerified: false }],
      };
      await traceChannelStages(page);
      await seedCouncilDelivery(page, 'Reviewing', null);
      // Preinstall the complete response sequence to avoid four serial browser
      // round trips. Every refresh still uses the real trusted pointer path;
      // unsolicited, duplicated or misbound native reads cannot consume a slot.
      function installEvidenceSequence({ own, foreign }: { own: { sessionId: string; cycleStartedAt: number; teamRevision: number }; foreign: { sessionId: string; cycleStartedAt: number; teamRevision: number } }): void {
        const w = window as Window & {
          __previewChannelTrace?: (event: Record<string, unknown>) => void;
          __previewChannelCouncilInspect?: (args: Record<string, unknown>) => unknown;
          __channelCouncilReadState?: { reads: number; refreshClicks: number; invalidReads: number };
        };
        const state = { reads: 0, refreshClicks: 0, invalidReads: 0 };
        w.__channelCouncilReadState = state;
        const responses = [foreign, own, foreign, own];
        document.addEventListener('click', event => {
          if (event.isTrusted && event.target instanceof Element && event.target.closest('.council-inspection-refresh'))
            state.refreshClicks++;
        }, true);
        w.__previewChannelCouncilInspect = args => {
          w.__previewChannelTrace?.({ stage: 'request', command: 'bot_shared_channel_council_inspect',
            channelId: args.channelId, deliveryId: args.deliveryId, cycleId: args.expectedCycleId,
            artifactRevision: args.expectedArtifactRevision });
          if (args.channelId !== 'sample-launch' || args.deliveryId !== 'delivery-one'
            || args.expectedCycleId !== 'cycle-one' || args.expectedArtifactRevision !== 'artifact'
            || state.reads !== state.refreshClicks || state.reads >= responses.length) {
            state.invalidReads++;
            throw new Error('Unexpected Channel Council fixture binding or read sequence.');
          }
          const response = responses[state.reads++];
          w.__previewChannelTrace?.({ stage: 'response', command: 'bot_shared_channel_council_inspect',
            sessionId: response.sessionId, cycleStartedAt: response.cycleStartedAt, teamRevision: response.teamRevision });
          return response;
        };
      }
      await page.addInitScript(installEvidenceSequence, { own, foreign });
      await showBots(page);
      await sidebar(page).getByRole('button', { name: '#launch' }).click();
      await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
      console.log('[channel-stage] ' + JSON.stringify({ stage: 'foreign-root-setup-ready', elapsed: Date.now() - startedAt }));
      await use({ startedAt });
    }, { timeout: 20_000 }],
  });

  foreignRootTest('Channel native inspection never replaces its bound delivery with a foreign root result', async ({ page, foreignRootReady }) => {
    const { startedAt } = foreignRootReady;
    console.log('[channel-stage] ' + JSON.stringify({ stage: 'foreign-root-behavior-start', elapsed: Date.now() - startedAt }));
    // A foreign response on the FIRST native read must never become the bound
    // Channel task or display its private findings/approval.
    // Do not defer opening across a newer Channel or modal intent.
    expect(await page.getByRole('button', { name: 'Inspect Council evidence' }).evaluate(button => {
      (button as HTMLButtonElement).click();
      return !!document.querySelector('#dialog[open][aria-label="Council inspection"]');
    })).toBe(true);
    const dialog = page.getByRole('dialog', { name: 'Council inspection' });
    await traceChannelExpectation('initial-foreign-render', startedAt, async () => {
      await expect(dialog.getByRole('alert')).toContainText('Council evidence does not match this task');
      await expect(dialog).not.toContainText('Other Channel secret finding');
      await expect(dialog).not.toContainText('Verified native pass');
    });
    const refresh = dialog.getByRole('button', { name: 'Refresh native evidence' });
    await refresh.click();
    await traceChannelExpectation('first-own-render', startedAt, async () => {
      await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
      await expect(dialog.getByRole('alert')).toHaveCount(0);
    });
    // The same binding must remain in force across subsequent refreshes.
    await refresh.click();
    await traceChannelExpectation('second-foreign-render', startedAt, async () => {
      await expect(dialog.getByRole('alert')).toContainText('Council evidence does not match this task');
      await expect(dialog).not.toContainText('Other Channel secret finding');
      await expect(dialog).not.toContainText('Verified native pass');
    });
    await refresh.click();
    await traceChannelExpectation('final-own-render', startedAt, async () => {
      await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
      await expect(dialog.getByRole('alert')).toHaveCount(0);
    });
    expect(await page.evaluate(() => (window as Window & {
      __channelCouncilReadState?: { reads: number; refreshClicks: number; invalidReads: number };
    }).__channelCouncilReadState)).toEqual({ reads: 4, refreshClicks: 3, invalidReads: 0 });
  });

  test('closing Channel inspection erases evidence and fences a late native result', async ({ page }) => {
    test.setTimeout(60_000);
    const own = {
      sessionId: 'channel-root', cycleStartedAt: 1000, teamRevision: 7,
      status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
      verifiedPass: false, criteria: [], attempts: [], reservedChildren: [],
    };
    await seedCouncilDelivery(page, 'Reviewing', null);
    await page.route('**/src/preview.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(/if\s*\(\s*command\s*===\s*['"]bots_list['"]\s*\|\|\s*command\.startsWith\(\s*['"]bot_['"]\s*\)\s*\)/,
        match => 'if (command === "bot_shared_channel_council_inspect" && args.channelId === "sample-launch" && args.deliveryId === "delivery-one") {' +
          'if (window.__deferClosedCouncilRead) { await new Promise(resolve => { window.__releaseClosedCouncilRead = resolve; }); window.__closedCouncilReadResolved = true; }' +
          'return ' + JSON.stringify(own) + '; } ' + match);
      if (body === source) throw new Error('Deferred Channel inspector interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const open = page.getByRole('button', { name: 'Inspect Council evidence' });
    const dialog = page.getByRole('dialog', { name: 'Council inspection' });
    const retained = page.locator('#dialog .bc-council-inspector-host .council-inspection');
    await open.click();
    await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
    await dialog.getByRole('button', { name: 'Close dialog' }).click();
    await expect(retained).toHaveCount(0);

    await page.evaluate(() => { (window as any).__deferClosedCouncilRead = true; });
    await open.click();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseClosedCouncilRead)).toBe('function');
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await page.evaluate(() => {
      const w = window as any;
      w.__deferClosedCouncilRead = false;
      w.__releaseClosedCouncilRead();
    });
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__closedCouncilReadResolved))).toBe(true);
    await expect(retained).toHaveCount(0);
    await open.click();
    await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
  });

  test('native task navigation retires the departing Channel Council inspector and its pending read', async ({ page }) => {
    test.setTimeout(60_000);
    const own = {
      sessionId: 'channel-root', cycleStartedAt: 1000, teamRevision: 7,
      status: { state: 'reviewing', round: 1, lowest: null, target: 9, stale: false },
      verifiedPass: false, criteria: [], attempts: [], reservedChildren: [],
    };
    await seedCouncilDelivery(page, 'Reviewing', null);
    await page.addInitScript(snapshot => {
      const w = window as any;
      w.__previewChannelCouncilInspect = (args: Record<string, unknown>) => {
        if (args.channelId !== 'sample-launch' || args.deliveryId !== 'delivery-one')
          throw new Error('Unexpected Council inspection scope.');
        if (!w.__holdDepartingCouncilRead) return snapshot;
        return new Promise(resolve => {
          w.__releaseDepartingCouncilRead = () => {
            w.__departingCouncilReadResolved = true;
            resolve(snapshot);
          };
        });
      };
    }, own);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await page.getByRole('button', { name: 'Inspect Council evidence' }).click();
    const dialog = page.getByRole('dialog', { name: 'Council inspection' });
    const retained = page.locator('#dialog .bc-council-inspector-host .council-inspection');
    await expect(dialog.getByText('Native pass not verified', { exact: false })).toBeVisible();
    await page.evaluate(() => { (window as any).__holdDepartingCouncilRead = true; });
    await dialog.getByRole('button', { name: 'Refresh native evidence' }).click();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseDepartingCouncilRead)).toBe('function');
    // The native overlay can navigate without a click through the modal.
    await page.evaluate(() => (window as any).__previewEmit('overlay-open-task', { sessionId: 'session-1' }));
    await expect(page.locator('#prompt[data-session-id="session-1"]')).toBeVisible();
    await expect(dialog).toBeHidden();
    await expect(retained).toHaveCount(0);
    await page.evaluate(async () => {
      const w = window as any;
      w.__holdDepartingCouncilRead = false;
      w.__releaseDepartingCouncilRead();
      await new Promise<void>(resolve => setTimeout(resolve, 0));
    });
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__departingCouncilReadResolved))).toBe(true);
    await expect(retained).toHaveCount(0);
    await expect(dialog).toBeHidden();
  });

  test('Channel Back retires the bound Council inspector and rejects its late native read', async ({ page }) => {
    test.setTimeout(60_000);
    const accepted = {
      sessionId: 'channel-root', cycleStartedAt: 1000, teamRevision: 7,
      status: { state: 'passed', round: 1, lowest: 9.7, target: 9, stale: false },
      verifiedPass: true, criteria: [], attempts: [], reservedChildren: [],
      verifiedCompletion: { sessionId: 'channel-root', cycleId: 'channel-root:1000',
        teamRevision: 7, round: 1, lowest: 9.7 },
    };
    await seedCouncilDelivery(page, 'Passed', 9.7);
    await page.addInitScript(snapshot => {
      const w = window as any;
      w.__backCouncilReads = 0;
      w.__previewChannelCouncilInspect = (args: Record<string, unknown>) => {
        if (args.channelId !== 'sample-launch' || args.deliveryId !== 'delivery-one'
          || args.expectedCycleId !== 'cycle-one' || args.expectedArtifactRevision !== 'artifact')
          throw new Error('Unexpected Council inspection scope.');
        w.__backCouncilReads++;
        if (!w.__holdBackCouncilRead) return snapshot;
        return new Promise(resolve => {
          w.__releaseBackCouncilRead = () => {
            w.__backCouncilReadResolved = true;
            resolve(snapshot);
          };
        });
      };
    }, accepted);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await page.getByRole('button', { name: 'Inspect Council evidence' }).click();
    const dialog = page.getByRole('dialog', { name: 'Council inspection' });
    const retained = page.locator('#dialog .bc-council-inspector-host .council-inspection');
    await expect(dialog.getByText('Verified native pass', { exact: false })).toBeVisible();
    await expect(retained.locator('.council-verified-completion')).toHaveCount(1);
    await page.evaluate(() => { (window as any).__holdBackCouncilRead = true; });
    await dialog.getByRole('button', { name: 'Refresh native evidence' }).click();
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseBackCouncilRead)).toBe('function');
    const readsBeforeBack = await page.evaluate(() => (window as any).__backCouncilReads);
    // The modal blocks pointer interaction with the underlying Back button;
    // dispatch its real action to exercise the same navigation handler.
    await page.evaluate(() => {
      const back = document.querySelector<HTMLButtonElement>('[data-action="close-shared-channel"]');
      if (!back) throw new Error('Channel back navigation is unavailable');
      back.click();
    });
    await expect(dialog).toBeHidden();
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveCount(0);
    await expect(retained).toHaveCount(0);
    await page.evaluate(async () => {
      const w = window as any;
      w.__holdBackCouncilRead = false;
      w.__releaseBackCouncilRead();
      w.__previewEmit('bot-shared-channel-changed', { channelId: 'other-channel' });
      w.__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
      await new Promise<void>(resolve => setTimeout(resolve, 0));
    });
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__backCouncilReadResolved))).toBe(true);
    await expect(retained).toHaveCount(0);
    await expect(page.locator('#dialog .council-verified-completion')).toHaveCount(0);
    await expect(dialog).toBeHidden();
    expect(await page.evaluate(() => (window as any).__backCouncilReads)).toBe(readsBeforeBack);
  });

  test('bot collaboration: narrow Channel Council keeps long reviewer identities and inspection actions within the thread', async ({ page }) => {
    test.setTimeout(60_000);
    await page.setViewportSize({ width: 320, height: 640 });
    const longName = 'SpecialistSecurityReviewerWithAnUnbrokenDisplayName'.repeat(4);
    // Seed the preview's authoritative delivery, rather than appending a DOM
    // row that the next legitimate Channel refresh must remove.
    await seedPreviewChannelDelivery(page, {
      id: 'long-council-delivery', kind: 'assigned', authorBotId: null,
      text: '', status: 'Completed', createdAt: 1,
      council: {
        cycleId: 'cycle-one', sessionId: 'task-owned-channel-session',
        state: 'Reviewing', round: 1, target: 9, lowest: null,
        artifactRevision: 'frozen-revision', reviewers: [{
          botId: 'security-bot', name: longName, lens: longName,
          round: 1, score: null, skills: [],
        }],
      },
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-history')).toBeVisible();
    await refreshUnchangedChannel(page, 'sample-launch');
    const assignment = page.locator('.bc-history .bc-assigned[data-message-id="long-council-delivery"]');
    const inspector = assignment.getByRole('button', { name: 'Inspect Council evidence' });
    await expect(assignment.locator('.bc-council-reviewers')).toContainText('SpecialistSecurityReviewer');
    await expect(inspector).toBeVisible();
    await expect(assignment.getByRole('button', { name: 'View Council report' })).toBeVisible();
    const overflow = await assignment.evaluate(element => {
      const history = element.closest<HTMLElement>('.bc-history')!;
      const summary = element.querySelector<HTMLElement>('.bc-council-summary')!;
      const parentBounds = history.getBoundingClientRect();
      const assignmentBounds = element.getBoundingClientRect();
      return {
        assignment: element.scrollWidth - element.clientWidth,
        summary: summary.scrollWidth - summary.clientWidth,
        left: parentBounds.left - assignmentBounds.left,
        right: assignmentBounds.right - parentBounds.right,
      };
    });
    expect(overflow.assignment).toBeLessThanOrEqual(1);
    expect(overflow.summary).toBeLessThanOrEqual(1);
    expect(overflow.left).toBeLessThanOrEqual(1);
    expect(overflow.right).toBeLessThanOrEqual(1);
    await inspector.focus();
    await expect(inspector).toBeFocused();
  });

  test('Channel summary omits invalid scores while preserving native state and valid boundaries', async ({ page }) => {
    await page.goto('/?bots=sample');
    const summaries = await page.evaluate(async () => {
      const module = '/src/bot-shared-channels.ts';
      const { sharedChannelThreadHtml } = await import(module);
      const cases = [
        { lowest: 10.1, scores: [10.1, -1, 9.5], state: 'Inconclusive' },
        { lowest: '10', scores: ['9.5', null, NaN, Infinity], state: 'Inconclusive' },
        { lowest: 0, scores: [0, 10], state: 'Needs correction' },
        { lowest: null, scores: [null, undefined], state: 'Reviewing' },
      ];
      return cases.map(({ lowest, scores, state }) => {
        const html = sharedChannelThreadHtml({
          id: 'channel-score', name: 'score', memberIds: [], leadBotId: null,
          archived: false, updatedAt: 1, activeBotIds: [],
          messages: [{
            id: 'delivery-score', kind: 'assigned', authorBotId: null,
            text: '', status: 'Completed', createdAt: 1,
            council: {
              cycleId: 'cycle-score', sessionId: 'session-score', state,
              round: 1, target: 9, lowest, artifactRevision: 'frozen',
              reviewers: scores.map((score, index) => ({
                botId: null, name: 'Reviewer ' + (index + 1), lens: 'security', round: 1, score,
              })),
            },
          }],
        }, []);
        return new DOMParser().parseFromString(html, 'text/html')
          .querySelector('.bc-council-summary')?.textContent ?? '';
      });
    });
    expect(summaries[0]).toContain('Council: Inconclusive');
    expect(summaries[0]).not.toContain('lowest 10.1/10');
    expect(summaries[0]).not.toContain('(security) 10.1');
    expect(summaries[0]).not.toContain('(security) -1.0');
    expect(summaries[0]).toContain('Reviewer 3 (security) 9.5');
    expect(summaries[1]).toContain('Council: Inconclusive');
    expect(summaries[1]).not.toContain('lowest ');
    expect(summaries[1]).not.toContain('(security) 9.5');
    expect(summaries[1]).not.toContain('NaN');
    expect(summaries[1]).not.toContain('Infinity');
    expect(summaries[2]).toContain('Council: Needs correction');
    expect(summaries[2]).toContain('lowest 0.0/10');
    expect(summaries[2]).toContain('Reviewer 1 (security) 0.0');
    expect(summaries[2]).toContain('Reviewer 2 (security) 10.0');
    expect(summaries[3]).toContain('Council: Reviewing');
    expect(summaries[3]).not.toContain('lowest ');
    expect(summaries[3]).not.toContain('(security) 0.0');
  });

  test('renders isolated reviewer skill provenance with keyboard-readable details', async ({ page }) => {
    await page.goto('/?bots=sample');
    const html = await page.evaluate(async () => {
      const module = '/src/bot-shared-channels.ts';
      const { sharedChannelThreadHtml } = await import(module);
      return sharedChannelThreadHtml({
        id: 'channel-one', name: 'isolated', memberIds: [], leadBotId: null,
        archived: false, updatedAt: 1, activeBotIds: [],
        messages: [{
          id: 'delivery-one', kind: 'assigned', authorBotId: null,
          text: '', status: 'Completed', createdAt: 1,
          council: {
            cycleId: 'cycle-one', sessionId: 'private-session-one',
            state: 'Passed', round: 1, target: 9, lowest: 9.5,
            artifactRevision: 'frozen-revision',
            reviewers: [{
              botId: 'selected-bot', name: 'Selected bot', lens: 'security',
              round: 1, score: 9.5,
              skills: [{
                id: 'skill-a', status: 'not_verified',
                sha256: 'a'.repeat(64), sourceKind: 'github',
                sourceRef: 'main', sourceCommit: 'c'.repeat(40),
                required: true, nativeRetrieval: true,
                nativeCheckVerified: false,
                correctiveAction: 'Dispatch a new authorized Council round.',
              }],
            }],
          },
        }],
      }, []);
    });
    await page.setContent(html);
    const receipt = page.getByRole('note', { name: /skill-a.*not_verified/i });
    await expect(receipt).toBeVisible();
    await expect(receipt).toHaveAttribute('tabindex', '0');
    await expect(receipt).toHaveAttribute('title', /SHA-256 a{64}/);
    await expect(receipt).toContainText('Skills: 1');
    await expect(page.locator('.bc-council-summary')).toContainText('Selected bot');
    expect(html).not.toContain('sensitive/path');
  });

  test('switches directly from a shared channel to a bot conversation', async ({ page }) => {
    // Sample bot bootstrapping may leave no initial conversation selected.
    // Open a real bot conversation before asserting its composer and switching
    // to the channel; keep the complete navigation and draft-retention checks.
    test.setTimeout(60_000);
    await showBots(page);
    const initialBot = sidebar(page).getByRole('button', { name: /^Chat with Scout/ });
    await expect(initialBot).toBeVisible();
    await initialBot.click();
    await expect(page.locator('#composer-area #composer')).toBeVisible();
    const pageErrors: string[] = [];
    page.on('pageerror', error => pageErrors.push(error.message));
    const channel = sidebar(page).getByRole('button', { name: '#launch' });
    await expect(channel).toBeVisible();
    await channel.click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-channel')).toBeVisible();

    // The new bot conversation must replace the channel without clicking Back.
    await page.getByRole('textbox', { name: 'Message channel' }).fill('Unsent channel draft');
    const bot = sidebar(page).getByRole('button', { name: /^Chat with Scout/ });
    await expect(bot).toBeVisible();
    await bot.click();
    // A positive destination assertion must pass before checking that the channel
    // class went away; otherwise a blank intermediate view could pass that check.
    await expect(page.locator('#breadcrumb .bot-crumb')).toContainText('Scout');
    await expect(page.locator('.conversation-pane')).not.toHaveClass(/channel-thread/);
    await expect(page.locator('#transcript .bc-channel')).toHaveCount(0);
    await expect(page.locator('#composer #prompt')).toBeVisible();
    await expect(sidebar(page).locator('.channel-row[aria-current="page"]')).toHaveCount(0);

    // The channel keeps a draft that was not sent before the switch.
    // Re-resolve the current channel row after the bot switch; the sidebar can
    // replace its nodes asynchronously, so clicking a detached old element is inert.
    await channel.click();
    await expect(page.getByRole('textbox', { name: 'Message channel' })).toHaveValue('Unsent channel draft');
    expect(pageErrors).toEqual([]);
  });

  test('creates a channel from the sidebar and opens its settings', async ({ page }) => {
    await showBots(page);
    await sidebar(page).getByRole('button', { name: 'Bot actions', exact: true }).click();
    await sidebar(page).getByRole('menu', { name: 'Bot actions', exact: true }).getByRole('menuitem', { name: 'New channel' }).click();

    const dialog = page.getByRole('dialog', { name: 'New channel' });
    await dialog.getByRole('textbox', { name: 'Channel name' }).fill('release-test');
    await dialog.getByRole('checkbox', { name: 'Scout' }).check();
    await dialog.getByRole('checkbox', { name: 'Writer' }).check();
    await dialog.getByRole('button', { name: 'Create channel' }).click();

    await expect(sidebar(page).getByRole('group', { name: 'Channels' })).toContainText('#release-test');
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(page.locator('#breadcrumb')).toContainText('#release-test');
    await expect(channel.getByText('Add bots in channel settings to start work.')).toHaveCount(0);
    await channel.getByRole('button', { name: 'Channel settings' }).click();
    await expect(page.getByRole('dialog', { name: 'Channel settings' })).toBeVisible();
  });

  test('a bot-only group change preserves the Channel row and its navigation identity', async ({ page }) => {
    capturePreviewBoot(page);
    await preferFilesForChannelEvidence(page);
    await showBots(page);
    await page.locator('html[data-preview-boot-complete="true"]').waitFor({ state: 'attached' });
    const launch = sidebar(page).getByRole('group', { name: 'Channels', exact: true }).getByRole('button', { name: '#launch' });
    await expect(launch).toBeVisible();
    await expect(sidebar(page).getByRole('group', { name: 'Pinned', exact: true })).toHaveCount(0);
    const result = await page.evaluate(async path => {
      const { setBotPinned } = await import(path);
      const panel = document.querySelector('#sidebar-bots-panel');
      const botId = panel?.querySelector<HTMLElement>('[data-bot-group="bots"]')?.dataset.botRow;
      const search = panel?.querySelector<HTMLInputElement>('[data-bots-search]');
      const channel = () => panel?.querySelector<HTMLElement>('.bots-group-channels [data-channel="sample-launch"]');
      const original = channel(), group = original?.closest('.bots-group-channels');
      if (!botId || !search || !original || !group) throw new Error('Expected a loaded bot roster and Channel.');
      // Control only the saved pin state, then use the real sidebar input render
      // path with the unchanged query. Do not replace any Channel DOM in the fixture.
      const update = (pinned: boolean) => {
        setBotPinned(botId, pinned);
        search.dispatchEvent(new Event('input', { bubbles: true }));
        const current = channel();
        return { pinned: Boolean(panel?.querySelector('[data-bot-group="pinned"][data-bot-row="' + CSS.escape(botId) + '"]')),
          sameRow: current === original && original.isConnected,
          sameGroup: current?.closest('.bots-group-channels') === group && group.isConnected };
      };
      const inserted = update(true), removed = update(false);
      const clicks: string[] = [];
      (window as Window & { __botGroupChannelClicks?: string[] }).__botGroupChannelClicks = clicks;
      document.addEventListener('click', event => {
        const row = event.target instanceof Element ? event.target.closest<HTMLElement>('.channel-row[data-channel]') : null;
        if (row?.dataset.channel) clicks.push(row.dataset.channel);
      }, true);
      return { inserted, removed };
    }, '/src/sidebar-bots.ts');
    expect(result).toEqual({ inserted: { pinned: true, sameRow: true, sameGroup: true },
      removed: { pinned: false, sameRow: true, sameGroup: true } });
    await launch.click();
    await expect(page.locator('.conversation-pane.channel-thread .bc-channel')).toHaveAttribute('data-channel-id', 'sample-launch');
    expect(await page.evaluate(() => (window as Window & { __botGroupChannelClicks?: string[] }).__botGroupChannelClicks)).toEqual(['sample-launch']);
  });

  test('a pressed Channel row cannot be retargeted by an archive refresh', async ({ page }) => {
    capturePreviewBoot(page);
    await preferFilesForChannelEvidence(page);
    await showBots(page);
    await expect(page.locator('html')).toHaveAttribute('data-preview-boot-complete', 'true');
    const followupId = await page.evaluate(async path => {
      const { invoke } = await import(path);
      const launch = await invoke('bot_shared_channel_detail', { channelId: 'sample-launch' });
      const followup = await invoke('bot_shared_channel_create', { name: 'followup', memberIds: launch.memberIds.slice(0, 1) });
      return followup.id;
    }, '/src/preview.ts');
    const active = sidebar(page).getByRole('group', { name: 'Channels', exact: true });
    const launch = active.getByRole('button', { name: '#launch' });
    const followup = active.getByRole('button', { name: '#followup' });
    await expect(active.getByRole('button')).toHaveCount(2);
    await expect(active.getByRole('button').first()).toHaveAccessibleName('#launch');
    await launch.hover();
    const original = await launch.elementHandle();
    expect(original).not.toBeNull();
    const bounds = await launch.boundingBox();
    if (!bounds) throw new Error('Expected a visible Channel row.');
    await page.evaluate(() => {
      const clicks: string[] = [];
      (window as any).__pressedChannelClicks = clicks;
      document.addEventListener('click', event => {
        const row = event.target instanceof Element ? event.target.closest<HTMLElement>('.channel-row[data-channel]') : null;
        if (row?.dataset.channel) clicks.push(row.dataset.channel);
      }, true);
    });
    await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
    await page.mouse.down();
    try {
      await page.evaluate(async path => {
        const { invoke } = await import(path);
        await invoke('bot_shared_channel_archive', { channelId: 'sample-launch', archived: true });
      }, '/src/preview.ts');
      await expect(followup).toBeVisible();
      await expect(launch).toHaveCount(0);
      await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' }).getByRole('button', { name: '#launch' })).toBeVisible();
      expect(await page.evaluate(old => ({ connected: old?.isConnected, channel: old?.getAttribute('data-channel') }), original)).toEqual({ connected: false, channel: 'sample-launch' });
    } finally {
      await page.mouse.up();
    }
    expect(await page.evaluate(() => (window as any).__pressedChannelClicks)).toEqual([]);
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(channel).toHaveCount(0);
    await followup.click();
    await expect(channel).toHaveAttribute('data-channel-id', followupId);
  });

  test('late Channel list cannot undo a newer archive in the sidebar', async ({ page }) => {
    await page.route('**/src/preview-bots.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(/(case\s+['"]bot_shared_channels['"]\s*:[\s\S]*?)(\bbreak\s*;)/, (_match, listCase, end) =>
        listCase + ' if (window.__holdNextChannelList) { window.__holdNextChannelList = false; ' +
        'await new Promise(resolve => { window.__releaseStaleChannelList = resolve; }); } ' + end);
      if (body === source) throw new Error('Delayed Channel list interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    const row = sidebar(page).getByRole('button', { name: '#launch' });
    await expect(row).toBeVisible();
    await page.evaluate(() => {
      (window as any).__holdNextChannelList = true;
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseStaleChannelList)).toBe('function');
    await row.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete' }).click();
    const deleted = sidebar(page).getByRole('group', { name: 'Deleted channels' });
    await expect(deleted).toContainText('#launch');
    // The old response captured the active Channel before the archive.
    // Let its continuation and resulting render finish before checking the list.
    await page.evaluate(async () => {
      (window as any).__releaseStaleChannelList();
      await new Promise<number>(requestAnimationFrame);
      await new Promise<number>(requestAnimationFrame);
    });
    await expect(deleted).toContainText('#launch');
    await expect(sidebar(page).getByRole('group', { name: 'Channels', exact: true }).getByRole('button', { name: '#launch' })).toHaveCount(0);
  });

  test('a roster arriving after Channel detail reconciles the open Council without silently dropping a selected reviewer', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview-bots.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(/(case\s+['"]bots_list['"]\s*:[\s\S]*?)(\bbreak\s*;)/, (_match, listCase, end) =>
        listCase + ' if (window.__deferCouncilRoster) { window.__deferCouncilRoster = false; ' +
        'await new Promise(resolve => { window.__releaseCouncilRoster = resolve; }); ' +
        'window.__changedCouncilRoster = true; } if (window.__changedCouncilRoster) { ' +
        'result = result.filter(bot => bot.name !== "Ledger").map(bot => bot.name === "Writer" ? {...bot, name: "Current Writer"} : bot); } ' + end);
      if (body === source) throw new Error('Delayed Council roster interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const composer = page.locator('#shared-channel-composer');
    const prompt = composer.getByRole('textbox', { name: 'Message channel' });
    await prompt.fill('Keep the pending review draft.');
    await composer.getByRole('button', { name: 'Council: off' }).click();
    const panel = composer.getByRole('dialog', { name: 'Council' });
    await panel.getByRole('switch', { name: 'Council' }).check();
    await panel.getByRole('radio', { name: 'Bots' }).check();
    await panel.getByRole('checkbox', { name: 'Writer', exact: true }).check();
    await panel.getByRole('checkbox', { name: 'Ledger', exact: true }).check();
    await panel.getByRole('spinbutton', { name: 'Additional automatic reviewers' }).fill('1');
    await page.evaluate(() => { (window as any).__deferCouncilRoster = true; });
    await refreshUnchangedChannel(page, 'sample-launch');
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseCouncilRoster)).toBe('function');
    await expect(panel.getByRole('checkbox', { name: 'Ledger', exact: true })).toBeChecked();
    await page.evaluate(() => (window as any).__releaseCouncilRoster());
    await expect(sidebar(page).getByRole('button', { name: 'Current Writer settings' })).toBeVisible();
    await expect(panel.getByRole('checkbox', { name: 'Current Writer', exact: true })).toBeChecked();
    await expect(panel.getByRole('checkbox', { name: 'Ledger', exact: true })).toHaveCount(0);
    await expect(panel.getByRole('alert')).toContainText('A selected Council reviewer is no longer available');
    await expect(panel.getByRole('spinbutton', { name: 'Additional automatic reviewers' })).toHaveValue('1');
    await expect(prompt).toHaveValue('Keep the pending review draft.');
    await page.keyboard.press('Escape');
    await composer.locator('button[type=submit]').click();
    await expect(page.locator('#toast')).toHaveText('Confirm the updated Council reviewer roster before sending.');
    await expect(prompt).toHaveValue('Keep the pending review draft.');
  });

  test('a late bot roster cannot restore stale reviewer identities in the sidebar', async ({ page }) => {
    test.setTimeout(60_000);
    await page.route('**/src/preview-bots.ts*', async route => {
      const response = await route.fetch();
      const source = await response.text();
      const body = source.replace(/(case\s+['"]bots_list['"]\s*:[\s\S]*?)(\bbreak\s*;)/, (_match, listCase, end) =>
        listCase + ' if (window.__botRosterResponse === "stale") { window.__botRosterResponse = ""; ' +
        'result = result.map(bot => bot.name === "Scout" ? {...bot, name: "Stale Scout"} : bot); ' +
        'await new Promise(resolve => { window.__releaseStaleBotRoster = resolve; }); ' +
        'window.__staleBotRosterReturned = true; } else if (window.__botRosterResponse === "fresh") { ' +
        'result = result.map(bot => bot.name === "Scout" ? {...bot, name: "Current Scout"} : bot); } ' + end)
        .replace(/(case\s+['"]bot_task_links['"]\s*:[\s\S]*?)(\bbreak\s*;)/, (_match, linksCase, end) =>
          linksCase + ' if (window.__staleBotRosterReturned) window.__staleBotRosterLinksRead = true; ' + end);
      if (body === source || !body.includes('window.__staleBotRosterLinksRead')) throw new Error('Delayed bot roster interceptor was not installed.');
      await route.fulfill({ response, body });
    });
    await showBots(page);
    await expect(sidebar(page).getByRole('button', { name: 'Scout settings' })).toBeVisible();
    await page.evaluate(() => {
      (window as any).__botRosterResponse = 'stale';
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    await expect.poll(() => page.evaluate(() => typeof (window as any).__releaseStaleBotRoster)).toBe('function');
    await page.evaluate(() => {
      (window as any).__botRosterResponse = 'fresh';
      (window as any).__previewEmit('bot-shared-channel-changed', { channelId: 'sample-launch' });
    });
    const current = sidebar(page).getByRole('button', { name: 'Current Scout settings' });
    await expect(current).toBeVisible();
    // The older roster must not appear even transiently after the newer one.
    await page.evaluate(() => {
      const w = window as any;
      w.__staleBotRosterPainted = false;
      const observer = new MutationObserver(() => {
        if (document.querySelector('[aria-label="Stale Scout settings"]')) w.__staleBotRosterPainted = true;
      });
      observer.observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['aria-label'] });
      w.__stopBotRosterObservation = () => observer.disconnect();
    });
    await page.evaluate(() => (window as any).__releaseStaleBotRoster());
    await expect.poll(() => page.evaluate(() => Boolean((window as any).__staleBotRosterLinksRead))).toBe(true);
    await page.evaluate(async () => {
      await new Promise<number>(requestAnimationFrame);
      await new Promise<number>(requestAnimationFrame);
    });
    await expect(current).toBeVisible();
    expect(await sidebar(page).getByRole('button', { name: 'Stale Scout settings' }).count()).toBe(0);
    expect(await page.evaluate(() => {
      const w = window as any;
      w.__stopBotRosterObservation();
      return w.__staleBotRosterPainted;
    })).toBe(false);
  });

  test('an empty channel explains how to start and an archived channel is preview only', async ({ page }) => {
    await preferFilesForChannelEvidence(page);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: 'Bot actions', exact: true }).click();
    await sidebar(page).getByRole('menu', { name: 'Bot actions', exact: true }).getByRole('menuitem', { name: 'New channel' }).click();
    const create = page.getByRole('dialog', { name: 'New channel' });
    await create.getByRole('textbox', { name: 'Channel name' }).fill('notes');
    await create.getByRole('button', { name: 'Create channel' }).click();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(channel).toContainText('Add bots in channel settings to start work.');
    await expect(channel.locator('textarea')).toHaveCount(0);
    await page.getByRole('button', { name: 'Back to conversation' }).click();

    const row = sidebar(page).getByRole('button', { name: '#notes' });
    await row.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Delete' }).click();
    await expect(sidebar(page).getByRole('group', { name: 'Deleted channels' })).toContainText('#notes');
    await sidebar(page).getByRole('button', { name: '#notes' }).click();
    const archived = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(archived).toContainText('Deleted channel. Preview only.');
    await expect(archived.locator('textarea')).toHaveCount(0);
    await expect(archived.getByRole('button', { name: 'Channel settings' })).toHaveCount(0);
  });

  test('routes to at most two mentioned bots and lets the user stop and reassign', async ({ page }) => {
    await preferFilesForChannelEvidence(page);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await page.getByRole('textbox', { name: 'Message channel' }).fill('@Scout and @Writer and @Ledger, review launch.');
    await page.locator('#shared-channel-composer button[type=submit]').click();
    await expect(channel.locator('.bc-assigned')).toHaveCount(2);
    await expect(channel.locator('.bc-assigned')).toContainText(['Assigned to Scout', 'Assigned to Writer']);
    await expect(channel.locator('.bc-working-status')).toHaveText('Scout and Writer are working');
    await page.locator('#composer-area').getByRole('button', { name: 'Stop' }).click();
    await expect(page.locator('#composer-area .bc-channel-actions')).toContainText('This message stopped.');
    await page.locator('#composer-area').getByRole('button', { name: /Reassign/ }).click();
    await page.locator('#composer-area .bc-reassign-menu').getByRole('button', { name: 'Ledger' }).click();
    await expect(channel.locator('.bc-assigned').last()).toContainText('Assigned to Ledger');
    await expect(channel.locator('.bc-working-status')).toHaveText('Ledger is working');
  });

  test('keeps an open Reassign menu through a refresh and names who Stop stops', async ({ page }) => {
    await preferFilesForChannelEvidence(page);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    await page.getByRole('textbox', { name: 'Message channel' }).fill('@Writer draft the post.');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    const actions = page.locator('#composer-area .bc-channel-actions');
    await expect(actions.getByRole('button', { name: 'Stop Writer' })).toBeVisible();
    await expect(actions.getByRole('status')).toHaveCount(0);
    await actions.getByRole('button', { name: 'Stop Writer' }).click();
    await actions.getByRole('button', { name: /Reassign/ }).click();
    const menu = page.locator('#composer-area .bc-reassign-menu');
    await expect(menu).toBeVisible();
    const before = await menu.elementHandle();
    expect(before).not.toBeNull();
    await refreshUnchangedChannel(page);
    // The real detail refresh must retain the open menu and its event targets.
    expect(await page.evaluate(old => document.querySelector('#composer-area .bc-reassign-menu') === old, before)).toBe(true);
    await expect(menu).toBeVisible();
    await expect(actions.getByRole('button', { name: /Reassign/ })).toHaveAttribute('aria-expanded', 'true');
  });

  test('a failed post can be continued, and removing a member stops its work', async ({ page }) => {
    await preferFilesForChannelEvidence(page);
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    const actions = page.locator('#composer-area .bc-channel-actions');
    await expect(channel.locator('.bc-history')).toBeVisible();
    await page.getByRole('textbox', { name: 'Message channel' }).fill('[post-fails] ship it');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    await expect(actions).toContainText('This message failed.');
    await actions.getByRole('button', { name: 'Continue' }).click();
    await expect(channel.locator('.bc-working-status')).toHaveText('Scout is working');
    await expect(channel.locator('.bc-assigned')).toHaveCount(2);

    await channel.getByRole('button', { name: 'Channel settings' }).click();
    const settings = page.getByRole('dialog', { name: 'Channel settings' });
    await settings.getByRole('checkbox', { name: 'Scout' }).uncheck();
    await settings.getByRole('button', { name: 'Save' }).click();
    await expect(actions).toContainText('This message stopped.');
    await expect(channel.locator('.bc-working')).toHaveCount(0);
    await expect(channel.locator('.bc-assigned').last()).toContainText('Stopped');
  });

  test('uses the channel lead when a post has no bot mention', async ({ page }) => {
    await showBots(page);
    await sidebar(page).getByRole('button', { name: '#launch' }).click();
    const channel = page.locator('.conversation-pane.channel-thread .bc-channel');
    await expect(sidebar(page).locator('.channel-row[aria-current="page"]')).toHaveText('#launch');
    await expect(sidebar(page).locator('.bot-row.selected')).toHaveCount(0);
    await expect(page.locator('#shared-channel-composer .send-button')).toBeVisible();
    await expect(channel.locator('.bc-history')).toBeVisible();
    // Enter sends, like the task composer.
    await page.getByRole('textbox', { name: 'Message channel' }).fill('Review launch.');
    await page.getByRole('textbox', { name: 'Message channel' }).press('Enter');
    await expect(channel.locator('.bc-assigned')).toHaveCount(1);
    await expect(channel.locator('.bc-assigned')).toContainText('Assigned to Scout');
  });
});
