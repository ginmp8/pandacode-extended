import { escape, icon } from './dom';
import type { Session } from './types';

/** A persistent specialist bot offered for work from an ordinary task. Private instructions never arrive here. */
export interface TaskSpecialistSpecialist {
  id: string;
  name: string;
  role: string;
  provider: string;
  model: string;
  mode: string;
  skills: string[];
  available: boolean;
  reason: string | null;
}

export interface TaskSpecialistSource {
  sessionId: string;
  projectId: string;
  worktreePath: string;
  commit: string;
  latestChangeId: string | null;
}

export interface TaskSpecialistInvocation {
  id: string;
  sourceSessionId?: string;
  sourceProjectId?: string;
  sourceWorktreePath?: string;
  sourceCommit?: string | null;
  sourceChangeId?: string | null;
  assignment?: string;
  acceptanceCriteria?: string;
  targetBotId?: string;
  targetSessionId?: string | null;
  idempotencyKey?: string;
  status: string;
  contextJson?: string | null;
  artifactSha256?: string | null;
  botSnapshotJson?: string | null;
  botSnapshot?: unknown;
  specialist?: unknown;
  permissionPolicy?: string | null;
  correlationId?: string | null;
  result?: string | null;
  resultSha256?: string | null;
  resultTruncated?: boolean;
  error?: string | null;
  createdAt?: string | number | null;
  startedAt?: string | number | null;
  finishedAt?: string | number | null;
  updatedAt?: string | number | null;
  replayed?: boolean;
}

export interface TaskSpecialistOptions {
  enabled: boolean;
  available: boolean;
  reason: string | null;
  source: TaskSpecialistSource;
  specialists: TaskSpecialistSpecialist[];
  invocations: TaskSpecialistInvocation[];
}

export interface TaskSpecialistChoiceItem {
  id: string;
  label: string;
  description?: string;
  leading?: string;
  icon?: string;
  disabled?: boolean;
}

export interface TaskSpecialistChoices {
  title: string;
  width?: number;
  items: TaskSpecialistChoiceItem[];
  onSelect: (id: string) => void | Promise<void>;
}

export interface TaskSpecialistsHost {
  call<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  webMode: boolean;
  currentSession(): string;
  task(sessionId: string): Session | undefined;
  eligible(task: Session): boolean;
  choose(anchor: HTMLElement, options: TaskSpecialistChoices): Promise<void>;
  modal(title: string, body: string, cls?: string): HTMLDialogElement;
  closeModal(): void;
  refreshComposer(): void;
  report(error: unknown): void;
}

export interface TaskSpecialistsFeature {
  button(task: Session): string;
  strip(sessionId: string): string;
  sync(sessionId: string): void;
  openMenu(anchor: HTMLElement): Promise<void>;
  cancel(element: HTMLElement): Promise<void>;
  changed(sessionId: string): Promise<void>;
}

const ACTIVE_STATUSES = new Set(['queued', 'dispatching', 'running']);
const OUTPUT_LIMIT = 600;
const DESKTOP_ONLY_TEXT = 'Specialist invocation is only available in the desktop app.';

function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {};
}

function text(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback;
}

function nullableText(value: unknown): string | null {
  return typeof value === 'string' && value ? value : null;
}

function stringList(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [];
}

function normalizeSpecialist(raw: unknown): TaskSpecialistSpecialist | null {
  const record = asRecord(raw);
  const id = text(record.id).trim();
  if (!id) return null;
  return {
    id,
    name: text(record.name, id),
    role: text(record.role),
    provider: text(record.provider),
    model: text(record.model),
    mode: text(record.mode),
    skills: stringList(record.skills),
    available: record.available !== false,
    reason: nullableText(record.reason),
  };
}

function normalizeInvocation(raw: unknown): TaskSpecialistInvocation | null {
  const record = asRecord(raw);
  const id = text(record.id).trim();
  if (!id) return null;
  const result = record.result;
  const error = record.error;
  return {
    ...(record as unknown as TaskSpecialistInvocation),
    id,
    status: text(record.status).trim() || 'queued',
    result: typeof result === 'string' ? result : result == null ? null : String(result),
    error: typeof error === 'string' ? error : error == null ? null : String(error),
  };
}

