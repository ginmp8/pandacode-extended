/* Bot Skills discovery (issue #266): shows harness skills already installed for the bot's
 * provider (same scan as Settings → Tools → Skills), classifies them against the library,
 * and links one into the library explicitly without copying the package or accepting a path
 * from the client. Pure helpers are exported for Node tests. */
import { escape, icon } from './dom.ts';
import { harnessName } from './skill-manager-model.ts';
import { errorText } from './error-text.ts';
import type { Bot } from './bots.ts';
import type { PanelContext } from './bots-panels.ts';

export type DiscoveredStatus = 'available' | 'linked' | 'assigned' | 'disabled' | 'quarantined' | 'unresolved' | 'changed' | 'collision';
export interface DiscoveredSkill {
  name: string;
  description: string;
  harness: string;
  scope: 'user' | 'project';
  projectId?: string;
  location: string;
  libraryId?: string;
  status: DiscoveredStatus;
  reason?: string;
}
export interface LibrarySkillRow { id: string; name: string; description: string; }

const STATUS_LABELS: Record<DiscoveredStatus, string> = {
  available: 'Available',
  linked: 'Linked in library',
  assigned: 'Assigned',
  disabled: 'Off in Settings',
  quarantined: 'Quarantined',
  unresolved: 'Unresolved',
  changed: 'Changed since linking',
  collision: 'Name conflict',
};

export function statusLabel(status: string): string {
  return STATUS_LABELS[status as DiscoveredStatus] ?? status;
}

export type StatusTone = 'ready' | 'warn' | 'danger' | '';
export function statusTone(status: string): StatusTone {
  switch (status) {
    case 'available':
    case 'linked':
    case 'assigned': return 'ready';
    case 'disabled':
    case 'changed': return 'warn';
    case 'quarantined':
    case 'unresolved':
    case 'collision': return 'danger';
    default: return '';
  }
}

/** Only available skills and existing same-folder links can be linked/assigned by the button. */
export function canLink(status: string): boolean {
  return status === 'available' || status === 'linked';
}

/** Mirrors `skills::slug` in src-tauri/src/skills.rs. */
export function skillSlug(name: string): string {
  let out = '';
  for (const c of name.trim().toLowerCase()) {
    if (/[a-z0-9]/.test(c)) out += c;
    else if (!out.endsWith('-') && out.length) out += '-';
  }
  return out.replace(/-+$/, '').slice(0, 64);
}

/** Library rows for the curated list: existing library skills plus linked/assigned discovered
 * skills (deduplicated by id) so a linked skill is checkable in preview and native refreshes. */
export function mergeDiscovered(
  _bot: Pick<Bot, 'skills'>,
  librarySkills: readonly LibrarySkillRow[],
  discovered: readonly DiscoveredSkill[],
): LibrarySkillRow[] {
  const rows: LibrarySkillRow[] = [];
  const seen = new Set<string>();
  for (const skill of librarySkills) {
    if (seen.has(skill.id)) continue;
    seen.add(skill.id);
    rows.push({ id: skill.id, name: skill.name, description: skill.description });
  }
  for (const candidate of discovered) {
    if (candidate.status !== 'linked' && candidate.status !== 'assigned') continue;
    const id = candidate.libraryId ?? skillSlug(candidate.name);
    if (!id || seen.has(id)) continue;
    seen.add(id);
    rows.push({
      id,
      name: candidate.name,
      description: candidate.description || `Linked from ${candidate.scope} skills`,
    });
  }
  return rows;
}

/** Exact IPC arguments for `bot_link_discovered_skill`; never includes a filesystem path. */
export function linkArgs(botId: string, candidate: Pick<DiscoveredSkill, 'name' | 'scope' | 'projectId'>): Record<string, string> {
  const args: Record<string, string> = { botId, name: candidate.name, scope: candidate.scope };
  if (candidate.projectId) args.projectId = candidate.projectId;
  return args;
}

interface DiscoveredState {
  key: string;
  status: 'loading' | 'ready' | 'error';
  items: DiscoveredSkill[];
  error?: string;
}
let discoveredState: DiscoveredState | null = null;
let discoveredGeneration = 0;

function discoveryKey(bot: Pick<Bot, 'id' | 'provider' | 'projectId'>): string {
  return `${bot.id}\u0000${bot.provider}\u0000${bot.projectId}`;
}

export function invalidateDiscovered(): void {
  discoveredGeneration += 1;
  discoveredState = null;
}

/** Discovered candidates currently ready for this bot (empty while loading or for another bot). */
export function discoveredSkills(detail: Pick<{ bot: Bot }, 'bot'>): DiscoveredSkill[] {
  const key = discoveryKey(detail.bot);
  return discoveredState?.key === key && discoveredState.status === 'ready' ? discoveredState.items : [];
}

