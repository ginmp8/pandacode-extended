import { escape, icon } from './dom';
import { webMode } from './bridge';
import { infoMark } from './tooltip';
import { renderCapabilityPanel, capabilityClick, capabilitySubmit } from './bot-capability-panel';
import type { Activity, BotDetail, Channel, Schedule } from './bots';
import { channelGuide, connectChange, connectClick, connectSection, connectSubmit, kindLabel } from './bots-connect';
import { errorText } from './error-text';

export type Tab = 'capabilities' | 'skills' | 'conversations' | 'memory' | 'schedules' | 'channels' | 'rules' | 'activity';
export interface PanelContext {
  call<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  notify(text: string): void;
  notifyError?(text: string): void;
  openTask(sessionId: string): void;
  running(sessionId: string): boolean;
  detail(): BotDetail | null;
  reload(): Promise<void>;
  rerender(): void;
  work(action: () => Promise<void>): Promise<void>;
  confirm(title: string, text: string, button: string, action: () => Promise<void>): void;
}

const ACTIVITY_ICONS: Record<string, string> = { inbound: 'chat', reply: 'arrow', notify: 'spark', scheduled: 'refresh', approval: 'unlock', memory: 'leaf', schedule: 'refresh', channel: 'globe', pairing: 'check', rule: 'select', error: 'alert', stopped: 'stop', created: 'plus', updated: 'edit', reset: 'reset' };

const RELATIVE_TIME = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto', style: 'short' });
/** Half-minute ticks aligned to `:00` and `:30`, so minute-rounded ages never lag past 30 s. */
const AGE_STEP_MS = 30_000;

function validAgeTimestamp(at: number | null | undefined): at is number {
  if (typeof at !== 'number' || !Number.isFinite(at) || at <= 0) return false;
  return new Date(at).getTime() > 0;
}

/** "5 min. ago", "in 2 hr.": short relative times for lists. */
export function age(at: number | null, now = Date.now()): string {
  if (!validAgeTimestamp(at)) return '';
  const minutes = Math.round((at - now) / 60000);
  if (Math.abs(minutes) < 1) return at > now ? 'in a moment' : 'just now';
  if (Math.abs(minutes) < 60) return RELATIVE_TIME.format(minutes, 'minute');
  if (Math.abs(minutes) < 1440) return RELATIVE_TIME.format(Math.round(minutes / 60), 'hour');
  return RELATIVE_TIME.format(Math.round(minutes / 1440), 'day');
}

/** Relative time marked so the open Bots view can update its text in place without re-rendering. */
export function ageHtml(at: number, now = Date.now()): string {
  if (!validAgeTimestamp(at)) return '';
  return `<time data-bot-age="${at}" aria-live="off" datetime="${new Date(at).toISOString()}">${escape(age(at, now))}</time>`;
}

/** Updates only changed relative-time text nodes under `root`. */
export function refreshAges(root: ParentNode, now = Date.now()): void {
  for (const node of root.querySelectorAll<HTMLElement>('[data-bot-age]')) {
    const at = Number(node.dataset.botAge);
    if (!validAgeTimestamp(at)) continue;
    const text = age(at, now);
    if (node.textContent !== text) node.textContent = text;
  }
}

/** Delay to the next `:00` or `:30` minute-aligned tick, always in `(0, AGE_STEP_MS]`. */
export function nextAgeDelay(now = Date.now()): number {
  return AGE_STEP_MS - (((now % AGE_STEP_MS) + AGE_STEP_MS) % AGE_STEP_MS);
}

let scheduleKind: Schedule['kind'] = 'daily';

let activity: { botId: string; items: Activity[]; done: boolean; loading: boolean } = { botId: '', items: [], done: false, loading: false };

function threadLabel(detail: BotDetail, channelId: string, externalId: string): string {
  if (channelId === 'desktop') return 'This app';
  if (channelId === 'schedule') return 'Scheduled work';
  if (channelId === 'superagent')
    return 'SuperAgent task · ' + (externalId.length > 12 ? '…' + externalId.slice(-8) : externalId);
  const channel = detail.channels.find(item => item.id === channelId);
  const kind = channel ? kindLabel(channel.kind) : 'Removed channel';
  return channel?.kind === 'web' ? kind : `${kind} · ${externalId.length > 14 ? `…${externalId.slice(-8)}` : externalId}`;
}

