import type { Bot } from './bots';
import type { CouncilCriterion } from './architect-types';
import { nativeCouncilScore } from './council';
import { FILE_CHECK_FIELDS, fileCheckLens, readFileCheck, readCriterionDescription } from './council-criteria-editor';
import { botAvatarHtml } from './bot-avatars';
import { escape, icon, markdown } from './dom';
import { bindFileLinkContext, type FileLinkContext } from './file-links';
import { WORKING_LABELS } from './bot-thread';

export interface SharedChannelSummary {
  id: string;
  name: string;
  memberIds: string[];
  leadBotId: string | null;
  archived: boolean;
  updatedAt: number;
}
export interface SharedChannelMessage {
  id: string;
  kind: 'user' | 'reply' | 'assigned' | 'bot_post' | 'bot_request' | 'direct_delegation';
  authorBotId: string | null;
  recipientIds?: string[];
  text: string;
  status: 'Queued' | 'In progress' | 'Completed' | 'Failed' | 'Stopped' | null;
  createdAt: number;
  council?: ChannelCouncilView;
}
export interface ChannelCouncilView {
  cycleId: string;
  sessionId: string;
  state: string;
  round: number;
  target: number;
  lowest: number | null;
  artifactRevision: string;
  acceptanceRevision?: string;
  notice?: string | null;
  reviewers: {
    botId: string | null; name: string; lens: string; round: number; score: number | null;
    skills?: {
      id: string; status: string; sha256?: string | null; sourceKind?: string | null;
      sourceRef?: string | null; sourceCommit?: string | null; required: boolean;
      nativeRetrieval: boolean; nativeCheckVerified: boolean; correctiveAction?: string | null;
    }[];
  }[];
  followupStatus?: string | null;
  followupUrl?: string | null;
  followupError?: string | null;
  acceptanceReason?: string | null;
  acceptedBy?: string | null;
}
export interface SharedChannelDetail extends SharedChannelSummary {
  messages: SharedChannelMessage[];
  activeBotIds: string[];
  /** Older history exists beyond the latest page returned. */
  hasMore?: boolean;
  /** Local projection only: the latest native detail could not be confirmed. */
  councilEvidenceUnavailable?: boolean;
}
export interface SharedChannelUiOptions {
  call<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  bots: Bot[];
  modal(title: string, body: string, cls?: string): HTMLDialogElement;
  closeModal(): void;
  changed(): Promise<void>;
  openChannel(channelId: string): void;
  notify(text: string): void;
}

/** Distinguishes an invalid native Channel payload from other refresh failures. */
export class SharedChannelIdentityError extends Error {}

export function withoutSharedChannelCouncilEvidence(detail: SharedChannelDetail): SharedChannelDetail {
  return { ...detail, councilEvidenceUnavailable: true,
    messages: detail.messages.map(message => message.council ? { ...message, council: undefined } : message) };
}

/** Bind native detail responses to the requested Channel before rendering or editing. */
export async function readSharedChannelDetail(call: SharedChannelUiOptions['call'], channelId: string, limit?: number): Promise<SharedChannelDetail> {
  const detail = await call<SharedChannelDetail>('bot_shared_channel_detail', { channelId, ...(limit === undefined ? {} : { limit }) });
  if (detail?.id !== channelId) throw new SharedChannelIdentityError('Channel details do not match the requested channel.');
  const ids = new Set<string>();
  if (!Array.isArray(detail.messages) || detail.messages.some(message => {
    if (typeof message?.id !== 'string' || !message.id.trim() || ids.has(message.id)) return true;
    ids.add(message.id);
    return false;
  })) throw new SharedChannelIdentityError('Channel details contain invalid or duplicate message identities.');
  return detail;
}

const channelName = (name: string) => `#${name.replace(/^#+/, '')}`;

function faces(ids: string[], bots: Bot[], cls = ''): string {
  const members = ids.map(id => bots.find(bot => bot.id === id)).filter((bot): bot is Bot => Boolean(bot));
  if (!members.length) return `<span class="bc-empty-face" aria-hidden="true">${icon('bot')}</span>`;
  const shown = members.length > 4 ? members.slice(0, 3) : members;
  return `<span class="bc-faces ${cls}" aria-label="${escape(members.map(bot => bot.name).join(', '))}">${shown.map(bot => botAvatarHtml(bot.avatar, bot.name, 'bc-face', bot.color)).join('')}${members.length > 4 ? `<span class="bc-face-count">+${members.length - 3}</span>` : ''}</span>`;
}

export function channelFaceCluster(ids: string[], bots: Bot[]): string { return faces(ids, bots, 'bc-cluster'); }

export function createChannelBody(bots: Bot[]): string {
  return `<form class="bc-create-form"><p class="dialog-description">A shared conversation for a small group of bots.</p>
    <label class="field-label" for="bc-new-name">Channel name</label><input id="bc-new-name" name="name" type="text" maxlength="48" autocomplete="off" required placeholder="e.g. launch">
    <fieldset class="bc-member-list"><legend>Bots</legend>${bots.map(bot => `<label><input type="checkbox" name="member" value="${escape(bot.id)}">${botAvatarHtml(bot.avatar, bot.name, 'bc-pick-face', bot.color)}<span>${escape(bot.name)}</span></label>`).join('')}</fieldset>
    <div class="dialog-footer"><button type="button" class="secondary-button" data-shared-action="cancel">Cancel</button><button type="submit" class="primary-button">Create channel</button></div></form>`;
}