function ensureDiscovered(detail: Pick<{ bot: Bot }, 'bot'>, context: PanelContext): void {
  const key = discoveryKey(detail.bot);
  if (discoveredState?.key === key) return;
  const generation = ++discoveredGeneration;
  discoveredState = { key, status: 'loading', items: [] };
  void context.call<DiscoveredSkill[]>('bot_discovered_skills', {
    botId: detail.bot.id,
    projectId: detail.bot.projectId,
  }).then(items => {
    if (discoveredGeneration !== generation || discoveredState?.key !== key) return;
    discoveredState = { key, status: 'ready', items: Array.isArray(items) ? items : [] };
    context.rerender();
  }).catch(cause => {
    if (discoveredGeneration !== generation || discoveredState?.key !== key) return;
    discoveredState = { key, status: 'error', items: [], error: errorText(cause) };
    context.rerender();
  });
}

/** The "Discovered in <harness>" section, rendered below the curated library list. */
export function renderHarnessSkills(detail: Pick<{ bot: Bot }, 'bot'>, context: PanelContext): string {
  ensureDiscovered(detail, context);
  const key = discoveryKey(detail.bot);
  if (discoveredState?.key !== key || discoveredState.status !== 'ready') return '';
  const items = discoveredState.items;
  if (!items.length) return '';
  const harness = harnessName(items[0]?.harness ?? detail.bot.provider);
  const heading = `Discovered in ${harness}`;
  const rows = items.map(candidate => {
    const tone = statusTone(candidate.status);
    const iconName = tone === 'ready' ? 'check' : tone === 'warn' || tone === 'danger' ? 'alert' : 'info';
    const eligible = canLink(candidate.status);
    const reason = candidate.reason?.trim() || '';
    const provenance = `${candidate.scope === 'project' ? 'Project skills' : 'User skills'} · ${harnessName(candidate.harness)}`;
    const title = eligible ? `Link ${candidate.name} to bot` : reason || statusLabel(candidate.status);
    return `<li data-bot-discovered="${escape(candidate.name)}" data-bot-discovered-scope="${escape(candidate.scope)}" data-bot-status="${escape(candidate.status)}">
      <span class="bots-item-main"><b>${escape(candidate.name)}</b><small>${escape(provenance)}</small>${reason ? `<small class="bot-harness-reason">${escape(reason)}</small>` : ''}</span>
      <span class="bot-harness-status"><span class="bot-harness-status-icon" data-state-tone="${escape(tone)}" aria-hidden="true">${icon(iconName)}</span>${escape(statusLabel(candidate.status))}</span>
      <button type="button" class="secondary-button" data-bot-link-skill="${escape(candidate.name)}" data-bot-link-scope="${escape(candidate.scope)}" ${eligible ? '' : 'disabled'} title="${escape(title)}">Link to bot</button>
    </li>`;
  }).join('');
  return `<section class="bot-harness-skills" aria-label="${escape(heading)}">
    <h4>${escape(heading)}</h4>
    <p class="bots-empty-note">Installed for ${escape(harness)}. Linking references the folder in the bot library; nothing is copied or switched on automatically.</p>
    <ul class="bots-items bots-harness-list">${rows}</ul>
  </section>`;
}

/** Panel click hook for `[data-bot-link-skill]`. Returns true when it handled the click. */
export function linkDiscoveredClick(target: HTMLElement, context: PanelContext): boolean {
  const button = target.closest<HTMLElement>('[data-bot-link-skill]');
  if (!button) return false;
  const detail = context.detail();
  if (!detail) return true;
  const name = button.dataset.botLinkSkill ?? '';
  const scope = button.dataset.botLinkScope ?? '';
  const candidate = discoveredState?.items.find(item => item.name === name && item.scope === scope);
  if (!candidate) {
    context.notify('That skill is no longer listed. Refresh Skills and try again.');
    return true;
  }
  if (!canLink(candidate.status)) {
    context.notify(candidate.reason ?? statusLabel(candidate.status));
    return true;
  }
  const botId = detail.bot.id;
  void context.work(async () => {
    invalidateDiscovered();
    await context.call('bot_link_discovered_skill', linkArgs(botId, candidate));
    context.notify(`Linked ${candidate.name}`);
    await context.reload();
  });
  return true;
}

/** Panel checkbox hook: invalidates discovery before the existing capabilities save persists. */
export function discoveredSkillChange(target: HTMLElement, save: () => void): boolean {
  const dataset = (target as HTMLInputElement).dataset;
  if (dataset.botSkill === undefined && dataset.botMcp === undefined) return false;
  invalidateDiscovered();
  save();
  return true;
}
