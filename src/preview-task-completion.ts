/** Browser preview for #250 task completion Slack notices. Native-shaped validation and in-memory
 *  state: no network, no Slack calls and no real credentials. Settings persist in localStorage so
 *  the preview can verify reload persistence with stable sample IDs. */
import type { Project, Session } from './types';
import { previewSlackSources } from './preview-bots';
import {
  isTaskCompletionScope,
  previewTaskCompletionMessage,
  validSlackMention,
  type ResolvedTaskCompletionSetting,
  type TaskCompletionOutcome,
  type TaskCompletionReceipt,
  type TaskCompletionScope,
  type TaskCompletionSetting,
} from './task-completion-model';

export interface PreviewTaskCompletionHost {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  sessions(): Session[];
  projects(): Project[];
  emit(name: string, payload: unknown): void;
}

const STORAGE_KEY = 'pandacode.preview.taskCompletion.settings.v1';
const GLOBAL_SCOPE_ID = 'global';
const MAX_ATTEMPTS = 3;
const SEED_AT = Date.UTC(2026, 11, 28, 15, 30, 0);
const settings = new Map<string, TaskCompletionSetting>();
let loaded = false;

function scopeKey(scope: TaskCompletionScope, scopeId: string): string {
  return `${scope}:${scopeId}`;
}

function loadSettings(): void {
  if (loaded) return;
  loaded = true;
  try {
    const raw = typeof localStorage === 'undefined' ? null : localStorage.getItem(STORAGE_KEY);
    if (!raw) return;
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return;
    for (const value of parsed) {
      if (!value || typeof value !== 'object') continue;
      const row = value as Partial<TaskCompletionSetting>;
      if (!isTaskCompletionScope(row.scope) || typeof row.scopeId !== 'string' || !row.scopeId) continue;
      if (variantScopeId(row.scope, row.scopeId) !== row.scopeId) continue;
      settings.set(scopeKey(row.scope, row.scopeId), {
        scope: row.scope,
        scopeId: row.scopeId,
        enabled: row.enabled === true,
        channelId: typeof row.channelId === 'string' ? row.channelId : '',
        thread: typeof row.thread === 'string' ? row.thread : '',
        mention: typeof row.mention === 'string' ? row.mention : '',
        updatedAt: typeof row.updatedAt === 'number' ? row.updatedAt : Date.now(),
      });
    }
  } catch {
    /* Malformed preview storage behaves like an empty store. */
  }
}

function variantScopeId(scope: TaskCompletionScope, scopeId: string): string {
  return scope === 'global' ? GLOBAL_SCOPE_ID : scopeId;
}

function persistSettings(): void {
  try {
    if (typeof localStorage === 'undefined') return;
    localStorage.setItem(STORAGE_KEY, JSON.stringify([...settings.values()]));
  } catch {
    /* Preview stays in memory if storage is unavailable. */
  }
}

function sanitizeError(raw: string): string {
  let redactNext = false;
  const cleaned = String(raw ?? '').split(/\s+/).filter(Boolean).map(word => {
    const lower = word.toLowerCase();
    if (redactNext) {
      redactNext = false;
      return '[redacted]';
    }
    if (lower.startsWith('bearer:')) {
      if (!/[a-z0-9]/i.test(lower.slice('bearer:'.length))) redactNext = true;
      return '[redacted]';
    }
    if (lower.startsWith('bearer')) {
      redactNext = true;
      return '[redacted]';
    }
    if (lower.includes('xoxb-') || lower.includes('xoxp-') || lower.includes('xapp-') || lower.startsWith('xox')) return '[redacted]';
    return word.replace(/[\u0000-\u001f\u007f]/g, '');
  });
  return cleaned.join(' ').slice(0, 200) || 'Delivery failed.';
}

