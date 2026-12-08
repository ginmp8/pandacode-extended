import { escape, icon, isImeKey, morph } from './dom';
import { reducedMotion, springKeyframes, trackSegment } from './motion';
import { hidePopover, showPopover } from './popover-motion';
import { teamActive, type CouncilConfig, type CouncilNestedReviewer, type TeamSnapshot } from './architect-types';
import type { ProviderId } from './types';
import { createCouncilCriteriaEditor } from './council-criteria-editor';
import { createCouncilInspector } from './council-inspector';
import { COUNCIL_REVIEWERS, COUNCIL_ROUNDS, COUNCIL_TARGETS, councilDefaults, councilForNewThreads, setCouncilForNewThreads, councilAsking, councilAcceptanceArgs, councilAcceptanceNeedsRevision, councilNotice, councilProgress, councilStateText, firstAndFinal, finishedBelow, formatScore, outOfTen, provisional, saveCouncilDefaults, seatReviewTarget, seatScore, type CouncilProgress, type CouncilRound, type CouncilSeatWorker } from './council';

/* Council in the composer: the tray's settings button and panel, and one compact strip inside the prompt box (its state,
 * the reviewers on demand, and what to do next). The Agents flyout shows the same state line and rows. */

export type CouncilHost = {
  call<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  /** The executor is never an eligible reviewer; native validates this independently. */
  executorBotId?(sessionId: string): string | null;
  harnessAvailable?(provider: ProviderId): boolean;
  team(sessionId: string): TeamSnapshot | null;
  /** Whether the thread's team (or that it has none) is known yet: false while it still loads. */
  loaded(sessionId: string): boolean;
  /** Turns on an automatic team; false when nothing changed. May throw with the reason. */
  startTeam(sessionId: string): Promise<boolean>;
  /** A snapshot from native, for the app's usual team update. */
  updated(team: TeamSnapshot): void;
  /** Keep fixing: a follow-up to the lead. Throws with the reason when it cannot go. */
  keepFixing(sessionId: string): Promise<void>;
  requestAcceptanceReason(sessionId: string): Promise<string | undefined>;
  /** Settings → Classic team setup: a thread with no team opens that setup rather than starting an automatic team. */
  classicSetup(): boolean;
  openClassicSetup(anchor: HTMLElement): void;
  /** Reads a change aloud through the composer's live region. */
  announce(text: string): void;
};

type Field = 'target' | 'maxRounds' | 'reviewers';
type ReviewerBot = { id: string; name: string; role: string; provider: ProviderId; model: string; paused: boolean; skills?: string[]; available?: boolean; reason?: string | null };
type ChildSettings = Omit<CouncilNestedReviewer, 'botId'>;
type ReviewerSelection = { selected: boolean; ids: string[]; nested: Record<string, ChildSettings>; idsEdited?: boolean; automaticReviewers?: number; optionalSkills?: string[]; checkSkills?: string[]; scoped?: boolean; fileScope?: string; authorizationId?: string };
const FIELDS: readonly { key: Field; label: string; options: readonly number[]; name(value: number): string }[] = [
  { key: 'target', label: 'Target score', options: COUNCIL_TARGETS, name: formatScore },
  { key: 'maxRounds', label: 'Max rounds', options: COUNCIL_ROUNDS, name: String },
  { key: 'reviewers', label: 'Reviewers', options: COUNCIL_REVIEWERS, name: value => value ? String(value) : 'Auto' },
];
/** Wide enough that "10.0" keeps clear of its segment's edge. */
const PANEL_WIDTH = 300;
const MAX_CHILD_LEAF_ATTEMPTS = 256; // Native Council pre-dispatch cap, shared by every nested bot in this task.
const MAX_COMPOSED_REVIEW_ATTEMPTS = 1024; // Native worst-case cap across root and child rounds.
const BUTTON = '.composer-council-button';
/** A balance: reviewers weighing the work. Its own glyph, apart from the sidebar's Agent usage. */
const COUNCIL_ICON = '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v16M8 20h8M5 7h14M5 7l-3 6.5a3 3 0 0 0 6 0zM19 7l-3 6.5a3 3 0 0 0 6 0z"/></svg>';
/** The panel's one description, at most two lines: what Council does, then what turning it on means. */
const ABOUT = 'Reviewers score the work until all reach your target.';
/** The strip control whose panel is open (`session:field`), so a redraw of the strip keeps its aria-expanded. */
let expandedOpener = '';
const NOTE_ON = 'Uses more of your plan.';
const NOTE_OFF = 'These settings become your defaults.';
const NOTE_NO_TEAM = 'Starts a team; these become your defaults.';
const AUTO = 'Auto: the lead picks reviewers for the work';
/** Every refusal reads the same in the panel, the strip and announcements. */
const notChanged = (reason: string): string => `Council was not changed: ${reason}`;


/** The team as the composer shows it: native's snapshot, except that a sent Keep fixing reads as running and fixing at once,
 *  until native's snapshot moves on and replaces it. */
function shownTeam(team: TeamSnapshot): TeamSnapshot {
  if (team.councilStatus?.state !== 'asking' || !actions.get(team.sessionId)?.sent) return team;
  return { ...team, status: 'running', error: null, councilStatus: { ...team.councilStatus, state: 'fixing', notice: null } };
}
const settled = (state: string): boolean => state === 'passed' || state === 'accepted' || state === 'limit';
/** The tray button is settings only: on or off, and a cue while asking or once the cycle has settled (not accepted). */
function face(native: TeamSnapshot | null): { label: string; on: boolean; cue: '' | 'asking' | 'settled' } {
  const team = native && shownTeam(native), progress = team && councilProgress(team);
  if (!progress) return { label: 'Council: off', on: false, cue: '' };
  if (councilAsking(progress.status)) return { label: 'Council needs you', on: true, cue: 'asking' };
  const ended = (settled(progress.state) && progress.state !== 'accepted') || finishedBelow(progress, team!);
  return { label: progress.rounds.length ? `Council: ${councilStateText(progress, team!, lowered(team!))}` : `Council: on, target ${formatScore(progress.status.target)}`, on: true, cue: ended ? 'settled' : '' };
}

