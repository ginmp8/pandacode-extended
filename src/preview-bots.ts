/** Browser preview for bots: in-memory sample data, no network, no channels. Native builds use src-tauri/src/bots. */
import type { Activity, Bot, BotDetail, BotInput, Channel, FailoverAsk, Memory, Pairing, Rule, Schedule, SharedChannelHistoryMode, SharedChannelHistoryPreference, Thread } from './bots';
import type { Project, Session } from './types';
import type { SharedChannelDetail, SharedChannelMessage, SharedChannelSummary } from './bot-shared-channels';
import type { TaskSpecialistInvocation, TaskSpecialistOptions, TaskSpecialistSpecialist, TaskSpecialistSource } from './task-specialists';

export interface PreviewBotsHost {
  invoke<T>(command: string, args: Record<string, any>): Promise<T>;
  emit(name: string, event: unknown): void;
  addProject(name: string): Project;
}
export interface PreviewTaskSpecialistsHost extends PreviewBotsHost {
  featureEnabled(): boolean;
  session(id: string): Session | undefined;
  project(id: string): Project | undefined;
}
interface Store { bot: Bot; memories: Memory[]; schedules: Schedule[]; channels: Channel[]; pairings: Pairing[]; threads: Thread[]; rules: Rule[]; activity: Activity[]; freshContextEachMessage: boolean; includeSharedChannelHistory: boolean }
const bots = new Map<string, Store>();
const failoverAsks = new Map<string, FailoverAsk>();
const sharedChannels = new Map<string, SharedChannelDetail>();
const channelHistoryOverrides = new Map<string, Map<string, 'include' | 'exclude'>>();
const capabilityPreferences = new Map<string, { visibility: string; summary: string }>();
export function previewCapabilityVisibility(id: string): string {
  return capabilityPreferences.get(id)?.visibility ?? 'local_bots';
}
let activityId = 1;
/** Ordinary tasks started with a bot, and those that have had its brief. */
const taskBots = new Map<string, string>(), taskBriefed = new Set<string>();
const MINUTE = 60_000;
const MODES = ['ask', 'auto', 'review', 'plan', 'full'];

function store(id: string): Store { const found = bots.get(id); if (!found) throw new Error('This bot no longer exists.'); return found; }
function log(entry: Store, kind: string, summary: string): void { entry.activity.unshift({ id: activityId++, kind, summary, detail: {}, at: Date.now() }); }
function validate(input: BotInput): BotInput {
  const name = String(input.name ?? '').trim().slice(0, 60);
  if (!name) throw new Error('Give the bot a name.');
  if (!MODES.includes(input.mode)) throw new Error('Choose a permission mode for the bot.');
  if (!input.provider) throw new Error('Choose a harness and model for the bot.');
  return { ...input, name, role: String(input.role ?? '').trim(), soul: String(input.soul ?? '').trim(), avatar: /^(panda:\d|data:image\/)/.test(String(input.avatar ?? '')) ? String(input.avatar) : [...String(input.avatar ?? '')].slice(0, 4).join(''), heartbeatMinutes: Number(input.heartbeatMinutes) || 0 };
}
function nextRun(input: Pick<Schedule, 'kind' | 'intervalMinutes' | 'timeOfDay'>, runAt: number | null): number | null {
  const now = Date.now();
  if (input.kind === 'interval') return input.intervalMinutes && input.intervalMinutes >= 5 && input.intervalMinutes <= 10080 ? now + input.intervalMinutes * MINUTE : null;
  if (input.kind === 'once') return runAt && runAt > now - MINUTE ? runAt : null;
  const match = /^(\d{2}):(\d{2})$/.exec(input.timeOfDay ?? '');
  if (!match || Number(match[1]) > 23 || Number(match[2]) > 59) return null;
  const next = new Date(); next.setHours(Number(match[1]), Number(match[2]), 0, 0);
  while (next.getTime() <= now || input.kind === 'weekdays' && [0, 6].includes(next.getDay())) next.setDate(next.getDate() + 1);
  return next.getTime();
}
function historyPreferences(entry: Store): SharedChannelHistoryPreference[] {
  const overrides = channelHistoryOverrides.get(entry.bot.id);
  return [...sharedChannels.values()]
    .filter(channel => !channel.archived && channel.memberIds.includes(entry.bot.id))
    .sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id))
    .map(channel => {
      const mode: SharedChannelHistoryMode = overrides?.get(channel.id) ?? 'default';
      return { channelId: channel.id, name: channel.name, mode,
        effective: mode === 'include' || (mode === 'default' && entry.includeSharedChannelHistory) };
    });
}
function detail(entry: Store): BotDetail {
  return structuredClone({ bot: entry.bot, memories: entry.memories, schedules: entry.schedules, channels: entry.channels, pairings: entry.pairings, threads: entry.threads, rules: entry.rules, freshContextEachMessage: entry.freshContextEachMessage, includeSharedChannelHistory: entry.includeSharedChannelHistory, sharedChannelHistory: historyPreferences(entry), serverPort: 47321 });
}
function channelOf(id: string): [Store, Channel] {
  for (const entry of bots.values()) { const channel = entry.channels.find(item => item.id === id); if (channel) return [entry, channel]; }
  throw new Error('This channel no longer exists.');
}

/** A sample sender asks to pair shortly after a chat channel is added, so the flow can be tried. */
function simulatePairing(host: PreviewBotsHost, entry: Store, channel: Channel): void {
  if (channel.kind === 'web') return;
  window.setTimeout(() => {
    if (!entry.channels.includes(channel)) return;
    const pairing: Pairing = { channelId: channel.id, senderId: 'preview-sender', senderName: 'Sample sender', status: 'pending', code: '4821', createdAt: Date.now() };
    entry.pairings.unshift(pairing);
    host.emit('bot-pairing', { botId: entry.bot.id, channelId: channel.id, senderName: pairing.senderName, code: pairing.code });
    host.emit('bots-changed', null);
  }, 400);
}

