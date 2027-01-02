/* Task completion Slack notices (#250): opt-in global, project and task settings over the
 * native `task_completion_*` commands, plus visible delivery receipts. Destinations are
 * limited to enabled Slack channels with a saved token, an approved pairing and a saved thread. */
import './task-completion.css';
import { call, subscribe } from './bridge';
import { escape, icon } from './dom';
import { errorText } from './error-text';
import type { Bot, BotDetail } from './bots';
import {
  describeEffective,
  eligibleSlackDestinations,
  formatSlackThread,
  outcomeLabel,
  previewTaskCompletionMessage,
  receiptStateLabel,
  resolveSettingRows,
  scopeLabel,
  taskCompletionSaveDisabled,
  taskCompletionSavePayload,
  type ResolvedTaskCompletionSetting,
  type SlackDestination,
  type TaskCompletionReceipt,
  type TaskCompletionScope,
  type TaskCompletionSetting,
} from './task-completion-model';

export interface TaskCompletionSettingsOptions {
  scope: TaskCompletionScope;
  /** Project or task ID for project and task scopes. Omitted for global. */
  scopeId?: string;
  /** Session used for task resolution and task receipt filtering. */
  sessionId?: string;
  /** Project context used for project receipts and bounded copy preview. */
  projectId?: string;
  projectName?: string;
  taskTitle?: string;
}

const MAX_RECEIPTS = 100;

function settingArgs(options: TaskCompletionSettingsOptions): Record<string, unknown> {
  const args: Record<string, unknown> = { scope: options.scope };
  if (options.scope !== 'global' && options.scopeId) args.scopeId = options.scopeId;
  return args;
}

async function fetchDestinations(): Promise<SlackDestination[]> {
  const bots = await call<Bot[]>('bots_list');
  if (!Array.isArray(bots) || !bots.length) return [];
  const details = await Promise.all(
    bots.map(bot =>
      call<BotDetail>('bot_detail', { botId: bot.id }).catch(() => null),
    ),
  );
  const sources = details
    .filter((detail): detail is BotDetail => Boolean(detail))
    .map(detail => ({
      bot: { id: detail.bot.id, name: detail.bot.name },
      channels: (detail.channels ?? []).map(channel => ({
        id: channel.id,
        kind: channel.kind,
        label: channel.label,
        enabled: channel.enabled,
        secrets: channel.secrets ?? [],
      })),
      pairings: (detail.pairings ?? []).map(pairing => ({
        channelId: pairing.channelId,
        senderId: pairing.senderId,
        senderName: pairing.senderName,
        status: pairing.status,
      })),
      threads: (detail.threads ?? []).map(thread => ({
        channelId: thread.channelId,
        externalId: thread.externalId,
        sessionId: thread.sessionId,
        updatedAt: thread.updatedAt,
      })),
    }));
  return eligibleSlackDestinations(sources);
}

async function fetchReceipts(options: TaskCompletionSettingsOptions): Promise<TaskCompletionReceipt[]> {
  const args: Record<string, unknown> = {};
  if (options.scope === 'task' && options.sessionId) args.sessionId = options.sessionId;
  else args.limit = MAX_RECEIPTS;
  const rows = await call<TaskCompletionReceipt[]>('task_completion_deliveries', args);
  const list = Array.isArray(rows) ? rows : [];
  if (options.scope === 'task' && options.sessionId) {
    return list.filter(receipt => receipt.sessionId === options.sessionId).slice(0, MAX_RECEIPTS);
  }
  if (options.scope === 'project' && options.projectId) {
    return list.filter(receipt => receipt.projectId === options.projectId).slice(0, MAX_RECEIPTS);
  }
  return list.slice(0, MAX_RECEIPTS);
}

function formatTime(timestamp: number): string {
  const date = new Date(timestamp);
  if (Number.isNaN(date.getTime())) return 'Unknown time';
  try {
    return date.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
  } catch {
    return date.toISOString();
  }
}

function safeDateTime(timestamp: number): string {
  const date = new Date(timestamp);
  return Number.isNaN(date.getTime()) ? '' : date.toISOString();
}