export function createCouncil(host: CouncilHost) {
  let panel: HTMLElement | undefined, panelSession = '', cleanup: (() => void) | undefined, panelCount = 0;
  /** The control that opened the panel (the composer button, or the strip's Lower target or Raise max rounds). */
  let opener: HTMLElement | undefined;
  /** Places the open panel again when its content changes, so nothing scrolls out of view. */
  let placeNow: (() => void) | undefined;
  /** Per thread: requests in flight, in order (one thread never waits on another's), with the newest asked-for council
   *  shown until they all answer; and a refusal not yet seen in the panel. */
  const pending = new Map<string, { tail: Promise<void>; count: number; asked: CouncilConfig | null }>(), failures = new Map<string, string>();
  const reviewerBots = new Map<string, ReviewerBot[]>();
  const reviewerLoads = new Map<string, string>();
  // A reopened panel may start a newer lookup before the older one settles.
  const reviewerLoadVersions = new Map<string, number>();
  const reviewerDraft = new Map<string, ReviewerSelection>();
  // Strategy is task-scoped; a pre-enable selection must not become a global default.
  const strategyDraft = new Map<string, 'parallel' | 'escalated' | 'two_phase'>();
  const escalationDraft = new Map<string, boolean>();
  // A recovery attempt never implicitly resumes the root or approves a child.
  const recoveringChildren = new Set<string>();
  const recoveryFeedback = new Map<string, { message: string; denied: boolean }>();
  const selection = (sessionId: string): ReviewerSelection => {
    let draft = reviewerDraft.get(sessionId);
    const persisted = shownConfig(sessionId);
    // The panel may open before the saved team appears; never keep a provisional
    // empty reviewer roster after native restoration, or override manual ID edits.
    if (draft?.selected && !draft.idsEdited && draft.ids.length === 0 && (persisted?.reviewerBotIds?.length || persisted?.nestedBotReviewers?.length)) {
      draft = { ...draft, ids: [...(persisted.reviewerBotIds ?? []), ...(persisted.nestedBotReviewers ?? []).map(child => child.botId)],
        nested: Object.fromEntries((persisted.nestedBotReviewers ?? []).map(child => [child.botId, { childReviewers: child.childReviewers, childTarget: child.childTarget, childMaxRounds: child.childMaxRounds, ...(child.escalationPolicy ? { escalationPolicy: child.escalationPolicy } : {}) }])),
        automaticReviewers: persisted.automaticReviewers ?? draft.automaticReviewers ?? 0,
        optionalSkills: [...(persisted.optionalSkillIds ?? [])],
        checkSkills: [...(persisted.requiredCheckSkillIds ?? [])] };
      reviewerDraft.set(sessionId, draft);
    }
    return draft ?? {
      selected: Boolean(persisted?.reviewerBotIds?.length || persisted?.nestedBotReviewers?.length),
      ids: [...(persisted?.reviewerBotIds ?? []), ...(persisted?.nestedBotReviewers ?? []).map(child => child.botId)],
      nested: Object.fromEntries((persisted?.nestedBotReviewers ?? []).map(child => [child.botId, { childReviewers: child.childReviewers, childTarget: child.childTarget, childMaxRounds: child.childMaxRounds, ...(child.escalationPolicy ? { escalationPolicy: child.escalationPolicy } : {}) }])),
      automaticReviewers: persisted?.automaticReviewers ?? 0,
      optionalSkills: [...(persisted?.optionalSkillIds ?? [])],
      checkSkills: [...(persisted?.requiredCheckSkillIds ?? [])],
      scoped: Boolean(persisted?.reviewPermissions),
      fileScope: persisted?.reviewPermissions?.grants[0]?.resource ?? '',
      authorizationId: persisted?.reviewPermissions?.authorizationId,
    };
  };
  /** A composed root quorum can include one selected bot and one automatic reviewer. */
  const selectedRosterReady = (draft: ReviewerSelection): boolean => draft.selected
    && draft.ids.length >= ((draft.automaticReviewers ?? 0) > 0 ? 1 : 2);
  const scopedFile = (path: string): boolean => path.length > 0 && path.length <= 240
    && !path.startsWith('/') && !path.startsWith('\\') && !path.includes(':')
    && path.split(/[\\/]/).every(part => Boolean(part) && part !== '..');
  function selectionConfig(sessionId: string): CouncilConfig {
    const draft = selection(sessionId), pendingStrategy = strategyDraft.get(sessionId);
    const council = { ...(shownConfig(sessionId) ?? councilDefaults()), ...(pendingStrategy ? {
      strategy: pendingStrategy, forceEscalation: pendingStrategy === 'escalated'
        ? (escalationDraft.get(sessionId) ?? false) : false,
    } : {}) };
    if (!draft.selected) return { ...council, automaticReviewers: undefined, reviewerBotIds: undefined, nestedBotReviewers: undefined, optionalSkillIds: undefined, requiredCheckSkillIds: undefined, reviewPermissions: undefined };
    const extras = draft.automaticReviewers ?? 0;
    const directBotIds = draft.ids.filter(id => !draft.nested[id]);
    const nestedBotReviewers = draft.ids.filter(id => draft.nested[id]).map(id => ({ botId: id, ...draft.nested[id] }));
    const childAttempts = nestedBotReviewers.reduce((count, child) => count + child.childReviewers * child.childMaxRounds, 0);
    if (!Number.isSafeInteger(childAttempts) || childAttempts > MAX_CHILD_LEAF_ATTEMPTS) {
      throw new Error(`Nested Council exceeds ${MAX_CHILD_LEAF_ATTEMPTS} child reviewer attempts per task. Reduce child reviewers or rounds.`);
    }
    const minimum = extras > 0 ? 1 : 2;
    if (!Number.isInteger(extras) || extras < 0 || extras > 7 || draft.ids.length < minimum || draft.ids.length > 8
      || draft.ids.length + extras > 8 || new Set(draft.ids).size !== draft.ids.length) {
      throw new Error(extras > 0 ? 'Choose at least one selected bot and at most eight combined Council seats.' : 'Select 2 to 8 distinct reviewer bots.');
    }
    if (nestedBotReviewers.length || extras > 0) {
      const plannedAttempts = (draft.ids.length + extras + childAttempts) * council.maxRounds;
      if (!Number.isSafeInteger(plannedAttempts) || plannedAttempts > MAX_COMPOSED_REVIEW_ATTEMPTS) {
        throw new Error(`Composed Council exceeds ${MAX_COMPOSED_REVIEW_ATTEMPTS} planned reviewer attempts across root and child rounds.`);
      }
    }
    const available = reviewerBots.get(sessionId) ?? [];
    const executor = host.executorBotId?.(sessionId);
    for (const id of draft.ids) {
      const bot = available.find(bot => bot.id === id);
      if (!bot || bot.paused || bot.available === false || bot.id === executor || host.harnessAvailable?.(bot.provider) === false) throw new Error(bot?.reason || 'A selected reviewer bot is unavailable or is the executor. Choose another bot.');
    }
    const reviewPermissions = draft.scoped ? {
      authorizationId: draft.authorizationId || '',
      grants: [{ tool: 'pandacode_open_file', action: 'call', resourceArgument: 'path', resource: draft.fileScope?.trim() || '' }],
    } : undefined;
    if (draft.scoped && (!reviewPermissions?.authorizationId || !scopedFile(reviewPermissions.grants[0].resource))) {
      throw new Error('Choose a relative file path to authorize one exact native host action.');
    }
    if (!directBotIds.length && (draft.scoped || draft.checkSkills?.length)) {
      throw new Error('Scoped reviewer grants and required skills need at least one direct bot reviewer.');
    }
    const allAssigned = new Set(available.filter(bot => directBotIds.includes(bot.id)).flatMap(bot => bot.skills ?? []));
    const optionalSkillIds = (draft.optionalSkills ?? []).filter(id => allAssigned.has(id));
    const requiredCheckSkillIds = (draft.checkSkills ?? []).filter(id => allAssigned.has(id) && !optionalSkillIds.includes(id));
    return { ...council, reviewers: extras > 0 || nestedBotReviewers.length ? 0 : council.reviewers,
      automaticReviewers: extras || undefined, reviewerBotIds: directBotIds.length ? directBotIds : undefined,
      nestedBotReviewers: nestedBotReviewers.length ? nestedBotReviewers : undefined,
      optionalSkillIds: optionalSkillIds.length ? optionalSkillIds : undefined,
      requiredCheckSkillIds: requiredCheckSkillIds.length ? requiredCheckSkillIds : undefined, reviewPermissions };
  }
  function selectedError(sessionId: string, error: string): void {
    failures.set(sessionId, error);
    host.announce(notChanged(error));
    paint(sessionId, true);
  }
  function loadReviewerBots(sessionId: string): void {
    const version = (reviewerLoadVersions.get(sessionId) ?? 0) + 1;
    reviewerLoadVersions.set(sessionId, version);
    reviewerLoads.set(sessionId, 'Loading available bots…');
    void host.call<ReviewerBot[]>('architect_council_reviewer_options', { sessionId }).then(bots => {
      if (reviewerLoadVersions.get(sessionId) !== version) return;
      reviewerBots.set(sessionId, bots);
      reviewerLoads.delete(sessionId);
      if (panelSession === sessionId) paint(sessionId);
    }).catch(cause => {
      if (reviewerLoadVersions.get(sessionId) !== version) return;
      reviewerLoads.set(sessionId, `Cannot load bots: ${cause instanceof Error ? cause.message : String(cause)}`);
      if (panelSession === sessionId) paint(sessionId);
    });
  }
  /** The rounds this cycle has run: Raise max rounds offers only more than that. */
  const roundsUsed = (sessionId: string): number => { const team = host.team(sessionId), progress = team && councilProgress(team); return Math.max(progress?.status.round ?? 0, progress?.latest?.number ?? 0); };
  const shownConfig = (sessionId: string): CouncilConfig | null => pending.has(sessionId) ? pending.get(sessionId)!.asked : host.team(sessionId)?.config.council ?? null;

  /** The visible thread's state text and scored seats as last seen, so a change is read aloud once. Seeing another
   *  thread (or council turning on) only sets a new baseline: what changed while a thread was not shown is never replayed. */
  let heard: { sessionId: string; text: string; scored: Set<string> } | undefined;
  function observe(sessionId: string): void {
    const native = host.team(sessionId), team = native && shownTeam(native), progress = team && councilProgress(team);
    const text = progress ? councilStateText(progress, team, lowered(team!)) : '', scored = progress?.rounds.flatMap(round => round.seats).filter(seat => seatScore(seat) !== null) ?? [];
    const before = heard?.sessionId === sessionId && heard.text ? heard : undefined;
    heard = { sessionId, text, scored: new Set(scored.map(seat => seat.id)) };
    if (!before || !progress) return;
    const news = scored.filter(seat => !before.scored.has(seat.id)).map(seat => `${seat.council.lens.trim() || seat.name} scored ${outOfTen(seatScore(seat)!, seatReviewTarget(team!, seat) ?? progress.status.target)}`);
    if (text !== before.text) {
      // A new state ends what the strip's last action said (a sent Keep fixing waits for native to leave asking).
      if (!(actions.get(sessionId)?.sent && native!.councilStatus?.state === 'asking')) actions.delete(sessionId);
      const { lowest, state } = progress.status, detail = lowest !== null && (state === 'fixing' || state === 'limit' || state === 'accepted') ? `, lowest ${outOfTen(lowest, progress.status.target)}` : '';
      news.push(`Council: ${text}${detail}${councilAsking(progress.status) ? `. ${councilNotice(team!)}` : ''}`);
    }
    if (news.length) host.announce(news.join('. '));
  }

  function button(sessionId: string): string {
    threadShown(sessionId);
    // The composer is drawing another thread: the panel belongs to the one it left.
    if (panel && panelSession !== sessionId) close();
    if (host.team(sessionId)) loaded(sessionId);
    observe(sessionId);
    const { label, on, cue } = face(host.team(sessionId));
    // The composer mounts this markup after it returns.
    faceSoon(sessionId);
    return `<button type="button" class="composer-council-button" data-action="council" data-session-id="${escape(sessionId)}" aria-haspopup="dialog" aria-expanded="${Boolean(panel) && panelSession === sessionId}" aria-busy="${pending.has(sessionId)}" ${on ? 'data-on' : ''} aria-label="${escape(label)}" data-tip="${escape(label)}"><span class="council-glyph" data-cue="${cue}" aria-hidden="true">${COUNCIL_ICON}</span><span class="sr-only">Council</span></button>`;
  }
  /** The strip's slot inside the prompt box: always there (empty while hidden), so the strip updates in place. */
  function strip(sessionId: string): string {
    const team = host.team(sessionId), html = team ? stripHtml(team) : '';
    // A missing team cache is not a loaded reviewer cycle: avoid beginning the
    // motion quiet window until the first actual team snapshot is available.
    if (team) loaded(sessionId);
    // An explicit empty strip is the baseline for future Council round entrance.
    // A strip already present on first paint is not a newly started review.
    if (!html && (team || host.loaded(sessionId))) motion(sessionId, 'strip', '', null, () => []);
    return `<div class="council-strip-slot" data-session-id="${escape(sessionId)}">${html}</div>`;
  }

  let inspectionVersion = '';
  /** The inspector follows acknowledged native Council state, not an optimistic switch. */
  function syncInspection(sessionId: string, team: TeamSnapshot | null): void {
    if (!panel || panel.dataset.compact) return;
    const current = panel.querySelector<HTMLElement>('.council-inspection');
    if (!team?.config.council || team.sessionId !== sessionId) {
      if (current) {
        const restoreFocus = current.contains(document.activeElement);
        current.remove();
        // Disconnect before invalidating: fence pending reads and erase old evidence.
        current.dispatchEvent(new Event('council-evidence-invalidated'));
        if (restoreFocus) panel.querySelector<HTMLElement>('.council-switch')?.focus({ preventScroll: true });
      }
      return;
    }
    // Native team events can revoke approval or replace findings without closing
    // the settings panel. Use the acknowledged snapshot, not an optimistic draft.
    const version = JSON.stringify([team.sessionId, team.councilSince, team.revision,
      team.updatedAt, team.status, team.councilStatus]);
    if (current) {
      if (inspectionVersion !== version) {
        inspectionVersion = version;
        current.dispatchEvent(new Event('council-evidence-invalidated'));
      }
      return;
    }
    inspectionVersion = version;
    const inspection = createCouncilInspector(includeLocalUsage => host.call('architect_council_inspect', { sessionId, ...(includeLocalUsage ? { includeLocalUsage: true } : {}) }), sessionId);
    panel.querySelector<HTMLElement>('.council-recovery, .council-foot')!.before(inspection);
    inspection.addEventListener('toggle', () => requestAnimationFrame(() => placeNow?.()));
  }

  function paint(sessionId: string, resetReviewerFields = false): void {
    if (!panel || panelSession !== sessionId) return;
    const shown = shownConfig(sessionId), values = shown ?? councilDefaults();
    // One description under the title: what Council does, then what turning it on costs (or, off, what the choices do).
    const about = `${ABOUT} ${shown ? NOTE_ON : host.team(sessionId) ? NOTE_OFF : NOTE_NO_TEAM}`, aboutLine = panel.querySelector<HTMLElement>('#council-about')!;
    if (aboutLine.textContent !== about) aboutLine.textContent = about;
    // Council on, the team resting, and no round yet: say so quietly.
    const team = host.team(sessionId), idle = Boolean(shown && team && !teamActive(team) && !councilProgress(team)?.rounds.length);
    syncInspection(sessionId, team);
    const idleLine = panel.querySelector<HTMLElement>('.council-idle')!;
    if (idleLine.hidden === idle) idleLine.hidden = !idle;
    // Raise max rounds: how many this cycle has used, under its title.
    if (panel.dataset.compact === 'maxRounds') {
      const used = `${roundsUsed(sessionId)} of ${values.maxRounds} rounds used`, usedLine = panel.querySelector<HTMLElement>('#council-maxRounds')!;
      if (usedLine.textContent !== used) usedLine.textContent = used;
    }
    const failure = failures.get(sessionId) ?? '';
    panel.querySelector<HTMLInputElement>('.council-switch')!.checked = Boolean(shown);
    if (!panel.dataset.compact) {
      const draft = selection(sessionId), bots = reviewerBots.get(sessionId) ?? [], executor = host.executorBotId?.(sessionId);
      const list = panel.querySelector<HTMLElement>('.council-bots')!;
      const assignedSkills = [...new Set(bots.filter(bot => draft.ids.includes(bot.id) && !draft.nested[bot.id]).flatMap(bot => bot.skills ?? []))].sort();
      const extraSeats = draft.automaticReviewers ?? 0;
      const minBots = extraSeats > 0 ? 1 : 2;
      const totalSeats = draft.ids.length + extraSeats;
      const extraOptions = Array.from({ length: Math.max(0, 8 - draft.ids.length) + 1 }, (_, n) =>
        `<option value="${n}"${n === extraSeats ? ' selected' : ''}>${n}</option>`).join('');
      const missing = draft.ids.filter(id => !bots.some(bot => bot.id === id)).map(id => `<label class="council-bot-choice is-unavailable"><input type="checkbox" data-reviewer-bot="${escape(id)}" checked><span class="council-bot-info"><strong>${escape(id)}</strong><small>Selected reviewer · remove to choose another bot</small></span><span class="council-bot-state">${reviewerLoads.has(sessionId) ? 'Unavailable' : 'Missing bot'}</span></label>`).join('');
      const markup = draft.selected ? `<p class="council-bot-heading">Task reviewers · ${minBots}–8 distinct bots</p><label class="council-mixed">Additional automatic Architect reviewers<select data-council-automatic aria-label="Additional automatic Architect reviewers">${extraOptions}</select></label><p class="council-bot-hint">Root Council: ${totalSeats} of 2–8 combined seats; every source is required.</p>${reviewerLoads.has(sessionId) ? `<p role="status">${escape(reviewerLoads.get(sessionId)!)}</p>` : ''}${bots.length ? bots.map(bot => {
        const unavailable = bot.paused || bot.available === false || bot.id === executor || host.harnessAvailable?.(bot.provider) === false;
        // An unavailable reviewer cannot be added, but an existing selection must remain removable.
        const checked = draft.ids.includes(bot.id), disabled = unavailable && !checked;
        const reason = bot.id === executor ? 'Executor' : bot.paused ? 'Paused' : bot.available === false ? (bot.reason || 'Unavailable') : host.harnessAvailable?.(bot.provider) === false ? 'Harness unavailable' : 'Available';
        const child = draft.nested[bot.id];
        const role = checked ? `<div class="council-child-settings"><label>Review role for ${escape(bot.name)}<select data-council-bot-role data-council-bot-id="${escape(bot.id)}" aria-label="Review role for ${escape(bot.name)}"><option value="direct">Direct reviewer</option><option value="nested"${child ? ' selected' : ''}>Own Council (task-isolated)</option></select></label>${child ? `<label>Child reviewers for ${escape(bot.name)}<input data-council-child-reviewers data-council-bot-id="${escape(bot.id)}" aria-label="Child reviewers for ${escape(bot.name)}" type="number" min="2" max="8" step="1" value="${child.childReviewers}"></label><label>Child target for ${escape(bot.name)}<input data-council-child-target data-council-bot-id="${escape(bot.id)}" aria-label="Child target for ${escape(bot.name)}" type="number" min="1" max="10" step="0.5" value="${child.childTarget}"></label><label>Child max rounds for ${escape(bot.name)}<input data-council-child-rounds data-council-bot-id="${escape(bot.id)}" aria-label="Child max rounds for ${escape(bot.name)}" type="number" min="1" max="100" step="1" value="${child.childMaxRounds}"></label><label>Escalation policy for ${escape(bot.name)}<select data-council-child-escalation data-council-bot-id="${escape(bot.id)}" aria-label="Escalation policy for ${escape(bot.name)}"><option value="always_nested">Always nested</option><option value="on_trigger"${child.escalationPolicy === 'on_trigger' ? ' selected' : ''}${(strategyDraft.get(sessionId) ?? shown?.strategy) === 'escalated' ? ' disabled' : ''}>On trigger (S2 unavailable)</option></select></label><small>On-trigger is an inactive preference outside S2; native preliminary review is not available yet.</small><small>Child reviewers run in isolated read-only native sessions. Completion requires independently authenticated callbacks.</small>` : ''}</div>` : '';
        return `<label class="council-bot-choice${unavailable ? ' is-unavailable' : ''}"><input type="checkbox" data-reviewer-bot="${escape(bot.id)}" ${checked ? 'checked' : ''} ${disabled ? 'disabled' : ''}><span class="council-bot-info"><strong>${escape(bot.name)}</strong><small>${escape(bot.role || 'Reviewer')} · ${escape(bot.provider)} / ${escape(bot.model)}</small></span><span class="council-bot-state">${escape(reason)}</span></label>${role}`;
      }).join('') : !reviewerLoads.has(sessionId) ? '<p role="status">No configured bots available.</p>' : ''}${missing}<p class="council-bot-hint">${draft.ids.length} of ${minBots}–8 reviewers selected${draft.ids.length < minBots ? ` · select at least ${minBots} to apply` : ''}</p>${draft.ids.length >= 2 && new Set(draft.ids.map(id => bots.find(bot => bot.id === id)).filter((bot): bot is ReviewerBot => Boolean(bot)).map(bot => `${bot.provider}:${bot.model}`)).size < draft.ids.filter(id => bots.some(bot => bot.id === id)).length ? '<p class="council-bot-hint">These bots share a provider/model; model diversity is reduced.</p>' : ''}<div class="council-review-permissions" role="group" aria-label="Optional reviewer skills"><small>Optional skills (unavailable items are reported; required skills always block)</small>${assignedSkills.length ? assignedSkills.map(id => `<label><input type="checkbox" data-council-optional-skill="${escape(id)}" ${draft.optionalSkills?.includes(id) ? 'checked' : ''}><span>${escape(id)}</span></label>`).join('') : '<small>No assigned skills in selected bots.</small>'}</div><div class="council-review-permissions" role="group" aria-label="Required native skill checks"><small>Require a native pinned-input integrity check before Council can pass. This is not a project test.</small>${assignedSkills.length ? assignedSkills.map(id => `<label><input type="checkbox" data-council-required-check="${escape(id)}" ${draft.checkSkills?.includes(id) ? 'checked' : ''}><span>${escape(id)}</span></label>`).join('') : '<small>No assigned skills.</small>'}</div><div class="council-review-permissions"><label><input type="checkbox" data-council-scoped ${draft.scoped ? 'checked' : ''}> Allow one exact native host action (file inspector)</label>${draft.scoped ? `<label>Relative file path<input type="text" data-council-path maxlength="240" autocomplete="off" placeholder="src/example.ts" value="${escape(draft.fileScope ?? '')}" aria-label="Allowed reviewer file path"></label>` : ''}<small>Read-only by default; this per-task action never grants shell or checkout writes.</small></div>` : '';
      const focusedBot = (document.activeElement as HTMLElement | null)?.closest<HTMLInputElement>('[data-reviewer-bot]')?.dataset.reviewerBot;
      const activeField = document.activeElement as HTMLElement | null;
      const focusedAutomatic = activeField?.hasAttribute('data-council-automatic') ?? false;
      const focusedChild = activeField?.dataset.councilBotId;
      const focusedChildKind = ['data-council-bot-role', 'data-council-child-reviewers', 'data-council-child-target', 'data-council-child-rounds', 'data-council-child-escalation'].find(attribute => activeField?.hasAttribute(attribute));
      const focusedPolicyKind = ['data-council-optional-skill', 'data-council-required-check', 'data-council-scoped', 'data-council-path'].find(attribute => activeField?.hasAttribute(attribute));
      const focusedPolicySkill = focusedPolicyKind === 'data-council-optional-skill' ? activeField?.dataset.councilOptionalSkill
        : focusedPolicyKind === 'data-council-required-check' ? activeField?.dataset.councilRequiredCheck : undefined;
      // Compare parsed markup with parsed markup. Browser serialization normalizes
      // boolean attributes and whitespace, so comparing it with the raw template
      // would detach live controls even when the roster and policy are unchanged.
      const nextRoster = document.createElement('template');
      nextRoster.innerHTML = markup;
      if (resetReviewerFields || list.innerHTML !== nextRoster.innerHTML) {
        // Actual changes and explicit rejections still reconcile input properties.
        const scroll = list.scrollTop;
        list.replaceChildren(nextRoster.content);
        list.scrollTop = scroll;
      }
      if (focusedBot && !list.contains(document.activeElement)) {
        const next = list.querySelector<HTMLInputElement>(`[data-reviewer-bot="${CSS.escape(focusedBot)}"]:not(:disabled)`) ?? list.querySelector<HTMLInputElement>('input:not(:disabled)');
        next?.focus({ preventScroll: true });
      }
      // Keep the automatic reviewer selector in the dialog's tab sequence after a roster repaint.
      if (focusedAutomatic && !list.contains(document.activeElement)) {
        list.querySelector<HTMLSelectElement>('[data-council-automatic]')?.focus({ preventScroll: true });
      }
      if (focusedChild && focusedChildKind && !list.contains(document.activeElement)) {
        list.querySelector<HTMLElement>(`[${focusedChildKind}][data-council-bot-id="${CSS.escape(focusedChild)}"]`)?.focus({ preventScroll: true });
      }
      if (focusedPolicyKind && !list.contains(document.activeElement)) {
        const selector = focusedPolicySkill === undefined ? `[${focusedPolicyKind}]`
          : `[${focusedPolicyKind}="${CSS.escape(focusedPolicySkill)}"]`;
        list.querySelector<HTMLElement>(selector)?.focus({ preventScroll: true });
      }
      list.hidden = !draft.selected;
    }
    // Which row had focus before this paint (its focused option may be hidden below).
    const hadFocus = document.activeElement?.closest<HTMLElement>('.council-panel [data-field]') ?? null;
    for (const { key, options, name } of FIELDS) {
      const group = panel.querySelector<HTMLElement>(`[data-field="${key}"]`)!;
      // A value set elsewhere (native allows any target, 1-100 rounds) shows as one more, selected option.
      let extra = group.querySelector<HTMLElement>('[data-extra]');
      if (options.includes(values[key])) extra?.remove();
      else {
        if (!extra) { extra = document.createElement('button'); extra.setAttribute('type', 'button'); extra.dataset.extra = ''; }
        extra.dataset.value = String(values[key]); extra.textContent = name(values[key]);
        // In numeric order among the offered options.
        const after = [...group.querySelectorAll<HTMLElement>(':scope > button:not([data-extra])')].find(option => Number(option.dataset.value) > values[key]) ?? null;
        if (extra.nextElementSibling !== after || extra.parentElement !== group) group.insertBefore(extra, after);
      }
      // A value that arrives while the panel is open fades in; the panel's own opening is the first sight.
      motion(sessionId, `panel${panelCount}:extra:${key}`, extra?.isConnected ? extra.dataset.value! : '', extra?.isConnected ? extra : null, element => fade(element));
      let selected: HTMLElement | null = null;
      const buttons = [...group.querySelectorAll<HTMLElement>('button')];
      for (const option of buttons) {
        const selectingBots = selection(sessionId).selected;
        const on = option.dataset.reviewersSource === 'selected'
          ? selectingBots
          : key !== 'reviewers' || !selectingBots ? Number(option.dataset.value) === values[key] : false;
        option.setAttribute('aria-pressed', String(on));
        if (on) selected = option;
      }
      // Compact from the strip: Lower target offers the current target and those below it; Raise max rounds only more rounds
      // than the team has used.
      if (panel.dataset.compact === 'target' && key === 'target') for (const option of buttons) option.hidden = Number(option.dataset.value) >= values.target;
      if (panel.dataset.compact === 'maxRounds' && key === 'maxRounds') for (const option of buttons) option.hidden = Number(option.dataset.value) <= roundsUsed(sessionId);
      // One Tab stop per row: the selected option (else, raising max rounds, your default limit when it is more than the rounds
      // used, else the first shown); arrows move within it.
      // (Lower target: the highest target below the current one.)
      const preferred = panel.dataset.compact === 'maxRounds' && key === 'maxRounds' ? buttons.find(option => !option.hidden && Number(option.dataset.value) === councilDefaults().maxRounds)
        : panel.dataset.compact === 'target' && key === 'target' ? buttons.filter(option => !option.hidden).at(-1) : undefined;
      const stop = selected && !selected.hidden ? selected : preferred ?? buttons.find(option => !option.hidden);
      for (const option of buttons) option.tabIndex = option === stop ? 0 : -1;
      // An option that had focus and is now hidden (Lower target to a value still above the lowest) hands focus to the row's
      // new Tab stop, so focus never drops to <body>.
      const focused = buttons.find(option => option === document.activeElement);
      if (focused?.hidden || (!document.activeElement || document.activeElement === document.body) && hadFocus === group) stop?.focus({ preventScroll: true });
      trackSegment(group, selected);
    }
    const error = panel.querySelector<HTMLElement>('.council-error')!, failed = failure && notChanged(failure);
    if (error.textContent !== failed) error.textContent = failed;
    error.hidden = !failure;
    const recovery = panel.querySelector<HTMLElement>('.council-recovery');
    if (recovery) {
      const team = host.team(sessionId);
      recovery.hidden = !(team?.config.council?.nestedBotReviewers?.length
        && ['paused', 'failed', 'interrupted'].includes(team.status));
      const control = recovery.querySelector<HTMLButtonElement>('[data-council-recover]')!;
      control.disabled = recoveringChildren.has(sessionId);
      control.setAttribute('aria-busy', String(control.disabled));
      const feedback = recovery.querySelector<HTMLElement>('.council-recovery-feedback')!;
      const result = recoveryFeedback.get(sessionId);
      feedback.textContent = result?.message ?? '';
      feedback.hidden = !result?.message;
      feedback.setAttribute('role', result?.denied ? 'alert' : 'status');
    }
    // Beside Target score: native's current lowest, so lowering it is an informed choice.
    const status = host.team(sessionId)?.councilStatus, lowest = status?.lowest, open = status?.state === 'reviewing' || status?.state === 'dispatch';
    const lowestNote = shown && typeof lowest === 'number' ? ` · lowest ${open ? 'so far' : 'now'} ${formatScore(lowest)}` : '';
    const lowestLine = panel.querySelector<HTMLElement>('.council-lowest')!;
    if (lowestLine.textContent !== lowestNote) lowestLine.textContent = lowestNote;
    const strategySelect = panel.querySelector<HTMLSelectElement>('[data-council-strategy]');
    const effectiveStrategy = strategyDraft.get(sessionId) ?? values.strategy ?? 'parallel';
    if (strategySelect) strategySelect.value = effectiveStrategy;
    for (const option of panel.querySelectorAll<HTMLElement>('.council-s2-trigger-policy')) {
      option.hidden = effectiveStrategy !== 'escalated';
    }
    const escalationToggle = panel.querySelector<HTMLInputElement>('[data-council-force-escalation]');
    // Native omits false from persisted S2 policies. An unsaved S2 selection is
    // on-demand; only an explicit user choice may require immediate escalation.
    if (escalationToggle) escalationToggle.checked = escalationDraft.get(sessionId)
      ?? (!strategyDraft.has(sessionId) && values.forceEscalation === true);
    panel.querySelector<HTMLInputElement>('.council-new-threads')!.checked = councilForNewThreads();
    // The switch is busy while an automatic team starts for it.
    const sw = panel.querySelector<HTMLInputElement>('.council-switch')!, starting = pending.has(sessionId) && !host.team(sessionId);
    if (sw.getAttribute('aria-busy') !== String(starting)) sw.setAttribute('aria-busy', String(starting));
    placeNow?.();
  }

  /** Keeps the composer's thread's button, strip and open panel on the true state without redrawing the composer. */
  function sync(sessionId: string): void {
    if (panel && panelSession !== sessionId) close();
    if (host.team(sessionId)) loaded(sessionId);
    refresh(sessionId);
  }
  /** A compact panel belongs to the strip control that opened it. A redrawn strip hands it the same control; once the
   *  control is gone (the target passed, the limit raised) the panel closes and focus goes to the composer's prompt. */
  function keepOpener(): void {
    if (!panel?.dataset.compact || opener?.isConnected) return;
    const again = document.querySelector<HTMLElement>(`#composer .council-strip [data-council-focus="${panel.dataset.compact}"]`);
    if (again) { opener = again; again.setAttribute('aria-expanded', 'true'); return; }
    opener = undefined;
    close();
    document.querySelector<HTMLElement>('#prompt')?.focus({ preventScroll: true });
  }
  /** Once per frame, on whichever button is mounted then: asking pops the glyph (the composer may rebuild the button). */
  let faceFrame = 0, faceThread = '';
  function faceSoon(sessionId: string): void {
    faceThread = sessionId;
    faceFrame ||= requestAnimationFrame(() => {
      faceFrame = 0;
      const live = document.querySelector<HTMLElement>(BUTTON);
      if (live?.dataset.sessionId !== faceThread) return;
      const { cue } = face(host.team(faceThread));
      motion(faceThread, 'face-cue', cue, live.querySelector<HTMLElement>('.council-glyph'), element => cue === 'asking' ? pop(element) : []);
    });
  }
  function refresh(sessionId: string, resetReviewerFields = false): void {
    const current = document.querySelector<HTMLElement>(BUTTON);
    if (current?.dataset.sessionId === sessionId) {
      observe(sessionId);
      const { label, on, cue } = face(host.team(sessionId));
      if (current.getAttribute('aria-label') !== label) {
        current.setAttribute('aria-label', label); current.dataset.tip = label;
        // Its tooltip, if showing, follows: the tooltip module has no update call, so the bubble's text changes here and a
        // scroll event (which the module listens for) places it again.
        const bubble = document.querySelector<HTMLElement>('.tip-bubble.tip-visible');
        if (bubble && (current.matches(':hover') || current.contains(document.activeElement))) { bubble.textContent = label; document.dispatchEvent(new Event('scroll')); }
      }
      current.toggleAttribute('data-on', on); current.querySelector<HTMLElement>('.council-glyph')!.dataset.cue = cue;
      current.setAttribute('aria-busy', String(pending.has(sessionId)));
      faceSoon(sessionId);
    }
    const slot = document.querySelector<HTMLElement>(`#composer .council-strip-slot[data-session-id="${CSS.escape(sessionId)}"]`), team = host.team(sessionId);
    if (slot) paintStrip(slot, team, host.loaded(sessionId));
    paint(sessionId, resetReviewerFields);
    keepOpener();
  }

  /** Native answers in the order asked; what stays shown is the newest request, then native's answer. */
  /** `remember`: save as the default for new threads (the composer panel), not when opened from an asking card. */
  function apply(sessionId: string, next: CouncilConfig | null, remember = true): Promise<void> {
    if (next?.strategy === 'escalated' && next.nestedBotReviewers?.some(child => child.escalationPolicy === 'on_trigger')) {
      selectedError(sessionId, 'On-trigger preliminary review is not available in S2. Choose Always nested or another strategy.');
      return Promise.resolve();
    }
    const entry = pending.get(sessionId) ?? { tail: Promise.resolve(), count: 0, asked: next };
    entry.count++; entry.asked = next;
    pending.set(sessionId, entry); failures.delete(sessionId);
    // The button and the panel show the change as on its way.
    refresh(sessionId);
    entry.tail = entry.tail.then(async () => {
      let reason = '';
      try {
        if (next && !host.team(sessionId) && !await host.startTeam(sessionId)) {
          // The user moved to another thread while the team started: nothing to report.
          if (document.querySelector<HTMLElement>(BUTTON)?.dataset.sessionId !== sessionId) return;
          throw new Error('The team could not start. Try again.');
        }
        const was = host.team(sessionId);
        const team = await host.call<TeamSnapshot | null>('architect_set_council', { sessionId, council: next });
        // A lowered target that is still above the lowest score: say so.
        const lowest = was?.councilStatus?.lowest;
        if (next && was?.config.council && next.target < was.config.council.target && typeof lowest === 'number' && lowest < next.target) host.announce(`Target ${formatScore(next.target)}. Lowest score ${formatScore(lowest)} is still below it.`);
        if (team) host.updated(team);
        else if (next) throw new Error('This task has no team.');
        if (next && remember) saveCouncilDefaults(next);
        // Turning Council on or off is read aloud too (the badge and panel change silently otherwise).
        if (next && !was?.config.council) host.announce(`Council is on. Target ${formatScore(next.target)}.`);
        else if (!next && was?.config.council) host.announce('Council is off.');
      } catch (cause) { reason = cause instanceof Error ? cause.message : String(cause); }
      finally {
        // Only the newest request's outcome is shown; an older one's was overtaken.
        if (--entry.count) return;
        pending.delete(sessionId);
        // Keep the UI synchronized with the native snapshot after success or refusal.
        // A rejected optimistic selected roster must not remain as though it were persisted.
        reviewerDraft.delete(sessionId);
        strategyDraft.delete(sessionId);
        escalationDraft.delete(sessionId);
        if (reason) {
          failures.set(sessionId, reason);
          // Closed since: say it now, and show it when the panel opens again for this thread.
          // Read aloud whether or not the panel is open (it also shows it, in its alert).
          host.announce(notChanged(reason));
        }
        refresh(sessionId, Boolean(reason));
      }
    });
    return entry.tail;
  }

  async function recoverInterruptedChild(sessionId: string): Promise<void> {
    const team = host.team(sessionId);
    if (recoveringChildren.has(sessionId)
      || !team?.config.council?.nestedBotReviewers?.length
      || !['paused', 'failed', 'interrupted'].includes(team.status)) return;
    recoveringChildren.add(sessionId);
    recoveryFeedback.delete(sessionId);
    paint(sessionId);
    try {
      // Native owns the authorization, immutable cycle and replacement; its
      // returned root snapshot is intentionally unchanged and must not replace
      // a newer UI snapshot while the request was in flight.
      await host.call<TeamSnapshot>('architect_control', { sessionId, action: 'recover' });
      const message = 'An unstarted child reservation was recovered. Reopen review evidence to inspect it, then resume the team separately.';
      recoveryFeedback.set(sessionId, { message, denied: false });
      host.announce(message);
    } catch {
      // Native recovery failures may include private task paths or session details.
      // Never echo backend text into the modal or the accessible live region.
      const message = 'Child Council recovery denied. Inspect the child Council state before retrying.';
      recoveryFeedback.set(sessionId, { message, denied: true });
      host.announce(message);
    } finally {
      recoveringChildren.delete(sessionId);
      paint(sessionId);
    }
  }

  function close(focus = false): void {
    if (!panel) return;
    const closing = panel;
    // A refusal seen in the panel is done with; one that lands after closing waits for the next open.
    failures.delete(panelSession);
    panel = undefined; panelSession = ''; placeNow = undefined; cleanup?.(); cleanup = undefined;
    hidePopover(closing);
    const current = document.querySelector<HTMLElement>(BUTTON), back = opener?.isConnected ? opener : current;
    current?.setAttribute('aria-expanded', 'false'); opener?.setAttribute('aria-expanded', 'false'); opener = undefined; expandedOpener = '';
    if (focus) back?.focus({ preventScroll: true });
  }

  /** `focusField`: the row to focus first (Lower target opens on Target score); otherwise the switch. */
  function open(anchor: HTMLElement, sessionId: string, focusField?: Field): void {
    if (panel && panelSession === sessionId) { close(); return; }
    close();
    panelSession = sessionId; opener = anchor; panelCount++;
    expandedOpener = anchor.dataset.councilFocus ? `${sessionId}:${anchor.dataset.councilFocus}` : '';
    panel = document.createElement('div');
    panel.className = 'floating-menu council-panel';
    // From the strip (Lower target, Raise max rounds): compact, that one row, no intro.
    if (anchor.closest('.council-strip')) panel.dataset.compact = focusField ?? 'target';
    panel.setAttribute('role', 'dialog');
    panel.setAttribute('aria-labelledby', 'council-title');
    panel.innerHTML = `<div class="council-panel-head"><label id="council-title" for="council-switch">Council</label><input id="council-switch" class="ds-toggle council-switch" type="checkbox" role="switch" tabindex="0" aria-describedby="council-about"></div><p id="council-about">${ABOUT}</p><p class="council-idle" role="status" hidden>No changes to review yet</p>${FIELDS.map(({ key, label, options, name }) => `<div class="council-field" data-field-row="${key}"><span id="council-${key}">${label}${key === 'target' ? '<small class="council-lowest"></small>' : ''}</span><div class="ds-seg" role="group" aria-labelledby="council-${key}" data-field="${key}">${options.map(value => `<button type="button" data-value="${value}" aria-pressed="false"${key === 'reviewers' && !value ? ` aria-label="${AUTO}" data-tip="${AUTO}"` : ''}>${name(value)}</button>`).join('')}${key === 'reviewers' ? '<button type="button" data-reviewers-source="selected" aria-label="Selected bots" data-tip="Review with existing configured bots" aria-pressed="false">Bots</button>' : ''}</div></div>`).join('')}${!panel.dataset.compact ? '<div class="council-strategy-field"><label>Review strategy<select data-council-strategy aria-label="Review strategy"><option value="parallel">Parallel (original)</option><option value="escalated">Escalated — on demand / two rounds</option><option value="two_phase">Two-phase — independent challenge round</option></select></label><small>Two-phase requires fresh independent read-only challenges from the enabled root and child sources; native evidence gates remain mandatory.</small><label class="council-s2-trigger-policy" hidden><input type="checkbox" data-council-force-escalation> Require immediate S2 escalation</label><small class="council-s2-trigger-policy" hidden>Unchecked: escalate only on native score, critical finding, missing evidence or conflict triggers. No extra reviewer sources are enabled.</small></div>' : ''}<div class="council-bots" role="group" aria-label="Selected reviewer bots" hidden></div><p class="council-error" role="alert" hidden></p><div class="council-foot"><label class="council-new"><input type="checkbox" class="council-new-threads" tabindex="0"><span>Start new threads with Council on</span></label></div>`;
    document.body.append(panel);
    if (!panel.dataset.compact) {
      const editor = createCouncilCriteriaEditor(
        shownConfig(sessionId) ?? councilDefaults(),
        () => shownConfig(sessionId),
        config => { void apply(sessionId, config, !anchor.closest('.council-strip')); },
        reason => selectedError(sessionId, reason),
      );
      panel.querySelector<HTMLElement>('.council-foot')!.before(editor);
      // This is an explicit, narrow native recovery action for a resting root,
      // not a shortcut around the interrupted reviewer/leaf authority gates.
      const recovery = document.createElement('section');
      recovery.className = 'council-recovery';
      recovery.setAttribute('aria-label', 'Child Council recovery');
      recovery.hidden = true;
      recovery.innerHTML = '<button type="button" class="ds-btn" data-council-recover>Recover interrupted child Council</button>' +
        '<small>Eligible unstarted children or fully stopped, unscored read-only reviews restart with fresh sessions. Completed, active or revoked reviewer work is never reused; resume the team separately.</small>' +
        '<p class="council-recovery-feedback" aria-live="polite" hidden></p>';
      panel.querySelector<HTMLElement>('.council-foot')!.before(recovery);
      // Opening or changing the disclosure alters the popover's natural height.
      // Reposition after the staged editor has updated its visibility.
      const positionEditor = () => requestAnimationFrame(() => placeNow?.());
      editor.addEventListener('click', positionEditor);
      editor.addEventListener('change', positionEditor);
    }
    // Compact (from the strip): only the row it opened on, titled by what it does (a heading, no longer the switch's label).
    if (panel.dataset.compact) {
      for (const row of panel.querySelectorAll<HTMLElement>('[data-field-row]')) row.hidden = row.dataset.fieldRow !== panel.dataset.compact;
      const title = panel.querySelector<HTMLElement>('#council-title')!;
      title.removeAttribute('for'); title.textContent = panel.dataset.compact === 'target' ? 'Lower target' : 'Raise max rounds';
      // Raise max rounds: the title names the row and its line says how many rounds were used (said once each).
      if (panel.dataset.compact === 'maxRounds') {
        const group = panel.querySelector<HTMLElement>('[data-field="maxRounds"]')!;
        group.setAttribute('aria-labelledby', 'council-title'); group.setAttribute('aria-describedby', 'council-maxRounds');
      }
    }
    const place = () => {
      // Anchored to the control that opened it; the composer button again if that one is gone (a redraw).
      const current = opener?.isConnected ? opener : document.querySelector<HTMLElement>(BUTTON);
      if (!panel || !current) return;
      const rect = current.getBoundingClientRect(), width = Math.min(selection(sessionId).selected && !panel.dataset.compact ? 340 : PANEL_WIDTH, window.innerWidth - 24);
      panel.style.width = `${width}px`;
      panel.style.left = `${Math.max(12, Math.min(window.innerWidth - width - 12, rect.left + rect.width / 2 - width / 2))}px`;
      // Above it when it fits (the composer), else on the roomier side; never over the opener: capped to the space and
      // scrolling inside.
      panel.style.maxHeight = '';
      // Its full height with borders (max-height counts them), so a panel with room never scrolls.
      const room = { above: rect.top - 22, below: window.innerHeight - rect.bottom - 22 }, natural = panel.offsetHeight;
      const above = natural <= room.above || room.above >= room.below;
      panel.style.maxHeight = `${Math.max(0, Math.min(natural, above ? room.above : room.below))}px`;
      panel.style.bottom = above ? `${window.innerHeight - rect.top + 10}px` : '';
      panel.style.top = above ? '' : `${rect.bottom + 10}px`;
      panel.dataset.placement = above ? 'above' : 'below';
    };
    loadReviewerBots(sessionId);
    paint(sessionId);
    place(); placeNow = place;
    showPopover(panel, anchor);
    anchor.setAttribute('aria-expanded', 'true');
    const field = focusField && panel.querySelector<HTMLElement>(`[data-field="${focusField}"]`);
    // Focus starts on the row's Tab stop (paint chose it: the selection, or for Raise max rounds your default limit).
    (field?.querySelector<HTMLElement>('button[tabindex="0"]:not([hidden])') ?? field?.querySelector<HTMLElement>('button:not([hidden])') ?? panel.querySelector<HTMLElement>('.council-switch')!).focus({ preventScroll: true });

    // Lowering the target from the strip is for this thread only; the composer panel also sets the defaults.
    const remember = !anchor.closest('.council-strip');
    const onChange = (event: Event) => {
      const input = event.target as HTMLInputElement;
      if (input.classList.contains('council-new-threads')) { setCouncilForNewThreads(input.checked); return; }
      if (input.hasAttribute('data-council-strategy')) {
        const strategy = input.value === 'escalated' ? 'escalated' : input.value === 'two_phase' ? 'two_phase' : 'parallel';
        const current = shownConfig(sessionId);
        if (strategy !== 'parallel' && (current ?? councilDefaults()).maxRounds < 2) {
          selectedError(sessionId, 'Escalated and two-phase Council require at least two review rounds.');
          return;
        }
        failures.delete(sessionId);
        if (current) void apply(sessionId, { ...current, strategy,
          forceEscalation: strategy === 'escalated' && current.strategy === 'escalated' && current.forceEscalation === true }, remember);
        else {
          strategyDraft.set(sessionId, strategy);
          escalationDraft.delete(sessionId);
          paint(sessionId);
        }
        return;
      }
      if (input.hasAttribute('data-council-force-escalation')) {
        const current = shownConfig(sessionId);
        if ((strategyDraft.get(sessionId) ?? current?.strategy ?? 'parallel') !== 'escalated') return;
        escalationDraft.set(sessionId, input.checked);
        failures.delete(sessionId);
        if (current) void apply(sessionId, { ...current, strategy: 'escalated', forceEscalation: input.checked }, remember);
        else paint(sessionId);
        return;
      }
      if (input.hasAttribute('data-council-bot-role') || input.hasAttribute('data-council-child-reviewers')
        || input.hasAttribute('data-council-child-target') || input.hasAttribute('data-council-child-rounds')
        || input.hasAttribute('data-council-child-escalation')) {
        const draft = selection(sessionId), id = input.dataset.councilBotId!;
        if (!draft.ids.includes(id)) { selectedError(sessionId, 'Select this bot before assigning its Council role.'); return; }
        const nested = { ...draft.nested };
        if (input.hasAttribute('data-council-bot-role')) {
          if (input.value === 'nested') nested[id] = nested[id] ?? {
            childReviewers: 2, childTarget: (shownConfig(sessionId) ?? councilDefaults()).target,
            childMaxRounds: (shownConfig(sessionId) ?? councilDefaults()).maxRounds,
          };
          else delete nested[id];
        } else {
          const current = nested[id];
          if (!current) { selectedError(sessionId, 'This bot is not configured as a child Council.'); return; }
          if (input.hasAttribute('data-council-child-escalation')) {
            if (input.value !== 'always_nested' && input.value !== 'on_trigger') {
              selectedError(sessionId, 'Choose a valid child escalation policy.'); return;
            }
            nested[id] = { ...current };
            if (input.value === 'on_trigger') nested[id].escalationPolicy = 'on_trigger';
            else delete nested[id].escalationPolicy;
          } else {
            const value = Number(input.value);
            const field = input.hasAttribute('data-council-child-reviewers') ? 'childReviewers'
              : input.hasAttribute('data-council-child-target') ? 'childTarget' : 'childMaxRounds';
            const bounded = Number.isFinite(value) && value >= (field === 'childReviewers' ? 2 : 1)
              && value <= (field === 'childReviewers' ? 8 : field === 'childTarget' ? 10 : 100)
              && (field === 'childTarget' || Number.isInteger(value));
            if (!bounded || !input.value) { selectedError(sessionId, 'Child Council counts and targets must be within their native limits.'); return; }
            nested[id] = { ...current, [field]: value };
          }
        }
        reviewerDraft.set(sessionId, { ...draft, nested });
        failures.delete(sessionId);
        if (shownConfig(sessionId) && draft.ids.length + (draft.automaticReviewers ?? 0) >= 2) {
          try { void apply(sessionId, selectionConfig(sessionId), remember); }
          catch (cause) { selectedError(sessionId, String(cause)); }
        } else paint(sessionId);
        return;
      }
      if (input.hasAttribute('data-council-automatic')) {
        const draft = selection(sessionId), automaticReviewers = Number(input.value);
        if (!Number.isInteger(automaticReviewers) || automaticReviewers < 0 || automaticReviewers > 7
          || draft.ids.length + automaticReviewers > 8) {
          selectedError(sessionId, 'Council allows at most eight combined reviewer seats.');
          return;
        }
        reviewerDraft.set(sessionId, { ...draft, automaticReviewers });
        failures.delete(sessionId);
        if (shownConfig(sessionId) && draft.ids.length >= (automaticReviewers > 0 ? 1 : 2)) {
          try { void apply(sessionId, selectionConfig(sessionId), remember); }
          catch (cause) { selectedError(sessionId, String(cause)); }
        } else paint(sessionId);
        return;
      }
      if (input.hasAttribute('data-council-scoped') || input.hasAttribute('data-council-path')) {
        const draft = selection(sessionId);
        reviewerDraft.set(sessionId, {
          ...draft,
          scoped: input.hasAttribute('data-council-scoped') ? input.checked : draft.scoped,
          fileScope: input.hasAttribute('data-council-path') ? input.value : draft.fileScope,
          authorizationId: input.hasAttribute('data-council-scoped') && input.checked
            ? (draft.authorizationId || crypto.randomUUID()) : draft.authorizationId,
        });
        if (shownConfig(sessionId) && selectedRosterReady(draft)) {
          try { void apply(sessionId, selectionConfig(sessionId), remember); }
          catch (cause) { selectedError(sessionId, String(cause)); }
        } else paint(sessionId);
        return;
      }
      if (input.hasAttribute('data-council-optional-skill')) {
        const id = input.dataset.councilOptionalSkill!, draft = selection(sessionId);
        const optionalSkills = input.checked ? [...new Set([...(draft.optionalSkills ?? []), id])] : (draft.optionalSkills ?? []).filter(value => value !== id);
        reviewerDraft.set(sessionId, { ...draft, optionalSkills, checkSkills: input.checked ? (draft.checkSkills ?? []).filter(value => value !== id) : draft.checkSkills });
        if (shownConfig(sessionId) && selectedRosterReady(draft)) {
          try { void apply(sessionId, selectionConfig(sessionId), remember); }
          catch (cause) { selectedError(sessionId, String(cause)); }
        } else paint(sessionId);
        return;
      }
      if (input.hasAttribute('data-council-required-check')) {
        const id = input.dataset.councilRequiredCheck!, draft = selection(sessionId);
        const checkSkills = input.checked ? [...new Set([...(draft.checkSkills ?? []), id])] : (draft.checkSkills ?? []).filter(value => value !== id);
        reviewerDraft.set(sessionId, { ...draft, checkSkills, optionalSkills: input.checked ? (draft.optionalSkills ?? []).filter(value => value !== id) : draft.optionalSkills });
        if (shownConfig(sessionId) && selectedRosterReady(draft)) {
          try { void apply(sessionId, selectionConfig(sessionId), remember); }
          catch (cause) { selectedError(sessionId, String(cause)); }
        } else paint(sessionId);
        return;
      }
      if (input.hasAttribute('data-reviewer-bot')) {
        const id = input.dataset.reviewerBot!, draft = selection(sessionId), ids = input.checked ? [...draft.ids, id] : draft.ids.filter(item => item !== id);
        if (ids.length + (draft.automaticReviewers ?? 0) > 8) { input.checked = false; selectedError(sessionId, 'Council allows at most 8 combined reviewer seats.'); return; }
        reviewerDraft.set(sessionId, { ...draft, selected: true, ids, idsEdited: true });
        failures.delete(sessionId);
        if (shownConfig(sessionId) && ids.length >= ((draft.automaticReviewers ?? 0) > 0 ? 1 : 2)) {
          try { void apply(sessionId, selectionConfig(sessionId), remember); } catch (cause) { selectedError(sessionId, String(cause)); }
        } else paint(sessionId);
        return;
      }
      // Classic team setup and no team yet: the user sets the team up first, rather than an automatic team starting.
      if (input.checked && !host.team(sessionId) && host.classicSetup()) {
        input.checked = false; close();
        host.openClassicSetup(document.querySelector<HTMLElement>(BUTTON) ?? anchor);
        return;
      }
      if (!input.checked) { void apply(sessionId, null, remember); return; }
      try { void apply(sessionId, selectionConfig(sessionId), remember); }
      catch (cause) { input.checked = false; selectedError(sessionId, cause instanceof Error ? cause.message : String(cause)); }
    };
    const onClick = (event: MouseEvent) => {
      if ((event.target as Element).closest('[data-council-recover]')) {
        void recoverInterruptedChild(sessionId);
        return;
      }
      const option = (event.target as Element).closest<HTMLElement>('[data-value], [data-reviewers-source]');
      if (!option) return;
      const key = option.closest<HTMLElement>('[data-field]')!.dataset.field as Field;
      const current = shownConfig(sessionId);
      if (option.dataset.reviewersSource === 'selected') {
        const draft = selection(sessionId);
        reviewerDraft.set(sessionId, { ...draft, selected: true, ids: [...draft.ids] });
        failures.delete(sessionId);
        // Configure once the user has actually chosen a valid roster; no partial request.
        if (current && draft.ids.length >= ((draft.automaticReviewers ?? 0) > 0 ? 1 : 2)) {
          try { void apply(sessionId, selectionConfig(sessionId), remember); }
          catch (cause) { selectedError(sessionId, String(cause)); }
        } else paint(sessionId);
        return;
      }
      const value = Number(option.dataset.value);
      if (key === 'reviewers') {
        const draft = selection(sessionId);
        reviewerDraft.set(sessionId, { ...draft, selected: false, ids: [...draft.ids], automaticReviewers: 0 });
      }
      // While Council is off, a reviewer-count click only sets what starts next.
      if (current) apply(sessionId, { ...current, [key]: value, ...(key === 'reviewers' ? { reviewerBotIds: undefined, nestedBotReviewers: undefined, automaticReviewers: undefined, optionalSkillIds: undefined, requiredCheckSkillIds: undefined, reviewPermissions: undefined } : {}) }, remember);
      else { saveCouncilDefaults({ ...councilDefaults(), [key]: value }); paint(sessionId); }
    };
    const onKey = (event: KeyboardEvent) => {
      // An IME cancelling its composition (in the prompt, say) keeps its Escape.
      if (event.key === 'Escape' && !isImeKey(event)) { event.preventDefault(); event.stopPropagation(); close(true); return; }
      // A segmented row is one Tab stop: arrows, Home and End move focus along it.
      const option = (event.target as Element | null)?.closest?.<HTMLElement>('.council-panel .ds-seg > button');
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
      if (option && (step || event.key === 'Home' || event.key === 'End')) {
        const row = [...option.parentElement!.querySelectorAll<HTMLElement>(':scope > button:not([hidden])')], at = row.indexOf(option);
        const next = row[event.key === 'Home' ? 0 : event.key === 'End' ? row.length - 1 : (at + step! + row.length) % row.length];
        // Focus only; Enter or Space picks (buttons do), so arrowing never changes the council.
        event.preventDefault(); for (const button of row) button.tabIndex = button === next ? 0 : -1; next.focus(); return;
      }
      // Tab and Shift+Tab always move inside the panel, in document order (the switch, each row's stop, the footer
      // checkbox), wrapping like a dialog: WebKit would otherwise skip plain checkboxes and leave the panel.
      if (event.key !== 'Tab' || !panel?.contains(document.activeElement)) return;
      const controls = [...panel.querySelectorAll<HTMLElement>('input:not(:disabled), select:not(:disabled), button:not(:disabled), details > summary')].filter(control => control.tabIndex !== -1 && control.offsetParent !== null);
      if (!controls.length) return;
      event.preventDefault();
      const at = controls.indexOf(document.activeElement as HTMLElement), dir = event.shiftKey ? -1 : 1;
      controls[at < 0 ? 0 : (at + dir + controls.length) % controls.length].focus();
    };
    const onOutside = (event: PointerEvent) => {
      const target = event.target as Element;
      // Any Council opener (the composer button, or the strip's Lower target or Raise max rounds) toggles the panel itself.
      if (panel && !panel.contains(target) && !target.closest('[data-action="council"]')) close();
    };
    panel.addEventListener('change', onChange);
    panel.addEventListener('click', onClick);
    document.addEventListener('keydown', onKey, true);
    document.addEventListener('pointerdown', onOutside, true);
    window.addEventListener('resize', place);
    cleanup = () => { document.removeEventListener('keydown', onKey, true); document.removeEventListener('pointerdown', onOutside, true); window.removeEventListener('resize', place); };
  }

  /** The strip's Keep fixing or Accept and finish (Council stays on; the strip reads "Accepted at …"). While one runs all three
   *  actions are busy (still focusable); a failure shows once, in the strip's alert, and focus returns to the button
   *  pressed; done, focus goes to the strip's disclosure (or the prompt once the strip is gone). */
  async function act(sessionId: string, action: 'keep' | 'accept', pressed: HTMLElement): Promise<void> {
    if (actions.get(sessionId)?.busy) return;
    // Capture before refresh can morph the pressed button to a newer snapshot.
    const displayedRevision = pressed.dataset.councilRevision;
    actions.set(sessionId, { busy: true, error: '' }); refresh(sessionId);
    let error = '';
    try {
      if (action === 'keep') await host.keepFixing(sessionId);
      else {
        // Capture the displayed revision before the confirmation. A newer
        // snapshot must never silently replace the review the user accepted.
        const reason = displayedRevision === undefined ? undefined : await host.requestAcceptanceReason(sessionId);
        if (displayedRevision === undefined || reason !== undefined) {
          const team = await host.call<TeamSnapshot | null>('architect_council_accept', councilAcceptanceArgs(sessionId, displayedRevision, reason));
          if (team) host.updated(team);
        }
      }
    } catch (cause) {
      error = `${action === 'keep' ? 'Keep fixing' : 'Accept and finish'} did not go through: ${cause instanceof Error ? cause.message : String(cause)}`;
    }
    // A sent follow-up reads as fixing until native's state changes (which clears this entry).
    actions.set(sessionId, { busy: false, error, sent: action === 'keep' && !error }); refresh(sessionId);
    // After the composer's own redraw (a send rebuilds it), so focus lands on what stays.
    await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
    const again = pressed.isConnected ? pressed : document.querySelector<HTMLElement>(`#composer .council-strip [data-action="${pressed.dataset.action}"]`);
    (error ? again : document.querySelector<HTMLElement>('#composer .council-strip-toggle') ?? document.querySelector<HTMLElement>('#prompt'))?.focus({ preventScroll: true });
  }
  /** The disclosure: the reviewer rows, remembered per thread; collapsed by default. */
  function toggle(sessionId: string): void {
    if (expanded.has(sessionId)) expanded.delete(sessionId); else expanded.add(sessionId);
    refresh(sessionId);
  }
  /** A settled strip's ×: hidden until the next cycle. */
  function dismiss(sessionId: string): void {
    const team = host.team(sessionId);
    if (team) dismissed.add(cycleKey(team));
    refresh(sessionId);
    document.querySelector<HTMLElement>('#prompt')?.focus({ preventScroll: true });
  }
  /** "Turn on for new threads": Council on for a new thread (its team starting, or its first send), with the defaults. */
  /** Resolves to the reason it failed, or '' (also when there was nothing to do). Classic team setup starts no automatic team. */
  const enableForNewThread = async (sessionId: string): Promise<string> => {
    if (!councilForNewThreads() || host.classicSetup()) return '';
    // Team startup and the first send can request Council concurrently. Join the
    // already-started request so the send observes its refusal instead of treating
    // an in-flight setup as a successful no-op.
    const inFlight = pending.get(sessionId);
    if (inFlight) {
      await inFlight.tail;
      return failures.get(sessionId) ?? '';
    }
    if (host.team(sessionId)?.config.council) return '';
    await apply(sessionId, councilDefaults(), false);
    return failures.get(sessionId) ?? '';
  };
  return { button, strip, open, close, sync, act, toggle, dismiss, enableForNewThread };
}

