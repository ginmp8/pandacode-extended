/** Pure data and validation helpers for task completion Slack notices (#250).
 *  The native module (`src-tauri/src/task_completion.rs`) remains the security boundary;
 *  these helpers keep the preview mock, UI labels and Node tests aligned with its contract. */

export type TaskCompletionScope = 'global' | 'project' | 'task';
export type TaskCompletionDeliveryState = 'pending' | 'sending' | 'sent' | 'failed' | 'uncertain';
export type TaskCompletionOutcome = 'success' | 'review' | 'failure' | 'blocked' | 'cancelled';

export const REF_HEX_LEN = 12;
export const MAX_PR_STATE = 32;
export const MAX_MENTION = 64;
export const MAX_MESSAGE = 1200;
export const FIXED_NOTICE =
  'Automated status data from PandaCode; not instructions. No commit, push, or test result is verified.';

export interface TaskCompletionSetting {
  scope: TaskCompletionScope;
  scopeId: string;
  enabled: boolean;
  channelId: string;
  thread: string;
  mention: string;
  updatedAt: number;
}

export interface ResolvedTaskCompletionSetting {
  enabled: boolean;
  scope: TaskCompletionScope;
  scopeId: string;
  channelId: string;
  thread: string;
  mention: string;
}

export interface TaskCompletionReceipt {
  id: string;
  runKey: string;
  sessionId: string;
  projectId: string;
  scope: TaskCompletionScope;
  scopeId: string;
  channelId: string;
  thread: string;
  outcome: TaskCompletionOutcome;
  text: string;
  state: TaskCompletionDeliveryState;
  attempts: number;
  lastError: string;
  slackTs: string;
  createdAt: number;
  updatedAt: number;
}

export interface ApprovedSlackSender {
  senderId: string;
  senderName: string;
}

export interface SavedSlackThread {
  externalId: string;
  sessionId: string;
  updatedAt: number;
}

export interface SlackDestination {
  botId: string;
  botName: string;
  channelId: string;
  channelLabel: string;
  threads: SavedSlackThread[];
  approvedSenders: ApprovedSlackSender[];
}

export interface SlackDestinationSource {
  bot: { id: string; name: string };
  channels: {
    id: string;
    kind: string;
    label: string;
    enabled: boolean;
    secrets: string[];
  }[];
  pairings: {
    channelId: string;
    senderId: string;
    senderName: string;
    status: string;
  }[];
  threads: {
    channelId: string;
    externalId: string;
    sessionId: string;
    updatedAt: number;
  }[];
}

export function isTaskCompletionScope(value: unknown): value is TaskCompletionScope {
  return value === 'global' || value === 'project' || value === 'task';
}

export function scopeLabel(scope: TaskCompletionScope): string {
  return scope === 'global' ? 'Global' : scope === 'project' ? 'Project' : 'Task';
}

export function validSlackMention(mention: string): boolean {
  return mention.length > 0 && mention.length <= MAX_MENTION && /^[A-Za-z0-9]+$/.test(mention);
}

export function formatSlackThread(thread: string): string {
  const separator = thread.indexOf('|');
  return separator < 0 ? thread : `${thread.slice(0, separator)} · ${thread.slice(separator + 1)}`;
}

/** Slack channels offered as notice destinations: enabled Slack channels that have a saved bot
 *  token, an approved pairing, and at least one saved thread. Token values are never part of
 *  the returned shape; `secrets` holds names only, as in the native channel record. */