export function openCreateChannel(options: SharedChannelUiOptions): void {
  const dialog = options.modal('New channel', createChannelBody(options.bots), 'bot-shared-dialog');
  const form = dialog.querySelector<HTMLFormElement>('.bc-create-form')!;
  const submit = form.querySelector<HTMLButtonElement>('button[type="submit"]')!;
  let created = false;
  form.addEventListener('submit', event => {
    event.preventDefault();
    event.stopPropagation();
    if (!dialog.open || !form.isConnected || submit.disabled) return;
    const data = new FormData(form), name = String(data.get('name') ?? '').trim().replace(/^#+/, '');
    if (!name) return;
    const memberIds = [...form.querySelectorAll<HTMLInputElement>('input[name=member]:checked')].map(input => input.value);
    submit.disabled = true;
    void options.call<SharedChannelSummary>('bot_shared_channel_create', { name, memberIds }).then(async channel => {
      // A successful native create must not be retried just because the sidebar refresh fails.
      created = true;
      await options.changed();
      // A departed create dialog cannot close or navigate away from newer user intent.
      if (dialog.open && form.isConnected) {
        options.closeModal();
        options.openChannel(channel.id);
      }
    }).catch(error => options.notify(created
      ? 'Channel was created, but the channel list could not be refreshed. Close this dialog to continue.'
      : error instanceof Error ? error.message : String(error)))
      .finally(() => { if (!created && submit.isConnected) submit.disabled = false; });
  });
  dialog.querySelector('[data-shared-action="cancel"]')?.addEventListener('click', options.closeModal);
}

function canAcceptCouncil(message: SharedChannelMessage): boolean {
  const council = message.council;
  return (message.kind === 'assigned' || message.kind === 'direct_delegation')
    && Boolean(council?.acceptanceRevision && council.round > 0
      && ['Limit reached', 'Needs correction', 'Inconclusive'].includes(council.state)
      && message.status !== 'Stopped' && message.status !== 'Failed');
}

/** A visible exception is valid only for the current, unambiguous native delivery revision. */
export function sharedChannelCouncilAcceptanceIsCurrent(detail: SharedChannelDetail, deliveryId: string, revision: string): boolean {
  if (detail.archived || detail.councilEvidenceUnavailable || !deliveryId || !revision) return false;
  const matches = detail.messages.filter(message => message.id === deliveryId);
  return matches.length === 1 && canAcceptCouncil(matches[0]) && matches[0].council?.acceptanceRevision === revision;
}

function messageHtml(message: SharedChannelMessage, bots: Bot[], allowAcceptance: boolean): string {
  if (message.kind === 'assigned' || message.kind === 'direct_delegation') {
    const bot = bots.find(item => item.id === message.authorBotId);
    const description = message.kind === "direct_delegation"
      ? `${bot?.name ?? "Bot"}: ${message.text}` : `Assigned to ${bot?.name ?? "bot"}`;
    const council = message.council;
    const lowest = nativeCouncilScore(council?.lowest);
    // Show only provenance safe for a channel: no local materialization paths,
    // private reviewer instructions or credentials. Details remain accessible
    // by keyboard/assistive technology without a second Customize registry.
    const reviewerSummary = council?.reviewers.map(reviewer => {
      const skills = reviewer.skills ?? [];
      const receipts = skills.map(skill => [
        skill.id, skill.status, skill.sha256 ? `SHA-256 ${skill.sha256}` : '',
        skill.sourceKind ?? '', skill.sourceRef ?? '', skill.sourceCommit ?? '',
        skill.nativeRetrieval ? 'retrieval recorded' : 'retrieval not verified',
        skill.nativeCheckVerified ? 'native check verified' : 'native check not verified',
        skill.correctiveAction ?? '',
      ].filter(Boolean).join(' · '));
      const skillNote = receipts.length
        ? ` <span class="bc-council-skill-receipts" role="note" tabindex="0" aria-label="${escape(receipts.join('; '))}" title="${escape(receipts.join('; '))}">Skills: ${skills.length}</span>`
        : '';
      const score = nativeCouncilScore(reviewer.score);
      return `${escape(reviewer.name)} (${escape(reviewer.lens ?? 'review')})${score === null ? '' : ` ${score.toFixed(1)}`}${skillNote}`;
    }).join(' · ') ?? '';
    const verdict = council ? `<span class="bc-council-summary" aria-label="Delivery Council status"><strong>Council: ${escape(council.state)}</strong>${council.round ? ` · round ${council.round}` : ''}${lowest !== null ? ` · lowest ${lowest.toFixed(1)}/10` : ''}<span class="bc-council-reviewers">${reviewerSummary}</span>${council.notice ? `<span class="bc-council-notice">${escape(council.notice)}</span>` : ''}${council.acceptanceReason ? `<span class="bc-council-acceptance">Accepted by local user: ${escape(council.acceptanceReason)}</span>` : ''}${council.followupStatus ? `<span class="bc-council-followup">GitHub follow-up: ${escape(council.followupStatus)}${council.followupError ? ` · ${escape(council.followupError)}` : ''}${council.followupUrl?.startsWith('https://github.com/') ? ` · <a href="${escape(council.followupUrl)}" target="_blank" rel="noopener noreferrer">Open issue</a>` : ''}</span>` : ''}${council.sessionId ? `<button type="button" class="secondary-button bc-council-report" data-action="channel-council-report" data-session-id="${escape(council.sessionId)}">View Council report</button><button type="button" class="secondary-button bc-council-report" data-action="channel-council-inspect" data-delivery-id="${escape(message.id)}">Inspect Council evidence</button>` : ''}${allowAcceptance && canAcceptCouncil(message) && council.acceptanceRevision ? `<button type="button" class="secondary-button" data-action="channel-council-accept" data-delivery-id="${escape(message.id)}" data-acceptance-revision="${escape(council.acceptanceRevision)}">Accept with reason</button>` : ''}</span>` : '';
    // A revision/cycle can change while the visible verdict stays identical.
    // Bind row retention to the native review identity, not just visible text.
    const councilIdentity = council ? ` data-council-cycle-id="${escape(council.cycleId)}" data-council-artifact-revision="${escape(council.artifactRevision)}"` : '';
    return `<div class="bc-assigned" role="note" data-message-id="${escape(message.id)}"${councilIdentity}><span>${escape(description)}</span>${message.status ? `<small>${escape(message.status)}</small>` : ""}${verdict}</div>`;
  }
  const bot = message.authorBotId ? bots.find(item => item.id === message.authorBotId) : undefined;
  const name = bot?.name ?? (message.kind === 'user' ? 'You' : 'Bot');
  const targets = (message.recipientIds ?? []).map(id => bots.find(item => item.id === id)?.name ?? 'Bot');
  const label = message.kind === 'bot_request' ? `Requested ${targets.join(' and ')}`
    : message.kind === 'bot_post' ? 'Channel update' : '';
  const marker = message.kind === 'bot_request' ? `<small class="bc-message-status">${escape([label, message.status].filter(Boolean).join(' · '))}</small>`
    : label ? `<small class="bc-message-status">${escape(label)}</small>`
    : message.status === 'Failed' || message.status === 'Stopped' ? `<small class="bc-message-status">${escape(message.status)}</small>` : '';
  return `<article class="bc-message ${message.kind === 'user' ? 'from-user' : 'from-bot'}" data-message-id="${escape(message.id)}" ${bot?.color ? `style="--bot-color:${escape(bot.color)}"` : ''}>
    ${bot ? botAvatarHtml(bot.avatar, bot.name, 'bc-message-avatar', bot.color) : ''}<div class="bc-message-main"><header><strong>${escape(name)}</strong>${marker}</header><div class="bc-message-text" data-message-id="${escape(message.id)}"></div></div></article>`;
}

function workingHtml(channel: SharedChannelDetail, bots: Bot[]): string {
  const ids = channel.activeBotIds;
  if (!ids.length) return '';
  const names = ids.map(id => bots.find(bot => bot.id === id)?.name).filter(Boolean) as string[];
  const label = names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names.at(-1)} are working` : `${names[0] ?? 'A bot'} is working`;
  return `<div class="bc-working bot-working" data-shimmer><span class="bc-working-faces">${faces(ids, bots)}</span><span class="bot-working-label">${escape(WORKING_LABELS[0])}</span><span class="bc-working-status sr-only" role="status">${escape(label)}</span></div>`;
}

export function sharedChannelThreadHtml(channel: SharedChannelDetail, bots: Bot[]): string {
  const members = channel.memberIds.map(id => bots.find(bot => bot.id === id)).filter((bot): bot is Bot => Boolean(bot));
  const empty = channel.messages.length === 0;
  // A delivery/message ID is the authority binding for every inspection and
  // exception action. An ambiguous snapshot must not render either payload or
  // expose controls that could resolve to the other row's native delivery.
  const counts = new Map<string, number>();
  for (const message of channel.messages) {
    counts.set(message.id, (counts.get(message.id) ?? 0) + 1);
  }
  const messages = channel.messages.map(message => {
    if (typeof message.id === 'string' && message.id.trim() && counts.get(message.id) === 1) return messageHtml(message, bots, !channel.archived && !channel.councilEvidenceUnavailable);
    return `<article class="bc-message" data-message-id="${escape(message.id)}"><div class="bc-message-main"><div role="status">Channel message unavailable: ambiguous native message identity.</div></div></article>`;
  }).join('');
  return `<section class="bc-channel" data-channel-id="${escape(channel.id)}">
    <header class="bc-header"><span class="bc-title">${channelFaceCluster(channel.memberIds, bots)}<span class="bc-member-names">${escape(members.map(bot => bot.name).join(', ') || 'No members')}</span></span>${channel.archived ? '' : `<button type="button" class="icon-button bc-settings" data-action="shared-channel-settings" aria-label="Channel settings">${icon('settings')}</button>`}</header>
    ${channel.archived ? '<div class="bc-archived" role="status">Deleted channel. Preview only.</div>' : ''}
    <div class="bc-history" aria-label="Channel messages">${channel.councilEvidenceUnavailable ? '<p class="bc-council-notice" role="status">Council evidence unavailable: native Channel detail could not be confirmed. Refresh to inspect or accept a review.</p>' : ''}${channel.hasMore ? '<button type="button" class="secondary-button bc-earlier" data-shared-action="earlier">Show earlier messages</button>' : ''}${empty ? `<div class="bc-empty">${channelFaceCluster([], bots)}<p>${members.length ? 'No messages yet. @mention a bot or write to the lead.' : 'Add bots in channel settings to start work.'}</p></div>` : messages}${workingHtml(channel, bots)}</div>
  </section>`;
}

/** Refresh native history without detaching an unchanged Channel settings control. */
export function replaceSharedChannelThread(transcript: HTMLElement, markup: string, retainMessage?: (old: HTMLElement, next: HTMLElement) => boolean): void {
  const template = document.createElement('template');
  template.innerHTML = markup;
  const current = transcript.querySelector<HTMLElement>(':scope > .bc-channel');
  const next = template.content.querySelector<HTMLElement>('.bc-channel');
  const currentHeader = current?.querySelector<HTMLElement>(':scope > .bc-header');
  const nextHeader = next?.querySelector<HTMLElement>(':scope > .bc-header');
  if (current && next && currentHeader && nextHeader
    && current.dataset.channelId === next.dataset.channelId
    && currentHeader.outerHTML === nextHeader.outerHTML) {
    const currentHistory = current.querySelector<HTMLElement>(':scope > .bc-history');
    const nextHistory = next.querySelector<HTMLElement>(':scope > .bc-history');
    // Retain unchanged, uniquely identified delivery rows even before a
    // control receives focus. A refresh must not break an in-flight click
    // on one delivery merely because another delivery is focused.
    if (currentHistory && nextHistory
      && current.childElementCount === 2 && next.childElementCount === 2
      && currentHistory.cloneNode(false).isEqualNode(nextHistory.cloneNode(false))) {
      const byId = (history: HTMLElement) => {
        const rows = new Map<string, HTMLElement[]>();
        for (const row of history.querySelectorAll<HTMLElement>(':scope > [data-message-id]')) {
          const id = row.dataset.messageId!;
          const matches = rows.get(id) ?? [];
          matches.push(row);
          rows.set(id, matches);
        }
        return rows;
      };
      const oldRows = byId(currentHistory), newRows = byId(nextHistory);
      const retained = new Set<Node>();
      const desired = [...nextHistory.childNodes].map(node => {
        if (!(node instanceof HTMLElement) || !node.matches('[data-message-id]')) return node;
        const id = node.dataset.messageId!;
        const old = oldRows.get(id);
        if (id && old?.length === 1 && newRows.get(id)?.length === 1
          && (node.matches('.bc-assigned') ? old[0].outerHTML === node.outerHTML
            : node.matches('.bc-message') && old[0].matches('.bc-message') && retainMessage?.(old[0], node))) {
          retained.add(old[0]);
          return old[0];
        }
        return node;
      });
      // Remove stale/ambiguous rows first. Avoid moving retained rows when
      // their order is unchanged, so focused and pointer targets stay live.
      for (const node of [...currentHistory.childNodes]) {
        if (!retained.has(node)) node.remove();
      }
      let cursor = currentHistory.firstChild;
      for (const node of desired) {
        if (node === cursor) cursor = cursor.nextSibling;
        else currentHistory.insertBefore(node, cursor);
      }
      return;
    }
    // Keep the live settings button connected, including an in-flight click.
    // The history and archive notice still come from the latest native detail.
    while (currentHeader.nextSibling) currentHeader.nextSibling.remove();
    while (nextHeader.nextSibling) current.append(nextHeader.nextSibling);
    return;
  }
  transcript.replaceChildren(template.content);
}

// Scope reuse to the live Channel row, its native source and its workspace authority.
const channelMarkdownRows = new WeakMap<HTMLElement, { key: string; shell: string }>();
export function renderSharedChannelThread(transcript: HTMLElement, channel: SharedChannelDetail, bots: Bot[], context: FileLinkContext | undefined, onError: (error: unknown) => void): void {
  const messages = new Map<string, SharedChannelMessage>();
  for (const message of channel.messages) if (!messages.has(message.id)) messages.set(message.id, message);
  const scope = JSON.stringify([channel.id, channel.memberIds, channel.leadBotId, channel.archived, context?.projectId, context?.sessionId]);
  const keyFor = (message: SharedChannelMessage) => JSON.stringify([scope, message.kind, message.authorBotId, message.recipientIds, message.createdAt, message.status, message.text]);
  replaceSharedChannelThread(transcript, sharedChannelThreadHtml(channel, bots), (old, next) => {
    const previous = channelMarkdownRows.get(old);
    const message = messages.get(next.dataset.messageId!);
    return Boolean(previous && message && previous.key === keyFor(message) && previous.shell === next.outerHTML);
  });
  for (const row of transcript.querySelectorAll<HTMLElement>('.bc-history > .bc-message[data-message-id]')) {
    if (channelMarkdownRows.has(row)) continue;
    const message = messages.get(row.dataset.messageId!);
    const target = row.querySelector<HTMLElement>('.bc-message-text');
    if (!message || !target) continue;
    const snapshot = { key: keyFor(message), shell: row.outerHTML };
    channelMarkdownRows.set(row, snapshot);
    bindFileLinkContext(target, context);
    void markdown(target, message.text, transcript).catch(error => {
      if (channelMarkdownRows.get(row) === snapshot) channelMarkdownRows.delete(row);
      onError(error);
    });
  }
}

export function sharedChannelActionsHtml(channel: SharedChannelDetail, bots: Bot[]): string {
  if (channel.archived) return `<div class="bc-channel-actions" data-channel-id="${escape(channel.id)}"><span role="status">Deleted channel · preview only</span></div>`;
  // A stopped or failed post can run again; the thread above already says who is working.
  const stopped = [...channel.messages].reverse().find(message => (message.status === 'Stopped' || message.status === 'Failed') && message.kind === 'user');
  const members = channel.memberIds.map(id => bots.find(bot => bot.id === id)).filter((bot): bot is Bot => Boolean(bot));
  const queued = channel.messages.filter(message => message.kind === 'assigned' && message.status === 'Queued').map(message => message.authorBotId ?? '');
  const busyIds = [...new Set([...channel.activeBotIds, ...queued])];
  const busy = busyIds.map(id => bots.find(bot => bot.id === id)?.name ?? 'bot');
  const stop = busy.length ? `<button type="button" class="secondary-button" data-shared-action="stop" data-stop-bots="${escape(JSON.stringify(busyIds))}">${escape(`Stop ${busy.length > 1 ? `${busy.slice(0, -1).join(', ')} and ${busy.at(-1)}` : busy[0]}`)}</button>` : '';
  const stoppedRow = stopped && members.length ? `<span>${stopped.status === 'Failed' ? 'This message failed.' : 'This message stopped.'}</span><button type="button" class="secondary-button" data-shared-action="continue" data-message="${escape(stopped.id)}">Continue</button><button type="button" class="secondary-button" data-shared-action="reassign-toggle" aria-expanded="false">Reassign ${icon('down')}</button><div class="bc-reassign-menu" hidden>${members.map(bot => `<button type="button" data-shared-action="reassign" data-message="${escape(stopped.id)}" data-bot="${escape(bot.id)}">${botAvatarHtml(bot.avatar, bot.name, 'bc-pick-face', bot.color)}${escape(bot.name)}</button>`).join('')}</div>` : '';
  return stop || stoppedRow ? `<div class="bc-channel-actions" data-channel-id="${escape(channel.id)}" role="group" aria-label="Channel activity">${stop}${stoppedRow}</div>` : '';
}


/** Retain a live Reassign menu when only the independent Stop action changes. */
export function replaceSharedChannelActions(composerArea: HTMLElement, composer: HTMLFormElement, previousMarkup: string, nextMarkup: string): void {
  const live = composerArea.querySelector<HTMLElement>(':scope > .bc-channel-actions');
  const parse = (markup: string): HTMLElement | null => {
    const template = document.createElement('template');
    template.innerHTML = markup;
    return template.content.querySelector<HTMLElement>('.bc-channel-actions');
  };
  const previous = parse(previousMarkup);
  const next = parse(nextMarkup);
  if (live && previous && next) {
    const stopSelector = ':scope > [data-shared-action="stop"]';
    const previousStop = previous.querySelector<HTMLElement>(stopSelector);
    const nextStop = next.querySelector<HTMLElement>(stopSelector);
    const currentStop = live.querySelector<HTMLElement>(stopSelector);
    if (previous.querySelector('.bc-reassign-menu') && next.querySelector('.bc-reassign-menu')) {
      previousStop?.remove();
      nextStop?.remove();
      // Compare the generated stopped-message identity, status and entire roster,
      // not the live menu's transient expanded/focused state.
      if (previous.outerHTML === next.outerHTML) {
        if (currentStop && nextStop) {
          if (currentStop.outerHTML !== nextStop.outerHTML) currentStop.replaceWith(nextStop);
        } else if (currentStop) currentStop.remove();
        else if (nextStop) live.prepend(nextStop);
        return;
      }
    }
    // A new failed/stopped delivery must replace its old Continue/Reassign
    // controls, but not an independent Stop action with the same native targets.
    // The generated button includes the exact bot IDs, not only their names.
    if (currentStop && previousStop && nextStop
      && currentStop.outerHTML === previousStop.outerHTML
      && previousStop.outerHTML === nextStop.outerHTML) {
      for (const node of [...live.childNodes]) if (node !== currentStop) node.remove();
      for (const node of [...next.childNodes]) if (node !== nextStop) live.append(node);
      return;
    }
  }
  live?.remove();
  composer.insertAdjacentHTML('beforebegin', nextMarkup);
}

/** A Council form rebuild must not detach unchanged, same-Channel activity controls. */
export function replaceSharedChannelComposer(composerArea: HTMLElement, oldForm: HTMLFormElement | null,
  channelId: string, previousActionsMarkup: string | undefined, actionsMarkup: string, formMarkup: string): void {
  if (oldForm?.parentElement === composerArea && oldForm.dataset.channelId === channelId
    && previousActionsMarkup !== undefined && formMarkup) {
    if (previousActionsMarkup !== actionsMarkup) {
      replaceSharedChannelActions(composerArea, oldForm, previousActionsMarkup, actionsMarkup);
    }
    oldForm.outerHTML = formMarkup;
    return;
  }
  // A different Channel or unavailable composer cannot inherit an open menu.
  composerArea.innerHTML = actionsMarkup + formMarkup;
}

/** Keep the manual criterion draft separate from an explicitly selected native check. */
function syncSharedChannelFileCheckFields(row: HTMLElement, inactive: boolean): void {
  const kind = row.querySelector<HTMLSelectElement>('[data-file-check-kind]')!;
  const path = row.querySelector<HTMLInputElement>('[data-file-check-path]')!;
  const sha = row.querySelector<HTMLInputElement>('[data-file-check-sha]')!;
  const fragment = row.querySelector<HTMLTextAreaElement>('[data-file-check-text]')!;
  const lens = row.querySelector<HTMLInputElement>('input[name="councilCriterionLens"]')!;
  const evidence = row.querySelector<HTMLInputElement>('input[name="councilCriterionEvidence"]')!;
  const preview = row.querySelector<HTMLElement>('[data-channel-file-check-preview]')!;
  const active = kind.value !== '';
  kind.disabled = inactive;
  row.querySelector<HTMLElement>('[data-file-check-fields]')!.hidden = !active;
  row.querySelector<HTMLElement>('[data-file-check-sha-field]')!.hidden = kind.value !== 'reviewed_file_sha256';
  row.querySelector<HTMLElement>('[data-file-check-text-field]')!.hidden = kind.value !== 'reviewed_file_text_contains';
  path.disabled = inactive || !active;
  sha.disabled = inactive || kind.value !== 'reviewed_file_sha256';
  fragment.disabled = inactive || kind.value !== 'reviewed_file_text_contains';
  for (const manual of [lens, evidence]) {
    manual.disabled = inactive || active;
    manual.closest('label')!.hidden = active;
  }
  preview.hidden = !active;
  preview.textContent = active ? `${fileCheckLens(kind.value, path.value)} (required native evidence)` : '';
}

/** Read the actual task criteria; native evidence is never an execution grant. */
export function readSharedChannelCriteria(form: HTMLFormElement): CouncilCriterion[] {
  return [...form.querySelectorAll<HTMLElement>('[data-council-criterion-row]')].map(row => {
    const nativeEvidence = readFileCheck(row);
    const lens = nativeEvidence && 'path' in nativeEvidence
      ? fileCheckLens(nativeEvidence.kind, nativeEvidence.path)
      : row.querySelector<HTMLInputElement>('input[name="councilCriterionLens"]')?.value.trim() ?? '';
    const description = readCriterionDescription(row.querySelector<HTMLInputElement>('input[name="councilCriterionDescription"]')?.value ?? '');
    return {
      id: row.querySelector<HTMLInputElement>('input[name="councilCriterionId"]')?.value.trim() ?? '',
      lens,
      target: Number(row.querySelector<HTMLInputElement>('input[name="councilCriterionTarget"]')?.value ?? NaN),
      required: true,
      evidenceRequired: Boolean(nativeEvidence) || (row.querySelector<HTMLInputElement>('input[name="councilCriterionEvidence"]')?.checked ?? false),
      ...(description ? { description } : {}),
      ...(nativeEvidence ? { nativeEvidence } : {}),
    };
  });
}

/** Preserve unsent, per-message Council inputs across a channel refresh only. */
export function restoreSharedChannelCouncilInputs(previous: HTMLFormElement | null, next: HTMLFormElement | null): void {
  if (!previous || !next || previous.dataset.channelId !== next.dataset.channelId) return;
  // A refresh rebuilds the form: recreate every criterion row before restoring
  // values, so distinct user-required lenses cannot collapse into the first row.
  const previousRows = previous.querySelectorAll<HTMLElement>('[data-council-criterion-row]');
  const newRows = next.querySelector<HTMLElement>('.bc-council-criterion-rows');
  const template = newRows?.querySelector<HTMLElement>('[data-council-criterion-row]');
  if (newRows && template) {
    for (let i = 1; i < Math.min(previousRows.length, 8); i++) {
      newRows.append(template.cloneNode(true));
    }
  }
  // A refreshed membership roster may no longer contain a selected reviewer.
  // Never silently submit a smaller (but still valid) Council on the user's behalf.
  const nextReviewerIds = new Set([...next.querySelectorAll<HTMLInputElement>('input[name="councilReviewer"]')].map(input => input.value));
  // Track dormant selections too: switching to Auto must not silently shrink
  // the saved bot roster if the user switches back to Bots after a refresh.
  const lostReviewer = [...previous.querySelectorAll<HTMLInputElement>('input[name="councilReviewer"]:checked')].some(input => !nextReviewerIds.has(input.value));
  if (lostReviewer || previous.dataset.councilRosterChanged === 'true') next.dataset.councilRosterChanged = 'true';
  type CouncilDraftControl = HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;
  const selector = 'input[name^="council"], select[name^="council"], textarea[name^="council"]';
  const oldInputs = [...previous.querySelectorAll<CouncilDraftControl>(selector)];
  const nextInputs = [...next.querySelectorAll<CouncilDraftControl>(selector)];
  for (const input of nextInputs) {
    const match = (item: CouncilDraftControl): boolean =>
      item.name === input.name && item.dataset.botId === input.dataset.botId
      && (!(item instanceof HTMLInputElement) || (item.type !== 'checkbox' && item.type !== 'radio')
        || item.value === input.value);
    // Multiple criterion rows have identical field names; restore by row order.
    const index = nextInputs.filter(match).indexOf(input);
    const old = oldInputs.filter(match)[index];
    if (!old) continue;
    if (input instanceof HTMLInputElement && (input.type === 'checkbox' || input.type === 'radio')) {
      input.checked = (old as HTMLInputElement).checked;
    } else input.value = old.value;
  }
}

/** Preserve the focused Council control without transferring it to another bot on roster changes. */
export function resolveSharedChannelCouncilFocus(previous: HTMLElement, next: HTMLElement, focused: HTMLElement): HTMLElement | null {
  const selector = 'button, input, select, textarea, summary';
  if (!previous.contains(focused)) return null;
  const reviewer = focused.closest<HTMLElement>('.bc-council-reviewer');
  if (reviewer) {
    const botId = reviewer.dataset.botId;
    if (!botId) return null;
    const replacement = [...next.querySelectorAll<HTMLElement>('.bc-council-reviewer')]
      .find(row => row.dataset.botId === botId);
    const index = [...reviewer.querySelectorAll<HTMLElement>(selector)].indexOf(focused);
    return replacement?.querySelectorAll<HTMLElement>(selector)[index] ?? null;
  }
  // The remaining settings retain their order when reviewer rows are removed,
  // added or reordered. Criterion rows are restored before focus resolution.
  const settings = (panel: HTMLElement) => [...panel.querySelectorAll<HTMLElement>(selector)]
    .filter(control => !control.closest('.bc-council-reviewer'));
  return settings(next)[settings(previous).indexOf(focused)] ?? null;
}

export function sharedChannelComposerHtml(channel: SharedChannelDetail, bots: Bot[] = []): string {
  if (channel.archived || !channel.memberIds.length) return '';
  const members = channel.memberIds.map(id => bots.find(bot => bot.id === id)).filter((bot): bot is Bot => Boolean(bot));
  const options = members.map(bot => '<div class="bc-council-reviewer" data-bot-id="' + escape(bot.id) + '">' +
    '<label><input name="councilReviewer" type="checkbox" value="' + escape(bot.id) + '"><span>' + escape(bot.name) + '</span></label>' +
    '<label class="bc-council-role" hidden>Review role<select name="councilReviewerRole" data-bot-id="' + escape(bot.id) + '" aria-label="Review role for ' + escape(bot.name) + '">' +
      '<option value="direct">Direct reviewer</option><option value="nested">Own Council</option></select></label>' +
    '<div class="bc-council-child-settings" hidden>' +
      '<label>Child reviewers<input name="councilChildReviewers" data-bot-id="' + escape(bot.id) + '" type="number" min="2" max="8" step="1" value="2"></label>' +
      '<label>Child target<input name="councilChildTarget" data-bot-id="' + escape(bot.id) + '" type="number" min="1" max="10" step="0.5" value="9"></label>' +
      '<label>Child max rounds<input name="councilChildMaxRounds" data-bot-id="' + escape(bot.id) + '" type="number" min="1" max="100" step="1" value="10"></label>' +
      '<label>Escalation policy<select name="councilChildEscalation" data-bot-id="' + escape(bot.id) + '" aria-label="Escalation policy for ' + escape(bot.name) + '"><option value="always_nested">Always nested</option><option value="on_trigger">On trigger (S2 unavailable)</option></select></label>' +
      '<small>On-trigger is an inactive preference outside S2; native preliminary review is not available yet.</small>' +
    '</div></div>').join('');
  return `<form id="shared-channel-composer" data-channel-id="${escape(channel.id)}" class="composer bc-composer"><textarea id="shared-channel-prompt" name="text" aria-label="Message channel" aria-description="Enter to send. Shift Enter for a new line." rows="2" placeholder="Message ${escape(channelName(channel.name))}… @mention up to two bots"></textarea>
    <div class="composer-toolbar"><button type="button" class="bc-council-trigger composer-council-button" data-action="channel-council" aria-label="Council: off" aria-haspopup="dialog" aria-expanded="false" aria-controls="bc-council-panel" title="Council settings"><span class="council-glyph"><svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v16M8 20h8M5 7h14M5 7l-3 6.5a3 3 0 0 0 6 0zM19 7l-3 6.5a3 3 0 0 0 6 0z"/></svg></span></button><span class="bc-composer-spacer"></span><button type="submit" class="send-button" title="Send message" aria-label="Send message">${icon('arrow')}</button></div>
    <section id="bc-council-panel" class="floating-menu council-panel bc-council-panel" role="dialog" aria-labelledby="bc-council-title" popover="auto">
      <div class="bc-council-controls">
        <div class="council-panel-head"><label id="bc-council-title" for="bc-council-enabled">Council</label><input id="bc-council-enabled" class="ds-toggle council-switch" type="checkbox" role="switch" name="councilEnabled" aria-describedby="bc-council-about"></div>
        <p id="bc-council-about">Reviewers score this message until they reach your target. These settings apply only to this message.</p>
        <fieldset class="bc-council-options"><legend class="sr-only">Council settings for this message</legend>
        <div class="council-field"><span id="bc-council-target-label">Target score</span><div class="bc-council-value-row"><div class="ds-seg" role="group" aria-labelledby="bc-council-target-label"><button type="button" data-council-preset="target" data-value="7" aria-pressed="false">7.0</button><button type="button" data-council-preset="target" data-value="8" aria-pressed="false">8.0</button><button type="button" data-council-preset="target" data-value="8.5" aria-pressed="false">8.5</button><button type="button" data-council-preset="target" data-value="9" aria-pressed="true">9.0</button><button type="button" data-council-preset="target" data-value="9.5" aria-pressed="false">9.5</button><button type="button" data-council-preset="target" data-value="10" aria-pressed="false">10.0</button></div><input type="number" name="councilTarget" aria-label="Custom target score" title="Target score (1–10)" min="1" max="10" step="0.5" value="9"></div></div>
        <div class="council-field"><span id="bc-council-rounds-label">Max rounds</span><div class="bc-council-value-row"><div class="ds-seg" role="group" aria-labelledby="bc-council-rounds-label"><button type="button" data-council-preset="rounds" data-value="3" aria-pressed="false">3</button><button type="button" data-council-preset="rounds" data-value="5" aria-pressed="false">5</button><button type="button" data-council-preset="rounds" data-value="10" aria-pressed="true">10</button><button type="button" data-council-preset="rounds" data-value="25" aria-pressed="false">25</button></div><input type="number" name="councilMaxRounds" aria-label="Custom max rounds" title="Max rounds (1–100)" min="1" max="100" step="1" value="10"></div></div>
        <div class="bc-council-mode-group"><span class="bc-council-section-label">Reviewers</span>
          <div class="bc-council-modes ds-seg" role="group" aria-label="Reviewer mode">
            <label><input type="radio" name="councilMode" value="auto" checked><span>Auto</span></label>
            <label><input type="radio" name="councilMode" value="selected"><span>Bots</span></label>
          </div>
        </div>
        <div class="bc-council-reviewer-options"><p>Choose channel members who are not message executors. Two to eight combined root seats are required.</p>
          <label class="bc-council-automatic">Additional automatic reviewers<input name="councilAutomaticReviewers" type="number" aria-label="Additional automatic reviewers" min="0" max="7" step="1" value="0"></label>
          ${options}
        </div>
        <div class="bc-council-advanced">
          <label>Review strategy<select name="councilStrategy" aria-label="Review strategy"><option value="parallel">Parallel</option><option value="escalated">Escalated (on demand / fresh review)</option><option value="two_phase">Two-phase adversarial</option></select></label>
          <label class="bc-council-s2-trigger" hidden><input type="checkbox" name="councilForceEscalation" disabled> Require immediate S2 escalation</label>
          <small class="bc-council-s2-trigger" hidden>Unchecked: escalate only on native score, critical finding, missing evidence or conflict triggers. No extra reviewer sources are enabled.</small>
          <label>Criteria source<select name="councilCriteriaSource" aria-label="Criteria source"><option value="architect">Architect-defined</option><option value="user">User-defined</option><option value="hybrid">Hybrid</option></select></label>
          <div class="bc-council-criterion-fields" hidden>
            <div class="bc-council-criterion-rows">
              <fieldset class="bc-council-criterion-row" data-council-criterion-row>
                <legend>Required criterion</legend>
                <label>Criterion ID<input name="councilCriterionId" type="text" maxlength="64" autocomplete="off"></label>
                <label>Review lens<input name="councilCriterionLens" type="text" maxlength="80" autocomplete="off"></label>
                <label>Criterion description (optional)<input name="councilCriterionDescription" type="text" maxlength="1024" autocomplete="off"></label>
                <label>Minimum criterion score<input name="councilCriterionTarget" type="number" min="1" max="10" step="0.1" value="9"></label>
                <label><input name="councilCriterionEvidence" type="checkbox"> Require independently verified native evidence</label>
                ${FILE_CHECK_FIELDS}<small data-channel-file-check-preview hidden></small>
                <button type="button" class="secondary-button" data-council-criterion-remove disabled>Remove criterion</button>
              </fieldset>
            </div>
            <button type="button" class="secondary-button" data-council-criterion-add>Add criterion</button>
            <small>Up to eight unique required criteria. Required user criteria cannot be removed or weakened by automatic reviewers.</small>
          </div>
          <div class="bc-council-roster-warning" hidden><p role="alert">A selected Council reviewer is no longer available in this channel. Review the updated roster before sending.</p><button type="button" class="secondary-button" data-council-roster-confirm>Confirm updated reviewer roster</button></div>
          <p class="bc-council-plan" role="status" aria-live="polite">Council preview: automatic native reviewers.</p>
        </div>
        <div class="bc-council-followup"><label><input type="checkbox" name="councilGithubIssue"> After Council approval, create one GitHub issue with accepted findings</label>
          <label>Authorized repository (owner/name) <input type="text" name="councilGithubRepo" maxlength="201" placeholder="owner/repository" autocomplete="off"></label>
          <small>Uses the existing signed-in GitHub CLI. A failed or uncertain external write is reported separately; it never changes the Council verdict.</small></div>
        <div class="bc-council-selected-permissions"><label><input type="checkbox" name="councilScopedFile"> Allow one exact native file-inspection action</label><label>Authorized relative file path <input type="text" name="councilFilePath" maxlength="240" placeholder="src/example.ts" autocomplete="off"></label><small>Read-only by default. This does not authorize shell commands or checkout writes.</small></div>
        </fieldset>
      </div>
    </section></form>`;
}

/** Bind the per-message Council panel without changing the channel's native submission contract. */
let activeCouncilPlacement: (() => void) | null = null;
export function bindSharedChannelCouncil(form: HTMLFormElement | null): void {
  if (activeCouncilPlacement) window.removeEventListener('resize', activeCouncilPlacement);
  activeCouncilPlacement = null;
  if (!form) return;
  const panel = form.querySelector<HTMLElement>('.bc-council-panel');
  const trigger = form.querySelector<HTMLButtonElement>('.bc-council-trigger');
  if (!panel || !trigger) return;
  const sync = () => {
    const enabled = form.querySelector<HTMLInputElement>('input[name="councilEnabled"]')?.checked ?? false;
    // An opt-out message has no Council configuration to validate. Keep its
    // editable draft, but do not let inactive numeric constraints block sending.
    form.noValidate = !enabled;
    trigger.dataset.on = enabled ? 'true' : 'false';
    trigger.setAttribute('aria-label', enabled ? 'Council: on' : 'Council: off');
    const selected = panel.querySelector<HTMLInputElement>('input[name="councilMode"]:checked')?.value === 'selected';
    panel.querySelector<HTMLElement>('.bc-council-roster-warning')!.hidden = !enabled || !selected || form.dataset.councilRosterChanged !== 'true';
    const selectedBots = [...panel.querySelectorAll<HTMLInputElement>('input[name="councilReviewer"]:checked')];
    const escalated = panel.querySelector<HTMLSelectElement>('select[name="councilStrategy"]')?.value === 'escalated';
    for (const row of panel.querySelectorAll<HTMLElement>('.bc-council-reviewer')) {
      const checked = row.querySelector<HTMLInputElement>('input[name="councilReviewer"]')?.checked ?? false;
      const role = row.querySelector<HTMLSelectElement>('select[name="councilReviewerRole"]')?.value;
      const roleVisible = selected && checked;
      row.querySelector<HTMLElement>('.bc-council-role')!.hidden = !roleVisible;
      row.querySelector<HTMLSelectElement>('select[name="councilReviewerRole"]')!.disabled = !roleVisible;
      const childSettings = row.querySelector<HTMLElement>('.bc-council-child-settings')!;
      childSettings.hidden = !roleVisible || role !== 'nested';
      // Hidden controls still participate in HTML constraint validation unless
      // disabled. Preserve drafts without validating or submitting inactive seats.
      for (const input of childSettings.querySelectorAll<HTMLInputElement | HTMLSelectElement>('input, select')) {
        input.disabled = childSettings.hidden;
      }
      const policy = childSettings.querySelector<HTMLSelectElement>('select[name="councilChildEscalation"]');
      if (policy) policy.options[1].disabled = escalated;
    }
    for (const control of panel.querySelectorAll<HTMLElement>('.bc-council-s2-trigger')) control.hidden = !escalated;
    panel.querySelector<HTMLInputElement>('input[name="councilForceEscalation"]')!.disabled = !escalated;
    const source = panel.querySelector<HTMLSelectElement>('select[name="councilCriteriaSource"]')?.value;
    const criterionFields = panel.querySelector<HTMLElement>('.bc-council-criterion-fields')!;
    criterionFields.hidden = source === 'architect';
    for (const input of criterionFields.querySelectorAll<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>('input, select, textarea')) {
      input.disabled = criterionFields.hidden;
    }
    for (const row of criterionFields.querySelectorAll<HTMLElement>('[data-council-criterion-row]')) {
      syncSharedChannelFileCheckFields(row, criterionFields.hidden);
    }
    panel.querySelector<HTMLInputElement>('input[name="councilAutomaticReviewers"]')!.disabled = !selected;
    const rows = panel.querySelectorAll<HTMLElement>('[data-council-criterion-row]');
    for (const remove of panel.querySelectorAll<HTMLButtonElement>('[data-council-criterion-remove]')) {
      remove.disabled = rows.length <= 1;
    }
    const extra = selected ? Number(panel.querySelector<HTMLInputElement>('input[name="councilAutomaticReviewers"]')?.value ?? 0) : 0;
    const seats = selected ? selectedBots.length + extra : 0;
    const criteriaNote = source !== 'architect' ? ` · ${rows.length} required ${rows.length === 1 ? 'criterion' : 'criteria'} (not yet verified)` : '';
    panel.querySelector<HTMLElement>('.bc-council-plan')!.textContent = (selected
      ? `Council preview: ${seats} root seats (${selectedBots.length} selected bots + ${extra} automatic). Each child Council counts once.`
      : 'Council preview: automatic native reviewers.') + criteriaNote;
    for (const choice of panel.querySelectorAll<HTMLButtonElement>('button[data-council-preset]')) {
      const name = choice.dataset.councilPreset === 'target' ? 'councilTarget' : 'councilMaxRounds';
      const input = form.elements.namedItem(name) as HTMLInputElement | null;
      choice.setAttribute('aria-pressed', String(Number(input?.value) === Number(choice.dataset.value)));
    }
  };
  panel.addEventListener('click', event => {
    if ((event.target as Element).closest('[data-council-roster-confirm]')) {
      delete form.dataset.councilRosterChanged;
      sync();
      panel.querySelector<HTMLInputElement>('input[name="councilMode"]:checked')?.focus({ preventScroll: true });
      return;
    }
    const action = (event.target as Element).closest<HTMLButtonElement>('[data-council-criterion-add], [data-council-criterion-remove]');
    if (action) {
      const rows = panel.querySelector<HTMLElement>('.bc-council-criterion-rows')!;
      const first = rows.querySelector<HTMLElement>('[data-council-criterion-row]')!;
      if (action.hasAttribute('data-council-criterion-add')) {
        if (rows.children.length >= 8) {
          panel.querySelector<HTMLElement>('.bc-council-plan')!.textContent = 'Council allows at most eight required criteria.';
          return;
        }
        const next = first.cloneNode(true) as HTMLElement;
        for (const input of next.querySelectorAll<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>('input, select, textarea')) {
          if (input instanceof HTMLInputElement && input.type === 'checkbox') input.checked = false;
          else if (input.name === 'councilCriterionTarget') input.value = form.querySelector<HTMLInputElement>('input[name="councilTarget"]')?.value ?? '9';
          else input.value = '';
        }
        rows.append(next);
        next.querySelector<HTMLInputElement>('input[name="councilCriterionId"]')?.focus({ preventScroll: true });
      } else if (rows.children.length > 1) {
        const row = action.closest<HTMLElement>('[data-council-criterion-row]')!;
        const neighbor = (row.nextElementSibling ?? row.previousElementSibling) as HTMLElement;
        row.remove();
        neighbor.querySelector<HTMLInputElement>('input[name="councilCriterionId"]')?.focus({ preventScroll: true });
      }
      sync();
      return;
    }
    const choice = (event.target as Element).closest<HTMLButtonElement>('button[data-council-preset]');
    if (!choice) return;
    const name = choice.dataset.councilPreset === 'target' ? 'councilTarget' : 'councilMaxRounds';
    const input = form.elements.namedItem(name) as HTMLInputElement | null;
    if (!input) return;
    input.value = choice.dataset.value ?? input.value;
    input.dispatchEvent(new Event('input', { bubbles: true }));
  });
  panel.addEventListener('keydown', event => {
    if (event.key === 'Tab' && panel.matches(':popover-open') && panel.contains(document.activeElement)) {
      // This is a dialog, not an ordinary form disclosure: keyboard navigation
      // must not leave the Council settings while its popover is open.
      const controls = [...panel.querySelectorAll<HTMLElement>(
        'input:not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled), details > summary, a[href]'
      )].filter(control => control.tabIndex >= 0 && control.getClientRects().length > 0);
      if (!controls.length) return;
      const at = controls.indexOf(document.activeElement as HTMLElement);
      const next = event.shiftKey
        ? (at <= 0 ? controls.length - 1 : at - 1)
        : (at < 0 || at === controls.length - 1 ? 0 : at + 1);
      event.preventDefault();
      controls[next].focus();
      return;
    }
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    panel.hidePopover();
    trigger.focus({ preventScroll: true });
  });
  const place = () => positionSharedChannelCouncilPanel(trigger, panel);
  panel.addEventListener('toggle', event => {
    const open = event.newState === 'open';
    trigger.setAttribute('aria-expanded', String(open));
    if (open) {
      if (activeCouncilPlacement) window.removeEventListener('resize', activeCouncilPlacement);
      activeCouncilPlacement = place;
      window.addEventListener('resize', place);
      place();
    } else if (activeCouncilPlacement === place) {
      window.removeEventListener('resize', place);
      activeCouncilPlacement = null;
    }
  });
  form.addEventListener('change', sync);
  form.addEventListener('input', sync);
  sync();
}

/** Keep the floating Council panel within the viewport, including after a window resize. */
function positionSharedChannelCouncilPanel(trigger: HTMLElement, panel: HTMLElement): void {
  const rect = trigger.getBoundingClientRect();
  const width = Math.max(0, Math.min(380, window.innerWidth - 24));
  const natural = Math.min(560, panel.scrollHeight);
  const above = rect.top - 12, below = window.innerHeight - rect.bottom - 12;
  const placeAbove = above >= natural || above > below;
  const room = Math.max(0, placeAbove ? above : below);
  const height = Math.min(560, room);
  const top = placeAbove ? Math.max(12, rect.top - 10 - Math.min(natural, height)) : rect.bottom + 10;
  panel.style.width = width + 'px';
  panel.style.left = Math.max(12, Math.min(window.innerWidth - width - 12, rect.left + rect.width / 2 - width / 2)) + 'px';
  panel.style.top = top + 'px';
  // Keep the popover inside the viewport even before the resize event is delivered.
  // The dynamic viewport cap responds to resizing independently of the JS re-anchor.
  panel.style.maxHeight = `min(${height}px, max(0px, calc(100dvh - ${top}px - 12px)))`;
}

/** Show Council above the channel tray as a non-modal popover, like the direct-chat Council. */
export function toggleSharedChannelCouncil(trigger: HTMLElement): void {
  const panel = trigger.closest<HTMLFormElement>('#shared-channel-composer')?.querySelector<HTMLElement>('.bc-council-panel');
  if (!panel) return;
  if (panel.matches(':popover-open')) { panel.hidePopover(); trigger.focus({ preventScroll: true }); return; }
  panel.showPopover();
  positionSharedChannelCouncilPanel(trigger, panel);
  trigger.setAttribute('aria-expanded', 'true');
  panel.querySelector<HTMLElement>('.council-switch')?.focus({ preventScroll: true });
}

async function editChannel(options: SharedChannelUiOptions, channel: SharedChannelDetail): Promise<void> {
  const selected = new Set(channel.memberIds);
  const fields = options.bots.map(bot => `<label><input type="checkbox" name="member" value="${escape(bot.id)}" ${selected.has(bot.id) ? 'checked' : ''}>${botAvatarHtml(bot.avatar, bot.name, 'bc-pick-face', bot.color)}<span>${escape(bot.name)}</span></label>`).join('');
  const dialog = options.modal('Channel settings', `<form class="bc-settings-form"><label class="field-label" for="bc-edit-name">Name</label><input id="bc-edit-name" name="name" value="${escape(channel.name)}" maxlength="48" required>
    <fieldset class="bc-member-list"><legend>Members</legend>${fields || '<p>No bots are available.</p>'}</fieldset><label class="field-label" for="bc-lead">Lead</label><select id="bc-lead" name="lead">${channel.memberIds.map(id => options.bots.find(bot => bot.id === id)).filter((bot): bot is Bot => Boolean(bot)).map((bot, index) => `<option value="${escape(bot.id)}" ${bot.id === channel.leadBotId || (!channel.leadBotId && index === 0) ? 'selected' : ''}>${escape(bot.name)}</option>`).join('')}</select>
    <div class="dialog-footer"><button type="button" class="secondary-button" data-shared-action="settings-cancel">Cancel</button><button type="submit" class="primary-button">Save</button></div></form>`, 'bot-shared-dialog');
  const form = dialog.querySelector<HTMLFormElement>('.bc-settings-form')!;
  const save = form.querySelector<HTMLButtonElement>('button[type="submit"]')!;
  form.addEventListener('submit', event => {
    event.preventDefault();
    event.stopPropagation();
    if (!dialog.open || !form.isConnected || save.disabled) return;
    const data = new FormData(form), memberIds = [...form.querySelectorAll<HTMLInputElement>('input[name=member]:checked')].map(input => input.value);
    const requestedLead = String(data.get('lead') ?? '');
    const leadBotId = memberIds.includes(requestedLead) ? requestedLead : memberIds[0] ?? null;
    save.disabled = true;
    void options.call('bot_shared_channel_update', { channelId: channel.id, name: String(data.get('name') ?? ''), memberIds, leadBotId }).then(async () => {
      // The native update still refreshes the sidebar, but must not close a newer dialog.
      if (dialog.open && form.isConnected) options.closeModal();
      await options.changed();
    }).catch(error => options.notify(error instanceof Error ? error.message : String(error))).finally(() => { if (save?.isConnected) save.disabled = false; });
  });
  dialog.querySelector('[data-shared-action="settings-cancel"]')?.addEventListener('click', options.closeModal);
}

export async function openSharedChannel(channelId: string, options: SharedChannelUiOptions): Promise<void> {
  options.openChannel(channelId);
}

export async function openSharedChannelSettings(channelId: string, options: SharedChannelUiOptions, isCurrent: () => boolean): Promise<void> {
  if (!isCurrent()) return;
  try {
    const detail = await readSharedChannelDetail(options.call, channelId);
    if (isCurrent()) await editChannel(options, detail);
  } catch (error) {
    if (isCurrent()) options.notify(error instanceof Error ? error.message : String(error));
  }
}


// A pending native acceptance belongs to its delivery, not to a particular modal.
const pendingCouncilAcceptances = new Set<string>();

/** This is a local user action, not a model instruction or a bot tool. */
export function openSharedChannelCouncilAcceptance(channelId: string, deliveryId: string, acceptanceRevision: string, options: SharedChannelUiOptions): void {
  const dialog = options.modal('Accept Council exception', `<form class="bc-council-accept-form">
    <p class="dialog-description">The Council has not passed. Accept this review as a user exception only with an explicit reason. The result will be attributed to the local user.</p>
    <label for="bc-council-accept-reason">Acceptance reason</label>
    <textarea id="bc-council-accept-reason" name="reason" required minlength="8" maxlength="1024" rows="4" placeholder="Explain why you accept this result despite the Council findings"></textarea>
    <div class="dialog-footer"><button type="button" class="secondary-button" data-shared-action="accept-cancel">Cancel</button>
    <button type="submit" class="primary-button">Accept with reason</button></div>
  </form>`, 'bot-shared-dialog');
  const form = dialog.querySelector<HTMLFormElement>('.bc-council-accept-form')!;
  form.dataset.channelId = channelId;
  form.dataset.deliveryId = deliveryId;
  form.dataset.acceptanceRevision = acceptanceRevision;
  form.addEventListener('submit', event => {
    event.preventDefault();
    // The document-level generic submit handler must not re-enable this button
    // while the native acceptance is pending.
    event.stopPropagation();
    const submit = form.querySelector<HTMLButtonElement>('button[type="submit"]');
    if (!dialog.open || !form.isConnected || submit?.disabled) return;
    if (pendingCouncilAcceptances.has(deliveryId)) {
      options.notify('An acceptance request for this delivery is already in progress.');
      return;
    }
    const reason = String(new FormData(form).get('reason') ?? '').trim();
    if (reason.length < 8 || reason.length > 1024) { options.notify('Enter an acceptance reason (8–1024 characters).'); return; }
    pendingCouncilAcceptances.add(deliveryId);
    if (submit) submit.disabled = true;
    void options.call('bot_shared_channel_council_accept', { deliveryId, acceptanceRevision, reason }).then(async () => {
      if (dialog.open && form.isConnected) options.closeModal();
      await options.changed();
    }).catch(error => options.notify(error instanceof Error ? error.message : String(error)))
      .finally(() => {
        pendingCouncilAcceptances.delete(deliveryId);
        if (submit?.isConnected) submit.disabled = false;
      });
  });
  dialog.querySelector('[data-shared-action="accept-cancel"]')?.addEventListener('click', options.closeModal);
}