/** Per thread: a strip action under way (all three are busy), its failure, and a Keep fixing already sent. */
const actions = new Map<string, { busy: boolean; error: string; sent?: boolean }>();
/** Threads whose strip shows its reviewer rows; cycles whose settled strip was dismissed. */
const expanded = new Set<string>(), dismissed = new Set<string>();
const cycleKey = (team: TeamSnapshot): string => `${team.sessionId}:${team.councilSince ?? 0}`;

const MARK_PULSE = '<span class="council-pulse" aria-hidden="true"></span>';
/** A seat's score or state, in words for every reader, plus its mark. The shape says what the tone says. */
type SeatState = 'passed' | 'below' | 'failed' | 'stopped' | 'attention' | 'reviewing' | 'quiet';
/** A seat's score or state, in words for every reader, plus its mark. Shape and tone both differ by state, so colour never
 *  carries it alone: a check (saver) at target, a warning (full) below it, a plain cross (no tone) for a reviewer that failed. */
function seatStatus(seat: CouncilSeatWorker, target: number, active: boolean, asking: (sessionId: string) => boolean, first?: number, { lowest = false, accepted = false } = {}): { html: string; spoken: string; tone: string; mark: string; scored: boolean; state: SeatState } {
  const score = seat.council.score;
  if (typeof score === 'number' && Number.isFinite(score)) {
    const passed = score >= target, moved = first !== undefined && formatScore(first) !== formatScore(score);
    // Settled: first → final, the first muted; just the final when they match.
    const html = `${moved ? `<span class="council-first">${formatScore(first!)} → </span>` : ''}${formatScore(score)}`;
    // Below target: the round's lowest seat carries the warning (muted once accepted); the others a quiet open ring.
    // Accepted: every mark neutral (a plain check at target, a ring below), so no warning sits under "Accepted".
    // Below target and not its complete round's lowest (or accepted): a small muted ring, apart from pending reviewers (pulse
    // or clock) and from the lowest's warning.
    const mark = passed ? icon('check') : lowest && !accepted ? icon('alert') : '<span class="council-ring" aria-hidden="true"></span>', tone = accepted ? '' : passed ? 'success' : lowest ? 'full' : '';
    return { html, spoken: `${moved ? `first ${formatScore(first!)}, final ` : ''}${formatScore(score)}, ${passed ? 'at target' : 'below target'}`, tone, mark, scored: true, state: passed ? 'passed' : 'below' };
  }
  const [word, state]: [string, SeatState] = seat.status === 'failed' ? ['Failed', 'failed'] : seat.status === 'stopped' ? ['Stopped', 'stopped'] : seat.status === 'completed' ? ['No score', 'failed']
    : !active ? ['Paused', 'quiet'] : seat.status === 'waiting' || asking(seat.sessionId) ? ['Needs attention', 'attention'] : seat.status === 'running' ? ['Reviewing', 'reviewing'] : ['Queued', 'quiet'];
  const marks: Record<SeatState, string> = { passed: '', below: '', failed: icon('close'), stopped: icon('stop'), attention: icon('alert'), reviewing: MARK_PULSE, quiet: icon('clock') };
  return { html: escape(word), spoken: word.toLowerCase(), tone: state === 'reviewing' ? 'team' : state === 'attention' ? 'full' : '', mark: marks[state], scored: false, state };
}