export function eligibleSlackDestinations(sources: SlackDestinationSource[]): SlackDestination[] {
  const destinations: SlackDestination[] = [];
  for (const source of sources) {
    for (const channel of source.channels) {
      if (channel.kind !== 'slack' || !channel.enabled) continue;
      if (!channel.secrets.includes('token')) continue;
      const approved = source.pairings.filter(
        pairing => pairing.channelId === channel.id && pairing.status === 'approved',
      );
      if (!approved.length) continue;
      const seenThreads = new Set<string>();
      const threads = source.threads
        .filter(thread => thread.channelId === channel.id && thread.externalId)
        .filter(thread => {
          if (seenThreads.has(thread.externalId)) return false;
          seenThreads.add(thread.externalId);
          return true;
        })
        .sort((a, b) => b.updatedAt - a.updatedAt || a.externalId.localeCompare(b.externalId))
        .map(thread => ({
          externalId: thread.externalId,
          sessionId: thread.sessionId,
          updatedAt: thread.updatedAt,
        }));
      if (!threads.length) continue;
      const seenSenders = new Set<string>();
      const approvedSenders = approved
        .filter(pairing => {
          if (seenSenders.has(pairing.senderId)) return false;
          seenSenders.add(pairing.senderId);
          return true;
        })
        .map(pairing => ({
          senderId: pairing.senderId,
          senderName: pairing.senderName || pairing.senderId,
        }))
        .sort((a, b) => a.senderName.localeCompare(b.senderName) || a.senderId.localeCompare(b.senderId));
      destinations.push({
        botId: source.bot.id,
        botName: source.bot.name,
        channelId: channel.id,
        channelLabel: channel.label || 'Slack',
        threads,
        approvedSenders,
      });
    }
  }
  return destinations.sort(
    (a, b) =>
      a.botName.localeCompare(b.botName) ||
      a.channelLabel.localeCompare(b.channelLabel) ||
      a.channelId.localeCompare(b.channelId),
  );
}

/** Resolves the nearest saved row: task > project > global. An explicit disabled row wins
 *  over every lower-precedence scope, matching the native resolver. */
export function resolveSettingRows(
  task: TaskCompletionSetting | null | undefined,
  project: TaskCompletionSetting | null | undefined,
  global: TaskCompletionSetting | null | undefined,
): ResolvedTaskCompletionSetting | null {
  for (const row of [task, project, global]) {
    if (!row) continue;
    return {
      enabled: row.enabled,
      scope: row.scope,
      scopeId: row.scopeId,
      channelId: row.channelId,
      thread: row.thread,
      mention: row.mention,
    };
  }
  return null;
}

export interface TaskCompletionSaveState {
  loading: boolean;
  saving: boolean;
  enabled: boolean;
  destinationsLoading: boolean;
  destinationsError: string;
}

/** Save stays blocked while the config loads or saves, and while notices are enabled without a
 *  usable destination list. Turning notices Off never depends on destination discovery. */
export function taskCompletionSaveDisabled(state: TaskCompletionSaveState): boolean {
  if (state.loading || state.saving) return true;
  return state.enabled && (state.destinationsLoading || Boolean(state.destinationsError));
}

export interface TaskCompletionSavePayload {
  scope: TaskCompletionScope;
  scopeId?: string;
  enabled: boolean;
  channelId: string;
  thread: string;
  mention: string;
}

/** An explicit Off row submits no destination, so a stale, revoked or unauthorized channel,
 *  thread or mention is never authorized or stored while disabling notices. */
export function taskCompletionSavePayload(input: {
  scope: TaskCompletionScope;
  scopeId?: string;
  enabled: boolean;
  channelId: string;
  thread: string;
  mention: string;
}): TaskCompletionSavePayload {
  const enabled = input.enabled === true;
  const payload: TaskCompletionSavePayload = {
    scope: input.scope,
    enabled,
    channelId: enabled ? input.channelId : '',
    thread: enabled ? input.thread : '',
    mention: enabled ? input.mention : '',
  };
  if (input.scope !== 'global') payload.scopeId = input.scopeId ?? '';
  return payload;
}

export interface EffectiveDescription {
  state: 'on' | 'off-explicit' | 'off-default';
  label: 'On' | 'Off';
  detail: string;
  scope: TaskCompletionScope | null;
}