/** Mirrors the native format checks; the preview never contacts a service. */
function previewIdentity(input: any): { name: string; link: string | null; invite: string | null; warnings: string[] } {
  const secret = (name: string) => String(input?.secrets?.[name] ?? '').trim();
  switch (input?.kind) {
    case 'telegram':
      if (!/^\d+:.{30,}$/.test(secret('token'))) throw new Error("That doesn't look like a Telegram bot token. It looks like 123456789:AAE… — copy the whole line BotFather sent.");
      return { name: '@preview_pandacode_bot', link: 'https://t.me/preview_pandacode_bot', invite: null, warnings: [] };
    case 'slack':
      if (secret('token').startsWith('xapp-') && secret('app_token').startsWith('xoxb-')) throw new Error('The two Slack tokens are swapped: the bot token starts with xoxb-, the app-level token with xapp-.');
      if (!secret('token').startsWith('xoxb-')) throw new Error('The bot token starts with xoxb-. Find it under OAuth & Permissions → Bot User OAuth Token (install the app first).');
      if (!secret('app_token').startsWith('xapp-')) throw new Error('The app-level token starts with xapp-. Create it under Basic Information → App-Level Tokens with the connections:write scope.');
      return { name: '@scout in Preview Workspace', link: 'https://preview.slack.com/', invite: null, warnings: [] };
    case 'discord':
      if (secret('token').split('.').length !== 3 || secret('token').length < 50) throw new Error("That doesn't look like a Discord bot token. In the Developer Portal open Bot → Reset Token and copy the whole value. (The Client Secret and Public Key are different values.)");
      return { name: 'Scout', link: null, invite: 'https://discord.com/oauth2/authorize?client_id=1234567890&scope=bot&permissions=274877975552', warnings: ['Message Content intent is off, so the bot cannot read messages. Turn it on at https://discord.com/developers/applications/1234567890/bot under Privileged Gateway Intents.'] };
    case 'whatsapp':
      if (!/^\d+$/.test(String(input?.config?.phoneNumberId ?? ''))) throw new Error('Enter the phone number ID (digits only) from WhatsApp → API Setup. It is not the phone number itself.');
      return { name: 'Preview Business (+1 555 0100)', link: 'https://wa.me/15550100', invite: null, warnings: [] };
    case 'web': return { name: 'Web chat on this computer', link: null, invite: null, warnings: [] };
    default: throw new Error('Choose web, Telegram, Slack, Discord or WhatsApp.');
  }
}

const briefed = new Set<string>();
async function desktopThread(host: PreviewBotsHost, entry: Store): Promise<Thread> {
  let thread = entry.threads.find(item => item.channelId === 'desktop');
  if (!thread) {
    const session = await host.invoke<Session>('create_session', { projectId: entry.bot.projectId, provider: entry.bot.provider, model: entry.bot.model, mode: entry.bot.mode });
    await host.invoke('update_session', { sessionId: session.id, title: `${entry.bot.name} · You` });
    thread = { channelId: 'desktop', externalId: 'desktop', sessionId: session.id, updatedAt: Date.now() };
    entry.threads.push(thread);
  }
  return thread;
}

/** Mirrors the native one-line preview of a bot conversation's latest message. */
async function lastMessage(host: PreviewBotsHost, sessionId: string): Promise<Bot['lastMessage']> {
  const page = await host.invoke<{ messages: { role: string; content: string; createdAt?: number; created_at?: number }[] }>('get_messages', { sessionId }).catch(() => null);
  const latest = [...(page?.messages ?? [])].reverse().find(message => (message.role === 'user' || message.role === 'assistant') && message.content.trim());
  if (!latest) return null;
  const line = latest.content.split(/\n\nBot brief:/)[0].replace(/[*_`#>]/g, '').split(/\s+/).filter(Boolean).join(' ');
  return { role: latest.role as 'user' | 'assistant', text: [...line].length > 160 ? [...line].slice(0, 160).join('') + '…' : line, at: latest.createdAt ?? latest.created_at ?? Date.now() };
}

function createBot(host: PreviewBotsHost, input: BotInput, projectId?: string): Bot {
  const normalized = validate(input);
  const id = crypto.randomUUID(), now = Date.now();
  const bot: Bot = { ...normalized, soul: normalized.soul ?? '', skills: [], mcp: [], id,
    projectId: projectId ?? host.addProject(normalized.name).id, paused: false, memoryVersion: 0,
    notifyChannelId: null, notifyThread: null,
    nextHeartbeatAt: normalized.heartbeatMinutes ? now + normalized.heartbeatMinutes * MINUTE : null,
    createdAt: now, updatedAt: now };
  const entry: Store = { bot, memories: [], schedules: [], channels: [], pairings: [], threads: [], rules: [],
    activity: [], freshContextEachMessage: false, includeSharedChannelHistory: true };
  log(entry, 'created', `Created ${bot.name}`);
  bots.set(id, entry);
  host.emit('bots-changed', null);
  return structuredClone(bot);
}

const params = typeof location === 'undefined' ? new URLSearchParams() : new URLSearchParams(location.search);
let sampleSeed: Promise<void> | undefined;
let sampleChannelSeeded = false;
/** Sample threads that look busy (their work is simulated by events, not a preview run), so a message waits in the queue as it would natively. */
const sampleBusy = new Set<string>();
/** Sample threads that show as working without a preview run behind them. */
export const previewBotBusy = (sessionId: string): boolean => sampleBusy.has(sessionId);
/** `?bots=sample` starts with four bots, one in each sidebar state: waiting for approval, working,
 *  at a usage limit, and paused. `?botsDelay=ms` holds the first list, to show the loading rows. */
function seedSamples(host: PreviewBotsHost): Promise<void> {
  if (params.get('bots') !== 'sample') return Promise.resolve();
  // Boot lists bots and channels concurrently. Every reader must await the same
  // seed, including reloads triggered synchronously by the seed's own events.
  return sampleSeed ??= Promise.resolve().then(() => seedSampleData(host));
}
async function seedSampleData(host: PreviewBotsHost): Promise<void> {
  const base: Pick<BotInput, 'instructions' | 'goals' | 'provider' | 'model' | 'mode' | 'heartbeatMinutes'> = {
    instructions: 'Sample bot.', goals: '', provider: 'claude', model: 'sonnet', mode: 'ask', heartbeatMinutes: 0,
  };
  const sampleProjectId = host.addProject('Sample bots').id;
  const make = (name: string, role: string, avatar: string, profile: Partial<BotInput> = {}) =>
    createBot(host, { ...base, name, role, avatar, ...profile }, sampleProjectId);
  const [waiting, working, limited, paused] = await Promise.all([make('Scout', 'Research', 'panda:5'), make('Writer', 'Drafts posts', 'panda:4'), make('Ledger', 'Finance', 'panda:7', { color: '#14b8a6', reasoningEffort: 'high', backupModels: [{ provider: 'codex', model: 'gpt-5' }], fallbackMode: 'auto', notify: false, whileWorking: 'steer', showPlan: true }), make('Dozy', 'Night shift', 'panda:8')]);
  if (!sampleChannelSeeded) {
    sampleChannelSeeded = true;
    const at = Date.now();
    sharedChannels.set('sample-launch', { id: 'sample-launch', name: 'launch', memberIds: [waiting.id, working.id, limited.id, paused.id], leadBotId: waiting.id, archived: false, updatedAt: at, activeBotIds: [], messages: [] });
  }
  await invokeBots('bot_set_paused', { botId: paused.id, paused: true }, host);
  const [ask, busy, capped] = await Promise.all([waiting, working, limited].map(bot => invokeBots<string>('bot_desktop_thread', { botId: bot.id }, host)));
  sampleBusy.add(ask); sampleBusy.add(busy);
  // Once the window has the new threads, they report live work like real runs do.
  window.setTimeout(() => {
    host.emit('agent-event', { sessionId: ask, kind: 'approval', requestId: 'sample-approval', text: 'Run `curl https://example.com`?' });
    host.emit('agent-event', { sessionId: busy, kind: 'status', text: 'Working…' });
    host.emit('agent-event', { sessionId: capped, kind: 'limited', text: 'Usage limit reached', data: { resetsAt: Date.now() + 3 * 3_600_000 } });
  }, 600);
}