const lowestOf = ({ status }: CouncilProgress, round: CouncilRound): number | null => status.round === round.number && status.lowest !== null ? status.lowest : round.lowest;
/** The target each cycle started with (by thread and cycle), as first seen here: a pass after lowering it says so. Kept for
 *  this window only (after a reload a pass reads plainly). */
const firstTargets = new Map<string, number>();
function lowered(team: TeamSnapshot): boolean {
  const target = team.councilStatus?.target ?? team.config.council?.target;
  if (target === undefined) return false;
  const key = `${team.sessionId}:${team.councilSince ?? 0}`, first = firstTargets.get(key);
  if (first === undefined) { firstTargets.set(key, target); return false; }
  return target < first;
}
/** The round whose rows show: the latest, or while the team rests with an unscored latest round, the last scored one. */
function shownRound(progress: CouncilProgress, team: TeamSnapshot): CouncilRound | undefined {
  const resting = !teamActive(team) || councilAsking(progress.status) || settled(progress.state);
  return resting && progress.latest?.lowest === null ? [...progress.rounds].reverse().find(round => round.lowest !== null) ?? progress.latest : progress.latest;
}
/** One short row per reviewer (shared by the strip and the Agents flyout): mark, lens, score; first → final once settled.
 *  A row opens that reviewer, like a worker row. */