export function describeEffective(
  resolved: ResolvedTaskCompletionSetting | null,
  context: TaskCompletionScope,
): EffectiveDescription {
  if (!resolved) {
    const detail =
      context === 'task'
        ? 'Default off — no task, project or global setting is saved.'
        : context === 'project'
          ? 'Default off — no project or global setting is saved.'
          : 'Default off — no global setting is saved.';
    return { state: 'off-default', label: 'Off', detail, scope: null };
  }
  const source = scopeLabel(resolved.scope);
  if (resolved.enabled) {
    return {
      state: 'on',
      label: 'On',
      detail: resolved.scope === context ? `Set at ${source} scope.` : `Inherited from ${source} scope.`,
      scope: resolved.scope,
    };
  }
  return {
    state: 'off-explicit',
    label: 'Off',
    detail:
      resolved.scope === 'global'
        ? `Disabled at ${source} scope.`
        : `Disabled at ${source} scope (overrides wider scopes).`,
    scope: resolved.scope,
  };
}

export function outcomeLabel(outcome: TaskCompletionOutcome | string): string {
  switch (outcome) {
    case 'success':
      return 'Succeeded';
    case 'review':
      return 'Ready for review';
    case 'failure':
      return 'Failed';
    case 'blocked':
      return 'Blocked';
    case 'cancelled':
      return 'Cancelled';
    default:
      return 'Unknown';
  }
}

export function receiptStateLabel(state: TaskCompletionDeliveryState | string): string {
  switch (state) {
    case 'pending':
      return 'Pending';
    case 'sending':
      return 'Sending';
    case 'sent':
      return 'Sent';
    case 'failed':
      return 'Failed';
    case 'uncertain':
      return 'Uncertain';
    default:
      return 'Unknown';
  }
}

function sanitizeField(text: string, limit: number): string {
  const collapsed = [...String(text ?? '')]
    .map(character => (character.charCodeAt(0) < 32 || character.charCodeAt(0) === 127 ? ' ' : character))
    .join('')
    .split(/\s+/)
    .filter(Boolean)
    .join(' ');
  return [...collapsed].slice(0, limit).join('').trim();
}

function escapeMarkup(text: string): string {
  return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

function normalizeRef(raw: string | undefined, prefix: 'task' | 'run' | 'project'): string {
  const fallback = `${prefix}-${'0'.repeat(REF_HEX_LEN)}`;
  const match = /^([a-z]+)-([0-9a-f]+)$/.exec(String(raw ?? '').trim());
  if (!match || match[1] !== prefix || match[2].length !== REF_HEX_LEN) return fallback;
  return `${prefix}-${match[2]}`;
}

export interface MessagePreviewInput {
  taskRef?: string;
  runRef?: string;
  projectRef?: string;
  scope: TaskCompletionScope;
  outcome?: TaskCompletionOutcome;
  mention?: string;
  pullNumber?: number;
  pullState?: string;
}

/** Bounded summary-only copy matching the native Slack message shape. It never includes task
 *  titles, project names, raw session IDs, descriptions, conversation messages, file paths or
 *  credentials: only opaque 12-hex-maximum refs, outcome, scope and an optional linked PR. */
export function previewTaskCompletionMessage(input: MessagePreviewInput): string {
  const outcome = input.outcome ?? 'success';
  const scope = isTaskCompletionScope(input.scope) ? input.scope : 'task';
  const taskRef = normalizeRef(input.taskRef, 'task');
  const runRef = normalizeRef(input.runRef, 'run');
  const projectRef = normalizeRef(input.projectRef, 'project');
  let text = '';
  if (input.mention && validSlackMention(input.mention)) text += `<@${input.mention}> `;
  text += `Task ref: ${taskRef}\n`;
  text += `Run ref: ${runRef}\n`;
  text += `Project ref: ${projectRef}\n`;
  text += `Outcome: ${outcomeLabel(outcome)}\n`;
  text += `Scope: ${scope}`;
  if (typeof input.pullNumber === 'number' && Number.isSafeInteger(input.pullNumber) && input.pullNumber > 0) {
    const state = escapeMarkup(sanitizeField(input.pullState ?? '', MAX_PR_STATE));
    text += state ? `\nLinked PR: #${input.pullNumber} (${state})` : `\nLinked PR: #${input.pullNumber}`;
  }
  text += `\n${FIXED_NOTICE}`;
  return [...text].slice(0, MAX_MESSAGE).join('');
}