/** Stops a sample channel's work (only `botIds`' assignments, when given), as Stop, archive and member removal do natively. */
function stopChannelWork(channel: SharedChannelDetail, botIds?: string[]): void {
  const mine = (item: SharedChannelDetail['messages'][number]) => !botIds || botIds.includes(item.authorBotId ?? '');
  for (const marker of channel.messages.filter(item => item.kind === 'assigned' && (item.status === 'In progress' || item.status === 'Queued') && mine(item))) marker.status = 'Stopped';
  const latest = [...channel.messages].reverse().find(item => item.kind === 'user' && item.status === 'In progress');
  channel.activeBotIds = channel.activeBotIds.filter(id => botIds && !botIds.includes(id));
  if (latest && !channel.activeBotIds.length) latest.status = 'Stopped';
}

type SharedChannelPreviewOperation = 'detail' | 'post';

// Browser tests can hold a real preview operation without rewriting Vite modules.
function waitForSharedChannelPreviewOperation(operation: SharedChannelPreviewOperation, channelId: string): Promise<void> | undefined {
  const w = window as Window & { __previewSharedChannelGate?: (operation: SharedChannelPreviewOperation, channelId: string) => Promise<void> | undefined };
  return w.__previewSharedChannelGate?.(operation, channelId);
}

/* Task specialists in the preview: deterministic in-memory rows. `?taskSpecialists=sample` adds one virtual
 * specialist and one completed sample invocation; `?bots=sample` exposes the sample bots as specialists. */
const SAMPLE_TASK_SPECIALIST: TaskSpecialistSpecialist = {
  id: 'sample-code-reviewer',
  name: 'Code Reviewer',
  role: 'Reviews changes before they ship',
  provider: 'claude',
  model: 'sonnet',
  mode: 'ask',
  skills: ['code-review'],
  available: true,
  reason: null,
};
const TASK_SPECIALIST_COMMIT = '4f3c2a1b9e8d7c6b5a4938271605f4e3d2c1b0a9';
const TASK_SPECIALIST_CHANGE_ID = '7c1e5a20-3b4d-4f6a-8c9d-0e1f2a3b4c5d';
const TASK_SPECIALIST_SAMPLE_AT = 1_767_225_600_000;
const taskSpecialistInvocations: TaskSpecialistInvocation[] = [];
const seededSampleInvocations = new Set<string>();
const sampleTaskSpecialists = params.get('taskSpecialists') === 'sample';

function taskSpecialistSource(host: PreviewTaskSpecialistsHost, sessionId: string): TaskSpecialistSource {
  const task = host.session(sessionId);
  if (!task) throw new Error('Task not found.');
  const project = host.project(task.projectId);
  return {
    sessionId: task.id,
    projectId: task.projectId,
    worktreePath: task.worktreePath ?? project?.path ?? '',
    commit: TASK_SPECIALIST_COMMIT,
    latestChangeId: TASK_SPECIALIST_CHANGE_ID,
  };
}

function includeSampleSpecialist(host: PreviewTaskSpecialistsHost): boolean {
  return sampleTaskSpecialists || (params.get('bots') === 'sample' && host.featureEnabled());
}

function taskSpecialistList(host: PreviewTaskSpecialistsHost): TaskSpecialistSpecialist[] {
  const specialists = new Map<string, TaskSpecialistSpecialist>();
  for (const entry of bots.values()) {
    const bot = entry.bot;
    specialists.set(bot.id, {
      id: bot.id,
      name: bot.name,
      role: bot.role,
      provider: bot.provider,
      model: bot.model,
      mode: bot.mode,
      skills: [...bot.skills],
      available: !bot.paused,
      reason: bot.paused ? 'This specialist bot is paused.' : null,
    });
  }
  if (includeSampleSpecialist(host) && !specialists.has(SAMPLE_TASK_SPECIALIST.id)) {
    specialists.set(SAMPLE_TASK_SPECIALIST.id, structuredClone(SAMPLE_TASK_SPECIALIST));
  }
  return [...specialists.values()];
}

function seedSampleTaskInvocation(host: PreviewTaskSpecialistsHost, source: TaskSpecialistSource): void {
  if (!includeSampleSpecialist(host) || seededSampleInvocations.has(source.sessionId)) return;
  seededSampleInvocations.add(source.sessionId);
  const id = `sample-invocation-${source.sessionId}`;
  if (taskSpecialistInvocations.some(item => item.id === id)) return;
  taskSpecialistInvocations.push({
    id,
    sourceSessionId: source.sessionId,
    sourceProjectId: source.projectId,
    sourceWorktreePath: source.worktreePath,
    sourceCommit: source.commit,
    sourceChangeId: source.latestChangeId,
    assignment: 'Review the saved sample change snapshot for correctness and missing tests.',
    acceptanceCriteria: 'Report concrete findings with file paths and severity.',
    targetBotId: SAMPLE_TASK_SPECIALIST.id,
    targetSessionId: `specialist:${id}`,
    idempotencyKey: 'sample-task-specialist-key',
    status: 'completed',
    contextJson: null,
    artifactSha256: null,
    botSnapshotJson: JSON.stringify(SAMPLE_TASK_SPECIALIST),
    permissionPolicy: 'native_read_only',
    correlationId: `correlation:${id}`,
    result: 'Read-only review completed for the saved sample snapshot: no blocking issues found. 1 suggestion in src/components/search.ts.',
    resultSha256: null,
    resultTruncated: false,
    error: null,
    createdAt: TASK_SPECIALIST_SAMPLE_AT,
    startedAt: TASK_SPECIALIST_SAMPLE_AT + 1000,
    finishedAt: TASK_SPECIALIST_SAMPLE_AT + 45_000,
    updatedAt: TASK_SPECIALIST_SAMPLE_AT + 45_000,
  });
}