function rowsHtml(progress: CouncilProgress, team: TeamSnapshot): string {
  const round = shownRound(progress, team);
  if (!round) return '';
  const { state, status } = progress, ended = settled(state) || finishedBelow(progress, team);
  const firsts = ended ? new Map(firstAndFinal(progress.rounds).map(({ lens, first }) => [lens, first])) : null;
  return round.seats.map(seat => {
    const lens = seat.council.lens.trim() || seat.name, score = seatScore(seat), target = seatReviewTarget(team, seat) ?? status.target;
    const lowest = score !== null && (score === round.lowest || (target > status.target && score < target)) && !provisional(progress, round);
    const reviewerLabel = (seat.reviewerBinding?.reviewerBotId ? `${seat.name} · ${lens}` : lens) + (target > status.target ? ` · target ${formatScore(target)}` : '');
    const skillReceipt = seat.reviewerBinding?.snapshot?.skills;
    const supplied = skillReceipt?.pins ?? [], skipped = skillReceipt?.skipped ?? [];
    const observed = seat.reviewerBinding?.skillEvidence ?? {};
    const skillSummary = [
      ...supplied.map(pin => {
        const evidence = observed[pin.id];
        const matches = evidence?.contentSha256 === pin.contentSha256
          && evidence?.artifactRevision === seat.reviewerBinding?.artifactRevision;
        const retrieved = matches && evidence?.invoked;
        const verified = retrieved && evidence?.checkExecuted && evidence?.evidenceVerified
          && evidence?.checkKind === 'pinned_input_integrity';
        return `${pin.id}: supplied; native retrieval ${retrieved ? 'recorded' : 'not verified'}; pinned input integrity ${verified ? 'verified' : pin.checkRequired ? 'required; not verified' : 'not verified'}; SHA-256 ${pin.contentSha256}`;
      }),
      ...skipped.map(skill => `${skill.id}: skipped (${skill.reason})`),
    ];
    const skillNote = skillSummary.length ? `<small class="council-row-skills" title="${escape(skillSummary.join('; '))}">${escape(`Skills: ${supplied.length} supplied, ${skipped.length} skipped`)}${skipped.length ? ` · ${escape(skipped.map(skill => `${skill.id}: ${skill.reason}`).join('; '))}` : ''}</small>` : '';
    const s = seatStatus(seat, target, teamActive(team), () => false, firsts?.get(lens), { lowest, accepted: state === 'accepted' });
    return `<button type="button" class="council-row" data-id="${escape(seat.id)}" data-action="open-team-worker" data-worker-id="${escape(seat.id)}" aria-label="${escape(`${reviewerLabel}${skillSummary.length ? `; ${skillSummary.join('; ')}` : ''}: ${s.spoken}. Open reviewer`)}"><span class="council-row-mark"${s.tone ? ` data-state-tone="${s.tone}"` : ''}>${s.mark}</span><span class="council-row-lens">${escape(reviewerLabel)}${skillNote}</span><span class="council-row-score"${s.scored ? ` data-scored="${formatScore(seatScore(seat)!)}"` : ''}>${s.html}</span></button>`;
  }).join('');
}
/** The strip's state line: the state, then the lowest against the target ("so far" while the round is open). */
function stateLine(progress: CouncilProgress, team: TeamSnapshot): { text: string; score: string } {
  const round = shownRound(progress, team), lowest = round ? lowestOf(progress, round) : null, target = formatScore(progress.status.target);
  const sofar = round && provisional(progress, round) ? ' <small>so far</small>' : '';
  return { text: councilStateText(progress, team, lowered(team)), score: lowest === null ? `Target ${target}` : `${formatScore(lowest)} / ${target}${sofar}` };
}
/** The Agents flyout's Council: the state line and the rows, no actions (they live in the composer's strip). */
export function councilSummaryHtml(native: TeamSnapshot): string {
  const team = shownTeam(native), progress = councilProgress(team);
  if (!progress?.rounds.length) return '';
  const { text, score } = stateLine(progress, team);
  return `<section class="council-summary" data-session-id="${escape(team.sessionId)}" aria-label="Council"><p class="council-summary-state"><span>${escape(text)}</span><span class="council-strip-score">${score}</span></p><div class="council-rows">${rowsHtml(progress, team)}</div></section>`;
}
/** The composer's strip: shown while Council is on and the cycle has a round or is asking, until a settled strip is
 *  dismissed. One line (glyph, state, lowest / target, disclosure), the reviewers when expanded, and what to do next. */