function normalizeOptions(raw: unknown, sessionId: string): TaskSpecialistOptions {
  const record = asRecord(raw);
  const sourceRecord = asRecord(record.source);
  const specialists = Array.isArray(record.specialists)
    ? record.specialists.map(normalizeSpecialist).filter((item): item is TaskSpecialistSpecialist => Boolean(item))
    : [];
  const invocations = Array.isArray(record.invocations)
    ? record.invocations.map(normalizeInvocation).filter((item): item is TaskSpecialistInvocation => Boolean(item))
    : [];
  return {
    enabled: record.enabled === true,
    available: record.available !== false,
    reason: nullableText(record.reason),
    source: {
      sessionId: text(sourceRecord.sessionId, sessionId),
      projectId: text(sourceRecord.projectId),
      worktreePath: text(sourceRecord.worktreePath),
      commit: text(sourceRecord.commit),
      latestChangeId: nullableText(sourceRecord.latestChangeId),
    },
    specialists,
    invocations,
  };
}

function bounded(value: string, limit = OUTPUT_LIMIT): { text: string; truncated: boolean } {
  const characters = [...value.trim()];
  if (characters.length <= limit) return { text: characters.join(''), truncated: false };
  return { text: characters.slice(0, limit).join('').trimEnd() + '…', truncated: true };
}

function commitLabel(commit: string): string {
  const value = commit.trim();
  if (!value) return 'unknown';
  return value.length > 12 ? value.slice(0, 12) : value;
}

function snapshotFor(invocation: TaskSpecialistInvocation, options: TaskSpecialistOptions | undefined): TaskSpecialistSpecialist | undefined {
  const known = options?.specialists.find(item => item.id === invocation.targetBotId);
  const direct = invocation as unknown as Record<string, unknown>;
  let snapshot: Record<string, unknown> = {};
  const rawSnapshot = invocation.botSnapshot ?? invocation.botSnapshotJson ?? invocation.specialist;
  if (rawSnapshot !== undefined && rawSnapshot !== null) {
    let parsed: unknown = rawSnapshot;
    if (typeof parsed === 'string') {
      try { parsed = JSON.parse(parsed); } catch { parsed = undefined; }
    }
    const record = asRecord(parsed);
    snapshot = asRecord(record.bot ?? record.specialist ?? record);
  }
  const name = text(snapshot.name) || text(direct.botName) || text(direct.specialistName) || known?.name || invocation.targetBotId || 'Specialist';
  const provider = text(snapshot.provider) || text(direct.provider) || known?.provider || '';
  const model = text(snapshot.model) || text(direct.model) || known?.model || '';
  const snapshotSkills = stringList(snapshot.skills);
  const skills = snapshotSkills.length ? snapshotSkills : stringList(direct.skills).length ? stringList(direct.skills) : known?.skills ?? [];
  return {
    id: invocation.targetBotId || known?.id || '',
    name,
    role: text(snapshot.role) || known?.role || '',
    provider,
    model,
    mode: text(snapshot.mode) || known?.mode || '',
    skills,
    available: true,
    reason: null,
  };
}

function statusMark(status: string): string {
  const value = status.toLowerCase();
  if (value === 'completed') return `<span class="task-specialist-mark" data-state-tone="ready" aria-hidden="true">${icon('check')}</span>`;
  if (value === 'failed') return `<span class="task-specialist-mark" data-state-tone="danger" aria-hidden="true">${icon('alert')}</span>`;
  if (value === 'cancelled') return `<span class="task-specialist-mark" aria-hidden="true">${icon('close')}</span>`;
  if (value === 'running') return `<span class="task-specialist-mark" aria-hidden="true">${icon('refresh')}</span>`;
  return `<span class="task-specialist-mark" aria-hidden="true">${icon('clock')}</span>`;
}