/** Every conversation the bot has: this app, each channel thread, and its scheduled work. Each opens as a task. */
function conversationsPanel(detail: BotDetail, context: PanelContext): string {
  // The native gateway records SuperAgent WorkItems in bot_threads with the
  // same bot identity, pinned model, permissions and session ID as any other chat.
  // Never copy messages into a synthetic SuperAgent transcript.
  const threads = [...detail.threads].sort((a, b) =>
    b.updatedAt - a.updatedAt);
  const assigned = threads.filter(thread => thread.channelId === 'superagent');
  // Preserve the native bot-chat ordering: "This app" is first regardless
  // of more recent external/scheduled work. SuperAgent tasks are a separate
  // read-only grouping, never a replacement for this native behavior.
  const ordinary = threads.filter(thread => thread.channelId !== 'superagent')
    .sort((a,b) => Number(b.channelId === 'desktop') -
      Number(a.channelId === 'desktop') || b.updatedAt - a.updatedAt);
  const web = detail.channels.find(item => item.kind === 'web' && item.enabled);
  const row = (thread: BotDetail['threads'][number]) =>
    '<li><span class="bots-item-main"><b>' +
      escape(threadLabel(detail, thread.channelId, thread.externalId)) +
      '</b><small>' + (context.running(thread.sessionId) ? 'Working…' : ageHtml(thread.updatedAt)) +
      '</small></span><button type="button" class="secondary-button" data-open-task="' +
      escape(thread.sessionId) + '">Open chat</button></li>';
  return '<section class="bots-superagent-threads" aria-label="SuperAgent tasks">' +
    '<div class="bots-conversations-heading"><h3>SuperAgent tasks</h3><small>' +
      assigned.length + ' native conversations</small></div>' +
    '<p>Managed WorkItems appear here in their original bot-owned chats. ' +
      'Model, skills and tool permissions remain those of the admitted bot profile.</p>' +
    (assigned.length
      ? '<ul class="bots-items">' + assigned.map(row).join('') + '</ul>'
      : '<p class="bots-empty-note">No SuperAgent tasks assigned to this bot yet.</p>') +
    '</section><section class="bots-ordinary-threads" aria-label="Other bot conversations">' +
    '<div class="bots-conversations-heading"><h3>Other conversations</h3></div>' +
    (ordinary.length
      ? '<ul class="bots-items">' + ordinary.map(row).join('') + '</ul>'
      : '<p class="bots-empty-note">No other conversations yet. Open chat to start one.</p>') +
    '</section>' +
    (web ? '<div class="bots-callout">' + icon('globe') +
      '<span>Also chat from any browser on this computer.</span>' +
      '<button type="button" class="secondary-button" data-web-open="' +
      escape(web.id) + '">Open web chat</button></div>' : '');
}

function memoryPanel(detail: BotDetail): string {
  const items = [...detail.memories].reverse();
  return `<form class="bots-inline-form bots-memory"><input name="content" maxlength="2000" placeholder="Add a memory" aria-label="New memory" autocomplete="off"><button type="submit" class="secondary-button">Remember</button></form>
    ${items.length ? `<ul class="bots-items">${items.map(memory => { const when = ageHtml(memory.createdAt); return `<li><span class="bots-item-main"><span>${escape(memory.content)}</span><small>${memory.source === 'bot' ? 'Learned' : 'Added by you'}${when ? ` · ${when}` : ''}</small></span><button type="button" class="icon-button" data-forget="${escape(memory.id)}" aria-label="Forget this memory" title="Forget">${icon('trash')}</button></li>`; }).join('')}</ul>` : '<p class="bots-empty-note">No memories yet.</p>'}`;
}

export function describeSchedule(schedule: Pick<Schedule, 'kind' | 'intervalMinutes' | 'timeOfDay' | 'nextRunAt'>): string {
  switch (schedule.kind) {
    case 'interval': { const minutes = schedule.intervalMinutes ?? 0; return minutes % 60 === 0 ? `Every ${minutes / 60 === 1 ? 'hour' : `${minutes / 60} hours`}` : `Every ${minutes} minutes`; }
    case 'daily': return `Daily at ${schedule.timeOfDay}`;
    case 'weekdays': return `Weekdays at ${schedule.timeOfDay}`;
    default: return validAgeTimestamp(schedule.nextRunAt) ? `Once, ${new Date(schedule.nextRunAt).toLocaleString([], { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' })}` : 'Once';
  }
}