function stripHtml(native: TeamSnapshot): string {
  const team = shownTeam(native), progress = councilProgress(team);
  if (!progress) return '';
  const asks = councilAsking(progress.status), finished = finishedBelow(progress, team), ended = settled(progress.state) || finished;
  if ((!progress.rounds.length && !asks) || (ended && dismissed.has(cycleKey(team)))) return '';
  const id = team.sessionId, open = expanded.has(id), { text, score } = stateLine(progress, team), { busy = false, error = '' } = actions.get(id) ?? {};
  const off = busy ? ' aria-disabled="true" aria-busy="true"' : '';
  const panelButton = (field: 'target' | 'maxRounds', label: string, cls = 'ds-btn') => `<button type="button" class="${cls}" data-action="council" data-council-focus="${field}" aria-haspopup="dialog" aria-expanded="${expandedOpener === `${id}:${field}`}"${off}>${label}</button>`;
  // What to do next: asking, the three ways on; at the limit, raise it; finished or stopped, a short hint.
  const halted = !teamActive(team) && team.status !== 'completed' && team.status !== 'ready' && !ended && !asks;
  const canLower = COUNCIL_TARGETS.some(target => target < progress.council.target);
  const used = Math.max(progress.status.round, progress.latest?.number ?? 0);
  const canRaise = COUNCIL_ROUNDS.some(rounds => rounds > used);
  const next = asks ? `<span class="council-strip-actions" role="group" aria-label="Council needs you"><button type="button" class="ds-btn-primary" data-action="council-keep-fixing"${off}>Keep fixing</button>${canLower ? panelButton('target', 'Lower target') : ''}<button type="button" class="ds-btn" data-action="council-accept"${councilAcceptanceNeedsRevision(progress.council) ? ` data-council-revision="${escape(String(native.revision))}"` : ''}${off}>Accept and finish</button></span>`
    : progress.state === 'limit' && canRaise ? `<span class="council-strip-actions">${panelButton('maxRounds', 'Raise max rounds')}</span>`
    : finished ? '<span class="council-strip-hint">Send a message to continue, or lower the target.</span>'
    : halted ? '<span class="council-strip-hint">Send a message to continue.</span>' : '';
  const close = ended ? '<button type="button" class="icon-button council-strip-dismiss" data-action="council-dismiss" aria-label="Dismiss Council result" data-tip="Dismiss">' + icon('close') + '</button>' : '';
  const tone = asks || progress.state === 'limit' || finished ? 'full' : progress.state === 'passed' ? 'success' : '';
  return `<section class="council-strip" data-session-id="${escape(id)}" data-state="${progress.state}" aria-label="Council"><div class="council-strip-head"><button type="button" class="council-strip-toggle" data-action="council-strip-toggle" aria-expanded="${open}" aria-controls="council-rows-${escape(id)}"><span class="council-glyph" aria-hidden="true">${COUNCIL_ICON}</span><span class="council-strip-state"${tone ? ` data-state-tone="${tone}"` : ''}>${escape(text)}</span><span class="council-strip-score">${score}</span>${icon('chevron')}</button>${next || close ? `<span class="council-strip-end">${next}${close}</span>` : ''}</div>${error ? `<p class="council-strip-error" role="alert">${escape(error)}</p>` : ''}<div class="council-rows" id="council-rows-${escape(id)}"${open ? '' : ' hidden'}>${open ? rowsHtml(progress, team) : ''}</div></section>`;
}
const STRIP_EXIT_MS = 120;
/** Draws the strip in place (morph keeps focus), with its motion: it enters and leaves with a short fade and a few pixels of
 *  rise (never the height of anything else), its state cross-fades, and a score lands. */