export function createTaskSpecialists(host: TaskSpecialistsHost): TaskSpecialistsFeature {
  const cache = new Map<string, TaskSpecialistOptions>();
  const failures = new Map<string, string>();
  const loaded = new Set<string>();
  const loading = new Map<string, Promise<TaskSpecialistOptions | null>>();
  const versions = new Map<string, number>();
  const cancelling = new Set<string>();
  const lastRendered = new Map<string, string>();

  function invocationHtml(sessionId: string, invocation: TaskSpecialistInvocation, options: TaskSpecialistOptions | undefined): string {
    const status = invocation.status || 'queued';
    const normalizedStatus = status.toLowerCase();
    const snapshot = snapshotFor(invocation, options);
    const name = snapshot?.name || invocation.targetBotId || 'Specialist';
    const provider = snapshot?.provider || 'unknown harness';
    const model = snapshot?.model || 'default';
    const skills = snapshot?.skills ?? [];
    const commit = invocation.sourceCommit ?? '';
    const changeId = invocation.sourceChangeId ?? '';
    const result = text(invocation.result);
    const error = text(invocation.error);
    let output = '';
    if (normalizedStatus === 'failed' || normalizedStatus === 'cancelled') {
      if (error) {
        const boundedError = bounded(error);
        output = `<p class="task-specialist-output" data-kind="error">${escape(boundedError.text)}${boundedError.truncated || invocation.resultTruncated ? ' <span class="task-specialist-truncated">(truncated)</span>' : ''}</p>`;
      }
    } else if (result) {
      const boundedResult = bounded(result);
      output = `<p class="task-specialist-output" data-kind="result">${escape(boundedResult.text)}${boundedResult.truncated || invocation.resultTruncated ? ' <span class="task-specialist-truncated">(truncated)</span>' : ''}</p>`;
    } else if (normalizedStatus === 'completed') {
      output = '<p class="task-specialist-output" data-kind="muted">No result was reported.</p>';
    }
    const active = ACTIVE_STATUSES.has(normalizedStatus);
    const key = `${sessionId}:${invocation.id}`;
    const cancel = active
      ? `<div class="task-specialist-actions"><button type="button" class="secondary-button task-specialist-cancel" data-action="task-specialist-cancel" data-session-id="${escape(sessionId)}" data-invocation-id="${escape(invocation.id)}"${cancelling.has(key) ? ' disabled aria-busy="true"' : ''}>Cancel</button></div>`
      : '';
    const skillsText = skills.length ? skills.join(', ') : 'none';
    return `<li class="task-specialist-row" data-task-specialist-row data-invocation-id="${escape(invocation.id)}" data-session-id="${escape(sessionId)}" data-status="${escape(status)}"><div class="task-specialist-main">${statusMark(status)}<span class="task-specialist-status">${escape(status)}</span><strong class="task-specialist-name">${escape(name)}</strong><span class="task-specialist-model">${escape(provider)}/${escape(model)}</span></div><div class="task-specialist-details"><span class="task-specialist-skills">Configured skills (not invoked in this slice): ${escape(skillsText)}</span><span class="task-specialist-commit" title="${escape(commit)}">Commit ${escape(commitLabel(commit))} · Change ${escape(changeId || 'none')}</span></div>${output}${cancel}</li>`;
  }

  function renderSection(sessionId: string): string {
    const task = host.task(sessionId);
    if (!task || !host.eligible(task)) return '';
    if (host.webMode) {
      return `<section class="task-specialists" data-task-specialists data-session-id="${escape(sessionId)}" aria-label="Specialists"><p class="task-specialists-desktop-note" role="note"><span class="task-specialist-mark" aria-hidden="true">${icon('monitor')}</span><span>${escape(DESKTOP_ONLY_TEXT)}</span></p></section>`;
    }
    const options = cache.get(sessionId);
    const failure = failures.get(sessionId);
    if (!options && !failure) return '';
    const invocations = options?.invocations ?? [];
    const rows = invocations.map(invocation => invocationHtml(sessionId, invocation, options)).join('');
    const failureHtml = failure
      ? `<p class="task-specialists-notice" role="alert">Could not load specialist status: ${escape(bounded(failure, 240).text)}</p>`
      : '';
    if (!rows && !failureHtml) return '';
    return `<section class="task-specialists" data-task-specialists data-session-id="${escape(sessionId)}" aria-label="Specialists"><div class="task-specialists-head"><span class="task-specialists-title">${icon('shield')}<span>Specialists</span></span><span class="task-specialists-count">${invocations.length} ${invocations.length === 1 ? 'invocation' : 'invocations'}</span></div>${failureHtml}${rows ? `<ul class="task-specialists-list">${rows}</ul>` : ''}</section>`;
  }

  function slotsFor(sessionId: string): HTMLElement[] {
    return [...document.querySelectorAll<HTMLElement>('.task-specialists-slot[data-session-id]')].filter(slot => slot.dataset.sessionId === sessionId);
  }

  function maybePaint(sessionId: string): void {
    const content = renderSection(sessionId);
    const previous = lastRendered.get(sessionId);
    lastRendered.set(sessionId, content);
    if (previous === content) return;
    for (const slot of slotsFor(sessionId)) slot.innerHTML = content;
    if (host.currentSession() === sessionId) host.refreshComposer();
  }

  function scheduleLoad(sessionId: string): void {
    if (host.webMode || loaded.has(sessionId) || loading.has(sessionId)) return;
    void loadOptions(sessionId).catch(() => undefined);
  }

  async function loadOptions(sessionId: string, force = false): Promise<TaskSpecialistOptions | null> {
    if (host.webMode) return null;
    if (!force && loading.has(sessionId)) return loading.get(sessionId)!;
    const ticket = (versions.get(sessionId) ?? 0) + 1;
    versions.set(sessionId, ticket);
    const request = host.call<TaskSpecialistOptions>('task_specialist_options', { sessionId }).then(raw => {
      if (versions.get(sessionId) !== ticket) return cache.get(sessionId) ?? null;
      const options = normalizeOptions(raw, sessionId);
      cache.set(sessionId, options);
      failures.delete(sessionId);
      loaded.add(sessionId);
      maybePaint(sessionId);
      return options;
    }, error => {
      if (versions.get(sessionId) === ticket) {
        failures.set(sessionId, error instanceof Error ? error.message : String(error));
        maybePaint(sessionId);
      }
      throw error;
    });
    loading.set(sessionId, request);
    try { return await request; }
    finally { if (loading.get(sessionId) === request) loading.delete(sessionId); }
  }

  function mergeInvocation(sessionId: string, invocation: TaskSpecialistInvocation): void {
    const current = cache.get(sessionId);
    if (!current) return;
    const invocations = current.invocations.filter(item => item.id !== invocation.id);
    cache.set(sessionId, { ...current, invocations: [...invocations, invocation] });
  }

  function openForm(sessionId: string, specialist: TaskSpecialistSpecialist, options: TaskSpecialistOptions): void {
    const idempotencyKey = typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
      ? crypto.randomUUID()
      : `${Date.now()}-${Math.random().toString(36).slice(2)}`;
    const latestChangeId = options.source.latestChangeId ?? '';
    const skills = specialist.skills.length ? specialist.skills.join(', ') : 'none';
    const body = `<form id="task-specialist-form" class="task-specialist-form" data-session-id="${escape(sessionId)}" data-bot-id="${escape(specialist.id)}"><p class="dialog-description">Send a bounded, read-only handoff from this task to the selected persistent bot. The recipient uses its own role and instructions; saved memories and this task's transcript are not included. Frozen changed files are screened best-effort for sensitive paths and credential patterns; screening is not a guarantee that no secret remains.</p><div class="task-specialist-target"><strong class="task-specialist-target-name">${escape(specialist.name)}</strong><span class="task-specialist-target-meta">${escape(specialist.role || 'Specialist')} · ${escape(specialist.provider)}/${escape(specialist.model || 'default')} · ${escape(specialist.mode || 'ask')}</span><span class="task-specialist-target-meta">Configured skills (not invoked in this slice): ${escape(skills)}</span></div><label class="field-label" for="task-specialist-assignment">Assignment</label><textarea id="task-specialist-assignment" name="assignment" rows="4" maxlength="8000" required placeholder="What should ${escape(specialist.name)} do?"></textarea><label class="field-label" for="task-specialist-acceptance">Acceptance criteria</label><textarea id="task-specialist-acceptance" name="acceptanceCriteria" rows="3" maxlength="4000" placeholder="Optional: what must be true for this work to be accepted?"></textarea><label class="field-label" for="task-specialist-change-id">Saved change snapshot</label><input id="task-specialist-change-id" name="changeId" value="${escape(latestChangeId)}" maxlength="128" required autocomplete="off" spellcheck="false" placeholder="Saved change ID for this task"><p class="field-help">Commit ${escape(commitLabel(options.source.commit))} · ${escape(options.source.worktreePath || 'Local task')}</p><p class="task-specialist-error field-help" role="alert" hidden></p><div class="dialog-footer"><button type="button" class="secondary-button" data-action="close-dialog">Cancel</button><button type="submit" class="primary-button">Invoke specialist</button></div></form>`;
    const dialog = host.modal(`Invoke ${specialist.name}`, body, 'compact-dialog task-specialist-dialog');
    const form = dialog.querySelector<HTMLFormElement>('#task-specialist-form');
    if (!form) return;
    const error = form.querySelector<HTMLElement>('.task-specialist-error');
    const submit = form.querySelector<HTMLButtonElement>('button[type="submit"]');
    let busy = false;
    const fail = (message: string): void => {
      if (!error || !form.isConnected) return;
      error.textContent = message;
      error.hidden = false;
    };
    form.addEventListener('submit', event => {
      event.preventDefault();
      if (busy) return;
      const assignment = form.querySelector<HTMLTextAreaElement>('#task-specialist-assignment')?.value.trim() ?? '';
      const acceptanceCriteria = form.querySelector<HTMLTextAreaElement>('#task-specialist-acceptance')?.value.trim() ?? '';
      const changeId = form.querySelector<HTMLInputElement>('#task-specialist-change-id')?.value.trim() ?? '';
      if (!assignment) { fail('Enter an assignment for this specialist.'); return; }
      if (assignment.length > 8000) { fail('Assignment is too long (maximum 8000 characters).'); return; }
      if (acceptanceCriteria.length > 4000) { fail('Acceptance criteria are too long (maximum 4000 characters).'); return; }
      if (!changeId) { fail('Choose a saved change snapshot for this task.'); return; }
      busy = true;
      if (error) { error.hidden = true; error.textContent = ''; }
      if (submit) { submit.disabled = true; submit.setAttribute('aria-busy', 'true'); }
      void host.call<TaskSpecialistInvocation>('task_specialist_invoke', {
        sessionId, botId: specialist.id, assignment, changeId, acceptanceCriteria, idempotencyKey,
      }).then(async raw => {
        const invocation = normalizeInvocation(raw);
        if (invocation) mergeInvocation(sessionId, invocation);
        host.closeModal();
        maybePaint(sessionId);
        await loadOptions(sessionId, true).catch(() => undefined);
      }).catch(reason => {
        busy = false;
        if (submit) { submit.disabled = false; submit.removeAttribute('aria-busy'); }
        const message = reason instanceof Error ? reason.message : String(reason);
        fail(bounded(message, 400).text || 'Could not invoke the specialist.');
      });
    });
  }

  async function openMenu(anchor: HTMLElement): Promise<void> {
    if (host.webMode) {
      host.modal('Specialists', `<p class="dialog-description">${escape(DESKTOP_ONLY_TEXT)} Open this task in PandaCode on your computer to invoke a persistent specialist bot.</p><div class="dialog-footer"><button type="button" class="secondary-button" data-action="close-dialog">Close</button></div>`, 'compact-dialog task-specialist-notice-dialog');
      return;
    }
    const sessionId = host.currentSession();
    if (!sessionId) return;
    const task = host.task(sessionId);
    if (!task || !host.eligible(task)) return;
    const options = await loadOptions(sessionId, true).catch(reason => {
      host.report(reason);
      return null;
    });
    if (!options) return;
    if (!options.enabled) {
      host.modal('Specialists', '<p class="dialog-description">Specialist invocation is off. Turn it on in Settings → Feature controls to invoke a persistent bot from an ordinary task.</p><div class="dialog-footer"><button type="button" class="secondary-button" data-action="close-dialog">Close</button><button type="button" class="primary-button" data-action="settings-page" data-id="features">Open Feature controls</button></div>', 'compact-dialog task-specialist-notice-dialog');
      return;
    }
    if (!options.available) {
      host.modal('Specialists', `<p class="dialog-description">${escape(options.reason || 'Specialist invocation is not available for this task.')}</p><div class="dialog-footer"><button type="button" class="secondary-button" data-action="close-dialog">Close</button></div>`, 'compact-dialog task-specialist-notice-dialog');
      return;
    }
    if (!options.specialists.length) {
      host.modal('Specialists', `<p class="dialog-description">${escape(options.reason || 'No eligible specialist bots are available. Create or configure a bot in Bots first.')}</p><div class="dialog-footer"><button type="button" class="secondary-button" data-action="close-dialog">Close</button></div>`, 'compact-dialog task-specialist-notice-dialog');
      return;
    }
    await host.choose(anchor, {
      title: 'Choose a specialist',
      width: 320,
      items: options.specialists.map(specialist => ({
        id: specialist.id,
        label: specialist.name || specialist.id,
        description: [specialist.role, `${specialist.provider}/${specialist.model || 'default'}`, specialist.available ? '' : (specialist.reason || 'Unavailable')].filter(Boolean).join(' · '),
        leading: icon('bot'),
        disabled: specialist.available === false,
      })),
      onSelect: async id => {
        const specialist = options.specialists.find(item => item.id === id);
        if (!specialist || specialist.available === false) return;
        openForm(sessionId, specialist, options);
      },
    });
  }

  async function cancel(element: HTMLElement): Promise<void> {
    if (host.webMode) return;
    const sessionId = element.dataset.sessionId || host.currentSession();
    const invocationId = element.dataset.invocationId;
    if (!sessionId || !invocationId) return;
    const key = `${sessionId}:${invocationId}`;
    if (cancelling.has(key)) return;
    cancelling.add(key);
    if (element instanceof HTMLButtonElement) {
      element.disabled = true;
      element.setAttribute('aria-busy', 'true');
    }
    try {
      const raw = await host.call<TaskSpecialistInvocation>('task_specialist_cancel', { sessionId, invocationId });
      const invocation = normalizeInvocation(raw);
      if (invocation) mergeInvocation(sessionId, invocation);
    } catch (reason) {
      host.report(reason);
    } finally {
      cancelling.delete(key);
      if (host.currentSession() === sessionId) host.refreshComposer();
    }
  }

  function button(task: Session): string {
    if (!host.eligible(task)) return '';
    const description = host.webMode ? 'Specialists: only available in the desktop app' : 'Specialists: invoke a persistent specialist bot on this task';
    return `<button type="button" id="composer-specialist" class="composer-specialist-button" data-action="task-specialist-menu" data-session-id="${escape(task.id)}" aria-label="Specialists" aria-description="${escape(description)}" aria-haspopup="dialog" aria-expanded="false" data-tip="${escape(description)}">${icon('shield')}<span class="sr-only">Specialists</span></button>`;
  }

  function strip(sessionId: string): string {
    const task = host.task(sessionId);
    if (!task || !host.eligible(task)) return '';
    const content = renderSection(sessionId);
    lastRendered.set(sessionId, content);
    scheduleLoad(sessionId);
    return `<div class="task-specialists-slot" data-task-specialists-slot data-session-id="${escape(sessionId)}">${content}</div>`;
  }

  function sync(sessionId: string): void {
    if (!sessionId) return;
    const task = host.task(sessionId);
    if (!task || !host.eligible(task)) return;
    if (host.webMode) {
      const content = renderSection(sessionId);
      lastRendered.set(sessionId, content);
      for (const slot of slotsFor(sessionId)) slot.innerHTML = content;
      return;
    }
    const slot = slotsFor(sessionId)[0];
    lastRendered.set(sessionId, slot ? slot.innerHTML : '');
    if (!loaded.has(sessionId) && !loading.has(sessionId)) void loadOptions(sessionId).catch(() => undefined);
  }

  async function changed(sessionId: string): Promise<void> {
    if (!sessionId || host.webMode) return;
    await loadOptions(sessionId, true).catch(() => undefined);
    if (host.currentSession() === sessionId) host.refreshComposer();
  }

  return { button, strip, sync, openMenu, cancel, changed };
}