export async function invokeTaskSpecialists<T>(specialistCommand: string, args: Record<string, any>, host: PreviewTaskSpecialistsHost): Promise<T> {
  const changed = (sessionId: string, invocationId: string) => host.emit('task-specialists-changed', { sessionId, invocationId });
  let result: unknown = null;
  switch (specialistCommand) {
    case 'task_specialist_options': {
      await seedSamples(host);
      const sessionId = String(args.sessionId ?? '');
      const task = host.session(sessionId);
      if (!task) throw new Error('Task not found.');
      const source = taskSpecialistSource(host, sessionId);
      seedSampleTaskInvocation(host, source);
      const available = !task.remoteDevice && !task.cloud;
      result = {
        enabled: host.featureEnabled(),
        available,
        reason: available ? null : 'Specialist invocation is only available in local desktop tasks.',
        source,
        specialists: taskSpecialistList(host),
        invocations: taskSpecialistInvocations.filter(item => item.sourceSessionId === sessionId).map(item => structuredClone(item)),
      } satisfies TaskSpecialistOptions;
      break;
    }
    case 'task_specialist_invoke': {
      if (!host.featureEnabled()) throw new Error('task_specialists_disabled: Enable task specialists in Settings > Feature controls.');
      await seedSamples(host);
      const sessionId = String(args.sessionId ?? '');
      const task = host.session(sessionId);
      if (!task) throw new Error('Task not found.');
      const source = taskSpecialistSource(host, sessionId);
      const botId = String(args.botId ?? '').trim();
      const assignment = String(args.assignment ?? '').trim();
      const acceptanceCriteria = String(args.acceptanceCriteria ?? '').trim();
      const changeId = String(args.changeId ?? '').trim();
      const idempotencyKey = String(args.idempotencyKey ?? '').trim() || crypto.randomUUID();
      if (!assignment) throw new Error('Enter an assignment for the specialist.');
      if (assignment.length > 8000) throw new Error('Assignment is too long (maximum 8000 characters).');
      if (acceptanceCriteria.length > 4000) throw new Error('Acceptance criteria are too long (maximum 4000 characters).');
      if (!changeId) throw new Error('Choose a saved change snapshot for this task.');
      if (idempotencyKey.length > 128 || /[^\x20-\x7e]/.test(idempotencyKey)) throw new Error('The idempotency key is invalid.');
      const specialist = taskSpecialistList(host).find(item => item.id === botId);
      if (!specialist) throw new Error('This specialist is unavailable.');
      if (!specialist.available) throw new Error(specialist.reason || 'This specialist is unavailable.');
      const existing = taskSpecialistInvocations.find(item => item.sourceSessionId === sessionId && item.idempotencyKey === idempotencyKey);
      if (existing) {
        if (existing.targetBotId !== botId || existing.assignment !== assignment
          || (existing.acceptanceCriteria ?? '') !== acceptanceCriteria || existing.sourceChangeId !== changeId) {
          throw new Error('This idempotency key was already used with a different request.');
        }
        result = { ...structuredClone(existing), replayed: true };
        break;
      }
      const id = crypto.randomUUID();
      const at = Date.now();
      const invocation: TaskSpecialistInvocation = {
        id,
        sourceSessionId: sessionId,
        sourceProjectId: source.projectId,
        sourceWorktreePath: source.worktreePath,
        sourceCommit: source.commit,
        sourceChangeId: changeId,
        assignment,
        acceptanceCriteria,
        targetBotId: specialist.id,
        targetSessionId: `specialist:${id}`,
        idempotencyKey,
        status: 'running',
        contextJson: null,
        artifactSha256: null,
        botSnapshotJson: JSON.stringify(specialist),
        permissionPolicy: 'native_read_only',
        correlationId: crypto.randomUUID(),
        result: null,
        resultSha256: null,
        resultTruncated: false,
        error: null,
        createdAt: at,
        startedAt: at,
        finishedAt: null,
        updatedAt: at,
      };
      taskSpecialistInvocations.push(invocation);
      changed(sessionId, id);
      result = structuredClone(invocation);
      break;
    }
    case 'task_specialist_cancel': {
      const sessionId = String(args.sessionId ?? '');
      const invocationId = String(args.invocationId ?? '');
      const invocation = taskSpecialistInvocations.find(item => item.id === invocationId && item.sourceSessionId === sessionId);
      if (!invocation) throw new Error('This specialist invocation no longer exists.');
      if (invocation.status === 'completed' || invocation.status === 'failed') throw new Error('This specialist invocation has already finished.');
      if (invocation.status !== 'cancelled') {
        invocation.status = 'cancelled';
        invocation.error = null;
        invocation.finishedAt = Date.now();
        invocation.updatedAt = invocation.finishedAt;
        changed(sessionId, invocationId);
      }
      result = structuredClone(invocation);
      break;
    }
    default: throw new Error(`Unknown task specialist command: ${specialistCommand}`);
  }
  return structuredClone(result) as T;
}