export function mountTaskCompletionSettings(
  host: HTMLElement,
  options: TaskCompletionSettingsOptions,
): () => void {
  let disposed = false;
  let loadSeq = 0;
  let loading = true;
  let destinationsLoading = true;
  let receiptsLoading = true;
  let saving = false;
  let enabled = false;
  let channelId = '';
  let thread = '';
  let mention = '';
  let destinations: SlackDestination[] = [];
  let resolved: ResolvedTaskCompletionSetting | null = null;
  let receipts: TaskCompletionReceipt[] = [];
  let loadError = '';
  let destinationsError = '';
  let receiptsError = '';
  let saveError = '';
  let savedNote = '';
  let savedDestinationUnavailable = false;
  let savedMentionUnavailable = false;
  let unsubscribe: (() => void) | undefined;

  const findDestination = (id: string) => destinations.find(destination => destination.channelId === id);

  /**
   * When a saved settings row loads, keep it only if its destination is still eligible. The
   * unavailable note stays until the user picks a valid destination or saves.
   */
  function adoptRow(row: TaskCompletionSetting | null, destinationList: SlackDestination[]): void {
    if (!row) {
      enabled = false;
      channelId = '';
      thread = '';
      mention = '';
      savedDestinationUnavailable = false;
      savedMentionUnavailable = false;
      return;
    }
    enabled = row.enabled;
    const destination = destinationList.find(item => item.channelId === row.channelId);
    if (!destination) {
      channelId = '';
      thread = '';
      mention = '';
      savedDestinationUnavailable = Boolean(row.channelId || row.thread);
      savedMentionUnavailable = Boolean(row.mention);
      return;
    }
    channelId = destination.channelId;
    const threadExists = destination.threads.some(item => item.externalId === row.thread);
    thread = threadExists ? row.thread : destination.threads[0]?.externalId ?? '';
    savedDestinationUnavailable = Boolean(row.thread && !threadExists);
    const mentionApproved = !row.mention || destination.approvedSenders.some(item => item.senderId === row.mention);
    mention = mentionApproved ? row.mention : '';
    savedMentionUnavailable = Boolean(row.mention && !mentionApproved);
  }

  async function fetchResolved(row: TaskCompletionSetting | null): Promise<ResolvedTaskCompletionSetting | null> {
    if (options.scope === 'task' && options.sessionId) {
      return call<ResolvedTaskCompletionSetting | null>('task_completion_resolved', { sessionId: options.sessionId });
    }
    if (options.scope === 'project') {
      const globalRow = await call<TaskCompletionSetting | null>('task_completion_setting_get', { scope: 'global' });
      return resolveSettingRows(null, row, globalRow);
    }
    return row
      ? {
          enabled: row.enabled,
          scope: row.scope,
          scopeId: row.scopeId,
          channelId: row.channelId,
          thread: row.thread,
          mention: row.mention,
        }
      : null;
  }

  function focusKey(): string | undefined {
    const active = document.activeElement;
    if (!(active instanceof HTMLElement) || !host.contains(active)) return undefined;
    return active.dataset.tcFocus;
  }

  function draw(preferredFocus?: string): void {
    if (disposed) return;
    const activeKey = focusKey() ?? preferredFocus;
    const destination = findDestination(channelId);
    const effective = describeEffective(resolved, options.scope);
    const context =
      options.scope === 'global'
        ? 'Global default — used by tasks without a project or task override.'
        : options.scope === 'project'
          ? `Project override for ${escape(options.projectName || 'this project')} — tasks inherit it unless they have their own setting.`
          : `Task override for ${escape(options.taskTitle || 'this task')} — it overrides the project and global settings.`;
    const configDisabled = loading || saving;
    const saveDisabled = taskCompletionSaveDisabled({ loading, saving, enabled, destinationsLoading, destinationsError });
    const channelOptions = [
      '<option value="">Choose a paired Slack channel…</option>',
      ...destinations.map(
        item =>
          `<option value="${escape(item.channelId)}"${item.channelId === channelId ? ' selected' : ''}>${escape(item.botName)} · ${escape(item.channelLabel)}</option>`,
      ),
    ].join('');
    const threadOptions = destination
      ? destination.threads
          .map(
            item =>
              `<option value="${escape(item.externalId)}"${item.externalId === thread ? ' selected' : ''}>${escape(formatSlackThread(item.externalId))}</option>`,
          )
          .join('')
      : '<option value="">Choose a channel first</option>';
    const mentionOptions = [
      '<option value="">No mention</option>',
      ...(destination?.approvedSenders ?? []).map(
        sender =>
          `<option value="${escape(sender.senderId)}"${sender.senderId === mention ? ' selected' : ''}>${escape(sender.senderName)} (${escape(sender.senderId)})</option>`,
      ),
    ].join('');
    const preview = previewTaskCompletionMessage({
      scope: resolved?.scope ?? options.scope,
      outcome: 'success',
      mention: mention || undefined,
    });
    const destinationLabel = (receipt: TaskCompletionReceipt): string => {
      const match = findDestination(receipt.channelId);
      const channel = match ? `${match.botName} · ${match.channelLabel}` : 'Saved Slack destination';
      return `${channel} · ${formatSlackThread(receipt.thread)}`;
    };
    const receiptsMarkup = receipts.length
      ? receipts
          .map(
            receipt => `<li class="tc-receipt" data-state="${escape(receipt.state)}" data-outcome="${escape(receipt.outcome)}">
              <div class="tc-receipt-head">
                <strong class="tc-receipt-outcome">${escape(outcomeLabel(receipt.outcome))}</strong>
                <span class="tc-chip" data-state="${escape(receipt.state)}">${escape(receiptStateLabel(receipt.state))}</span>
                <time class="tc-receipt-time" datetime="${escape(safeDateTime(receipt.updatedAt))}">${escape(formatTime(receipt.updatedAt))}</time>
              </div>
              <p class="tc-receipt-meta">${escape(scopeLabel(receipt.scope))} scope · ${escape(destinationLabel(receipt))} · ${escape(String(receipt.attempts))} ${receipt.attempts === 1 ? 'attempt' : 'attempts'}</p>
              ${receipt.lastError ? `<p class="tc-receipt-error" role="alert">${escape(receipt.lastError)}</p>` : ''}
            </li>`,
          )
          .join('')
      : '<li class="tc-panel"><p class="tc-note">No delivery receipts yet. Receipts appear here after a task settles and PandaCode tries to send its notice.</p></li>';

    const configMarkup = loadError
      ? `<div class="tc-card"><p class="tc-error" role="alert">${escape(loadError)}</p><div class="tc-actions"><button type="button" class="secondary-button" data-tc-retry data-tc-focus="retry">${icon('refresh')}Retry</button></div></div>`
      : `<div class="tc-card">
          <div class="tc-row">
            <div><strong class="tc-row-label">Enable completion notices</strong><small>Off by default. When on, PandaCode sends one summary message to the paired Slack thread after a task or team settles. Maintenance, command and goal-control runs never send notices.</small></div>
            <input type="checkbox" role="switch" class="ds-toggle" data-tc-toggle data-tc-focus="enable" aria-label="Enable task completion notices" ${enabled ? 'checked' : ''} ${configDisabled ? 'disabled' : ''}>
          </div>
          <div class="tc-row">
            <div><strong class="tc-row-label">Slack channel</strong><small>Only enabled Slack channels with a saved bot token, an approved pairing and a saved thread are listed.</small></div>
            <select class="tc-select" data-tc-channel data-tc-focus="channel" aria-label="Slack channel" ${configDisabled || destinationsLoading || Boolean(destinationsError) || !destinations.length ? 'disabled' : ''}>${channelOptions}</select>
          </div>
          <div class="tc-row">
            <div><strong class="tc-row-label">Saved Slack thread</strong><small>Choose one of this channel's existing conversations.</small></div>
            <select class="tc-select" data-tc-thread data-tc-focus="thread" aria-label="Slack thread" ${configDisabled || destinationsLoading || Boolean(destinationsError) || !destination ? 'disabled' : ''}>${threadOptions}</select>
          </div>
          <div class="tc-row">
            <div><strong class="tc-row-label">Mention (optional)</strong><small>Only senders already approved for this Slack channel can be mentioned.</small></div>
            <select class="tc-select" data-tc-mention data-tc-focus="mention" aria-label="Slack mention" ${configDisabled || destinationsLoading || Boolean(destinationsError) || !destination ? 'disabled' : ''}>${mentionOptions}</select>
          </div>
          ${destinationsLoading ? '<p class="tc-note tc-warning" role="status">Loading paired Slack destinations…</p>' : ''}
          ${destinationsError ? `<p class="tc-error" role="alert">${escape(destinationsError)}</p><div class="tc-actions"><button type="button" class="secondary-button" data-tc-retry data-tc-focus="retry">${icon('refresh')}Retry</button></div>` : ''}
          ${!destinationsLoading && !destinationsError && !destinations.length ? '<p class="tc-note tc-warning">Add a Slack channel in Bots, approve a pairing and save a thread before enabling notices.</p>' : ''}
          ${savedDestinationUnavailable ? '<p class="tc-note tc-warning">The saved Slack destination is no longer available. Choose an enabled paired channel and saved thread before enabling notices.</p>' : ''}
          ${savedMentionUnavailable ? '<p class="tc-note tc-warning">The saved mention is no longer an approved sender for this channel.</p>' : ''}
          <div class="tc-actions">
            <button type="button" class="primary-button" data-tc-save data-tc-focus="save" ${saveDisabled ? 'disabled' : ''}>${saving ? 'Saving…' : 'Save'}</button>
            ${savedNote ? `<p class="tc-status" role="status" aria-live="polite">${escape(savedNote)}</p>` : ''}
          </div>
          ${saveError ? `<p class="tc-error" role="alert">${escape(saveError)}</p>` : ''}
        </div>`;

    host.innerHTML = `<div class="tc-scope" data-scope="${escape(options.scope)}">
      <p class="tc-scope-note">${context}</p>
      ${configMarkup}
      <section class="tc-panel tc-effective" aria-label="Effective setting">
        <h3 class="tc-title">Effective ${options.scope === 'global' ? 'default' : options.scope === 'project' ? 'for this project' : 'for this task'}</h3>
        ${loading ? '<p class="tc-note" role="status">Checking the effective setting…</p>' : `<p class="tc-effective-line" data-effective-state="${effective.state}"><strong class="tc-effective-label">${effective.label}</strong><span>${escape(effective.detail)}</span></p>`}
      </section>
      <section class="tc-panel tc-preview" aria-label="Message preview">
        <h3 class="tc-title">Message preview (summary only)</h3>
        <p class="tc-preview-text">${escape(preview)}</p>
        <p class="tc-note">Summary only: no task titles, project names, prompts, conversation messages, file paths or credentials are included. Opaque 12-hex refs identify the task, run and project, and the fixed notice is included in every message.</p>
      </section>
      <section class="tc-panel tc-receipts" aria-label="Delivery receipts">
        <div class="tc-section-head">
          <h3 class="tc-title">Delivery receipts</h3>
          <button type="button" class="secondary-button" data-tc-refresh data-tc-focus="refresh" ${receiptsLoading ? 'disabled' : ''}>${icon('refresh')}Refresh</button>
        </div>
        ${receiptsError ? `<p class="tc-error" role="alert">${escape(receiptsError)}</p>` : ''}
        ${receiptsLoading ? '<p class="tc-note" role="status">Loading delivery receipts…</p>' : ''}
        ${!receiptsLoading ? `<ul class="tc-receipts-list">${receiptsMarkup}</ul>` : ''}
      </section>
    </div>`;

    if (activeKey) {
      host.querySelector<HTMLElement>(`[data-tc-focus="${activeKey}"]`)?.focus({ preventScroll: true });
    }
  }

  async function refreshReceipts(): Promise<void> {
    const restoreFocus = focusKey();
    try {
      const next = await fetchReceipts(options);
      if (disposed) return;
      receipts = next;
      receiptsError = '';
    } catch (failure) {
      if (disposed) return;
      receiptsError = errorText(failure, 'Could not load delivery receipts.');
    } finally {
      if (!disposed) {
        receiptsLoading = false;
        draw(restoreFocus);
      }
    }
  }

  async function loadAll(): Promise<void> {
    const seq = ++loadSeq;
    loading = true;
    destinationsLoading = true;
    receiptsLoading = true;
    loadError = '';
    destinationsError = '';
    receiptsError = '';
    saveError = '';
    savedNote = '';
    draw();
    const [rowResult, destinationsResult] = await Promise.allSettled([
      call<TaskCompletionSetting | null>('task_completion_setting_get', settingArgs(options)),
      fetchDestinations(),
    ]);
    if (disposed || seq !== loadSeq) return;
    if (destinationsResult.status === 'fulfilled') {
      destinations = destinationsResult.value;
      destinationsError = '';
    } else {
      destinations = [];
      destinationsError = errorText(destinationsResult.reason, 'Could not load paired Slack channels.');
    }
    destinationsLoading = false;
    if (rowResult.status === 'fulfilled') {
      loadError = '';
      adoptRow(rowResult.value, destinations);
    } else {
      loadError = errorText(rowResult.reason, 'Could not load the task completion setting.');
      adoptRow(null, destinations);
    }
    if (!loadError) {
      try {
        const next = await fetchResolved(rowResult.status === 'fulfilled' ? rowResult.value : null);
        if (disposed || seq !== loadSeq) return;
        resolved = next;
      } catch (failure) {
        if (disposed || seq !== loadSeq) return;
        loadError = errorText(failure, 'Could not resolve the effective setting.');
      }
    }
    try {
      const nextReceipts = await fetchReceipts(options);
      if (disposed || seq !== loadSeq) return;
      receipts = nextReceipts;
      receiptsError = '';
    } catch (failure) {
      if (disposed || seq !== loadSeq) return;
      receiptsError = errorText(failure, 'Could not load delivery receipts.');
    }
    if (disposed || seq !== loadSeq) return;
    loading = false;
    receiptsLoading = false;
    draw();
  }

  async function save(): Promise<void> {
    if (saving || loading) return;
    const restoreFocus = focusKey() ?? 'save';
    saving = true;
    saveError = '';
    savedNote = '';
    draw(restoreFocus);
    const payload = taskCompletionSavePayload({
      scope: options.scope,
      scopeId: options.scopeId,
      enabled,
      channelId,
      thread,
      mention,
    });
    try {
      const saved = await call<TaskCompletionSetting>('task_completion_setting_set', { ...payload });
      if (disposed) return;
      enabled = saved.enabled;
      channelId = saved.channelId;
      thread = saved.thread;
      mention = saved.mention;
      savedDestinationUnavailable = false;
      savedMentionUnavailable = false;
      savedNote = `Saved · ${saved.enabled ? 'On' : 'Off'} at ${scopeLabel(saved.scope)} scope${saved.enabled ? '' : ' (explicit)'}.`;
      try {
        resolved = await fetchResolved(saved);
      } catch {
        /* Keep the saved confirmation; the next load retries resolution. */
      }
      try {
        receipts = await fetchReceipts(options);
        receiptsError = '';
      } catch {
        /* Receipts can be refreshed separately. */
      }
    } catch (failure) {
      if (!disposed) saveError = errorText(failure, 'Could not save the task completion setting.');
    } finally {
      saving = false;
      if (!disposed) draw(restoreFocus);
    }
  }

  const onClick = (event: MouseEvent) => {
    const target = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-tc-save],[data-tc-retry],[data-tc-refresh]') : null;
    if (!target || !host.contains(target)) return;
    if (target.hasAttribute('data-tc-save')) void save();
    else if (target.hasAttribute('data-tc-retry')) void loadAll();
    else if (target.hasAttribute('data-tc-refresh')) {
      receiptsLoading = true;
      draw();
      void refreshReceipts();
    }
  };

  const onChange = (event: Event) => {
    const target = event.target;
    if (!(target instanceof HTMLInputElement) && !(target instanceof HTMLSelectElement)) return;
    if (!host.contains(target)) return;
    saveError = '';
    savedNote = '';
    if (target instanceof HTMLInputElement && target.matches('[data-tc-toggle]')) {
      enabled = target.checked;
      draw();
    } else if (target instanceof HTMLSelectElement && target.matches('[data-tc-channel]')) {
      channelId = target.value;
      const destination = findDestination(channelId);
      thread = destination?.threads[0]?.externalId ?? '';
      if (!destination?.approvedSenders.some(sender => sender.senderId === mention)) mention = '';
      savedDestinationUnavailable = false;
      savedMentionUnavailable = false;
      draw();
    } else if (target instanceof HTMLSelectElement && target.matches('[data-tc-thread]')) {
      thread = target.value;
    } else if (target instanceof HTMLSelectElement && target.matches('[data-tc-mention]')) {
      mention = target.value;
    }
  };

  host.addEventListener('click', onClick);
  host.addEventListener('change', onChange);
  void loadAll();
  const subscribeEvent = subscribe as unknown as (name: string, callback: (event: unknown) => void) => Promise<() => void>;
  void subscribeEvent('task-completion-delivery', () => {
    if (!disposed) void refreshReceipts();
  })
    .then(stop => {
      if (disposed) stop();
      else unsubscribe = stop;
    })
    .catch(() => undefined);

  return () => {
    disposed = true;
    loadSeq += 1;
    unsubscribe?.();
    host.removeEventListener('click', onClick);
    host.removeEventListener('change', onChange);
  };
}