function paintStrip(slot: HTMLElement, team: TeamSnapshot | null, known: boolean): void {
  const html = team ? stripHtml(team) : '', id = slot.dataset.sessionId!, shown = slot.querySelector<HTMLElement>(':scope > .council-strip');
  if (!html && !shown) {
    // A settled empty state must count as a real baseline for the next round.
    if (team || known) motion(id, 'strip', '', null, () => []);
    return;
  }
  if (!html && shown) {
    if (shown.dataset.leaving) return;
    const out = motion(id, 'strip', '', shown, element => [element.animate([{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'translateY(4px)' }], { duration: STRIP_EXIT_MS, easing: 'ease-in', fill: 'forwards' })]);
    if (!out.length) { slot.replaceChildren(); return; }
    shown.dataset.leaving = 'true'; shown.inert = true;
    setTimeout(() => { if (shown.dataset.leaving && shown.parentElement === slot) slot.replaceChildren(); }, STRIP_EXIT_MS);
    return;
  }
  if (shown?.dataset.leaving) slot.replaceChildren();
  morph(slot, html);
  const strip = slot.querySelector<HTMLElement>(':scope > .council-strip');
  if (!strip) return;
  loaded(id);
  const entered = motion(id, 'strip', 'shown', strip, element => [element.animate([{ opacity: 0, transform: 'translateY(4px)' }, { opacity: 1, transform: 'none' }], { duration: 180, easing: 'ease-out' })]);
  // The entrance carries the children, but still establish their baseline for the next real change.
  const state = strip.querySelector<HTMLElement>('.council-strip-state');
  motion(id, 'strip-state', state?.textContent ?? '', entered.length ? null : state, element => fade(element, 180, 0.4));
  for (const score of strip.querySelectorAll<HTMLElement>('.council-row-score')) motion(id, `score:${score.closest<HTMLElement>('.council-row')!.dataset.id}`, score.dataset.scored ?? '', entered.length ? null : score, element => element.dataset.scored ? land(element) : []);
}