function schedulesPanel(detail: BotDetail): string {
  const field = (kinds: Schedule['kind'][], html: string) => `<div class="bots-when" data-kinds="${kinds.join(' ')}" ${kinds.includes(scheduleKind) ? '' : 'hidden'}>${html}</div>`;
  const soon = new Date(Date.now() + 3600000);
  const local = new Date(soon.getTime() - soon.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
  return `<form class="bots-schedule">
      <label class="bots-field"><span>What should it do?</span><textarea name="prompt" rows="2" maxlength="8000" placeholder="Check my GitHub notifications and summarize anything that needs me"></textarea></label>
      <div class="bots-grid three"><label class="bots-field"><span>Name</span><input name="title" maxlength="120" placeholder="Morning digest" autocomplete="off"></label>
      <label class="bots-field"><span>Repeat</span><select name="kind">${[['daily', 'Every day'], ['weekdays', 'Weekdays'], ['interval', 'Every few minutes or hours'], ['once', 'Once']].map(([id, label]) => `<option value="${id}" ${id === scheduleKind ? 'selected' : ''}>${label}</option>`).join('')}</select></label>
      ${field(['daily', 'weekdays'], '<label class="bots-field"><span>Time</span><input type="time" name="timeOfDay" value="09:00"></label>')}
      ${field(['interval'], '<label class="bots-field"><span>Every (minutes)</span><input type="number" name="intervalMinutes" min="5" max="10080" step="5" value="60"></label>')}
      ${field(['once'], `<label class="bots-field"><span>At</span><input type="datetime-local" name="runAt" value="${local}"></label>`)}</div>
      <div class="dialog-footer"><button type="submit" class="secondary-button">${icon('plus')}Add schedule</button></div></form>
    ${detail.schedules.length ? `<ul class="bots-items">${detail.schedules.map(schedule => { const nextAge = schedule.enabled && schedule.nextRunAt ? ageHtml(schedule.nextRunAt) : ''; return `<li class="${schedule.enabled ? '' : 'off'}"><span class="bots-item-main"><b>${escape(schedule.title)}${schedule.createdBy === 'bot' ? ' <span class="bots-chip">Set by bot</span>' : ''}</b><small>${escape(describeSchedule(schedule))}${nextAge ? ` · next ${nextAge}` : schedule.enabled ? '' : ' · off'}</small></span>
      <input type="checkbox" class="bots-switch" data-schedule-toggle="${escape(schedule.id)}" ${schedule.enabled ? 'checked' : ''} aria-label="${escape(schedule.title)} on">
      <button type="button" class="icon-button" data-run-schedule="${escape(schedule.id)}" aria-label="Run ${escape(schedule.title)} now" title="Run now">${icon('play')}</button>
      <button type="button" class="icon-button" data-delete-schedule="${escape(schedule.id)}" aria-label="Delete ${escape(schedule.title)}" title="Delete">${icon('trash')}</button></li>`; }).join('')}</ul>` : '<p class="bots-empty-note">No schedules yet. The bot can also schedule work for itself.</p>'}`;
}

function channelCard(detail: BotDetail, channel: Channel, context: PanelContext): string {
  const label = kindLabel(channel.kind);
  const actions = channel.kind === 'web' ? `<button type="button" class="secondary-button" data-web-copy="${escape(channel.id)}">Copy link</button><button type="button" class="icon-button" data-web-rotate="${escape(channel.id)}" aria-label="New link" title="New link: pages opened with the old link stop working">${icon('refresh')}</button>` : '';
  const identity = (channel.config.identity as { name?: string } | undefined)?.name;
  return `<li class="bots-channel ${channel.enabled ? '' : 'off'}" data-kind="${channel.kind}"><div class="bots-channel-row"><span class="bots-kind" data-kind="${channel.kind}" aria-hidden="true">${escape(label.slice(0, 1))}</span><span class="bots-item-main"><b>${escape(channel.label || label)}${identity && channel.kind !== 'web' ? ` <small class="bots-identity">${escape(identity)}</small>` : ''}</b><small>${escape(channel.enabled ? channel.status || 'Starting…' : 'Off')}</small></span>${actions}
    <input type="checkbox" class="bots-switch" data-channel-toggle="${escape(channel.id)}" ${channel.enabled ? 'checked' : ''} aria-label="${escape(channel.label || label)} on">
    <button type="button" class="icon-button" data-remove-channel="${escape(channel.id)}" aria-label="Remove ${escape(channel.label || label)}" title="Remove">${icon('trash')}</button></div>${channel.enabled ? channelGuide(detail, channel, context) : ''}</li>`;
}

function pairingsList(detail: BotDetail): string {
  if (!detail.pairings.length) return '';
  const label = (channelId: string) => kindLabel(detail.channels.find(channel => channel.id === channelId)?.kind);
  return `<h4>People ${infoMark('Unknown senders get a four-digit code. Approve it here to let them talk to the bot. Blocked senders are ignored.', 'About pairing')}</h4><ul class="bots-items">${detail.pairings.map(pairing => {
    const id = `data-channel="${escape(pairing.channelId)}" data-sender="${escape(pairing.senderId)}"`;
    const actions = pairing.status === 'pending' ? `<button type="button" class="primary-button" data-pairing="approved" ${id}>Approve</button><button type="button" class="secondary-button" data-pairing="blocked" ${id}>Block</button>`
      : `<button type="button" class="secondary-button" data-pairing="removed" ${id}>${pairing.status === 'blocked' ? 'Unblock' : 'Remove'}</button>`;
    return `<li class="bots-pairing ${pairing.status}"><span class="bots-item-main"><b>${escape(pairing.senderName || pairing.senderId)}</b><small>${escape(label(pairing.channelId))} · ${pairing.status === 'pending' ? `code <code>${escape(pairing.code)}</code>` : pairing.status}</small></span>${actions}</li>`;
  }).join('')}</ul>`;
}

function channelsPanel(detail: BotDetail, context: PanelContext): string {
  return `${detail.channels.length ? `<ul class="bots-items">${detail.channels.map(channel => channelCard(detail, channel, context)).join('')}</ul>` : ''}
    ${pairingsList(detail)}<h4>${detail.channels.length ? 'Add another channel' : 'Add a channel'}</h4>${connectSection(detail)}`;
}

function rulesPanel(detail: BotDetail): string {
  return `<form class="bots-inline-form bots-rule"><input name="pattern" maxlength="200" placeholder="git status*" aria-label="Pattern" autocomplete="off"><select name="decision" aria-label="Decision"><option value="allow">Allow</option><option value="ask">Ask</option><option value="deny">Deny</option></select><button type="submit" class="secondary-button">Add rule</button></form>
    ${detail.rules.length ? `<ul class="bots-items">${detail.rules.map(rule => `<li><span class="bots-chip ${rule.decision}">${rule.decision}</span><span class="bots-item-main"><code>${escape(rule.pattern)}</code></span><button type="button" class="icon-button" data-delete-rule="${escape(rule.id)}" aria-label="Delete rule ${escape(rule.pattern)}" title="Delete">${icon('trash')}</button></li>`).join('')}</ul>` : '<p class="bots-empty-note">No rules. Reply "always" to an approval request to add one.</p>'}`;
}

function activityPanel(detail: BotDetail, context: PanelContext): string {
  if (activity.botId !== detail.bot.id) { activity = { botId: detail.bot.id, items: [], done: false, loading: false }; void loadActivity(context, false); }
  if (!activity.items.length) return (activity.loading || !activity.done ? '<p class="dialog-loading" role="status">Loading activity…</p>' : '<p class="bots-empty-note">Nothing yet.</p>');
  return `<ul class="bots-activity">${activity.items.map(item => `<li data-kind="${escape(item.kind)}">${icon(ACTIVITY_ICONS[item.kind] ?? 'info')}<span>${escape(item.summary)}</span>${ageHtml(item.at)}</li>`).join('')}</ul>
    ${activity.done ? '' : '<div class="dialog-footer"><button type="button" class="secondary-button" data-more-activity>Show older</button></div>'}`;
}

async function loadActivity(context: PanelContext, older: boolean): Promise<void> {
  const botId = activity.botId;
  activity.loading = true;
  try {
    const before = older ? activity.items.at(-1)?.id : undefined;
    const items = await context.call<Activity[]>('bot_activity', { botId, before: before ?? null });
    if (activity.botId !== botId) return;
    activity = { botId, items: older ? [...activity.items, ...items] : items, done: items.length < 100, loading: false };
  } catch (cause) {
    activity = { ...activity, done: true, loading: false };
    (context.notifyError ?? context.notify)(errorText(cause));
  }
  context.rerender();
}

/** Library skills and configured MCP servers, read once per settings visit. Names only, never definitions. */
type SkillOption = { id: string; name: string; description: string };
type McpOption = { harness: string; name: string; source: string };
type CapabilityLoad<T> = { status: 'loading' | 'ready' | 'error'; items: T[]; error?: string };
let capabilitySkills: CapabilityLoad<SkillOption> | null = null;
let capabilityMcp: CapabilityLoad<McpOption> | null = null;
let skillsLoad: Promise<void> | null = null;
let mcpLoad: Promise<void> | null = null;
let skillsGeneration = 0;
let mcpGeneration = 0;
/** Harnesses that read skill folders; the rest get skills in the bot's brief. */
const SKILL_FOLDERS = ['claude', 'codex'];
type CapabilityFocus = 'retry-skills' | 'retry-mcp' | 'skills-loading' | 'mcp-loading';

function capabilityFocusKind(node: Element | null): CapabilityFocus | null {
  if (!(node instanceof HTMLElement)) return null;
  if (node.matches('[data-retry-skills]')) return 'retry-skills';
  if (node.matches('[data-retry-mcp]')) return 'retry-mcp';
  if (node.matches('[data-skills-loading]')) return 'skills-loading';
  if (node.matches('[data-mcp-loading]')) return 'mcp-loading';
  return null;
}

/** Keep keyboard focus in the settings panel while retry transitions loading/error/ready. */
function focusCapabilityFallback(pane: HTMLElement | null, kind: CapabilityFocus): void {
  if (!pane?.isConnected) return;
  const selectors = kind === 'retry-skills' || kind === 'skills-loading'
    ? ['[data-skills-loading]', '[data-bot-skill]:not(:disabled)', '[data-retry-skills]', '.bots-panel']
    : ['[data-mcp-loading]', '[data-bot-mcp]:not(:disabled)', '[data-retry-mcp]', '.bots-panel'];
  for (const selector of selectors) {
    const target = pane.querySelector<HTMLElement>(selector);
    if (!target) continue;
    if (!target.matches('input,button,select,textarea,a[href],summary') && !target.hasAttribute('tabindex')) {
      target.setAttribute('tabindex', '-1');
    }
    target.focus({ preventScroll: true });
    if (document.activeElement === target) return;
  }
}

function rerenderKeepingCapabilityFocus(context: PanelContext, active: Element | null): void {
  const kind = capabilityFocusKind(active);
  const pane = active instanceof HTMLElement ? active.closest<HTMLElement>('.bots-detail') : null;
  context.rerender();
  if (kind) focusCapabilityFallback(pane, kind);
}

function loadSkills(context: PanelContext, force = false): void {
  if (skillsLoad && !force) return;
  const generation = ++skillsGeneration;
  capabilitySkills = { status: 'loading', items: [] };
  skillsLoad = context.call<{ id: string; name: string; kind: string; description: string }[]>('skills_list').then(items => {
    if (generation !== skillsGeneration) return;
    capabilitySkills = { status: 'ready', items: items.filter(item => item.kind === 'skill') };
  }).catch(cause => {
    if (generation !== skillsGeneration) return;
    capabilitySkills = { status: 'error', items: [], error: errorText(cause) };
  }).finally(() => {
    if (generation !== skillsGeneration) return;
    skillsLoad = null;
    rerenderKeepingCapabilityFocus(context, document.activeElement);
  });
}

function loadMcp(context: PanelContext, force = false): void {
  if (mcpLoad && !force) return;
  const generation = ++mcpGeneration;
  capabilityMcp = { status: 'loading', items: [] };
  mcpLoad = context.call<{ entries: { harness: string; kind: string; name: string; source: string }[] }>('capabilities_inventory', { taskId: null }).then(inventory => {
    if (generation !== mcpGeneration) return;
    capabilityMcp = { status: 'ready', items: inventory.entries.filter(entry => entry.kind === 'mcp server') };
  }).catch(cause => {
    if (generation !== mcpGeneration) return;
    capabilityMcp = { status: 'error', items: [], error: errorText(cause) };
  }).finally(() => {
    if (generation !== mcpGeneration) return;
    mcpLoad = null;
    rerenderKeepingCapabilityFocus(context, document.activeElement);
  });
}

function skillsPanel(detail: BotDetail, context: PanelContext): string {
  if (!capabilitySkills) loadSkills(context);
  if (!capabilityMcp) loadMcp(context);
  const bot = detail.bot;
  const delivery = SKILL_FOLDERS.includes(bot.provider) ? 'Files in the bot\'s workspace' : 'In the bot\'s brief';
  const skillsState = capabilitySkills ?? { status: 'loading', items: [] };
  const mcpState = capabilityMcp ?? { status: 'loading', items: [] };
  const known = new Set(skillsState.status === 'ready' ? skillsState.items.map(skill => skill.id) : []);
  const skillRow = (skill: SkillOption, unavailable = false) => {
    const on = bot.skills.includes(skill.id), missing = !known.has(skill.id);
    const note = unavailable ? 'Library unavailable' : missing ? 'Not in the library' : on ? delivery : skill.description;
    return `<li><span class="bots-item-main"><b>${escape(skill.name)}</b><small>${escape(note)}</small></span><input type="checkbox" class="bots-switch" data-bot-skill="${escape(skill.id)}" ${on ? 'checked' : ''} ${unavailable ? 'disabled' : ''} aria-label="Use ${escape(skill.name)}"></li>`;
  };
  const mcpRow = (name: string, unavailable = false) => {
    const own = mcpState.status === 'ready' ? mcpState.items.find(entry => entry.name === name && entry.harness === bot.provider) : undefined;
    const status = unavailable ? 'Inventory unavailable' : own ? `From ${own.source}` : `Unsupported for this bot's harness`;
    return `<li class="${own ? '' : 'off'}"><span class="bots-item-main"><b>${escape(name)}</b><small data-mcp-status>${escape(status)}</small></span><input type="checkbox" class="bots-switch" data-bot-mcp="${escape(name)}" ${bot.mcp.includes(name) ? 'checked' : ''} ${unavailable ? 'disabled' : ''} aria-label="Use MCP server ${escape(name)}"></li>`;
  };
  let skillsMarkup: string;
  if (skillsState.status === 'loading') {
    const existing = bot.skills.map(id => skillRow({ id, name: id, description: '' }, true)).join('');
    skillsMarkup = '<p class="dialog-loading" role="status" tabindex="-1" data-skills-loading>Loading skills…</p>' +
      (existing ? `<ul class="bots-items bots-skills">${existing}</ul>` : '');
  } else if (skillsState.status === 'error') {
    const existing = bot.skills.map(id => skillRow({ id, name: id, description: '' }, true)).join('');
    skillsMarkup = `<div class="bots-error" role="alert" data-skills-error><span>Cannot load skills: ${escape(skillsState.error ?? '')}</span> <button type="button" class="secondary-button" data-retry-skills>Retry</button></div>` +
      (existing ? `<ul class="bots-items bots-skills">${existing}</ul>` : '');
  } else {
    const skills = [...skillsState.items, ...bot.skills.filter(id => !known.has(id)).map(id => ({ id, name: id, description: '' }))];
    skillsMarkup = skills.length
      ? `<ul class="bots-items bots-skills">${skills.map(skill => skillRow(skill)).join('')}</ul>`
      : `<p class="bots-empty-note" data-skills-empty>${webMode
        ? 'The skills library is empty. Add skills in Settings → Tools → Skills → Add skill, then choose Install to Bot library so they appear here. If adding skills is unavailable in this browser, use the PandaCode desktop app.'
        : 'The skills library is empty. Add skills in Settings → Tools → Skills → Add skill, with Install to set to Bot library.'}</p>`;
  }
  let mcpMarkup: string;
  if (mcpState.status === 'loading') {
    const existing = bot.mcp.map(name => mcpRow(name, true)).join('');
    mcpMarkup = '<p class="dialog-loading" role="status" tabindex="-1" data-mcp-loading>Loading MCP servers…</p>' +
      (existing ? `<ul class="bots-items bots-mcp">${existing}</ul>` : '');
  } else if (mcpState.status === 'error') {
    const existing = bot.mcp.map(name => mcpRow(name, true)).join('');
    mcpMarkup = `<div class="bots-error" role="alert" data-mcp-error><span>Cannot load MCP servers: ${escape(mcpState.error ?? '')}</span> <button type="button" class="secondary-button" data-retry-mcp>Retry</button></div>` +
      (existing ? `<ul class="bots-items bots-mcp">${existing}</ul>` : '');
  } else {
    const names = [...new Set([...mcpState.items.map(entry => entry.name), ...bot.mcp])];
    mcpMarkup = names.length
      ? `<ul class="bots-items bots-mcp">${names.map(name => mcpRow(name)).join('')}</ul>`
      : '<p class="bots-empty-note">No MCP servers are configured in your harnesses.</p>';
  }
  return `<h4>Skills ${infoMark('Chosen skills are turned on only in this bot\'s workspace, or for a project task started with this bot, where they ride in its brief. Switches in Settings → Tools → Skills also apply to bots: a skill switched off there stays off here.', 'About bot skills')}</h4>
    ${skillsMarkup}
    <h4>MCP servers ${infoMark('Servers come from each harness\'s own configuration and keep their credentials there. PandaCode passes no server definitions per run, so a server is usable only when the bot\'s harness already has it; others show as unsupported.', 'About MCP servers')}</h4>
    ${mcpMarkup}`;
}

/** Saves the checked skills and MCP servers. */
function saveCapabilities(target: HTMLElement, context: PanelContext): void {
  const detail = context.detail(); if (!detail) return;
  const panel = target.closest('.bots-panel')!;
  const checked = (key: string) => [...panel.querySelectorAll<HTMLInputElement>(`input[data-${key}]`)].filter(input => input.checked).map(input => input.getAttribute(`data-${key}`)!);
  void context.work(async () => { await context.call('bot_set_capabilities', { botId: detail.bot.id, skills: checked('bot-skill'), mcp: checked('bot-mcp') }); invalidateActivity(); context.notify('Saved'); await context.reload(); });
}

export function renderPanel(tab: Tab, detail: BotDetail, context: PanelContext): string {
  switch (tab) {
    case 'skills': return skillsPanel(detail, context);
    case 'capabilities': return renderCapabilityPanel(detail, context);
    case 'conversations': return conversationsPanel(detail, context);
    case 'memory': return memoryPanel(detail);
    case 'schedules': return schedulesPanel(detail);
    case 'channels': return channelsPanel(detail, context);
    case 'rules': return rulesPanel(detail);
    case 'activity': return activityPanel(detail, context);
  }
}

/** Fresh activity after any change, so the Activity tab never shows a stale page. */
export function invalidateActivity(): void { activity = { botId: '', items: [], done: false, loading: false }; }
/** Re-read the skills library and MCP inventory next time the Skills section opens. */
export function invalidateCapabilities(): void {
  capabilitySkills = null;
  capabilityMcp = null;
  skillsLoad = null;
  mcpLoad = null;
  skillsGeneration++;
  mcpGeneration++;
}

export function panelClick(target: HTMLElement, _tab: Tab, context: PanelContext): void {
  const detail = context.detail(); if (!detail) return;
  const bot = detail.bot;
  const data = target.dataset;
  const done = async (text: string) => { invalidateActivity(); context.notify(text); await context.reload(); };
  if (connectClick(target, context) || capabilityClick(target, context)) return;
  if (target.hasAttribute('data-retry-skills')) {
    const pane = target.closest<HTMLElement>('.bots-detail');
    loadSkills(context, true);
    context.rerender();
    focusCapabilityFallback(pane, 'retry-skills');
  } else if (target.hasAttribute('data-retry-mcp')) {
    const pane = target.closest<HTMLElement>('.bots-detail');
    loadMcp(context, true);
    context.rerender();
    focusCapabilityFallback(pane, 'retry-mcp');
  }
  else if (data.openTask) context.openTask(data.openTask);
  else if (data.forget) void context.work(async () => { await context.call('bot_forget', { botId: bot.id, memoryId: data.forget }); await done('Forgotten'); });
  else if (data.runSchedule) void context.work(async () => { await context.call('bot_run_schedule_now', { scheduleId: data.runSchedule }); await done('Started'); });
  else if (data.deleteSchedule) void context.work(async () => { await context.call('bot_schedule_delete', { botId: bot.id, scheduleId: data.deleteSchedule }); await done('Schedule deleted'); });
  else if (data.deleteRule) void context.work(async () => { await context.call('bot_rule_delete', { botId: bot.id, ruleId: data.deleteRule }); await done('Rule deleted'); });
  else if (data.removeChannel) {
    const channel = detail.channels.find(item => item.id === data.removeChannel);
    context.confirm('Remove this channel?', `${bot.name} stops listening on ${channel?.label || kindLabel(channel?.kind)}, and its saved tokens are deleted.`, 'Remove', async () => { await context.call('bot_channel_remove', { channelId: data.removeChannel }); await done('Channel removed'); });
  }
  else if (data.pairing) void context.work(async () => { await context.call('bot_pairing_decide', { channelId: data.channel, senderId: data.sender, decision: data.pairing }); await done(data.pairing === 'approved' ? 'Paired' : data.pairing === 'blocked' ? 'Blocked' : 'Removed'); });
  else if (target.hasAttribute('data-more-activity')) void loadActivity(context, true);
}

export function panelChange(target: HTMLElement, _tab: Tab, context: PanelContext): void {
  const detail = context.detail(); if (!detail) return;
  const input = target as HTMLInputElement;
  if (connectChange(target, context)) return;
  if (input.dataset.botSkill !== undefined || input.dataset.botMcp !== undefined) saveCapabilities(target, context);
  else if (target.matches('.bots-schedule select[name=kind]')) {
    scheduleKind = (target as HTMLSelectElement).value as Schedule['kind'];
    target.closest('form')?.querySelectorAll<HTMLElement>('.bots-when').forEach(element => { element.hidden = !element.dataset.kinds!.split(' ').includes(scheduleKind); });
  } else if (input.dataset.scheduleToggle) void context.work(async () => { await context.call('bot_schedule_set_enabled', { scheduleId: input.dataset.scheduleToggle, enabled: input.checked }); invalidateActivity(); await context.reload(); });
  else if (input.dataset.channelToggle) void context.work(async () => { await context.call('bot_channel_set_enabled', { channelId: input.dataset.channelToggle, enabled: input.checked }); invalidateActivity(); await context.reload(); });
}

export function panelSubmit(form: HTMLFormElement, _tab: Tab, context: PanelContext): void {
  const detail = context.detail(); if (!detail) return;
  const bot = detail.bot;
  const data = new FormData(form);
  const text = (name: string) => String(data.get(name) ?? '').trim();
  const done = async (message: string) => { invalidateActivity(); context.notify(message); await context.reload(); };
  if (capabilitySubmit(form, context)) return;
  if (form.matches('.bots-memory')) {
    const content = text('content'); if (!content) return;
    void context.work(async () => { await context.call('bot_remember', { botId: bot.id, content }); await done('Remembered'); });
  } else if (form.matches('.bots-rule')) {
    const pattern = text('pattern'); if (!pattern) return;
    void context.work(async () => { await context.call('bot_rule_add', { botId: bot.id, pattern, decision: text('decision') }); await done('Rule added'); });
  } else if (form.matches('.bots-schedule')) {
    const kind = text('kind') as Schedule['kind'];
    const runAt = kind === 'once' ? new Date(text('runAt')).getTime() : null;
    if (kind === 'once' && !Number.isFinite(runAt)) { context.notify('Choose when it should run.'); return; }
    const input = { title: text('title'), prompt: text('prompt'), kind, intervalMinutes: kind === 'interval' ? Number(text('intervalMinutes')) : null, timeOfDay: kind === 'daily' || kind === 'weekdays' ? text('timeOfDay') : null, runAt };
    void context.work(async () => { await context.call('bot_schedule_create', { botId: bot.id, input }); await done('Schedule added'); });
  } else connectSubmit(form, context);
}