function scopeIdFor(host: PreviewTaskCompletionHost, scope: TaskCompletionScope, raw: unknown): string {
  if (!isTaskCompletionScope(scope)) throw new Error('Scope must be global, project or task.');
  if (scope === 'global') return GLOBAL_SCOPE_ID;
  const id = String(raw ?? '').trim();
  if (scope === 'project') {
    if (!id || [...id].length > 200) throw new Error('A project scope needs a project ID.');
    if (!host.projects().some(project => project.id === id)) throw new Error('Project not found.');
    return id;
  }
  if (!id || [...id].length > 200) throw new Error('A task scope needs a task ID.');
  if (!host.sessions().some(session => session.id === id)) throw new Error('Task not found.');
  return id;
}

function validateDestination(host: PreviewTaskCompletionHost, channelId: string, thread: string, mention: string): void {
  const sources = previewSlackSources();
  const source = sources.find(item => item.channels.some(channel => channel.id === channelId));
  const channel = source?.channels.find(item => item.id === channelId);
  const approved = source?.pairings.filter(pairing => pairing.channelId === channelId && pairing.status === 'approved') ?? [];
  if (!channelId) throw new Error('Choose a Slack channel.');
  if (!source || !channel || channel.kind !== 'slack' || !channel.enabled) {
    throw new Error('The Slack channel is unavailable or disabled.');
  }
  if (!channel.secrets.includes('token')) throw new Error('The Slack channel has no saved bot token.');
  if (!thread) throw new Error('Choose an existing Slack thread for this channel.');
  if (!source.threads.some(item => item.channelId === channelId && item.externalId === thread)) {
    throw new Error('The Slack thread is not a saved conversation for this channel.');
  }
  if (!approved.length) throw new Error('The Slack channel has no approved pairing.');
  if (mention) {
    if (!validSlackMention(mention)) throw new Error('The Slack mention must be a short alphanumeric sender ID.');
    if (!approved.some(pairing => pairing.senderId === mention)) {
      throw new Error('The Slack mention is not an approved sender for this channel.');
    }
  }
}

function seededReceipts(): TaskCompletionReceipt[] {
  const base = {
    projectId: 'project-1',
    scope: 'global' as const,
    scopeId: 'global',
    channelId: 'preview-slack-ops',
    thread: 'C123|1700.1',
  };
  const text = (
    taskRef: string,
    runRef: string,
    projectRef: string,
    outcome: TaskCompletionOutcome,
    scope: TaskCompletionScope,
  ) => previewTaskCompletionMessage({ taskRef, runRef, projectRef, outcome, scope });
  return [
    {
      ...base,
      id: 'preview-receipt-sent',
      runKey: 'session-1:preview-run-sent',
      sessionId: 'session-1',
      outcome: 'success',
      text: text('task-000000000001', 'run-000000000001', 'project-000000000001', 'success', 'global'),
      state: 'sent',
      attempts: 1,
      lastError: '',
      slackTs: '1700.200',
      createdAt: SEED_AT - 180_000,
      updatedAt: SEED_AT - 150_000,
    },
    {
      ...base,
      id: 'preview-receipt-failed',
      runKey: 'session-1:preview-run-failed',
      sessionId: 'session-1',
      outcome: 'failure',
      text: text('task-000000000001', 'run-000000000002', 'project-000000000001', 'failure', 'global'),
      state: 'failed',
      attempts: MAX_ATTEMPTS,
      lastError: 'Slack: channel_not_found',
      slackTs: '',
      createdAt: SEED_AT - 3_600_000,
      updatedAt: SEED_AT - 3_540_000,
    },
    {
      ...base,
      id: 'preview-receipt-pending',
      runKey: 'session-2:preview-run-pending',
      sessionId: 'session-2',
      outcome: 'review',
      text: text('task-000000000002', 'run-000000000003', 'project-000000000001', 'review', 'global'),
      state: 'pending',
      attempts: 0,
      lastError: '',
      slackTs: '',
      createdAt: SEED_AT - 7_200_000,
      updatedAt: SEED_AT - 7_200_000,
    },
    {
      ...base,
      projectId: 'project-2',
      scope: 'project',
      scopeId: 'project-2',
      id: 'preview-receipt-sending',
      runKey: 'session-4:preview-run-sending',
      sessionId: 'session-4',
      outcome: 'cancelled',
      text: text('task-000000000004', 'run-000000000004', 'project-000000000002', 'cancelled', 'project'),
      state: 'sending',
      attempts: 1,
      lastError: '',
      slackTs: '',
      createdAt: SEED_AT - 10_800_000,
      updatedAt: SEED_AT - 10_800_000,
    },
  ];
}