/* Motion: one gate for every Council animation. An animation plays for a change seen while its thread is the one shown,
 * and has been for 500 ms (so a launch, a reload or a thread switch plays nothing), in a visible, ready window without
 * reduced motion, on an element on screen. A change is known by what it is (thread, subject, new value), never by the
 * element: a node rebuilt mid-animation joins it at its elapsed time, and one rebuilt after it plays nothing. Presentation
 * only, through the Web Animations API on opacity, transform and scale. */
let shownThread = '', shownAt = 0;
/** When the shown thread's team was first known (or its card first drawn): the quiet window runs from the later of that and
 *  the thread showing, so a slow first load plays nothing either. */
const loadedAt = new Map<string, number>();
function threadShown(sessionId: string): void {
  if (sessionId !== shownThread) { shownThread = sessionId; shownAt = performance.now(); loadedAt.clear(); }
}
function loaded(sessionId: string): void {
  if (!loadedAt.has(sessionId)) loadedAt.set(sessionId, performance.now());
}
const QUIET_MS = 500;
const lastSeen = new Map<string, string>();
const played = new Map<string, { at: number; end: number; prev: string | undefined; on: WeakSet<Element> }>();
type Play = (element: HTMLElement, prev: string | undefined) => Animation[];
const moving = (): boolean => document.documentElement.hasAttribute('data-ready') && !document.hidden && !reducedMotion();
const onScreen = (element: Element): boolean => { const rect = element.getBoundingClientRect(); return element.isConnected && rect.width > 0 && rect.bottom > 0 && rect.top < innerHeight; };
const endOf = (animation: Animation): number => Number(animation.effect?.getComputedTiming().endTime) || 0;
/** Records `value` for the thread's `subject` and plays `play` on `element` when it is a change the gate lets through.
 *  `fromNothing`: a subject first seen counts as a change (a card appearing); otherwise the first sight is a baseline. */
function motion(sessionId: string, subject: string, value: string, element: HTMLElement | null | undefined, play: Play, { fromNothing = false } = {}): Animation[] {
  const slot = `${sessionId}\n${subject}`, key = `${slot}\n${value}`, prev = lastSeen.get(slot), now = performance.now();
  lastSeen.set(slot, value);
  if (!element) return [];
  if (prev !== value && (prev !== undefined || fromNothing)) {
    played.delete(key);
    if (sessionId !== shownThread || now - Math.max(shownAt, loadedAt.get(sessionId) ?? Infinity) < QUIET_MS || !moving() || !onScreen(element)) return [];
    const animations = play(element, prev);
    for (const [old, change] of played) if (change.end < now) played.delete(old);
    if (animations.length) played.set(key, { at: now, end: now + Math.max(...animations.map(endOf)), prev, on: new WeakSet([element]) });
    return animations;
  }
  // The same change on a rebuilt node: it joins the running animation where it is, or stays still.
  const change = played.get(key);
  if (!change || change.on.has(element) || now >= change.end || !moving()) return [];
  change.on.add(element);
  const animations = play(element, change.prev);
  for (const animation of animations) animation.currentTime = now - change.at;
  return animations;
}
/** `from`: a kept node that changes cross-fades from part-way (never blinking to nothing); a new one fades from 0. */
function fade(element: Element | null | undefined, duration = 160, from = 0): Animation[] {
  return element ? [element.animate([{ opacity: from }, { opacity: 1 }], { duration, easing: 'ease-out' })] : [];
}
/** A small scale pop on a short spring (a touch of overshoot), for a cue that needs noticing. */
function pop(element: Element): Animation[] {
  const { keyframes, duration } = springKeyframes({ response: 0.22, damping: 0.72 }, progress => ({ scale: String(0.9 + 0.1 * progress) }));
  return [element.animate(keyframes, { duration, easing: 'linear' })];
}
/** A score lands once: it fades and scales in on a short spring from 0.94 (about 300 ms); its ink changes by the score's
 *  CSS colour transition. The number is final from the first frame, so a screen reader never hears a count. */
function land(score: HTMLElement): Animation[] {
  const { keyframes, duration } = springKeyframes({ response: 0.22 }, progress => ({ opacity: Math.min(1, progress * 1.6), scale: String(0.94 + 0.06 * progress) }));
  return [score.animate(keyframes, { duration, easing: 'linear' })];
}