export async function invokeBots<T>(command: string, args: Record<string, any>, host: PreviewBotsHost): Promise<T> {
  const changed = () => host.emit('bots-changed', null);
  let result: unknown = null;
  switch (command) {
    case 'bots_list': await seedSamples(host); if (params.has('botsDelay')) await new Promise(done => window.setTimeout(done, Number(params.get('botsDelay')) || 0)); result = await Promise.all([...bots.values()].map(async entry => {
      const desktopSession = entry.threads.find(thread => thread.channelId === 'desktop')?.sessionId ?? null;
      return { ...structuredClone(entry.bot), desktopSession, lastMessage: desktopSession ? await lastMessage(host, desktopSession) : null };
    })); break;
    case 'bot_desktop_thread': { const entry = store(args.botId); const known = entry.threads.length; result = (await desktopThread(host, entry)).sessionId; if (entry.threads.length !== known) { host.emit('sessions-changed', null); changed(); } break; }
    case 'bot_project_ids': result = [...bots.values()].map(entry => entry.bot.projectId); break;
    case 'bot_shared_channels': await seedSamples(host); result = [...sharedChannels.values()].map(({ messages: _messages, activeBotIds: _active, ...channel }) => structuredClone(channel)); break;
    case 'bot_shared_channel_detail': {
      const channelId = String(args.channelId);
      const pending = waitForSharedChannelPreviewOperation('detail', channelId);
      if (pending) await pending;
      const channel = sharedChannels.get(channelId);
      if (!channel) throw new Error('This channel no longer exists.');
      // Like the native side: the latest `limit` rows, and whether older ones exist.
      const limit = Math.max(1, Number(args.limit) || 100);
      result = { ...structuredClone(channel), messages: structuredClone(channel.messages.slice(-limit)), hasMore: channel.messages.length > limit }; break;
    }
    case 'bot_shared_channel_create': {
      const name = String(args.name ?? '').trim().replace(/^#+/, '').slice(0, 48);
      if (!name) throw new Error('Give the channel a name.');
      const memberIds = [...new Set(Array.isArray(args.memberIds) ? args.memberIds.map(String) : [])].filter(id => bots.has(id));
      const channel: SharedChannelDetail = { id: crypto.randomUUID(), name, memberIds, leadBotId: memberIds[0] ?? null, archived: false, updatedAt: Date.now(), activeBotIds: [], messages: [] };
      sharedChannels.set(channel.id, channel); result = structuredClone(channel); host.emit('bot-shared-channel-changed', { channelId: channel.id }); break;
    }
    case 'bot_shared_channel_update': {
      const channel = sharedChannels.get(String(args.channelId));
      if (!channel) throw new Error('This channel no longer exists.');
      if (channel.archived) throw new Error('This channel is deleted. Restore it to change it.');
      const memberIds = [...new Set(Array.isArray(args.memberIds) ? args.memberIds.map(String) : [])].filter(id => bots.has(id));
      const requested = String(args.leadBotId ?? '');
      channel.name = String(args.name ?? channel.name).trim().replace(/^#+/, '').slice(0, 48) || channel.name;
      const removed = channel.memberIds.filter(id => !memberIds.includes(id));
      if (removed.length) {
        stopChannelWork(channel, removed);
        for (const id of removed) channelHistoryOverrides.get(id)?.delete(channel.id);
      }
      channel.memberIds = memberIds; channel.leadBotId = memberIds.includes(requested) ? requested : memberIds[0] ?? null; channel.updatedAt = Date.now();
      result = structuredClone(channel); host.emit('bot-shared-channel-changed', { channelId: channel.id }); break;
    }
    case 'bot_shared_channel_archive': {
      const channel = sharedChannels.get(String(args.channelId));
      if (!channel) throw new Error('This channel no longer exists.');
      if (args.archived) {
        stopChannelWork(channel);
        for (const overrides of channelHistoryOverrides.values()) overrides.delete(channel.id);
      }
      channel.archived = Boolean(args.archived); channel.updatedAt = Date.now(); result = structuredClone(channel); host.emit('bot-shared-channel-changed', { channelId: channel.id }); break;
    }
    case 'bot_shared_channel_post': {
      const channelId = String(args.channelId);
      const pending = waitForSharedChannelPreviewOperation('post', channelId);
      if (pending) await pending;
      const channel = sharedChannels.get(channelId);
      if (!channel || channel.archived) throw new Error('This channel is deleted.');
      const text = String(args.text ?? '').trim(); if (!text) throw new Error('Send some text.');
      const requested = Array.isArray(args.recipients) ? args.recipients.map(String) : [];
      const recipients = [...new Set(requested)].filter(id => channel.memberIds.includes(id)).slice(0, 2);
      if (!recipients.length && channel.leadBotId) recipients.push(channel.leadBotId);
      const id = crypto.randomUUID(), now = Date.now();
      // Test hook: a post mentioning this fails to start, as when a bot's harness cannot launch.
      const status = text.includes('[post-fails]') ? 'Failed' : 'In progress';
      channel.messages.push({ id, kind: 'user', authorBotId: null, text, status: recipients.length ? status : null, createdAt: now });
      for (const botId of recipients) channel.messages.push({ id: crypto.randomUUID(), kind: 'assigned', authorBotId: botId, text: `Assigned to ${store(botId).bot.name}`, status, createdAt: now });
      channel.activeBotIds = status === 'Failed' ? [] : recipients; channel.updatedAt = now; result = structuredClone(channel); host.emit('bot-shared-channel-changed', { channelId: channel.id }); break;
    }
    case 'bot_shared_channel_stop': {
      const channel = sharedChannels.get(String(args.channelId)); if (!channel) throw new Error('This channel no longer exists.');
      stopChannelWork(channel); result = structuredClone(channel); host.emit('bot-shared-channel-changed', { channelId: channel.id }); break;
    }
    case 'bot_shared_channel_continue':
    case 'bot_shared_channel_reassign': {
      const channel = sharedChannels.get(String(args.channelId)); if (!channel) throw new Error('This channel no longer exists.');
      const target = channel.messages.find(item => item.id === String(args.messageId)); if (!target || (target.status !== 'Stopped' && target.status !== 'Failed')) throw new Error('This message is no longer stopped.');
      const botId = command === 'bot_shared_channel_reassign' ? String(args.botId ?? '') : channel.leadBotId ?? channel.memberIds[0];
      if (!botId || !channel.memberIds.includes(botId)) throw new Error('Choose a channel member.');
      target.status = 'In progress'; channel.activeBotIds = [botId];
      channel.messages.push({ id: crypto.randomUUID(), kind: 'assigned', authorBotId: botId, text: `Assigned to ${store(botId).bot.name}`, status: 'In progress', createdAt: Date.now() });
      result = structuredClone(channel); host.emit('bot-shared-channel-changed', { channelId: channel.id }); break;
    }
    case 'bot_message_markers': result = []; break;
    case 'bot_failover_pending': result = failoverAsks.get(String(args.sessionId)) ?? null; break;
    case 'bot_model_switches': result = [...bots.values()].flatMap(entry => entry.activity).filter(item => item.kind === 'model-switch' && item.detail.sessionId === args.sessionId).sort((a, b) => a.at - b.at).slice(-200); break;
    case 'bot_failover_decide': {
      const sessionId = String(args.sessionId ?? ''), ask = failoverAsks.get(sessionId);
      if (!ask || !['send', 'wait'].includes(String(args.action))) throw new Error('This message is no longer on hold.');
      failoverAsks.delete(sessionId); result = null; changed(); break;
    }
    case 'bot_capability_profile': {
      const bot = store(args.botId).bot;
      const prefs = capabilityPreferences.get(bot.id) ?? { visibility: 'local_bots', summary: '' };
      result = { schemaVersion: 1, botId: bot.id, name: bot.name,
        role: { value: bot.role || null, source: 'user_declared', status: bot.role ? 'self_report' : 'missing' },
        summary: { value: prefs.summary || null, source: 'explicitly_published', status: prefs.summary ? 'self_report' : 'missing' },
        conciseSummary: { value: prefs.summary || ('Declared role: ' + (bot.role || 'not declared') +
          '. Assigned Skill references: ' + (bot.skills.join(', ') || 'none') +
          '. Runtime execution capability is not verified.'),
          source: prefs.summary ? 'explicitly_published' : 'native_declared_configuration',
          status: prefs.summary ? 'self_report' : 'summarized' },
        instructions: { configured: !!bot.instructions, status: 'restricted' },
        skills: bot.skills.map(id => ({ id, status: 'not_verified', source: 'assigned_bot_config' })),
        mcp: bot.mcp.map(name => ({ name, status: 'not_verified' })),
        tools: [{ name: 'pandacode_bot_inspect_capabilities', status: 'conditional_on_runtime_scope' },
          { name: 'pandacode_bot_ask_capability', status: 'conditional_on_runtime_scope' }],
        provider: { value: bot.provider, status: 'current' },
        model: { value: bot.model, status: 'current' },
        permissionMode: { value: bot.mode, status: 'not_an_execution_grant' },
        projectScope: { projectId: bot.projectId, status: 'project_reference_only' },
        availability: { status: bot.paused ? 'unavailable' : 'not_paused_runtime_unknown', paused: bot.paused },
        executionLimits: { status: 'unknown' }, visibility: prefs.visibility,
        configurationUpdatedAt: bot.updatedAt, observedAt: Date.now(), cacheStatus: 'live' };
      break;
    }
    case 'bot_capability_question': {
      const bot = store(args.botId).bot;
      const q = String(args.question ?? '').toLowerCase();
      const topic = q.includes('skill') ? 'skills' : q.includes('what can') || q.includes('capabilit') || q.includes('role') ? 'summary' : q.includes('permission') ? 'permissions'
        : q.includes('model') ? 'harness' : q.includes('tool') ? 'tools'
        : q.includes('instruction') ? 'instructions' : 'unsupported';
      result = { botId: bot.id, topic, status: topic === 'unsupported' ? 'unsupported' : 'informational',
        fields: topic === 'skills' ? { skills: bot.skills.map(id => ({ id, status: 'not_verified' })) }
          : topic === 'summary' ? { conciseSummary: { value: 'Declared role: ' + (bot.role || 'not declared') + '; Skill references: ' + (bot.skills.join(', ') || 'none'), source: 'native_declared_configuration', status: 'summarized' } }
          : topic === 'permissions' ? { permissionMode: { value: bot.mode, status: 'not_an_execution_grant' } }
          : topic === 'harness' ? { model: bot.model, provider: bot.provider }
          : topic === 'instructions' ? { instructions: { status: 'restricted', configured: !!bot.instructions } }
          : topic === 'tools' ? { tools: ['pandacode_bot_inspect_capabilities'] } : { status: 'unsupported' },
        executed: false, authorizationGranted: false, observedAt: Date.now() };
      break;
    }
    case 'bot_capability_preferences_set': {
      store(args.botId);
      const visibility = String(args.visibility);
      if (!['local_bots', 'owner_only'].includes(visibility)) throw new Error('Invalid visibility.');
      const summary = String(args.summary ?? '').trim();
      if (summary.length > 500 || /api_key|password|secret=|token=/i.test(summary))
        throw new Error('Capability summary may not contain credentials.');
      capabilityPreferences.set(args.botId, { visibility, summary });
      result = { visibility, summary }; changed(); break;
    }
    case 'bot_detail': result = detail(store(args.botId)); break;
    case 'bot_create': result = createBot(host, args.input); break;
    case 'bot_update': {
      const entry = store(args.botId); const input = validate(args.input);
      entry.bot = { ...entry.bot, ...input, memoryVersion: entry.bot.memoryVersion + 1, updatedAt: Date.now() };
      log(entry, 'updated', 'Settings changed'); result = structuredClone(entry.bot); changed(); break;
    }
    case 'bot_set_fresh_context': {
      const entry = store(args.botId);
      entry.freshContextEachMessage = args.enabled === true;
      result = entry.freshContextEachMessage; changed(); break;
    }
    case 'bot_set_channel_history': {
      const entry = store(args.botId);
      entry.includeSharedChannelHistory = args.enabled === true;
      result = entry.includeSharedChannelHistory; changed(); break;
    }
    case 'bot_set_shared_channel_history_override': {
      const entry = store(args.botId);
      const mode = String(args.mode ?? '');
      if (!['default', 'include', 'exclude'].includes(mode)) throw new Error('Choose Use default, Include or Exclude.');
      const channel = sharedChannels.get(String(args.channelId));
      if (!channel || channel.archived || !channel.memberIds.includes(entry.bot.id)) {
        throw new Error('Choose a bot that belongs to this channel.');
      }
      let overrides = channelHistoryOverrides.get(entry.bot.id);
      if (!overrides) { overrides = new Map(); channelHistoryOverrides.set(entry.bot.id, overrides); }
      if (mode === 'default') overrides.delete(channel.id);
      else overrides.set(channel.id, mode as 'include' | 'exclude');
      result = historyPreferences(entry).find(item => item.channelId === channel.id);
      changed(); break;
    }
    case 'bot_set_mode': {
      const entry = store(args.botId), mode = String(args.mode ?? '');
      if (!MODES.includes(mode)) throw new Error('Choose a permission mode for the bot.');
      entry.bot = { ...entry.bot, mode, updatedAt: Date.now() };
      for (const thread of entry.threads) {
        const task = await host.invoke<Session>('get_task', { sessionId: thread.sessionId });
        if (task.status !== 'running' && task.status !== 'waiting') await host.invoke('update_session', { sessionId: thread.sessionId, mode });
      }
      log(entry, 'updated', 'Permissions changed');
      result = structuredClone(entry.bot); changed(); host.emit('sessions-changed', null); break;
    }
    case 'bot_set_paused': { const entry = store(args.botId); entry.bot = { ...entry.bot, paused: Boolean(args.paused), updatedAt: Date.now() }; log(entry, 'updated', args.paused ? 'Paused' : 'Resumed'); result = structuredClone(entry.bot); changed(); break; }
    case 'bot_reset': { const entry = store(args.botId); entry.memories = []; entry.schedules = []; entry.threads = []; entry.activity = []; log(entry, 'reset', 'Reset: conversations, memories and schedules cleared'); result = structuredClone(entry.bot); changed(); break; }
    case 'bot_delete': store(args.botId); capabilityPreferences.delete(String(args.botId)); bots.delete(args.botId); channelHistoryOverrides.delete(String(args.botId)); changed(); break;
    case 'bot_remember': {
      const entry = store(args.botId); const content = String(args.content ?? '').trim().slice(0, 2000);
      if (!content) throw new Error('A memory needs some text.');
      const existing = entry.memories.find(memory => memory.content.toLowerCase() === content.toLowerCase());
      const memory = existing ?? { id: crypto.randomUUID(), content, source: 'user' as const, createdAt: Date.now() };
      if (!existing) { entry.memories.push(memory); entry.bot.memoryVersion++; log(entry, 'memory', `Remembered: ${content.slice(0, 120)}`); }
      result = memory; changed(); break;
    }
    case 'bot_forget': { const entry = store(args.botId); const before = entry.memories.length; entry.memories = entry.memories.filter(memory => memory.id !== args.memoryId); if (before === entry.memories.length) throw new Error('That memory was already removed.'); log(entry, 'memory', 'Forgot a memory'); changed(); break; }
    case 'bot_activity': { const entry = store(args.botId); result = entry.activity.filter(item => args.before == null || item.id < args.before).slice(0, 100); break; }
    case 'bot_message': {
      const entry = store(args.botId); const text = String(args.text ?? '').trim();
      if (!text) throw new Error('Send some text.');
      if (entry.bot.paused) throw new Error('This bot is paused.');
      const thread = await desktopThread(host, entry);
      thread.updatedAt = Date.now();
      log(entry, 'inbound', `You (desktop): ${text.slice(0, 160)}`);
      // Like the native gateway, the first message of a thread carries the bot's brief; the transcript folds it.
      const brief = briefed.has(thread.sessionId) && !entry.freshContextEachMessage ? '' : `\n\nBot brief:\nYou are ${entry.bot.name}. ${entry.bot.instructions}${entry.bot.soul ? `\n\nPersonality (soul, from the user):\n${entry.bot.soul}` : ''}`.trimEnd();
      briefed.add(thread.sessionId);
      const prompt = text + brief, images = (args.imageIds ?? []).map((id: string) => ({ kind: 'image', id, name: 'Attached image' }));
      const task = await host.invoke<Session>('get_task', { sessionId: thread.sessionId });
      if (task.status === 'running' || task.status === 'waiting' || sampleBusy.has(thread.sessionId)) {
        if (args.forceQueue === true) {
          await host.invoke('queue_add', { sessionId: thread.sessionId, text: prompt, attachments: images });
          host.emit('queue-changed', { sessionId: thread.sessionId });
        } else if (entry.bot.whileWorking === 'steer' && !entry.freshContextEachMessage && !images.length && await host.invoke('steer_task', { sessionId: thread.sessionId, text: prompt }).then(() => true, () => false)) { /* Steered. */ }
        else {
          await host.invoke('queue_add', { sessionId: thread.sessionId, text: prompt, attachments: images });
          host.emit('queue-changed', { sessionId: thread.sessionId });
        }
      } else await host.invoke('send_message', { sessionId: thread.sessionId, text: prompt, imageIds: args.imageIds ?? [], moodboardIds: args.moodboardIds ?? [] });
      result = thread.sessionId; changed(); break;
    }
    case 'bot_set_capabilities': {
      const entry = store(args.botId);
      entry.bot = { ...entry.bot, skills: [...new Set<string>(args.skills ?? [])], mcp: [...new Set<string>(args.mcp ?? [])], memoryVersion: entry.bot.memoryVersion + 1, updatedAt: Date.now() };
      log(entry, 'updated', 'Skills and MCP servers changed'); result = structuredClone(entry.bot); changed(); break;
    }
    case 'bot_assign_task': {
      if ([...bots.values()].some(entry => entry.threads.some(thread => thread.sessionId === args.sessionId))) throw new Error('A bot\'s own conversations already use that bot.');
      taskBriefed.delete(args.sessionId);
      if (!args.botId) { taskBots.delete(args.sessionId); result = null; break; }
      result = structuredClone(store(args.botId).bot); taskBots.set(args.sessionId, args.botId); break;
    }
    case 'bot_task_links': result = Object.fromEntries(taskBots); break;
    case 'bot_task_brief': {
      const botId = taskBots.get(args.sessionId);
      if (!botId || taskBriefed.has(args.sessionId)) { result = null; break; }
      const bot = store(botId).bot; taskBriefed.add(args.sessionId);
      result = `\n\nBot brief:\nYou are ${bot.name}. ${bot.instructions}${bot.skills.length ? `\n\nSkills (from the PandaCode library):\n${bot.skills.map(id => `### ${id}`).join('\n')}` : ''}${bot.mcp.length ? `\n\nMCP servers chosen for this bot: ${bot.mcp.join(', ')}.` : ''}`;
      // Tests read the briefs sent, since the transcript hides them.
      ((globalThis as any).__botTaskBriefs ??= []).push({ sessionId: args.sessionId, brief: result });
      break;
    }
    case 'bot_schedule_create': {
      const entry = store(args.botId); const input = args.input ?? {};
      const prompt = String(input.prompt ?? '').trim();
      if (!prompt) throw new Error('A schedule needs a prompt: what should the bot do?');
      const next = nextRun(input, input.runAt ?? null);
      if (next == null) throw new Error('Check the schedule\'s time: intervals are 5 minutes to a week, times are HH:MM, one-off runs are within a year.');
      const schedule: Schedule = { id: crypto.randomUUID(), botId: entry.bot.id, title: String(input.title ?? '').trim() || prompt.slice(0, 60), prompt, kind: input.kind, intervalMinutes: input.intervalMinutes ?? null, timeOfDay: input.timeOfDay ?? null, nextRunAt: next, lastRunAt: null, enabled: true, createdBy: 'user', createdAt: Date.now() };
      entry.schedules.push(schedule); log(entry, 'schedule', `Scheduled: ${schedule.title}`); result = schedule; changed(); break;
    }
    case 'bot_schedule_set_enabled': {
      for (const entry of bots.values()) { const schedule = entry.schedules.find(item => item.id === args.scheduleId); if (schedule) { schedule.enabled = Boolean(args.enabled); schedule.nextRunAt = schedule.enabled ? nextRun(schedule, schedule.nextRunAt) : schedule.nextRunAt; result = schedule; } }
      if (!result) throw new Error('This schedule no longer exists.'); changed(); break;
    }
    case 'bot_schedule_delete': { const entry = store(args.botId); entry.schedules = entry.schedules.filter(item => item.id !== args.scheduleId); changed(); break; }
    case 'bot_run_schedule_now': {
      const entry = [...bots.values()].find(item => item.schedules.some(schedule => schedule.id === args.scheduleId));
      const schedule = entry?.schedules.find(item => item.id === args.scheduleId);
      if (!entry || !schedule) throw new Error('This schedule no longer exists.');
      if (entry.bot.paused) throw new Error('This bot is paused.');
      schedule.lastRunAt = Date.now(); log(entry, 'scheduled', `Scheduled: ${schedule.title}`); changed(); break;
    }
    case 'bot_channel_test': result = previewIdentity(args.input); break;
    case 'bot_channel_configure': {
      const [, channel] = channelOf(args.channelId);
      for (const [key, value] of Object.entries(args.config ?? {})) {
        if (key === 'remote' && channel.kind === 'web') channel.config = { ...channel.config, remote: Boolean(value) };
        else if (['publicUrl', 'publicUrls'].includes(key) && ['web', 'whatsapp'].includes(channel.kind)) {
          const raw = key === 'publicUrl' ? (String(value ?? '').trim() ? [{ url: value, kind: 'custom', default: true }] : []) : value;
          if (!Array.isArray(raw) || raw.length > 10) throw new Error('Save at most 10 external addresses.');
          const hosts = new Set<string>(), ids = new Set<string>(); let defaults = 0;
          const entries = raw.map(entry => {
            if (!entry || typeof entry !== 'object' || Array.isArray(entry) || typeof entry.url !== 'string') throw new Error('Paste the full address, starting with https://');
            const url = entry.url.trim().replace(/\/+$/, '');
            const invalid = () => new Error('Use the https:// address your tunnel or Tailscale shows, without a path or query.');
            if (!/^https:\/\/[^/\\?#@\s]+$/i.test(url)) throw invalid();
            let parsed: URL; try { parsed = new URL(url); } catch { throw invalid(); }
            if (parsed.protocol !== 'https:' || !parsed.hostname || parsed.username || parsed.password || parsed.search || parsed.hash || parsed.pathname !== '/') throw invalid();
            const host = parsed.hostname.replace(/\.$/, '').toLowerCase();
            if (hosts.has(host)) throw new Error('Each external address must have a different host.');
            hosts.add(host);
            for (const name of ['id', 'kind', 'label']) if (entry[name] !== undefined && typeof entry[name] !== 'string') throw new Error(`${name} must be text.`);
            const id = entry.id ?? host;
            if (!id || [...id].length > 64 || ids.has(id)) throw new Error('Each address needs a unique ID of at most 64 characters.');
            ids.add(id);
            const kind = entry.kind ?? 'custom';
            if (!['tailscale', 'cloudflared', 'ngrok', 'custom'].includes(kind)) throw new Error('Choose tailscale, cloudflared, ngrok or custom.');
            if (entry.default !== undefined && typeof entry.default !== 'boolean') throw new Error('Default is on or off.');
            const isDefault = entry.default === true; if (isDefault) defaults++;
            return { id, kind, label: entry.label ?? host, url, default: isDefault };
          });
          if (defaults > 1) throw new Error('Choose only one default external address.');
          if (entries.length && !defaults) entries[0].default = true;
          channel.config = { ...channel.config, publicUrls: entries };
          delete channel.config.publicUrl;
        } else throw new Error(`${key} cannot be changed for this channel.`);
      }
      result = channel; changed(); break;
    }
    case 'bot_channel_add': {
      const entry = store(args.botId); const input = args.input ?? {};
      const identity = previewIdentity(input);
      if (!['web', 'telegram', 'slack', 'discord', 'whatsapp'].includes(input.kind)) throw new Error('Choose web, Telegram, Slack, Discord or WhatsApp.');
      const required: Record<string, string[]> = { telegram: ['token'], discord: ['token'], slack: ['token', 'app_token'], whatsapp: ['access_token', 'signing_secret'], web: [] };
      if (input.kind === 'whatsapp' && !/^\d+$/.test(String(input.config?.phoneNumberId ?? ''))) throw new Error("Enter the WhatsApp phone number ID from Meta's API setup page.");
      for (const name of required[input.kind]) if (!String(input.secrets?.[name] ?? '').trim()) throw new Error(`Enter the ${name.replace('_', ' ')} for this channel.`);
      const config = { ...(input.config ?? {}), identity, ...(input.kind === 'whatsapp' ? { verifyToken: 'pandacode-preview0123456789' } : {}) };
      const channel: Channel = { id: crypto.randomUUID(), botId: entry.bot.id, kind: input.kind, label: String(input.label ?? '').trim(), config, enabled: true, status: input.kind === 'web' ? 'Ready on this computer' : 'Preview · not connected', secrets: required[input.kind] };
      entry.channels.push(channel); log(entry, 'channel', `Added a ${input.kind} channel`); result = channel; changed();
      simulatePairing(host, entry, channel); break;
    }
    case 'bot_channel_set_enabled': { const [, channel] = channelOf(args.channelId); channel.enabled = Boolean(args.enabled); channel.status = channel.enabled ? 'Preview · not connected' : 'Off'; result = channel; changed(); break; }
    case 'bot_channel_remove': { const [entry] = channelOf(args.channelId); entry.channels = entry.channels.filter(item => item.id !== args.channelId); entry.pairings = entry.pairings.filter(item => item.channelId !== args.channelId); log(entry, 'channel', 'Removed a channel'); changed(); break; }
    case 'bot_pairing_decide': {
      const [entry] = channelOf(args.channelId);
      if (!['approved', 'blocked', 'removed'].includes(args.decision)) throw new Error('Approve, block or remove the sender.');
      entry.pairings = args.decision === 'removed' ? entry.pairings.filter(item => !(item.channelId === args.channelId && item.senderId === args.senderId)) : entry.pairings.map(item => item.channelId === args.channelId && item.senderId === args.senderId ? { ...item, status: args.decision } : item);
      log(entry, 'pairing', `Sender ${args.decision}`); changed(); break;
    }
    case 'bot_web_new_link': { const [entry, channel] = channelOf(args.channelId); if (channel.kind !== 'web') throw new Error('Only web channels have a chat link.'); log(entry, 'channel', 'Created a new web chat link; old links stopped working'); changed(); result = `http://127.0.0.1:47321/chat/${channel.id}#preview-token-${crypto.randomUUID().slice(0, 8)}`; break; }
    case 'bot_web_link': { const [, channel] = channelOf(args.channelId); if (channel.kind !== 'web') throw new Error('Only web channels have a chat link.'); result = `http://127.0.0.1:47321/chat/${channel.id}#preview-token`; break; }
    case 'bot_tunnel_candidates': { result = [{ id: 'tailscale', label: 'Tailscale', stable: true, command: 'tailscale serve --bg 47321', hint: 'It prints an address like https://your-mac.tailnet.ts.net.' }]; break; }
    case 'bot_rule_add': {
      const entry = store(args.botId); const pattern = String(args.pattern ?? '').trim().slice(0, 200);
      if (pattern.replaceAll('*', '').trim().length < 2) throw new Error('A rule needs a pattern of at least two characters.');
      if (!['allow', 'ask', 'deny'].includes(args.decision)) throw new Error('A rule allows, asks or denies.');
      const rule: Rule = { id: crypto.randomUUID(), pattern, decision: args.decision, createdAt: Date.now() };
      entry.rules.push(rule); log(entry, 'rule', `Rule: ${rule.decision} "${pattern}"`); result = rule; changed(); break;
    }
    case 'bot_rule_delete': { const entry = store(args.botId); entry.rules = entry.rules.filter(item => item.id !== args.ruleId); changed(); break; }
    default: throw new Error(`Unknown bot command: ${command}`);
  }
  return structuredClone(result) as T;
}