function cleanError(raw: unknown): string {
  const text = String(raw ?? '').trim();
  return text ? sanitizeError(text) : '';
}

function receiptsFor(host: PreviewTaskCompletionHost): TaskCompletionReceipt[] {
  const injected = (globalThis as any).__previewTaskCompletionReceipts;
  if (Array.isArray(injected)) {
    return structuredClone(injected).map(receipt => ({ ...receipt, lastError: cleanError(receipt.lastError) }));
  }
  return seededReceipts().map(receipt => ({ ...receipt, lastError: cleanError(receipt.lastError) }));
}

function resolveFor(host: PreviewTaskCompletionHost, sessionId: string): ResolvedTaskCompletionSetting | null {
  const session = host.sessions().find(item => item.id === sessionId);
  if (!session) throw new Error('Task not found.');
  const candidate = (scope: TaskCompletionScope, scopeId: string) => settings.get(scopeKey(scope, scopeId)) ?? null;
  const task = candidate('task', sessionId);
  const project = session.projectId ? candidate('project', session.projectId) : null;
  const global = candidate('global', GLOBAL_SCOPE_ID);
  const row = task ?? project ?? global;
  if (!row) return null;
  return {
    enabled: row.enabled,
    scope: row.scope,
    scopeId: row.scopeId,
    channelId: row.channelId,
    thread: row.thread,
    mention: row.mention,
  };
}

export async function invokeTaskCompletion<T>(
  command: string,
  args: Record<string, any>,
  host: PreviewTaskCompletionHost,
): Promise<T> {
  // Native setting commands do not depend on bot discovery; preview seeding is best effort.
  await host.invoke('bots_list', {}).catch(() => undefined);
  loadSettings();
  switch (command) {
    case 'task_completion_setting_get': {
      const scope = String(args.scope ?? '');
      if (!isTaskCompletionScope(scope)) throw new Error('Scope must be global, project or task.');
      const scopeId = scopeIdFor(host, scope, args.scopeId);
      return structuredClone(settings.get(scopeKey(scope, scopeId)) ?? null) as T;
    }
    case 'task_completion_setting_set': {
      const fail = (globalThis as any).__taskCompletionSaveError;
      if (fail) throw new Error(String(fail));
      const scope = String(args.scope ?? '');
      if (!isTaskCompletionScope(scope)) throw new Error('Scope must be global, project or task.');
      const scopeId = scopeIdFor(host, scope, args.scopeId);
      const enabled = args.enabled === true;
      const channelId = String(args.channelId ?? '').trim();
      const thread = String(args.thread ?? '').trim();
      const mention = String(args.mention ?? '').trim();
      if (enabled || channelId || thread || mention) validateDestination(host, channelId, thread, mention);
      const saved: TaskCompletionSetting = { scope, scopeId, enabled, channelId, thread, mention, updatedAt: Date.now() };
      settings.set(scopeKey(scope, scopeId), saved);
      persistSettings();
      return structuredClone(saved) as T;
    }
    case 'task_completion_resolved':
      return structuredClone(resolveFor(host, String(args.sessionId ?? ''))) as T;
    case 'task_completion_deliveries': {
      const sessionId = args.sessionId == null ? null : String(args.sessionId);
      const rawLimit = Number(args.limit ?? 100);
      const limit = Number.isFinite(rawLimit) ? Math.min(200, Math.max(1, Math.trunc(rawLimit))) : 100;
      const list = receiptsFor(host)
        .filter(receipt => !sessionId || receipt.sessionId === sessionId)
        .sort((a, b) => b.createdAt - a.createdAt || b.id.localeCompare(a.id))
        .slice(0, limit);
      return structuredClone(list) as T;
    }
    default:
      throw new Error(`Unknown task completion command: ${command}`);
  }
}
