import './superagent.css';
import { escape } from './dom';
import { botAvatarHtml } from './bot-avatars';
import { requireNewTeamAck } from './superagent-team-ack';
import { isLinkedActivityKey, requireLinkedActivityPage, requireLinkedActivityRows } from './superagent-linked-activity';
import { isEffectReceipt } from './superagent-effect-receipts';
import { isHumanAcceptanceRecheck, applyCurrentReviewObservation } from './superagent-review-gate';
import { captureLocalTeamDraftFocus } from './superagent-draft-focus';

// This interface only invokes native policy/authorization decisions. It cannot
// grant tools, infer work, start tasks on import or bypass Council review.
type Call = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
interface Bot { id: string; name: string; paused: boolean; avatar?: string; color?: string }
interface Config {
  id: string; name: string; coordinatorBotId: string; workerBotId: string;
  projectId?: string; enabled: boolean; policyRevision: number;
  ticketCount?: number; runningCount?: number; blockedCount?: number; needsAttentionCount?: number;
  queuedCount?: number; completedCount?: number;
  waitingApprovalCount?: number; waitingReviewCount?: number; lastActivityAt?: number;
  workerCount?: number; reviewerCount?: number;
  manualEnableBlocker?: string | null;
  policyEditBlocker?: string | null;
}
interface TeamRoster { orchestrationId:string; policyRevision:number; coordinatorBotId:string;
  workerBotIds:string[]; reviewerBotIds:string[]; maxWorkerAttempts:number; purpose:string; strategy:string; executionReady:boolean }
interface EffectiveSkill {
  id:string; libraryStatus:string; safetyStatus:string;
  harnessEligibility:string; invocationEvidence:string;
}
interface EffectiveMember {
  role:string; position:number; botId:string; name:string;
  provider:string; model:string; mode:string; reasoningEffort:string; projectId:string;
  paused:boolean; present?:boolean; skills:EffectiveSkill[]; configurationIssues?:string[];
}
interface EffectiveTeam {
  orchestrationId:string; policyRevision:number; enabled:boolean;
  executionReady:boolean; grantsIssued:boolean; manualAdmissionBlockers:string[]; members:EffectiveMember[];
}
interface Ticket { id: string; orchestrationId: string; objective: string; state: string; revision: number; evidence: string | null; cancelledWorkItemCount?: number }
interface DemandOrigin { repository: string; repositoryId: string; subjectKey: string;
  eventKind: string; deliveryId: string }
interface DemandIndex { id: string; orchestrationId: string; objective: string;
  state: string; revision: number; updatedAt: number; projectId?: string; archived?: boolean;
  sourceOrigin?: DemandOrigin; cancelledWorkItemCount?: number }
// This is native cancellation evidence, not a new lifecycle state or a claim
// that every original requirement was delivered by a completed Demand.
function cancelledWorkItemsNote(count: number | undefined): string {
  if (typeof count !== 'number' || !Number.isSafeInteger(count) || count <= 0) return '';
  return ' · ' + count + ' planned WorkItem' + (count === 1 ? '' : 's') +
    ' cancelled (not executed)';
}
interface DemandQuery { limit?: number; beforeUpdatedAt?: number; beforeId?: string;
  orchestrationId?: string; stateFilter?: string; searchQuery?: string; projectId?: string; archived?: boolean }
interface Preview { wouldCreate: string[]; unchanged: string[]; importedPresetsDisabled: boolean; reviewDigest: string }
interface ImportResult { created: string[]; unchanged: string[]; backupPath?: string }
interface Mandate {
  actor: string; authorizationId: string; policyRevision: number; projectId: string;
  expiresAt: number; revoked: boolean; allowedTools: string[]; allowedSideEffects: boolean;
}
interface Assignment { id: string; botId: string; sessionId: string; state: string;
  attempt: number; createdAt?: number; updatedAt?: number; workItemId?: string }
type RecoveryAction = 'orphan_running' | 'detached' | 'expired' | 'revoked_authority' | 'terminal_orphan' | 'inactive_orphan';
interface RecoveryInspection {
  ticketId:string; orchestrationId:string; revision:number; state:string;
  action:RecoveryAction|null;
  recovery:{observationalOnly:boolean;automaticReplayAllowed:boolean};
}
const recoveryActionLabels: Record<RecoveryAction,string> = {
  orphan_running:'Running Demand lost its Team, Mandate or unique active assignment',
  detached:'Running Demand lost its native session or task thread',
  expired:'Native assignment exceeded its run or start budget',
  revoked_authority:'Running Demand lost its native execution authority',
  terminal_orphan:'Terminal Demand retains an orphaned assignment',
  inactive_orphan:'Non-running Demand retains an orphaned assignment',
};
interface EffectReceipt {
  effectKey: string; payloadSha256: string; state: 'pending' | 'uncertain' | 'applied';
  createdAt: number; updatedAt: number;
}
interface EffectReceiptPage {
  ticketId: string; ticketRevision: number; receipts: EffectReceipt[];
  nextCursor: {createdAt:number; effectKey:string} | null;
  filter: 'all' | 'unresolved'; totalUnresolved:number; pendingTotal:number; uncertainTotal:number;
  requiresLiveHostVerification:boolean; requiresIndependentRemoteReconciliation:boolean;
  observationalOnly:boolean; replayed:boolean;
}
interface UsageCostEstimate {
  estimatedUsd: number | null; pricedRecords: number; unpricedRecords: number;
  source: 'saved' | 'bundled' | 'live'; fetchedAt: number | null;
}
interface DemandUsage {
  orchestrationId: string; ticketId: string; ticketRevision: number; assignmentId?: string;
  assignmentCount: number; observedAssignmentCount: number;
  usage: {input:number; cacheRead:number; cacheWrite:number; output:number;
    costEstimate?: UsageCostEstimate} | null;
}
function usageCostLabel(result: Pick<DemandUsage, 'usage' | 'assignmentCount' | 'observedAssignmentCount'>): string {
  const cost = result.usage?.costEstimate;
  if (!cost || !Number.isSafeInteger(cost.pricedRecords) || cost.pricedRecords < 0 ||
      !Number.isSafeInteger(cost.unpricedRecords) || cost.unpricedRecords < 0 ||
      !['saved','bundled','live'].includes(cost.source) ||
      (cost.fetchedAt !== null && (!Number.isSafeInteger(cost.fetchedAt) ||
        cost.fetchedAt < 0 || cost.fetchedAt > 8.64e15))) return 'Cost unknown';
  const source = 'LiteLLM ' + cost.source + ' prices' +
    (cost.fetchedAt === null ? ' (price date unavailable)' : ' (fetched ' +
      new Date(cost.fetchedAt).toISOString().slice(0,10) + ')');
  const coverage = ' · ' + cost.unpricedRecords + ' unpriced records · ' + source;
  if (cost.estimatedUsd === null || !Number.isFinite(cost.estimatedUsd) ||
      cost.estimatedUsd < 0 || cost.pricedRecords === 0) return 'Cost unknown' + coverage;
  const partial = cost.unpricedRecords > 0 ||
    result.observedAssignmentCount < result.assignmentCount;
  return (partial ? 'Partial estimated API cost: $' : 'Estimated API cost: $') +
    String(Number(cost.estimatedUsd.toPrecision(6))) + coverage + ' · Not billed cost';
}
interface TeamUsage {
  orchestrationId: string; policyRevision: number; demandCount: number;
  assignmentCount: number; observedAssignmentCount: number; usage: DemandUsage['usage'];
}
interface AssignmentInsight {
  assignmentId: string; currentAssignment: boolean; hasResult: boolean;
  mandateRevoked: boolean; runBudgetExpired: boolean; remainingRunBudgetMs: number | null;
}
interface ManualPreflight {
  orchestrationId: string; policyRevision: number; projectId: string;
  selectedBotId: string; selectedRole: string; eligible: boolean; reason: string | null;
  canStageBlocked?: boolean; canQueueDispatch?: boolean; allowedTools: string[]; allowedSideEffects: boolean; attemptBudgetMs: number;
  teamWorkerAttemptLimit?: number;
}
function allowsDemandAttemptLimit(preflight: ManualPreflight, limit: number | null): boolean {
  if (limit === null) return true;
  const ceiling = preflight.teamWorkerAttemptLimit;
  return typeof ceiling === 'number' && Number.isSafeInteger(ceiling) &&
    ceiling >= 1 && ceiling <= 4 && Number.isSafeInteger(limit) && limit >= 1 && limit <= ceiling;
}
interface Activity { id: number; kind: string; detail: string; at: number }
interface ActivityPage { ticketId: string; items: Activity[]; hasMore: boolean; nextCursor: number | null }
interface MemberActivityCursor { createdAt: number; assignmentId: string }
interface MemberActivityItem {
  assignmentId: string; ticketId: string; orchestrationId: string; botId: string;
  sessionId: string; role: 'coordinator' | 'worker'; attempt: number;
  assignmentState: string; ticketState: string; createdAt: number; updatedAt: number;
  hasResult: boolean; chatAvailable: boolean;
}
interface MemberActivityPage {
  orchestrationId: string; botId: string; items: MemberActivityItem[];
  assignmentCount: number; demandCount: number; attentionDemandCount: number;
  attentionOnly?: boolean;
  hasMore: boolean; nextCursor: MemberActivityCursor | null;
}
interface AssignmentChatLink {
  orchestrationId: string; ticketId: string; assignmentId: string;
  botId: string; sessionId: string;
}
interface CouncilObservation {
  nativeStatus: string; nativeRound: number; nativeStale: boolean;
  nativePassVerified: boolean; ticketArtifactBound: boolean;
  frozenAssignmentId?: string; frozenTicketRevision?: number;
  reviewStartedAfterBinding?: boolean;
}
interface AdmittedMemberProfile {
  role: string; position: number; botId: string; projectId: string;
  provider: string; model: string; mode: string; reasoningEffort: string;
  assignedSkillIds: string[];
  workerSkillPrompt?: {status:'ready'|'unavailable'|'unsupported';sha256?:string};
}
interface AdmittedTeamProfile {
  policyRevision: number; capturedAt: number; members: AdmittedMemberProfile[];
}
interface TaskTimelineEntry {
  at: number; key: string; label: string; detail: string; assignmentId: string | null;
}
interface PlannedWorkItem {
  id:string; ticketId:string; requestKey:string; parentId:string|null;
  dependencyIds?:string[];
  summary:string; state:'planned'|'cancelled'|'accepted'; createdAt:number; cancelledAt:number|null;
  assignmentId?:string|null;
  assignmentState?:string|null;
  workerBotId?:string|null; routingReason?:string|null;
}
// Preview the native transitive cancellation scope; the backend independently
// recomputes the same graph at the confirmed Ticket revision.
function unexecutedWorkBranch(items:PlannedWorkItem[], root:PlannedWorkItem):PlannedWorkItem[]|null {
  const ids=new Set([root.id]);
  let previous=0;
  while(previous!==ids.size) {
    previous=ids.size;
    for(const item of items) {
      if(item.state!=='cancelled' &&
          ((item.parentId && ids.has(item.parentId)) || item.dependencyIds?.some(id=>ids.has(id)))) {
        ids.add(item.id);
      }
    }
  }
  const branch=items.filter(item=>ids.has(item.id));
  if(!branch.every(item=>item.state==='planned' && !item.assignmentId)) return null;
  // The native mutation is child-first. Do not offer cancellation for a
  // malformed cycle even if every item in it claims to be unexecuted.
  const remaining=[...branch];
  while(remaining.length) {
    const leaf=remaining.findIndex(item=>!remaining.some(other=>
      other.parentId===item.id || other.dependencyIds?.includes(item.id)));
    if(leaf<0) return null;
    remaining.splice(leaf,1);
  }
  return branch;
}
interface PendingDispatch {
  id:string; ticketId:string; requestKey:string; expectedRevision:number;
  kind:string; state:string;
}
interface NativeCommandObservation {
  assignmentId:string; sessionId:string; toolId:string; status:string;
  outcome:{kind:'exitCode';code:number}|{kind:'conflict'};
}
interface TicketDetails {
  ticket: Ticket; mandate: Mandate; assignments: Assignment[];
  nativeCommandObservations?: NativeCommandObservation[];
  truncatedNativeCommandObservations?: boolean;
  archived?: boolean;
  initialCoordinatorPending?: boolean;
  pendingDispatch?: PendingDispatch | null;
  admittedProfile?: AdmittedTeamProfile | null;
  admittedStrategy?: {policyRevision:number;purpose:string;strategy:string;capturedAt:number} | null;
  currentTeamPolicyRevision?: number;
  teamPolicyChangedSinceAdmission?: boolean;
  attemptInsights?: AssignmentInsight[];
  activity: Activity[]; timeline?: TaskTimelineEntry[];
  workItems?: PlannedWorkItem[]; truncatedWorkItems?: boolean;
  coordinatorPlanProposal?: {assignmentId:string;ticketRevision:number;planJson:string;proposalSha256:string};
  coordinatorPlanReviewRequired?: boolean | null;
  council?: CouncilObservation | null;
  finalizationGate?: 'not_pending' | 'native_recheck_required' | 'council_required' | 'effects_unresolved' | 'assignment_inconsistent' | 'read_only_change_observed' | 'scoped_creation_unverified';
  unresolvedExternalEffects?: number;
  scopedCreation?: {path:string;state:string;sha256?:string|null;assignmentId?:string|null;currentFileObservation?:string|null;test?:{command:string;state:string;exitCode?:number|null;outputSha256?:string|null}|null};
}
function scopedFileObservationLabel(observation: string): string {
  switch(observation) {
    case 'matching_bytes': return 'Matches reserved content digest.';
    case 'missing': return 'File is absent at the original destination.';
    case 'different_bytes': return 'Current bytes differ from the reserved digest.';
    case 'anchor_changed': return 'Original checkout or parent directory identity changed.';
    default: return 'Current filesystem observation unavailable.';
  }
}
function multiWorkerPlan(detail: TicketDetails | null): boolean {
  const profile = detail?.admittedProfile;
  return !!profile && profile.policyRevision === detail?.mandate.policyRevision &&
    profile.members.filter(member => member.role === 'worker').length > 1;
}
interface EventSource {
  id: string; orchestrationId: string; repository: string; actorFilter: string;
  eventKind: string; mode: 'off' | 'observe'; policyRevision: number; lastSequence: number;
}
interface ThreadLink {
  sourceId: string; ticketId: string; repository: string; subjectKey: string; createdAt: number;
}
interface RunGraphNode {
  id: string; kind: string; state: string; label: string;
  botId: string | null; attempt: number | null; active: boolean;
}
interface RunGraphEdge { from: string; to: string; relation: string }
interface RunGraph {
  ticketId: string; ticketRevision: number; truncatedAttempts: boolean;
  truncatedWorkItems?: boolean;
  nodes: RunGraphNode[]; edges: RunGraphEdge[];
}
interface SourceDecision {
  sourceId: string; deliveryId: string; eventKind: string; subjectKey: string;
  decision: string; sequence: number; policyRevision: number; at: number;
  occurredAt?: number; checkConclusion?: string; checkHeadSha?: string; checkCompletedAt?: number;
  reviewId?: number; reviewState?: string; reviewCommitSha?: string;
  linkedTicketId?: string;
}
interface LinkedActivityCursor { at: number; sourceId: string; deliveryId: string }
interface LinkedActivityPage { decisions: SourceDecision[]; nextCursor?: LinkedActivityCursor | null }
interface SourceIntegrity {
  sourceId: string; repository: string; repositoryId?: number | null; actorId?: number | null;
  mode: 'off' | 'observe';
  policyRevision: number; cursorKind: string; lastSequence: number;
  receiptCount: number; permittedReceiptCount: number;
  maxReceiptSequence: number; cursorConsistent: boolean;
  receiptCapacityReached: boolean;
  historyGapCursor?: number | null; historyGapDetectedAt?: number | null;
  historyGapReason?: 'cursor_missing' | 'window_unverified' | null;
  historyGapOccurrences?: number;
  historyGapVerifiedAt?: number | null; historyGapVerifiedSequence?: number | null;
  lastEventsFailure?: {
    stage: 'fetch_failed' | 'receipt_rejected'; policyRevision: number;
    cursorSequence: number; firstAt: number; lastAt: number; occurrences: number;
  } | null;
  backgroundSelected: boolean; nextAction: string;
  observationalOnly: boolean;
}

// Native source observations are scoped to one Team or source. Historical
// policy revisions remain readable; a foreign or duplicate identity does not.
function verifySourceList(rows: EventSource[], teamId: string): EventSource[] {
  if (!Array.isArray(rows) || rows.some(row => !row || row.orchestrationId !== teamId ||
      typeof row.id !== 'string' || !row.id) || new Set(rows.map(row => row.id)).size !== rows.length) {
    throw new Error('Native source list identity does not match the selected Team. Refresh before acting.');
  }
  return rows;
}
function verifySourceDecisions(rows: SourceDecision[], sourceId: string): SourceDecision[] {
  if (!Array.isArray(rows) || rows.some(row => !row || row.sourceId !== sourceId ||
      typeof row.deliveryId !== 'string' || !row.deliveryId) ||
      new Set(rows.map(row => row.deliveryId)).size !== rows.length) {
    throw new Error('Native source decision identity does not match the selected source. Refresh before acting.');
  }
  return rows;
}

type NativeAssignmentChatRoute = {
  teamId: string; ticketId: string; assignmentId: string; botId: string; sessionId: string;
};
type OpenNativeAssignmentChat = (route: NativeAssignmentChatRoute) => Promise<void>;

// A historical Assignment may be outside any bounded Ticket inspector page.
// Resolve its exact native identity again immediately before opening the chat.
export async function verifyNativeAssignmentChatRoute(
  call: Call, route: NativeAssignmentChatRoute,
): Promise<void> {
  const link = await call<AssignmentChatLink>('superagent_member_assignment_chat_link', {
    orchestrationId:route.teamId, ticketId:route.ticketId,
    assignmentId:route.assignmentId, botId:route.botId,
  });
  if (!link || link.orchestrationId !== route.teamId ||
      link.ticketId !== route.ticketId || link.assignmentId !== route.assignmentId ||
      link.botId !== route.botId || link.sessionId !== route.sessionId) {
    throw new Error('The native Ticket assignment or bot conversation changed. Refresh its evidence.');
  }
}

export function mountSuperagent(
  host: HTMLElement, call: Call, openAssignmentChat?: OpenNativeAssignmentChat,
): { refresh(): Promise<void> } {
  let bots: Bot[] = [], presets: Config[] = [], tickets: Ticket[] = [];
  let pendingWorkItem: {ticketId:string;summary:string;parentId:string|null;key:string}|null=null;
  let batchPlanDraft: {ticketId:string;json:string}|null=null;
  let pendingCombinedPlan: {ticketId:string;revision:number;json:string;key:string;continueOnFailure:boolean}|null=null;
  let pendingCancelWorkItem: {ticketId:string;itemId:string;key:string;includeDependents:boolean}|null=null;
  let pendingDesktopPlan: {ticketId:string;revision:number;key:string;continueOnFailure:boolean;retryAssignmentId?:string}|null=null;
  let allDemands: DemandIndex[] = [], allDemandsLoaded = false, allDemandsHasMore = false;
  let demandTeamFilter = '', demandProjectFilter = '', demandStateFilter = '', demandSearch = '', demandSearchDraft = '';
let demandArchived = false;
  let teamSearch = '', teamStatusFilter: 'all' | 'enabled' | 'disabled' = 'all';
  let reviewQueue: DemandIndex[] = [], reviewQueueLoaded = false, reviewQueueHasMore = false;
  let reviewTeamFilter = '';
  // Human rejection is scoped to one native review receipt, never to a board label.
  const independentContinuationChoice = '<label><input type="checkbox" name="continueIndependent"> Continue independent reviewed WorkItems (if eligible)</label>' +
    '<p>Optional: only unattempted items from the same previously authorized plan; no retry, grant or approval. Otherwise the Demand stays blocked.</p>';
  let globalRejection: {id:string; teamId:string; revision:number; evidence:string | null; filter:string; state:string} | null = null;
  let globalAcceptance: {id:string; teamId:string; revision:number; evidence:string; filter:string} | null = null;
  let globalDemandLayout: 'board' | 'list' = 'board';
  let selected = '', busy = false, loading = true, error = '', feedback = '', importText = '';
  // Freeze the submitted Team draft until its native mutation settles.
  let creatingTeam = false;
  let workspaceView: 'teams' | 'runs' | 'review' | 'sources' | 'portable' = 'teams';
  let preview: Preview | null = null, inspected: unknown = null;
  let confirm: { message: string; action: () => Promise<void>; returnFocus?: () => HTMLElement | null } | null = null;
  let taskKey = crypto.randomUUID();
  let demandDraftGeneration = 0;
  let demandObjective = '', demandMode: 'coordinated' | 'direct' = 'coordinated';
  let selectedDemandWorkerId = '';
  let scopedCreationDraft = '', scopedTestDraft = '';
  let demandAttemptLimit: number | null = null, preflightAttemptLimit: number | null = null;
  let demandDuration: number | null = null, preflightDuration: number | null = null;
  let demandPreflight: ManualPreflight | null = null;
  let preflightObjective = '', preflightMode: 'coordinated' | 'direct' = 'coordinated';
  let preflightWorkerId = '';
  // An unsent Demand and its idempotency/preflight state belong to one Team.
  // Every navigation path must honor the same boundary, including native
  // refresh fallback and read-only review/attention/history shortcuts.
  const resetDemandDraft = () => {
    demandDraftGeneration++;
    demandObjective = ''; demandMode = 'coordinated';
    scopedCreationDraft = ''; scopedTestDraft = '';
    taskKey = crypto.randomUUID();
    selectedDemandWorkerId = ''; demandPreflight = null;
    demandAttemptLimit = null; preflightAttemptLimit = null; demandDuration = null; preflightDuration = null;
    preflightObjective = ''; preflightMode = 'coordinated'; preflightWorkerId = '';
  };
  // Preserve only a failed roster refresh's read intent, never its data.
  let retryRosterFor = '';
  const selectDemandTeam = (next: string) => {
    if (selected !== next) {
      resetDemandDraft();
      retryRosterFor = '';
    }
    selected = next;
  };
  // Persist the user's editable preset draft across asynchronous list refreshes.
  let draftPresetName = '', draftPresetTemplate = '', draftWorkerAttemptLimit = 2;
  let draftPresetPurpose = '', draftPresetStrategy = 'balanced';
  // Team roles are an unsaved draft until native create confirms the exact roster.
  let draftCoordinatorBotId = '';
  let draftWorkerBotIds: string[] = [], draftReviewerBotIds: string[] = [];
  let draftMembersExpanded = false;
  let teamWizardStep: 0 | 1 | 2 | 3 | 4 | null = null;
  let rejectingTicket = '', inspectedTicket = '';
  let inspectedAssignmentId = '';
  let activityMode: 'all' | 'compact' | 'json' = 'all';
  let activityFilter = '';
  let olderActivity: Activity[] = [], olderActivityTicketId = '', olderActivityHasMore = true;
  let olderActivityAnchorId: number | undefined;
  let ticketDetails: TicketDetails | null = null;
  let recoveryInspection: RecoveryInspection | null = null;
  let demandUsage: DemandUsage | null = null;
  let attemptUsage: DemandUsage | null = null;
  let teamUsage: TeamUsage | null = null;
  let effectReceipts: EffectReceipt[] = [], effectReceiptsLoaded = false;
  let effectPage: EffectReceiptPage | null = null;
  let runGraph: RunGraph | null = null, runGraphLoaded = false;
  let roleRoster: TeamRoster | null = null;
  // Draft order is committed only by the native revision-guarded roster update.
  let workerOrder: string[] = [];
  // Keep unsaved reviewer choices across Worker selection and reorder renders.
  let reviewerDraft: string[] = [];
  let effectiveTeam: EffectiveTeam | null = null;
  let nativeSnapshotGeneration = 0;
  let memberActivityTeamId = '', memberActivityBotId = '';
  let memberActivityItems: MemberActivityItem[] = [];
  let memberActivityCounts: Pick<MemberActivityPage, 'assignmentCount' | 'demandCount' | 'attentionDemandCount'> | null = null;
  let memberActivityHasMore = false, memberActivityCursor: MemberActivityCursor | null = null;
  let memberActivityDemandFilter = '', memberActivityAttentionOnly = false;
  type AttemptActivityAnchor = NativeAssignmentChatRoute & {ticketRevision:number;attempt:number};
  let memberActivityAttempt: AttemptActivityAnchor | null = null;
  const memberActivityAnchorCurrent = (anchor: AttemptActivityAnchor): boolean => {
    const matches = ticketDetails?.assignments.filter(item => item.id === anchor.assignmentId);
    return workspaceView === 'runs' && selected === anchor.teamId &&
      inspectedTicket === anchor.ticketId && inspectedAssignmentId === anchor.assignmentId &&
      ticketDetails?.ticket.id === anchor.ticketId &&
      ticketDetails.ticket.orchestrationId === anchor.teamId &&
      ticketDetails.ticket.revision === anchor.ticketRevision &&
      matches?.length === 1 && matches[0].botId === anchor.botId &&
      matches[0].sessionId === anchor.sessionId && matches[0].attempt === anchor.attempt;
  };
  const clearMemberActivity = () => {
    memberActivityAttempt = null;
    memberActivityTeamId = ''; memberActivityBotId = '';
    memberActivityItems = []; memberActivityCounts = null;
    memberActivityHasMore = false; memberActivityCursor = null;
    memberActivityDemandFilter = ''; memberActivityAttentionOnly = false;
  };
  const assertAttemptActivityIdentity = (
    anchor: AttemptActivityAnchor | null, items: MemberActivityItem[], hasMore: boolean,
    demandId: string, attentionOnly: boolean,
  ): void => {
    if (!anchor) return;
    const matching = items.find(item => item.assignmentId === anchor.assignmentId);
    if ((matching && (matching.ticketId !== anchor.ticketId ||
        matching.orchestrationId !== anchor.teamId || matching.botId !== anchor.botId ||
        matching.sessionId !== anchor.sessionId || matching.attempt !== anchor.attempt)) ||
        (!matching && !hasMore && !attentionOnly && (!demandId || demandId === anchor.ticketId))) {
      clearMemberActivity();
      throw new Error('Native attempt activity no longer matches the selected Assignment.');
    }
  };
  let sources: EventSource[] = [], sourcesLoaded = false, decisionSourceId = '';
  let decisions: SourceDecision[] = [], threadLinks: ThreadLink[] = [];
  let sourceIntegrity: SourceIntegrity | null = null;
  let linkedDecisions: SourceDecision[] = [], linkedDecisionsLoaded = false;
  let linkedDecisionsHasMore = false;
  // A native linked receipt belongs to the Ticket/link observation that
  // initiated the read, not merely to its persistent Ticket ID.
  const linkedActivityObservation = () => {
    const detail = ticketDetails, ticketId = inspectedTicket, teamId = selected;
    const generation = nativeSnapshotGeneration, links = threadLinks;
    if (!detail || detail.ticket.id !== ticketId || detail.ticket.orchestrationId !== teamId) return null;
    return { ticketId, subjects: links.filter(link => link.ticketId === ticketId).map(link => link.subjectKey),
      current: () => nativeSnapshotGeneration === generation &&
      ticketDetails === detail && threadLinks === links &&
      inspectedTicket === ticketId && selected === teamId };
  };
  const linkedCheckSource = (link: ThreadLink): EventSource | undefined =>
    sourcesLoaded && link.ticketId === inspectedTicket && /^pull:[1-9][0-9]{0,11}$/.test(link.subjectKey)
      ? sources.find(source => source.id === link.sourceId &&
          source.orchestrationId === selected && source.mode === 'observe' &&
          source.eventKind === 'check_run.completed' &&
          source.repository.toLowerCase() === link.repository.toLowerCase())
      : undefined;
  const safe = (value: unknown) => escape(String(value ?? ''));
  // An absent or malformed historical receipt must not be presented as
  // a verified intake. This label never enables actions or implies Auto.
  const demandOriginLabel = (demand: DemandIndex): string => {
    const origin = demand.sourceOrigin;
    if (!origin || typeof origin.repository !== 'string' ||
        !/^[A-Za-z0-9_\[\]-]{1,80}\/[A-Za-z0-9_-][A-Za-z0-9_.-]{0,99}$/.test(origin.repository) ||
        origin.repository.includes('..') ||
        typeof origin.repositoryId !== 'string' || !/^[1-9][0-9]{0,18}$/.test(origin.repositoryId) ||
        typeof origin.deliveryId !== 'string' || !/^[A-Za-z0-9_\[\]-]{1,128}$/.test(origin.deliveryId) ||
        typeof origin.subjectKey !== 'string' ||
        !/^(issue|pull):[1-9][0-9]{0,18}$/.test(origin.subjectKey) ||
        typeof origin.eventKind !== 'string') return 'No verified GitHub intake receipt';
    const issue = origin.subjectKey.startsWith('issue:');
    const allowed = issue ? ['issues.opened','issues.reopened','issues.assigned'] :
      ['pull_request.opened','pull_request.reopened','pull_request.assigned'];
    if (!allowed.includes(origin.eventKind)) return 'No verified GitHub intake receipt';
    return 'GitHub intake (historical): ' + origin.repository + ' ' +
      origin.subjectKey + ' · ' + origin.eventKind;
  };
  // SQLite lower() folds ASCII only. Match the native literal-substring filter
  // without locale-sensitive case conversion that would reject valid UTF-8.
  const nativeCaseFold = (value: string): string =>
    value.replace(/[A-Z]/g, character => character.toLowerCase());
  const isDemandStateMatch = (filter: string | undefined, state: string): boolean =>
    !filter || filter === state ||
      (filter === 'needs_attention' &&
        ['blocked','failed','interrupted','inconclusive'].includes(state));
  const fetchDemandPage = async (query: DemandQuery, archived = demandArchived): Promise<DemandIndex[]> => {
    const nativeQuery: DemandQuery = archived ? {...query, archived:true} : query;
    const page = await call<DemandIndex[]>('superagent_all_demands', {query:nativeQuery});
    // A first page is untrusted until its native filter scope and identities
    // match this request. Never expose foreign rows or their Stop controls.
    // Continuations additionally validate their cursor against the last row.
    if (!query.beforeId) {
      const seen = new Set<string>();
      const searchNeedle = query.searchQuery ? nativeCaseFold(query.searchQuery.trim()) : '';
      if (!Array.isArray(page) || page.length > (query.limit ?? 200) ||
          page.some((item, index) => {
            if (!item || typeof item.id !== 'string' ||
                !/^[A-Za-z0-9_-]{1,128}$/.test(item.id) ||
                typeof item.orchestrationId !== 'string' ||
                !/^[A-Za-z0-9_-]{1,128}$/.test(item.orchestrationId) ||
                !Number.isSafeInteger(item.updatedAt) || item.updatedAt <= 0 ||
                !Number.isSafeInteger(item.revision) || item.revision < 0 ||
                typeof item.objective !== 'string' ||
                typeof item.state !== 'string' ||
                (query.searchQuery && !nativeCaseFold(item.objective).includes(searchNeedle)) ||
                (index > 0 && !(item.updatedAt < page[index - 1].updatedAt ||
                  (item.updatedAt === page[index - 1].updatedAt && item.id < page[index - 1].id))) ||
                (query.orchestrationId && item.orchestrationId !== query.orchestrationId) ||
                !isDemandStateMatch(query.stateFilter, item.state) ||
                (archived ? item.archived !== true : item.archived === true) ||
                (query.projectId && item.projectId !== query.projectId) ||
                seen.has(item.id)) return true;
            seen.add(item.id);
            return false;
          })) {
        throw new Error('Native Demand index returned invalid, duplicate or out-of-scope records; refresh the index.');
      }
    } else if (!Array.isArray(page) || page.length > (query.limit ?? 200) ||
        page.some(item => !item || typeof item.id !== 'string' ||
          !/^[A-Za-z0-9_-]{1,128}$/.test(item.id) ||
          typeof item.orchestrationId !== 'string' ||
          !/^[A-Za-z0-9_-]{1,128}$/.test(item.orchestrationId) ||
          typeof item.objective !== 'string' ||
          typeof item.state !== 'string' || !item.state ||
          !Number.isSafeInteger(item.revision) || item.revision < 0 ||
          !Number.isSafeInteger(item.updatedAt) || item.updatedAt <= 0 ||
          (item.projectId !== undefined && typeof item.projectId !== 'string') ||
          (archived ? item.archived !== true : item.archived === true))) {
      // Continuations get ordering, overlap and filter checks at the caller,
      // but still require valid native Ticket metadata before exposing actions.
      throw new Error('Native Demand continuation has malformed Ticket identity or revision; refresh the index.');
    }
    return page;
  };
  // Team-scoped review rows come from native SQLite before LIMIT; the
  // renderer validates response identity before exposing Open Demand controls.
  const fetchReviewPage = async (teamId: string, cursor?: DemandIndex): Promise<DemandIndex[]> => {
    const page = await call<DemandIndex[]>(
      teamId ? 'superagent_team_review_inbox' : 'superagent_review_inbox',
      {limit: 200, ...(teamId ? {orchestrationId: teamId} : {}),
        ...(cursor ? {beforeUpdatedAt: cursor.updatedAt, beforeId: cursor.id} : {})},
    );
    const known = new Set((cursor ? reviewQueue : []).map(item => item.id));
    const descends = (newer: DemandIndex, older: DemandIndex) =>
      older.updatedAt < newer.updatedAt ||
      (older.updatedAt === newer.updatedAt && older.id < newer.id);
    if (!Array.isArray(page) || page.length > 200 ||
        page.some((item, index) => {
          if (!item || typeof item.id !== 'string' ||
              !/^[A-Za-z0-9_-]{1,128}$/.test(item.id) ||
              typeof item.orchestrationId !== 'string' ||
              !/^[A-Za-z0-9_-]{1,128}$/.test(item.orchestrationId) ||
              (teamId && item.orchestrationId !== teamId) ||
              !['waiting_approval','waiting_review'].includes(item.state) ||
              typeof item.objective !== 'string' ||
              !Number.isSafeInteger(item.revision) || item.revision < 0 ||
              !Number.isSafeInteger(item.updatedAt) || item.updatedAt <= 0 ||
              known.has(item.id) ||
              ((cursor || index > 0) &&
                !descends(index === 0 ? cursor! : page[index - 1], item))) return true;
          known.add(item.id);
          return false;
        })) {
      throw new Error('Native review inbox returned invalid, overlapping or out-of-scope decisions; refresh before acting.');
    }
    return page;
  };
  // Native refresh retires the whole review inbox, including in-flight reads.
  const observeReviewInbox = <T>(read: () => Promise<T>, apply: (value: T) => void): Promise<void> => {
    const generation = nativeSnapshotGeneration, filter = reviewTeamFilter;
    return applyCurrentReviewObservation(
      () => generation === nativeSnapshotGeneration && filter === reviewTeamFilter,
      read, apply,
    );
  };
  // Require a native Team+bot match on EVERY page before exposing chat routes.
  // A reused bot ID cannot make another Team's assignments visible.
  const fetchMemberActivity = async (
    teamId: string, botId: string, before?: MemberActivityCursor, demandId?: string,
    attentionOnly = false,
  ): Promise<MemberActivityPage> => {
    const page = await call<MemberActivityPage>('superagent_member_activity_page', {
      orchestrationId: teamId, botId, limit: 25, ...(before ? {before} : {}),
      ...(demandId ? {demandId} : {}),
      ...(attentionOnly ? {attentionOnly: true} : {}),
    });
    const ids = new Set<string>();
    const ordered = (older: MemberActivityCursor, newer: MemberActivityCursor): boolean =>
      older.createdAt < newer.createdAt ||
      (older.createdAt === newer.createdAt && older.assignmentId < newer.assignmentId);
    if (!page || page.orchestrationId !== teamId || page.botId !== botId ||
        !Array.isArray(page.items) || page.items.length > 25 ||
        !Number.isSafeInteger(page.assignmentCount) || page.assignmentCount < page.items.length ||
        !Number.isSafeInteger(page.demandCount) || page.demandCount < 0 ||
        page.demandCount > page.assignmentCount ||
        !Number.isSafeInteger(page.attentionDemandCount) || page.attentionDemandCount < 0 ||
        page.attentionDemandCount > page.demandCount ||
        (page.attentionOnly ?? false) !== attentionOnly ||
        (attentionOnly && page.attentionDemandCount !== page.demandCount) ||
        typeof page.hasMore !== 'boolean' ||
        page.items.some((entry, index) => {
          if (!entry || entry.orchestrationId !== teamId || entry.botId !== botId ||
              (demandId && entry.ticketId !== demandId) ||
              (attentionOnly && !['blocked','failed','interrupted','inconclusive'].includes(entry.ticketState)) ||
              typeof entry.ticketId !== 'string' || !entry.ticketId ||
              typeof entry.assignmentId !== 'string' || !entry.assignmentId ||
              typeof entry.sessionId !== 'string' || !entry.sessionId ||
              !['worker','coordinator'].includes(entry.role) ||
              !Number.isSafeInteger(entry.attempt) || entry.attempt < 1 ||
              !Number.isSafeInteger(entry.createdAt) || entry.createdAt <= 0 ||
              !Number.isSafeInteger(entry.updatedAt) || entry.updatedAt <= 0 ||
              typeof entry.ticketState !== 'string' ||
              typeof entry.assignmentState !== 'string' ||
              typeof entry.hasResult !== 'boolean' || typeof entry.chatAvailable !== 'boolean' ||
              ids.has(entry.assignmentId)) return true;
          ids.add(entry.assignmentId);
          const newer = index === 0 ? before : page.items[index - 1];
          return !!newer && !ordered(entry, newer);
        }) ||
        (page.hasMore &&
          (!page.items.length || !page.nextCursor ||
            page.nextCursor.createdAt !== page.items[page.items.length - 1].createdAt ||
            page.nextCursor.assignmentId !== page.items[page.items.length - 1].assignmentId)) ||
        (!page.hasMore && page.nextCursor !== null)) {
      throw new Error('Native Team member activity returned invalid or out-of-scope history.');
    }
    return page;
  };
  const current = () => presets.find(item => item.id === selected);
  // Native eligibility must agree between the directory and Team inspector.
  // Neither view issues grants or overrides provider/Council policy.
  const teamActivationBlocker = (team: Config): string | null =>
    team.enabled ? null : team.manualEnableBlocker ||
      ((team.reviewerCount ?? 0) > 0
        ? 'Configured multi-member Teams cannot run without native scoped admission.'
        : null);
  const botName = (id: string) => bots.find(bot => bot.id === id)?.name ?? 'Missing bot';
  const activityTime = (timestamp?: number): string => typeof timestamp === 'number' &&
    Number.isFinite(timestamp) && timestamp > 0
    ? new Date(timestamp).toLocaleString() : 'Unavailable';
  const observedEventTime = (entry: SourceDecision): string =>
    'Received ' + safe(activityTime(entry.at)) +
    (entry.eventKind === 'check_run.completed' ? '' :
      ' · Occurred ' + safe(activityTime(entry.occurredAt)));
  const observedOutcome = (entry: SourceDecision): string =>
    entry.eventKind.startsWith('pull_request_review.') ?
      entry.reviewId && entry.reviewState && entry.reviewCommitSha
        ? ' · Observed GitHub review: ' + safe(entry.reviewState) +
          ' · Review #' + safe(String(entry.reviewId)) +
          ' · Reviewed commit ' + safe(entry.reviewCommitSha.slice(0, 12)) +
          ' · Context only, not Council approval'
        : ' · Review outcome unavailable (incomplete or legacy receipt)' :
    entry.eventKind !== 'check_run.completed' ? '' :
    entry.checkConclusion && entry.checkHeadSha && entry.checkCompletedAt
      ? ' · Observed Check: ' + safe(entry.checkConclusion) +
        ' · Head ' + safe(entry.checkHeadSha.slice(0, 12)) +
        ' · Completed ' + safe(activityTime(entry.checkCompletedAt))
      : ' · Check outcome unavailable (legacy receipt)';
  const isDemandIntakeKind = (kind: string): boolean =>
    kind === 'issues.opened' || kind === 'issues.reopened' || kind === 'issues.assigned' ||
    kind === 'pull_request.opened' || kind === 'pull_request.reopened' || kind === 'pull_request.assigned';
  // A receipt is context, never a grant. The native transaction must recheck
  // the selected Team, source policy, attested identities and request key.
  function observedIssueIntake() {
    const team = current();
    const source = sources.find(item => item.id === decisionSourceId);
    if (!team?.enabled || team.reviewerCount !== 0 ||
        !source || source.orchestrationId !== team.id ||
        source.mode !== 'observe' || !isDemandIntakeKind(source.eventKind)) return null;
    // A known native quarantine must not offer a new staging action. The
    // admission transaction still rechecks fresh state even without this view.
    if (sourceIntegrity?.sourceId === source.id &&
        sourceIntegrity.policyRevision === source.policyRevision &&
        sourceIntegrity.historyGapCursor === sourceIntegrity.lastSequence &&
        sourceIntegrity.historyGapVerifiedAt == null) return null;
    const workers = team.workerCount === 1 ? [team.workerBotId] :
      roleRoster?.orchestrationId === team.id &&
      roleRoster.policyRevision === team.policyRevision &&
      roleRoster.reviewerBotIds.length === 0 ? roleRoster.workerBotIds : [];
    const eligibleWorkers = workers.filter(id => bots.some(bot => bot.id === id && !bot.paused));
    const pull = source.eventKind.startsWith('pull_request.');
    const typedThread = pull ? /^pull:[1-9][0-9]{0,11}$/ : /^issue:[1-9][0-9]{0,11}$/;
    const subjectLabel = pull ? 'pull request' : 'issue';
    const titleLabel = pull ? 'Pull request' : 'Issue';
    const receipts = decisions.filter(d => d.sourceId === source.id &&
      d.eventKind === source.eventKind && d.decision === 'observed_permitted' &&
      d.policyRevision === source.policyRevision && typedThread.test(d.subjectKey) &&
      typeof d.occurredAt === 'number' && Number.isSafeInteger(d.occurredAt) && d.occurredAt > 0);
    return eligibleWorkers.length && receipts.length
      ? {team, source, workers:eligibleWorkers, receipts, subjectLabel, titleLabel} : null;
  }

  let pendingObservedIssue: {identity:string; key:string} | null = null;

  function render(): void {
    if (!host.isConnected) return;
    if (memberActivityAttempt && !memberActivityAnchorCurrent(memberActivityAttempt)) clearMemberActivity();
    const nativeCount = (n: number | undefined, label: string): string =>
      typeof n === 'number' && Number.isSafeInteger(n) && n >= 0 ? n + ' ' + label : label + ' unavailable';
    const roleSummary = (item:Config): string =>
      typeof item.workerCount === 'number' && typeof item.reviewerCount === 'number' &&
      Number.isInteger(item.workerCount) && Number.isInteger(item.reviewerCount) &&
      item.workerCount >= 1 && item.reviewerCount >= 0
        ? '1 Coordinator · ' + item.workerCount + ' Workers · ' + item.reviewerCount + ' Reviewers'
        : 'Member counts unavailable';
    // The native Ticket's admitted project can outlive changes to its Team.
    // Keep historical projects found in loaded pages and exact manual filters available.
    const projectChoices = [...new Set([
      ...presets.map(item => item.projectId),
      ...allDemands.map(item => item.projectId),
      demandProjectFilter,
    ].filter((id): id is string => typeof id === 'string' && id.length > 0))].sort();
    const visibleTeams = presets.filter(item =>
      item.name.toLowerCase().includes(teamSearch.trim().toLowerCase()) &&
      (teamStatusFilter === 'all' || item.enabled === (teamStatusFilter === 'enabled')));
    const list = visibleTeams.map(item =>
      '<li class="sa-item"><div><strong>' + safe(item.name) + '</strong><small>' +
      safe(botName(item.coordinatorBotId)) + ' / ' + safe(botName(item.workerBotId)) +
      '</small><small class="sa-role-counts" aria-label="Configured member counts">' +
      safe(roleSummary(item)) + '</small><small class="sa-counts" aria-label="Task counts">' +
      safe(nativeCount(item.ticketCount,'tasks')) + ' · ' +
      safe(nativeCount(item.runningCount,'running')) + ' · ' +
      safe(nativeCount(item.blockedCount,'blocked')) + '</small>' +
      '<button type="button" class="sa-attention-counts" data-sa-attention-team="' +
      safe(item.id) + '" aria-label="Show Demands needing attention for ' + safe(item.name) + '"' +
      (!Number.isSafeInteger(item.needsAttentionCount) || (item.needsAttentionCount ?? 0) < 1
        ? ' disabled' : '') + '>' +
      safe(nativeCount(item.needsAttentionCount,'needing attention')) + '</button>' +
      '<small class="sa-lifecycle-counts" aria-label="Native queued and completed Demand counts">' +
      safe(nativeCount(item.queuedCount,'queued')) + ' · ' +
      safe(nativeCount(item.completedCount,'completed')) + '</small>' +
      '<small class="sa-review-counts" aria-label="Native pending review counts">' +
      (Number.isSafeInteger(item.waitingApprovalCount) && Number.isSafeInteger(item.waitingReviewCount) &&
       (item.waitingApprovalCount ?? -1) >= 0 && (item.waitingReviewCount ?? -1) >= 0
        ? safe(item.waitingApprovalCount) + ' awaiting human approval · ' +
          safe(item.waitingReviewCount) + ' awaiting Council (not approved)'
        : 'Native review counts unavailable') + '</small>' +
      '<button type="button" data-sa-review-team="' + safe(item.id) +
      '" aria-label="Review pending decisions for ' + safe(item.name) +
      '">Open review inbox</button>' +
      '<small class="sa-last-activity">Last activity: ' + safe(activityTime(item.lastActivityAt)) +
      '</small></div><span>' +
      (item.enabled ? 'Manual' : 'Off') + '</span>' +
      '<button type="button" data-sa-select="' + safe(item.id) + '" aria-current="' +
      (item.id === selected) + '">Details</button>' +
      '<button type="button" data-sa-enable="' + safe(item.id) +
      '" aria-label="' + (item.enabled ? 'Deactivate ' : 'Activate ') +
      safe(item.name) + ' from Teams directory"' +
      (teamActivationBlocker(item) ? ' disabled' : '') + '>' +
      (item.enabled ? 'Disable Team' : 'Enable manual') + '</button>' +
      (teamActivationBlocker(item)
        ? '<small role="status">Manual activation unavailable: ' +
          safe(teamActivationBlocker(item)) + '</small>' : '') +
      '<button type="button" data-sa-assign-team="' + safe(item.id) +
      '" aria-label="Assign demand to ' +
      safe(item.name) + '">Assign demand</button></li>').join('');
    const optionsFor = (selected: string | string[]) => {
      const selectedIds = Array.isArray(selected) ? selected : [selected];
      return bots.map(bot => '<option value="' + safe(bot.id) + '"' +
        (bot.paused ? ' disabled' : '') + (selectedIds.includes(bot.id) ? ' selected' : '') +
        '>' + safe(bot.name) + (bot.paused ? ' (paused)' : '') + '</option>').join('');
    };
    // Native bot identities and shared PandaCode avatars; configuration only.
    // Checkbox names are submitted through the existing native roster API.
    const roleChoices = (name: 'workers' | 'reviewers', title: string,
      selectedIds: string[], excludedIds: string[]) =>
      '<fieldset class="sa-member-picker" aria-label="' + safe(title) + '">' +
      '<legend>' + safe(title) + '</legend><div class="sa-member-choice-list">' +
      (bots.filter(bot => !excludedIds.includes(bot.id)).map(bot =>
        '<label class="sa-member-choice"><input type="checkbox" name="' + name +
        '" value="' + safe(bot.id) + '"' +
        (selectedIds.includes(bot.id) ? ' checked' : '') +
        (bot.paused ? ' disabled' : '') + '>' +
        botAvatarHtml(bot.avatar ?? '', bot.name, '', bot.color ?? '') +
        '<span><strong>' + safe(bot.name) + '</strong><small>' +
        (bot.paused ? 'Paused · unavailable' : 'Existing bot') +
        '</small></span></label>').join('') ||
        '<p>No other existing bots available for this role.</p>') +
      '</div></fieldset>';
    const chosen = current();
    // The native directory inspects all durable Demands, not just the latest page.
    const policyEditBlocker = chosen?.policyEditBlocker ||
      (chosen?.enabled ? 'Disable the Team before changing its policy.' :
        tickets.some(ticket => !['completed','failed','stopped','interrupted','inconclusive'].includes(ticket.state))
          ? 'Active or reviewable Demands prevent Team policy edits.' : null);
    const recoveryControls = (ticket:Ticket):string => {
      const result = recoveryInspection;
      const same = result && result.ticketId === ticket.id && result.orchestrationId === selected &&
        result.revision === ticket.revision && result.state === ticket.state;
      return '<button type="button" data-sa-inspect-recovery="' + safe(ticket.id) +
        '">Inspect assignment recovery</button>' + (same
          ? '<section role="region" aria-label="Native assignment recovery"><p>' +
            safe(result.action ? recoveryActionLabels[result.action] : 'No supported native assignment quarantine') +
            '. This inspection does not confirm provider liveness or authorize replay.</p>' +
            (result.action ? '<button type="button" data-sa-quarantine-assignment="' +
              safe(ticket.id) + '">Quarantine native assignment fault</button>' : '') + '</section>' : '');
    };
    const inspected = tickets.find(ticket => ticket.id === inspectedTicket);
    const latestActivity = ticketDetails?.activity ?? [];
    const newestIds = new Set(latestActivity.map(entry => entry.id));
    const activityTrail = olderActivityTicketId === ticketDetails?.ticket.id
      ? [...latestActivity, ...olderActivity.filter(entry => !newestIds.has(entry.id))]
      : latestActivity;
    const activity = activityTrail.filter(entry => {
      const needle = activityFilter.trim().toLowerCase();
      return !needle || (entry.kind + ' ' + entry.detail + ' ' + entry.id).toLowerCase().includes(needle);
    });
    const compactGroups = activity.reduce<Array<{first:Activity; count:number; last:Activity}>>((groups, event) => {
      const tail = groups[groups.length - 1];
      if (tail && tail.first.kind === event.kind && tail.first.detail === event.detail) {
        tail.count += 1; tail.last = event;
      } else {
        groups.push({first:event,count:1,last:event});
      }
      return groups;
    }, []);
    const auditContent = activityMode === 'json'
      ? '<pre class="sa-audit-json"><code>' + safe(JSON.stringify(activity, null, 2)) + '</code></pre>'
      : '<ol class="sa-audit-list">' +
        (activityMode === 'compact'
          ? compactGroups.map(group => '<li>' + safe(activityTime(group.first.at)) + ' · ' +
              safe(group.first.kind) + ' · ' + safe(group.first.detail) +
              (group.count > 1 ? ' · ' + group.count + ' consecutive native events' : '') +
              '</li>').join('')
          : activity.map(entry => '<li>' + safe(activityTime(entry.at)) + ' · ' +
              safe(entry.kind) + ' · ' + safe(entry.detail) + ' · Event ' + entry.id +
              '</li>').join('')) +
        (!activity.length ? '<li>No matching native events.</li>' : '') + '</ol>';
    // The native Ticket snapshot builds assignment and audit ordering in the
    // same SQLite transaction. Never infer provider effects or child Tickets
    // from free-form audit text; older native audit pages remain append-only.
    const nativeTimeline = ticketDetails?.timeline;
    const plannedWorkItems = ticketDetails?.workItems ?? [];
    const validWorkItems = Array.isArray(plannedWorkItems) && plannedWorkItems.length <= 100 &&
      plannedWorkItems.every(item => item &&
        item.ticketId === ticketDetails?.ticket.id &&
        typeof item.id === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(item.id) &&
        typeof item.summary === 'string' && item.summary.length > 0 && item.summary.length <= 1000 &&
        ((item.workerBotId == null && item.routingReason == null) ||
          (typeof item.workerBotId === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(item.workerBotId) &&
            typeof item.routingReason === 'string' && item.routingReason.length > 0 && item.routingReason.length <= 512)) &&
        (item.state === 'planned' || item.state === 'cancelled' || item.state === 'accepted') &&
        (item.assignmentId == null || (typeof item.assignmentId === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(item.assignmentId))) &&
        (item.assignmentState == null || (typeof item.assignmentState === 'string' &&
          /^[a-z_]{1,32}$/.test(item.assignmentState) && !!item.assignmentId)) &&
        (item.state === 'cancelled' ? item.assignmentId == null : item.state !== 'accepted' || !!item.assignmentId) &&
        (item.state !== 'cancelled' ? item.cancelledAt === null :
          Number.isSafeInteger(item.cancelledAt) && (item.cancelledAt ?? 0) > 0) &&
        (item.parentId === null || plannedWorkItems.some(parent =>
          parent.id === item.parentId && parent.ticketId === item.ticketId)) &&
        (item.dependencyIds == null || (Array.isArray(item.dependencyIds) &&
          item.dependencyIds.length <= 15 && new Set(item.dependencyIds).size === item.dependencyIds.length &&
          item.dependencyIds.every(id => id !== item.id && id !== item.parentId &&
            plannedWorkItems.some(parent => parent.id === id && parent.ticketId === item.ticketId)))));
    const plannedWorkItemIds = new Set(validWorkItems ? plannedWorkItems.map(item=>item.id) : []);
    const cancellableBranchSizes = new Map<string,number>();
    if(validWorkItems && plannedWorkItemIds.size===plannedWorkItems.length &&
        !ticketDetails?.truncatedWorkItems && ['blocked','queued'].includes(ticketDetails?.ticket.state ?? '')) {
      for(const item of plannedWorkItems) {
        if(item.state!=='planned' || item.assignmentId) continue;
        const branch=unexecutedWorkBranch(plannedWorkItems,item);
        if(branch) cancellableBranchSizes.set(item.id,branch.length);
      }
    }
    const knownAssignmentIds = new Set(ticketDetails?.assignments.map(item => item.id) ?? []);
    // A timeline key and its optional navigation identity must describe the
    // same native record. A different valid Assignment ID is not sufficient.
    const validTimelineIdentity = (entry: TaskTimelineEntry): boolean => {
      if (entry.key.startsWith('assignment-start:')) {
        const id = entry.key.slice('assignment-start:'.length);
        return entry.assignmentId === id && knownAssignmentIds.has(id) &&
          ticketDetails?.assignments.some(item => item.id === id && item.createdAt === entry.at) === true;
      }
      if (entry.assignmentId !== null) return false;
      if (entry.key.startsWith('assignment-update:')) {
        const id = entry.key.slice('assignment-update:'.length);
        return ticketDetails?.assignments.some(item => item.id === id && item.updatedAt === entry.at &&
          typeof item.createdAt === 'number' && entry.at > item.createdAt) === true;
      }
      return true;
    };
    const validTimeline = Array.isArray(nativeTimeline) &&
      nativeTimeline.length <= 800 && nativeTimeline.every((entry, index) =>
        entry && Number.isSafeInteger(entry.at) && entry.at > 0 &&
        typeof entry.key === 'string' && (/^(audit:|assignment-start:|assignment-update:)/.test(entry.key) ||
          (validWorkItems && entry.key.startsWith('work-item:') &&
            plannedWorkItemIds.has(entry.key.slice('work-item:'.length))) ||
          (validWorkItems && entry.key.startsWith('work-item:~cancel:') &&
            plannedWorkItems.some(item =>
              item.id === entry.key.slice('work-item:~cancel:'.length) &&
              item.state === 'cancelled' && item.cancelledAt === entry.at))) &&
        typeof entry.label === 'string' && typeof entry.detail === 'string' &&
        validTimelineIdentity(entry) &&
        (index === 0 || nativeTimeline[index - 1].at < entry.at ||
          (nativeTimeline[index - 1].at === entry.at &&
            nativeTimeline[index - 1].key < entry.key)));
    const uniqueTimeline = validTimeline &&
      new Set(nativeTimeline.map(entry => entry.key)).size === nativeTimeline.length;
    const timelineKeys = new Set(uniqueTimeline ? nativeTimeline.map(entry => entry.key) : []);
    const taskTimeline: TaskTimelineEntry[] = uniqueTimeline ? [...nativeTimeline] : [];
    if (uniqueTimeline && olderActivityTicketId === ticketDetails?.ticket.id) {
      for (const event of olderActivity) {
        const key = 'audit:' + event.id;
        if (!timelineKeys.has(key) && Number.isSafeInteger(event.at) && event.at > 0) {
          taskTimeline.push({at:event.at, key, label:event.kind,
            detail:event.detail, assignmentId:null});
          timelineKeys.add(key);
        }
      }
      taskTimeline.sort((left, right) =>
        left.at - right.at || (left.key < right.key ? -1 : left.key > right.key ? 1 : 0));
    }
    const taskTimelineContent = '<section class="sa-task-timeline" role="region" aria-label="Task timeline">' +
      '<h5>Task timeline</h5><p>Chronological native Ticket audit, assignment and operator-planned WorkItem records. ' +
      'WorkItem attempts are recorded separately; explicit item acceptance does not prove engineering delivery; no provider text proves ' +
      'a file change, test pass or Council verdict. Older audit events require explicit page loading.</p>' +
      '<ol>' + (taskTimeline.map(entry =>
        '<li><time>' + safe(activityTime(entry.at)) + '</time> · <strong>' +
        safe(entry.label) + '</strong> · ' + safe(entry.detail) +
        (entry.assignmentId && knownAssignmentIds.has(entry.assignmentId)
          ? ' <button type="button" data-sa-inspect-assignment="' +
            safe(entry.assignmentId) + '">Inspect timeline attempt ' +
            safe(ticketDetails?.assignments.find(item => item.id === entry.assignmentId)?.attempt) +
            '</button>' : '') + '</li>').join('') ||
        '<li>' + (uniqueTimeline ? 'No recorded native Task events or assignments.' :
          'Native Task timeline unavailable or inconsistent; reload Ticket.') + '</li>') + '</ol></section>';
    const attempt = ticketDetails?.assignments.find(item => item.id === inspectedAssignmentId);
    const selectedUsage = attemptUsage && attempt &&
      attemptUsage.assignmentId === attempt.id && attemptUsage.ticketId === inspected?.id &&
      attemptUsage.orchestrationId === selected &&
      attemptUsage.ticketRevision === ticketDetails?.ticket.revision ? attemptUsage : null;
    const insight = ticketDetails?.attemptInsights?.find(item => item.assignmentId === inspectedAssignmentId);
    const commandObservations = attempt
      ? (ticketDetails?.nativeCommandObservations ?? []).filter(item =>
        item.assignmentId === attempt.id && item.sessionId === attempt.sessionId)
      : [];
    const attemptDetails = attempt
      ? '<section class="sa-assignment-inspector" role="region" aria-label="Native assignment inspector" tabindex="-1">' +
        '<h5>Attempt ' + attempt.attempt + ' · ' + safe(attempt.state) + '</h5>' +
        '<p>Native Ticket/Assignment snapshot; not provider liveness, a review verdict or a grant.</p>' +
        '<dl><dt>Bot</dt><dd>' + safe(botName(attempt.botId)) + '</dd>' +
        (attempt.workItemId ? '<dt>Native WorkItem</dt><dd><code>' +
          safe(attempt.workItemId) + '</code></dd>' : '') +
        '<dt>Session</dt><dd><code>' + safe(attempt.sessionId) + '</code>' +
        (openAssignmentChat
          ? ' <button type="button" data-sa-open-assignment-chat="' + safe(attempt.id) +
            '">Open native chat</button>' : ' · Native chat navigation unavailable') +
        ' <button type="button" data-sa-attempt-member-activity="' + safe(attempt.id) +
        '">View Team activity for this attempt</button>' +
        '</dd>' +
        '<dt>Current Ticket assignment</dt><dd>' +
        (insight ? (insight.currentAssignment ? 'Yes' : 'No') : 'Unavailable') + '</dd>' +
        '<dt>Native mandate</dt><dd>' +
        (insight ? (insight.mandateRevoked ? 'Revoked' : 'Recorded (not a tool grant)') : 'Unavailable') + '</dd>' +
        '<dt>Provider result</dt><dd>' +
        (insight ? (insight.hasResult ? 'Recorded (content hidden)' : 'Not recorded') : 'Unknown') + '</dd>' +
        '<dt>Started / updated</dt><dd>' + safe(activityTime(attempt.createdAt)) +
        ' / ' + safe(activityTime(attempt.updatedAt)) + '</dd>' +
        '<dt>Attempt run budget</dt><dd>' +
        (!insight ? 'Unavailable' : insight.runBudgetExpired ? 'Expired' :
          insight.remainingRunBudgetMs === null ? 'Not running' :
          Math.max(0, Math.floor(insight.remainingRunBudgetMs / 1000)) + ' seconds remain') +
        '</dd></dl><section role="region" aria-label="Native command observations">' +
        '<h5>Native command observations</h5><p>Recorded terminal provider metadata; not proof of a test pass, file change or task approval. Open the original native chat for the command and output.</p>' +
        '<ul>' + (commandObservations.map(item => '<li>' +
          safe(item.status) + ' · ' +
          (item.outcome?.kind === 'exitCode' && Number.isSafeInteger(item.outcome.code)
            ? 'Exit code ' + safe(item.outcome.code)
            : item.outcome?.kind === 'conflict' ? 'Conflicting terminal codes — unresolved' : 'Result unavailable') +
          '</li>').join('') || '<li>No structured command result recorded.</li>') + '</ul>' +
        (ticketDetails?.truncatedNativeCommandObservations
          ? '<p>Only the most recent recorded command observations for this Demand are included.</p>' : '') +
        '</section><section role="region" aria-label="Assignment usage">' +
        '<p>Observed local log usage for this attempt only. Attempt totals may overlap across resumed logs; do not add them to calculate Demand totals.</p>' +
        '<button type="button" data-sa-load-attempt-usage>Load attempt usage</button>' +
        (selectedUsage ? '<p>' + (selectedUsage.usage ?
          safe(selectedUsage.usage.input) + ' input · ' + safe(selectedUsage.usage.output) + ' output · ' +
          safe(selectedUsage.usage.cacheRead) + ' cache read · ' + safe(selectedUsage.usage.cacheWrite) + ' cache write'
          : 'Token usage unknown') + '</p><p>Linked log evidence: ' +
          safe(selectedUsage.observedAssignmentCount) + ' / 1 assignment · ' +
          safe(usageCostLabel(selectedUsage)) + '</p>' : '') +
        '</section><button type="button" data-sa-close-assignment>Close attempt</button></section>'
      : '';
    const usage = demandUsage && demandUsage.ticketId === inspected?.id &&
      demandUsage.orchestrationId === selected &&
      demandUsage.ticketRevision === ticketDetails?.ticket.revision ? demandUsage : null;
    const details = inspected && ticketDetails
      ? '<section class="sa-pane" role="region" aria-label="Ticket evidence">' +
        '<h4>Ticket evidence</h4><p>Read-only native snapshot. Model output is not task approval.</p>' +
        '<dl><dt>Ticket ID</dt><dd><code>' + safe(inspected.id) + '</code></dd>' +
        '<dt>State / revision</dt><dd>' + safe(inspected.state) + ' / ' + inspected.revision +
        safe(cancelledWorkItemsNote(ticketDetails.ticket.cancelledWorkItemCount)) + '</dd>' +
        '<dt>Actor</dt><dd>' + safe(ticketDetails.mandate.actor) + '</dd>' +
        '<dt>Authorization</dt><dd><code>' + safe(ticketDetails.mandate.authorizationId) + '</code></dd>' +
        '<dt>Project / policy</dt><dd>' + safe(ticketDetails.mandate.projectId) + ' / ' +
        ticketDetails.mandate.policyRevision + '</dd>' +
        '<dt>Mandate</dt><dd>' + (ticketDetails.mandate.revoked ? 'Revoked' : 'Issued') +
        ' · ' + (ticketDetails.mandate.allowedSideEffects ? 'Scoped side effects' : ticketDetails.scopedCreation ? 'No ambient effects; separate exact new-file authority below' : 'No side effects allowed') +
        ' · Tools: ' + safe(ticketDetails.mandate.allowedTools.join(', ') || 'none') + '</dd>' +
        '<dt>Expires</dt><dd>' + safe(new Date(ticketDetails.mandate.expiresAt).toLocaleString()) + '</dd>' +
        '<dt>Finalization</dt><dd id="sa-finalization-blocked">' +
        (ticketDetails.finalizationGate === 'scoped_creation_unverified'
          ? 'Blocked: exact native file creation receipt or current file bytes are unverified.'
          : ticketDetails.finalizationGate === 'read_only_change_observed'
          ? 'Blocked: native file change observed in a read-only Assignment; inspect the original task chat.'
          : ticketDetails.finalizationGate === 'council_required'
          ? 'Blocked: native Council task review required; no verified task-bound approval.'
          : ticketDetails.finalizationGate === 'assignment_inconsistent'
            ? 'Blocked: native Assignment is unsettled; recover it before accepting.'
          : ticketDetails.finalizationGate === 'effects_unresolved'
            ? 'Blocked: ' + (ticketDetails.unresolvedExternalEffects ?? 0) +
              ' unresolved external effects require authoritative reconciliation.'
            : ticketDetails.finalizationGate === 'native_recheck_required'
              ? 'Manual decision possible only after native authorization recheck.'
              : 'No finalization decision pending.') + '</dd></dl>' +
        (ticketDetails.scopedCreation ? '<section role="region" aria-label="Scoped file creation"><h5>Scoped new-file authority</h5><p><code>' + safe(ticketDetails.scopedCreation.path) + '</code> · ' + safe(ticketDetails.scopedCreation.state) + '</p>' + (ticketDetails.scopedCreation.sha256 ? '<p>Reserved content SHA-256: <code>' + safe(ticketDetails.scopedCreation.sha256) + '</code></p>' : '') + (ticketDetails.scopedCreation.currentFileObservation ? '<p>Current filesystem observation (read-only): ' + safe(scopedFileObservationLabel(ticketDetails.scopedCreation.currentFileObservation)) + '</p><p>This observation does not establish who created the file, settle an uncertain receipt or authorize replay.</p>' : '') + (ticketDetails.scopedCreation.test ? '<p>Required native test: <code>' + safe(ticketDetails.scopedCreation.test.command) + '</code> · ' + safe(ticketDetails.scopedCreation.test.state) + (ticketDetails.scopedCreation.test.exitCode != null ? ' · exit ' + safe(String(ticketDetails.scopedCreation.test.exitCode)) : '') + '</p>' : '') + '<p>Single use; an uncertain effect is never replayed. An applied receipt, matching file bytes and any required native test proof must be verified before acceptance.</p></section>' : '') +
        '<section role="region" aria-label="Demand usage"><h5>Demand usage</h5>' +
        '<p>Observed provider log tokens and public API-rate estimates; missing logs or prices remain unknown.</p>' +
        '<button type="button" data-sa-load-demand-usage>Load observed usage</button>' +
        (usage ? '<p>' + (usage.usage ?
          safe(usage.usage.input) + ' input · ' + safe(usage.usage.output) + ' output · ' +
          safe(usage.usage.cacheRead) + ' cache read · ' + safe(usage.usage.cacheWrite) + ' cache write'
          : 'Token usage unknown') + '</p><p>Linked log evidence: ' +
          safe(usage.observedAssignmentCount) + ' / ' + safe(usage.assignmentCount) +
          ' assignments · ' + safe(usageCostLabel(usage)) + '</p>' : '') + '</section>' +
        '<section class="sa-admitted-profile" role="region" aria-label="Admitted Team configuration">' +
        '<h5>Team configuration at Demand admission</h5>' +
        '<p>Historical native configuration, not provider capability, a tool grant, Skill invocation or Council approval. ' +
        'Editing the reusable Team cannot rewrite this Demand.</p>' +
        (ticketDetails.admittedStrategy
          ? '<p>Admitted Team strategy: ' + safe(ticketDetails.admittedStrategy.strategy) +
            ' · Purpose: ' + safe(ticketDetails.admittedStrategy.purpose || 'not specified') +
            ' · Policy revision ' + safe(ticketDetails.admittedStrategy.policyRevision) + '</p>'
          : '<p>Historical Team strategy unavailable for this legacy Demand.</p>') +
        (ticketDetails.admittedProfile &&
         ticketDetails.admittedProfile.policyRevision === ticketDetails.mandate.policyRevision
          ? '<p>Admitted policy revision ' + ticketDetails.admittedProfile.policyRevision +
            ' · Captured ' + safe(activityTime(ticketDetails.admittedProfile.capturedAt)) +
            ' · Current Team policy revision ' +
            safe(ticketDetails.currentTeamPolicyRevision ?? 'unavailable') + ' · ' +
            (ticketDetails.teamPolicyChangedSinceAdmission === true
              ? 'Team policy changed after admission; original Demand remains pinned.'
              : ticketDetails.teamPolicyChangedSinceAdmission === false
                ? 'Team policy revision unchanged since admission.'
                : 'Native policy drift comparison unavailable.') + '</p>' +
            '<ol>' + ticketDetails.admittedProfile.members.map(member =>
              '<li><strong>' + safe(member.role) + ' ' + (member.position + 1) +
              ' · Bot ID ' + safe(member.botId) + '</strong>' +
              ' · Project ID ' + safe(member.projectId) +
              ' · Harness ' + safe(member.provider) + ' · Model ' + safe(member.model) +
              ' · Mode ' + safe(member.mode) +
              ' · Reasoning ' + safe(member.reasoningEffort || 'not specified') +
              ' · Assigned Skills (not invocation evidence): ' +
              safe(member.assignedSkillIds?.join(', ') || 'none') +
              (member.workerSkillPrompt?.status === 'ready'
                ? ' · Assigned Skill prompt package pinned (delivery and invocation not verified)'
                : member.workerSkillPrompt?.status === 'unavailable'
                  ? ' · Assigned Skill prompt unavailable at admission'
                  : member.workerSkillPrompt?.status === 'unsupported'
                    ? ' · Assigned Skill prompt delivery unsupported for this harness'
                    : '') + '</li>').join('') + '</ol>'
          : '<p>Legacy or inconsistent admission snapshot unavailable; no role, model or Skill provenance inferred.</p>') +
        '</section>' +
        '<section class="sa-work-item-plan" role="region" aria-label="Operator-planned WorkItems">' +
        '<h5>Planned WorkItems</h5><p>Manual dispatch selects one dependency-ready item. Accept its evidence before dispatching the next; ' +
        'the Demand stays open while items remain. No permission grant or Council result is inferred.</p>' +
        (ticketDetails.initialCoordinatorPending === true
          ? '<p role="status">Wait for successful native Coordinator evidence before planning WorkItems. ' +
            'Use the native Coordinator dispatch or recovery action first.</p>' : '') +
        (ticketDetails.coordinatorPlanReviewRequired === true
          ? '<p id="sa-plan-review-required" role="status">Worker dispatch requires a reviewed dependency plan. ' +
            'Choose an explicit Worker and routing rationale for every item, then save the plan before dispatch. Unsupported response formats are not imported automatically.</p>' : '') +
        (ticketDetails.pendingDispatch?.ticketId===inspected.id && ticketDetails.pendingDispatch.state==='pending'
          ? '<section role="region" aria-label="Pending dispatch request">' +
            '<p><strong>Pending dispatch · Not admitted</strong> · ' +
            safe(ticketDetails.pendingDispatch.kind) + ' · Authorized revision ' +
            safe(ticketDetails.pendingDispatch.expectedRevision) + '</p>' +
            '<button type="button" data-sa-cancel-dispatch>Cancel pending dispatch</button></section>' : '') +
        (validWorkItems && ticketDetails.initialCoordinatorPending !== true &&
          !ticketDetails.pendingDispatch && ['queued','blocked'].includes(ticketDetails.ticket.state) && !ticketDetails.truncatedWorkItems &&
          plannedWorkItems.some(item=>item.state==='planned' && (!item.assignmentId || ticketDetails?.ticket.state==='blocked'))
          ? '<button type="button" data-sa-dispatch-reviewed-plan>Authorize sequential plan dispatch</button>' +
            '<button type="button" data-sa-dispatch-reviewed-plan data-sa-continue-on-failure>Authorize plan with independent failure continuation</button>' +
            '<p>Read-only Workers only. A new explicit authorization may retry a blocked item. The optional failure continuation never retries a failed item or accepts its evidence; successful results still require human acceptance.</p>' : '') +
        (validWorkItems ? '<ol>' + (plannedWorkItems.map(item => '<li><strong>' +
          safe(item.summary) + '</strong> · ' + safe(item.state) +
          (item.state==='cancelled' ? ' · Cancelled ' + safe(activityTime(item.cancelledAt ?? undefined)) : '') +
          ' · Plan key ' + safe(item.requestKey ?? '') +
          (item.parentId ? ' · Parent ' + safe(item.parentId) : item.dependencyIds?.length ? '' : ' · Demand root') +
          (item.dependencyIds?.length ? ' · Additional dependencies ' + safe(item.dependencyIds.join(', ')) : '') +
          (item.workerBotId ? ' · Reviewed route ' + safe(item.workerBotId) + ': ' + safe(item.routingReason ?? '') : '') +
          (item.assignmentId ? ' · Native attempt ' + safe(item.assignmentId) +
            ' · Attempt state: ' + safe(item.assignmentState ?? 'unavailable') : '') +
          (ticketDetails !== null && validWorkItems && plannedWorkItemIds.size===plannedWorkItems.length &&
            !ticketDetails.truncatedWorkItems && !ticketDetails.pendingDispatch &&
            ticketDetails.initialCoordinatorPending !== true && ticketDetails.ticket.state==='blocked' &&
            item.state==='planned' && item.assignmentId &&
            ['failed','finished'].includes(item.assignmentState ?? '')
              ? ' <button type="button" data-sa-dispatch-reviewed-plan data-sa-retry-work-item="' +
                safe(item.id) + '">Retry this WorkItem</button>' : '') +
          (cancellableBranchSizes.get(item.id)===1
              ? ' <button type="button" data-sa-cancel-work-item="' + safe(item.id) +
                '">Cancel planned WorkItem</button>'
              : (cancellableBranchSizes.get(item.id) ?? 0)>1
                  ? ' <button type="button" data-sa-cancel-work-item="' + safe(item.id) +
                    '" data-sa-cancel-dependents>Cancel WorkItem and dependents</button>'
                  : '') +
          '</li>').join('') || '<li>No operator-planned WorkItems.</li>') + '</ol>' :
          '<p>WorkItem snapshot inconsistent; reload before planning.</p>') +
        (ticketDetails.truncatedWorkItems ? '<p>Only the first 100 plans are shown.</p>' : '') +
        (validWorkItems && ticketDetails.initialCoordinatorPending !== true &&
          ['blocked','queued'].includes(ticketDetails.ticket.state)
          ? (ticketDetails.coordinatorPlanReviewRequired === true || multiWorkerPlan(ticketDetails) ? '' :
            '<form data-sa-form="plan-work-item"><label>New planned work item' +
            '<input type="text" name="summary" maxlength="1000" required ' +
            'placeholder="Describe a discrete task"></label>' +
            '<label>Parent work item<select name="parentId"><option value="">Demand root</option>' +
            plannedWorkItems.filter(item=>item.state!=='cancelled').map(item =>
              '<option value="' + safe(item.id) + '">' + safe(item.summary) +
              '</option>').join('') + '</select></label>' +
            '<button type="submit">Save plan without dispatch</button></form>') +
            '<form data-sa-form="plan-work-items"><label>Reviewed dependency plan (JSON)' +
            '<textarea name="planJson" rows="5" maxlength="16384" required>' +
            safe(batchPlanDraft?.ticketId===ticketDetails.ticket.id ? batchPlanDraft.json :
              ticketDetails.coordinatorPlanProposal?.ticketRevision===ticketDetails.ticket.revision
                ? ticketDetails.coordinatorPlanProposal.planJson : '') +
            '</textarea></label>' +
            (ticketDetails.coordinatorPlanProposal?.ticketRevision===ticketDetails.ticket.revision
              ? '<p>Untrusted Coordinator proposal from native attempt ' +
                safe(ticketDetails.coordinatorPlanProposal.assignmentId) +
                '. Review or edit every item before saving; no plan has been accepted.</p>' : '') +
            '<p>Up to 16 items. Each needs a stable requestKey and summary; ' +
            'Optional parentRequestKey and dependencyRequestKeys (up to 15 additional keys) must refer to unique preceding or existing WorkItems in this Demand. ' +
            (ticketDetails.coordinatorPlanReviewRequired === true || multiWorkerPlan(ticketDetails)
              ? 'Every new item requires workerBotId and routingReason matching an admitted same-project Worker. '
              : 'Optional workerBotId and routingReason must be supplied together and match an admitted same-project Worker. ') +
            'Review the entire plan before saving. Save without dispatch does not authorize a Worker; the separate dispatch option requires confirmation.</p>' +
            '<button type="submit">Save dependency plan without dispatch</button>' +
            (!ticketDetails.pendingDispatch && !ticketDetails.truncatedWorkItems && plannedWorkItems.length===0
              ? '<button type="submit" data-sa-combined-plan>Save and authorize read-only dispatch</button>' +
                '<button type="submit" data-sa-combined-plan data-sa-continue-on-failure>Save plan and continue independent work after failure</button>' : '') +
            '</form>' : '') +
        '</section>' +
        '<h5>Assignment attempts</h5><ul>' +
        (ticketDetails.assignments.map(item => '<li>Attempt ' + item.attempt + ' · ' +
          safe(item.state) + ' · Bot ' + safe(botName(item.botId)) + ' · Session <code>' +
          safe(item.sessionId) + '</code> <button type="button" data-sa-inspect-assignment="' +
          safe(item.id) + '" aria-expanded="' + (item.id === inspectedAssignmentId) +
          '">Inspect attempt ' + item.attempt + '</button></li>').join('') ||
          '<li>No worker assigned.</li>') +
        '</ul>' + attemptDetails +
        '<section class="sa-run-graph" role="region" aria-label="Native run graph">' +
        '<h5>Execution graph</h5><p>Native Ticket ownership, planned dependencies and recorded WorkItem attempt bindings. ' +
        'No inferred collaboration, child delegation or Council approval.</p>' +
        '<button type="button" data-sa-load-run-graph>Inspect graph</button>' +
        (runGraphLoaded && runGraph && runGraph.ticketId === inspected.id &&
         runGraph.ticketRevision === ticketDetails.ticket.revision
          ? '<ol class="sa-run-graph-nodes">' +
            (runGraph.nodes.map(node => '<li><strong>' + safe(node.label) + '</strong>' +
              ' · ' + safe(node.state) +
              (node.botId ? ' · Bot ' + safe(botName(node.botId)) : '') +
              (node.active ? ' · Active native assignment' : '') +
              '<small>' + (node.kind === 'ticket' ? 'Root Ticket' :
                node.kind === 'work_item' ? 'Operator WorkItem' +
                  runGraph!.edges.filter(edge => edge.relation === 'operator_planned' &&
                    edge.to === node.id && edge.from.startsWith('work-item:'))
                    .map(edge => ' · Depends on ' + safe(edge.from.slice('work-item:'.length))).join('') :
                node.kind === 'assignment' ?
                  (runGraph!.edges.some(edge => edge.to === node.id && edge.from === 'ticket:' + inspected.id &&
                    edge.relation === 'owns_attempt') ? 'Ticket owns attempt' : 'Native attempt ownership unavailable') +
                  runGraph!.edges.filter(edge => edge.relation === 'native_work_item_attempt' &&
                    edge.to === node.id && edge.from.startsWith('work-item:') &&
                    ticketDetails?.assignments.some(item => node.id === 'assignment:' + item.id &&
                      !!item.workItemId && edge.from === 'work-item:' + item.workItemId))
                    .map(edge => ' · WorkItem ' + safe(edge.from.slice('work-item:'.length))).join('') :
                'Ticket awaits decision') +
              '</small>' +
              (node.kind === 'assignment' && ticketDetails?.assignments.some(item =>
                node.id === 'assignment:' + item.id &&
                node.botId === item.botId && node.attempt === item.attempt)
                ? ' <button type="button" data-sa-graph-inspect-assignment="' +
                  safe(node.id.slice('assignment:'.length)) + '">' +
                  'Inspect graph attempt ' + node.attempt + '</button>' : '') +
              '</li>').join('') || '<li>No durable nodes.</li>') +
            '</ol>' + (runGraph.truncatedAttempts
              ? '<p>Only the latest 50 attempts are shown.</p>' : '') +
              (runGraph.truncatedWorkItems
                ? '<p>Only the first 100 WorkItems are shown.</p>' : '') :
            '<p>Graph not loaded.</p>') + '</section>' +
        '<section class="sa-effect-receipts" role="region" aria-label="Native effect receipts">' +
        '<h5>External effect receipts</h5><p>Native identity and state. A pending receipt can be quarantined after explicit confirmation. ' +
        'Pending may still be running; uncertain requires independent provider reconciliation. ' +
        'Neither state permits replay, approval or assumed success.</p>' +
        '<button type="button" data-sa-load-effect-receipts>Inspect receipts</button> ' +
        '<button type="button" data-sa-load-unresolved-effects>Inspect unresolved receipts</button>' +
        (effectReceiptsLoaded && effectPage ? '<p aria-live="polite">' +
          effectPage.totalUnresolved + ' unresolved · ' + effectPage.pendingTotal + ' pending · ' +
          effectPage.uncertainTotal + ' uncertain across this Ticket. ' +
          (effectPage.requiresLiveHostVerification ? 'Verify the live host before reconciliation. ' : '') +
          'Showing ' + (effectPage.filter === 'unresolved' ? 'unresolved' : 'all') + ' receipts.</p><ol>' +
          (effectReceipts.map(item => '<li><code>' + safe(item.effectKey) + '</code> · ' +
            safe(item.state) + ' · SHA-256 <code>' + safe(item.payloadSha256) +
            '</code> · Updated ' + safe(activityTime(item.updatedAt)) +
            (item.state === 'pending' && /^[a-f0-9]{64}$/.test(item.payloadSha256) &&
             /^[A-Za-z0-9_.:-]{1,128}$/.test(item.effectKey)
              ? ' <button type="button" data-sa-quarantine-effect="' + safe(item.effectKey) +
                '" aria-label="Quarantine pending effect ' + safe(item.effectKey) +
                '">Quarantine pending effect</button>' : '') + '</li>').join('') ||
            '<li>No native external effect receipts for this filter.</li>') + '</ol>' +
          (effectPage.nextCursor ? '<button type="button" data-sa-older-effects>Older receipts</button>' : '') :
            '<p>Receipts not loaded.</p>') + '</section>' +
        taskTimelineContent +
        '<h5>Native activity</h5>' +
        '<nav class="sa-activity-tabs" aria-label="Activity display">' +
        (['all','compact','json'] as const).map(mode =>
          '<button type="button" data-sa-activity-mode="' + mode + '" aria-pressed="' +
          (mode === activityMode) + '">' + mode[0].toUpperCase() + mode.slice(1) +
          '</button>').join('') + '</nav>' +
        '<label class="sa-activity-filter">Filter native activity<input type="search" data-sa-activity-filter value="' +
        safe(activityFilter) + '" placeholder="Event type, detail or ID"></label>' +
        '<p class="sa-activity-source" aria-live="polite">' + activity.length +
        ' matching of ' + activityTrail.length + ' loaded native events · ' +
        'latest-50 Ticket snapshot plus explicitly requested older pages. ' +
        'Native audit ID order; no inferred status.</p>' +
        auditContent +
        (latestActivity.length === 50 && olderActivityHasMore
          ? '<button type="button" data-sa-load-older-activity>Load older native events</button>'
          : '') +
        '<h5>Linked GitHub threads (context references only)</h5><ul class="sa-linked-threads">' +
        (threadLinks.map(link => '<li>' + safe(link.repository) + ' / ' +
          safe(link.subjectKey) + ' <button type="button" data-sa-unlink-source="' +
          safe(link.sourceId) + '" data-sa-unlink-thread="' + safe(link.subjectKey) +
          '" aria-label="Unlink ' + safe(link.repository) + ' / ' +
          safe(link.subjectKey) + '">Unlink</button>' +
          (linkedCheckSource(link)
            ? ' <button type="button" data-sa-linked-check-source="' + safe(link.sourceId) +
              '" data-sa-linked-check-pull="' + safe(link.subjectKey) +
              '" aria-label="Observe linked PR Checks for ' + safe(link.repository) + ' / ' +
              safe(link.subjectKey) + '">Observe linked PR Checks</button>'
            : '') + '</li>').join('') ||
          '<li>No threads linked.</li>') + '</ul>' +
        '<section class="sa-linked-activity" role="region" aria-label="Observed linked GitHub activity">' +
        '<h5>Observed linked GitHub activity</h5><p>Read-only, bounded native Observe receipts for explicitly linked threads. ' +
        'Event text is not loaded and no additional work is inferred.</p>' +
        '<button type="button" data-sa-load-linked-activity>Load linked source decisions</button>' +
        (linkedDecisionsLoaded ? '<ol>' +
          (linkedDecisions.map(entry => '<li>' + observedEventTime(entry) + ' · ' +
            safe(entry.eventKind) + ' · ' + safe(entry.subjectKey) + ' · ' +
            safe(entry.decision) + observedOutcome(entry) +
            ' · Delivery ' + safe(entry.deliveryId) + '</li>').join('') || '<li>No authenticated Observe decisions match linked threads.</li>') +
          '</ol>' : '') +
         (linkedDecisionsLoaded && linkedDecisionsHasMore
           ? '<button type="button" data-sa-load-older-linked-activity>Load older linked activity</button>' : '') +
         '</section>' +
        (sourcesLoaded && sources.length
          ? '<form data-sa-form="thread-link"><label>Event source<select name="sourceId" required>' +
            sources.map(src => '<option value="' + safe(src.id) + '">' +
              safe(src.repository) + ' · ' + safe(src.eventKind) + '</option>').join('') +
            '</select></label><label>Exact thread key<input name="subjectKey" required ' +
            'maxlength="24" placeholder="issue:42 or pull:123"></label>' +
            '<button type="submit">Link thread (context only)</button></form>'
          : '<p>Load event sources below before linking a thread.</p>') +
        (sourcesLoaded && threadLinks.some(link => link.subjectKey.startsWith('issue:'))
          ? '<form data-sa-form="issue-pull-link"><p>PR association is operator asserted. ' +
            'Optional authenticated verification checks both GitHub objects, not their ' +
            'relationship and never grants task authority.</p>' +
            '<label>Linked issue<select name="issueLink" required>' +
            threadLinks.filter(link => link.subjectKey.startsWith('issue:')).map(link =>
              '<option value="' + safe(link.sourceId + '|' + link.subjectKey) + '">' +
              safe(link.repository) + ' / ' + safe(link.subjectKey) + '</option>').join('') +
            '</select></label><label>PR event source<select name="pullSourceId">' +
            '<option value="">Use linked Issue source</option>' +
            sources.map(src => '<option value="' + safe(src.id) + '">' +
              safe(src.repository) + ' · ' + safe(src.eventKind) + '</option>').join('') +
            '</select></label><p>A different repository name requires matching native GitHub repository identities. ' +
            'Observe both configured sources first to attest a renamed repository.</p>' +
            '<label>Exact PR thread key<input name="pullKey" required ' +
            'maxlength="24" placeholder="pull:123"></label>' +
            '<label><input type="checkbox" name="verifyGitHub">' +
            'Verify Issue and PR objects with signed-in GitHub before associating</label>' +
            '<button type="submit">Associate PR with linked issue (context only)</button></form>'
          : '') +
        (ticketDetails.council
          ? '<section class="sa-council-observation" role="note" aria-label="Native Council observation">' +
            '<h5>Native Council (advisory)</h5><p>Native team status: ' +
            safe(ticketDetails.council.nativeStatus) + ' · Round ' +
            safe(ticketDetails.council.nativeRound) +
            (ticketDetails.council.nativeStale ? ' · stale' : '') + '. ' +
            (ticketDetails.council.ticketArtifactBound === true &&
             typeof ticketDetails.council.frozenAssignmentId === 'string' &&
             ticketDetails.council.frozenAssignmentId.trim() !== '' &&
             ticketDetails.council.frozenTicketRevision === ticketDetails.ticket.revision
              ? 'Frozen review target: Assignment ' + safe(ticketDetails.council.frozenAssignmentId) +
                ', Ticket revision ' + safe(ticketDetails.council.frozenTicketRevision) + '. ' +
                (ticketDetails.council.reviewStartedAfterBinding === true
                  ? 'Review start after binding verified (timing only)'
                  : 'Review start after binding is not verified')
              : ticketDetails.council.ticketArtifactBound === false
                ? 'Not bound to this ticket artifact'
                : 'Binding not verified for this ticket revision') +
            '; cannot authorize SuperAgent completion.</p></section>'
          : '') +
        '<button type="button" data-sa-close-details>Close evidence</button></section>'
      : '';
    const sourceRows = sources.map(src =>
      '<li><div><strong>' + safe(src.repository) + '</strong><small>' +
      safe(src.eventKind) + ' · ' + safe(src.actorFilter) + ' · Cursor ' +
      src.lastSequence + ' · Revision ' + src.policyRevision + '</small></div>' +
      '<span>' + safe(src.mode) + '</span>' +
      '<button type="button" data-sa-source-mode="' + safe(src.id) +
      '" data-sa-next-mode="' + (src.mode === 'off' ? 'observe' : 'off') + '">' +
      (src.mode === 'off' ? 'Enable Observe' : 'Turn Off') + '</button>' +
      (src.mode === 'observe'
        ? (src.eventKind === 'check_run.completed'
          ? '<label>Check Run ID <input data-sa-check-run-id="' + safe(src.id) +
            '" inputmode="numeric" pattern="[1-9][0-9]*" maxlength="16" aria-label="Check Run ID" /></label>' +
            '<button type="button" data-sa-source-check-run="' + safe(src.id) +
            '">Observe authenticated Check Run</button>'
          : '<button type="button" data-sa-source-poll="' + safe(src.id) +
            '">Poll authenticated GitHub</button>') : '') +
      '<button type="button" data-sa-source-decisions="' + safe(src.id) +
      '">View decisions</button>' +
      '<button type="button" data-sa-source-health="' + safe(src.id) +
      '">Inspect source health</button></li>').join('');
    const issueIntake = observedIssueIntake();
    const issueIntakeForm = issueIntake
      ? '<form data-sa-form="observed-issue-demand"><h5>Stage an observed ' + issueIntake.subjectLabel + ' as a manual Demand</h5>' +
        '<p>Stage a read-only Demand or explicitly authorize its initial dispatch. A GitHub assignment is not a local Worker grant.</p>' +
        '<label>Observed ' + issueIntake.subjectLabel + '<select name="deliveryId" required><option value="">Select a recorded ' + issueIntake.subjectLabel + '</option>' +
        issueIntake.receipts.map(d => '<option value="' + safe(d.deliveryId) + '">' +
          safe(d.subjectKey) + ' · ' + safe(d.deliveryId) + '</option>').join('') + '</select></label>' +
        '<label>' + issueIntake.titleLabel + ' Worker<select name="workerBotId" required><option value="">Select a Worker</option>' +
        issueIntake.workers.map(id => '<option value="' + safe(id) + '">' +
          safe(botName(id)) + '</option>').join('') + '</select></label>' +
        '<label>Initial role<select name="initialRole"><option value="worker">Worker directly</option>' +
        '<option value="coordinator">Coordinator first (review plan before Worker)</option></select></label>' +
        '<label>' + issueIntake.titleLabel + ' Demand objective<textarea name="objective" rows="3" maxlength="16000" required></textarea></label>' +
        '<label><input type="checkbox" name="authorizeDispatch"> Authorize initial read-only dispatch</label>' +
        '<label><input type="checkbox" name="continueAfterCoordinator"> Authorize one read-only Worker continuation after plain-text Coordinator advice (Coordinator-first dispatch only)</label>' +
        '<button type="submit">Review ' + issueIntake.subjectLabel + ' Demand</button></form>' : '';
    const sourcePanel = '<section class="sa-event-sources" aria-label="GitHub event sources">' +
      '<h4>GitHub event sources</h4><p>Off/Observe only. Authenticated GitHub Events polling is bounded; Checks API requires an explicit Check Run ID or an explicitly linked PR and a unique matching PR head. Neither is a gap-free subscription or an authorization to launch tasks or external writes.</p>' +
      (!sourcesLoaded ? '<button type="button" data-sa-load-sources>Load sources</button>'
        : '<form data-sa-form="source"><div class="sa-grid">' +
          '<label>Repository (owner/name)<input name="repository" maxlength="200" required></label>' +
          '<label>Exact actor<input name="actorFilter" maxlength="80" required></label></div>' +
          '<label>Event class<select name="eventKind">' +
          ['issues.opened','issues.edited','issues.closed','issues.reopened',
            'issues.assigned','issues.unassigned','issues.labeled','issues.unlabeled',
            'issue_comment.created','pull_request.opened',
            'pull_request.closed','pull_request.reopened','pull_request.merged',
            'pull_request.assigned','pull_request.unassigned',
            'pull_request.labeled','pull_request.unlabeled',
            'pull_request_review.submitted',
            'pull_request_review.updated','pull_request_review.dismissed',
            'pull_request_review_comment.created','check_run.completed']
            .map(kind => '<option value="' + kind + '">' + kind + '</option>').join('') +
          '</select></label><button type="submit">Add source (Off)</button></form>' +
          (sources.some(src => src.mode === 'observe')
            ? '<button type="button" data-sa-source-poll-team>Poll all enabled GitHub sources</button>'
            : '') +
          '<ul class="sa-tickets sa-source-list">' +
          (sourceRows || '<li class="sa-empty">No event sources configured.</li>') + '</ul>' +
          (sourceIntegrity ? '<section role="region" aria-label="Source integrity">' +
            '<h5>Native source integrity</h5><p>' +
            safe(sourceIntegrity.repository) + ' · ' + safe(sourceIntegrity.mode) +
            ' · Revision ' + safe(sourceIntegrity.policyRevision) + '</p>' +
            '<p>GitHub repository ID: ' + safe(sourceIntegrity.repositoryId ?? 'Not attested') +
            ' · GitHub Events actor ID: ' + safe(sourceIntegrity.actorId ?? 'Not attested') + '</p>' +
            '<p>Cursor type: ' +
            safe(sourceIntegrity.cursorKind === 'local_check_run_observation_count'
              ? 'Local Check Run observation count' : 'GitHub Events high-watermark') +
            ' · Stored cursor: ' + safe(sourceIntegrity.lastSequence) +
            ' · Highest durable receipt: ' + safe(sourceIntegrity.maxReceiptSequence) +
            '</p><p>Decisions: ' + safe(sourceIntegrity.receiptCount) +
            ' · Permitted: ' + safe(sourceIntegrity.permittedReceiptCount) +
            ' · ' + (sourceIntegrity.receiptCapacityReached
              ? 'Receipt capacity reached — operator intervention required'
              : 'Receipt capacity available') + '</p>' +
            '<p>' + (sourceIntegrity.cursorConsistent
              ? 'Cursor is consistent with stored receipts.'
              : 'Cursor behind durable receipts — new observations denied until reconciled.') +
            ' Native next action: ' + safe(sourceIntegrity.nextAction) + '</p>' +
            '<p role="status">' +
            (sourceIntegrity.cursorKind === 'local_check_run_observation_count'
              ? 'Periodic linked PR Checks Observe: ' : 'Periodic GitHub Events Observe: ') +
            (sourceIntegrity.backgroundSelected === true
              ? 'selected for this enabled Team (no guarantee of complete delivery)'
              : sourceIntegrity.cursorKind === 'local_check_run_observation_count'
                ? 'not selected; enable the Team and Observe source, then explicitly link a PR'
                : 'not selected; enable the Team and its Events source for periodic polling') +
            '. Explicit authenticated inspection never grants tools or starts Demands.</p>' +
            (sourceIntegrity.historyGapCursor
              ? (sourceIntegrity.historyGapVerifiedAt
                ? '<p>Historical GitHub continuity warning at cursor ' +
                  safe(sourceIntegrity.historyGapCursor) + ' (' +
                  safe(sourceIntegrity.historyGapReason === 'cursor_missing'
                    ? 'stored cursor absent from bounded feed' : 'bounded feed exhausted') +
                  ') was verified by a later bounded feed through event ' +
                  safe(sourceIntegrity.historyGapVerifiedSequence ?? 'unknown') +
                  '. Original incident retained; no missing events were invented or replayed.</p>'
                : '<p role="alert">GitHub history continuity not verified since cursor ' +
                  safe(sourceIntegrity.historyGapCursor) + ' (' +
                  safe(sourceIntegrity.historyGapReason === 'cursor_missing'
                    ? 'stored cursor absent from bounded feed' : 'bounded feed exhausted') +
                  '). Observed ' + safe(sourceIntegrity.historyGapOccurrences ?? 1) +
                  ' time(s). Operator reconciliation required; no lost events have been inferred or replayed. New ' +
                  (sources.find(src => src.id === sourceIntegrity?.sourceId)?.eventKind.startsWith('pull_request.') ? 'pull request' : 'issue') +
                  ' Demand staging is blocked until the exact cursor is verified.</p>')
              : '') +
            (sourceIntegrity.lastEventsFailure
              ? '<p>Last recorded Events failure: ' +
                (sourceIntegrity.lastEventsFailure.stage === 'fetch_failed'
                  ? 'Authenticated fetch failed' : 'Native receipt validation rejected the response') +
                ' · Revision ' + safe(sourceIntegrity.lastEventsFailure.policyRevision) +
                ' · Cursor ' + safe(sourceIntegrity.lastEventsFailure.cursorSequence) +
                ' · ' + safe(sourceIntegrity.lastEventsFailure.occurrences) + ' occurrence(s)' +
                ' · Last recorded ' + safe(new Date(sourceIntegrity.lastEventsFailure.lastAt).toLocaleString()) +
                '. Historical diagnostic, not current connectivity or an authorization.</p>'
              : '') +
            '<p>Observation only. No GitHub subscription completeness, worker admission, Council pass, or Auto authorization is implied.</p>' +
            '</section>' : '') +
          (decisionSourceId ? '<div role="region" aria-label="Source decisions">' +
            '<h5>Recorded decisions</h5><ol>' +
            (decisions.map(d => '<li>' + observedEventTime(d) + ' · ' +
              safe(d.decision) + ' · ' + safe(d.eventKind) + ' · ' +
              safe(d.subjectKey) + observedOutcome(d) +
              ' · Delivery ' + safe(d.deliveryId) +
              ' · Revision ' + d.policyRevision +
              (d.sourceId === decisionSourceId && d.decision === 'observed_permitted' &&
                typeof d.linkedTicketId === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(d.linkedTicketId)
                ? ' <button type="button" data-sa-source-linked-demand="' + safe(d.deliveryId) +
                  '">Open linked Demand ' + safe(d.linkedTicketId) + '</button>'
                : '') + '</li>').join('') ||
              '<li>No recorded events.</li>') + '</ol>' + issueIntakeForm + '</div>' : '')) + '</section>';
    // One native read of the bounded cross-Team Demand index powers both
    // accessible presentations. A board column is not a scheduler state.
    const demandCard = (demand: DemandIndex) => {
      const team = presets.find(item => item.id === demand.orchestrationId);
      return '<li class="sa-demand-card"><div><strong>' + safe(demand.objective) +
        '</strong><small>' + safe(team?.name ?? 'Unknown Team') +
        ' · ' + safe(demand.state) + safe(cancelledWorkItemsNote(demand.cancelledWorkItemCount)) + ' · Revision ' +
        demand.revision + ' · Project ' + safe(demand.projectId ?? 'Unknown') +
        ' · Updated ' + safe(activityTime(demand.updatedAt)) +
        '</small><small>' + safe(demandOriginLabel(demand)) +
        '</small></div><button type="button" data-sa-open-demand="' + safe(demand.id) +
        '">Open demand</button>' +
        (demand.state === 'blocked'
          ? !team?.enabled
            ? '<small>Manual retry unavailable: Team disabled or missing.</small>'
            : (team.reviewerCount ?? 0) > 0
              ? '<small>Manual retry unavailable: configured Council requires native review.</small>'
              : '<button type="button" data-sa-retry-global-demand="' + safe(demand.id) +
                '">Retry demand</button>'
          : '') +
        (demandArchived
          ? '<button type="button" data-sa-restore-global-demand="' + safe(demand.id) +
            '">Restore Demand</button>'
          : ['completed','failed','stopped','interrupted','inconclusive'].includes(demand.state)
            ? '<button type="button" data-sa-archive-global-demand="' + safe(demand.id) +
              '">Delete Demand</button>'
            : '<button type="button" data-sa-stop-global-demand="' + safe(demand.id) +
              '">Cancel Demand</button>') + '</li>';
    };
    const demandGroups = [
      {label:'Working',states:['queued','running']},
      {label:'Awaiting decision',states:['waiting_approval','waiting_review']},
      {label:'Needs attention',states:['blocked','failed','interrupted','inconclusive']},
      {label:'Finished or stopped',states:['completed','stopped']},
    ];
    const unmatchedDemands = allDemands.filter(demand =>
      !demandGroups.some(group => group.states.includes(demand.state)));
    const demandBoard = '<div class="sa-demand-board" role="group" aria-label="Demand status board">' +
      demandGroups.concat(unmatchedDemands.length ? [{label:'Other states',states:[]}] : [])
        .map(group => {
          const entries = group.states.length ? allDemands.filter(demand =>
            group.states.includes(demand.state)) : unmatchedDemands;
          return '<section class="sa-demand-column" aria-label="' + safe(group.label) + ' Demands">' +
            '<h4>' + safe(group.label) + ' <span class="sa-demand-count">' +
            entries.length + '</span></h4><ul class="sa-tickets">' +
            (entries.map(demandCard).join('') || '<li class="sa-empty">No Demands in this state.</li>') +
            '</ul></section>';
        }).join('') + '</div>';
    const globalDemands = '<section class="sa-pane sa-global-demands" aria-label="All Demands across Teams">' +
      '<header><h3>All Demands / Runs</h3><button type="button" data-sa-load-all-demands>' +
      (demandTeamFilter ? 'Refresh selected Team' : 'Refresh all Teams') + '</button></header>' +
      '<label class="sa-demand-team-filter">Filter by Team<select aria-label="Filter Demands by Team" data-sa-demand-team-filter>' +
      '<option value="">All Teams</option>' +
      presets.map(item => '<option value="' + safe(item.id) + '"' +
        (demandTeamFilter === item.id ? ' selected' : '') + '>' + safe(item.name) + '</option>').join('') +
      '</select></label>' +
      '<label class="sa-demand-project-filter">Filter by Project<select aria-label="Filter Demands by Project" data-sa-demand-project-filter>' +
      '<option value="">All Projects</option>' +
      projectChoices.map(id => '<option value="' + safe(id) + '"' +
        (demandProjectFilter === id ? ' selected' : '') + '>' + safe(id) + '</option>').join('') +
      '</select></label>' +
      '<form data-sa-form="demand-project-id" role="search" aria-label="Filter by exact admitted project">' +
      '<label>Historical project ID<input type="text" name="projectId" maxlength="128" ' +
      'aria-label="Exact admitted Project ID" value="' + safe(demandProjectFilter) + '"></label>' +
      '<button type="submit">Apply project filter</button></form>' +
      '<label>Visibility<select aria-label="Filter Demands by Visibility" data-sa-demand-visibility-filter>' +
      '<option value="active"' + (!demandArchived ? ' selected' : '') + '>Active</option>' +
      '<option value="archived"' + (demandArchived ? ' selected' : '') + '>Archived</option></select></label>' +
      '<label class="sa-demand-state-filter">Filter by State<select aria-label="Filter Demands by State" data-sa-demand-state-filter>' +
      '<option value="">All States</option>' +
      (['queued','running','waiting_approval','waiting_review','blocked','completed',
        'failed','stopped','interrupted','inconclusive','needs_attention'] as const)
        .map(state => '<option value="' + state + '"' +
          (demandStateFilter === state ? ' selected' : '') + '>' +
          state.split('_').join(' ') + '</option>').join('') +
      '</select></label>' +
      '<form data-sa-form="demand-search" role="search" aria-label="Search native Demands">' +
      '<label>Search objectives<input type="search" name="searchQuery" maxlength="128" ' +
      'aria-label="Search Demands by objective" data-sa-demand-search value="' +
      safe(demandSearchDraft) + '"></label>' +
      '<button type="submit">Search Demands</button></form>' +
      '<p>Native Tickets ' + (demandTeamFilter ? 'for this Team' : 'across Teams') +
      (demandProjectFilter ? ' in native project ' + safe(demandProjectFilter) : '') +
      (demandStateFilter ? ' in state ' + safe(demandStateFilter.split('_').join(' ')) : '') +
      (demandSearch ? ' matching objective "' + safe(demandSearch) + '"' : '') +
      (demandArchived ? ' in archived history' : ' in active history') +
      ', loaded 200 at a time in newest-first order. Search filters native records ' +
      'before pagination (ASCII case-insensitive, literal text). Board counts cover ' +
      'only loaded pages, not all saved Demands. Open a Demand to act within its Team.</p>' +
      (!allDemandsLoaded ? '<p role="status">Load Demands for the selected Team scope.</p>' :
        '<div class="sa-demand-layout-toggle" role="group" aria-label="Demand presentation">' +
        (['board','list'] as const).map(layout =>
          '<button type="button" data-sa-global-demand-layout="' + layout +
          '" aria-pressed="' + (globalDemandLayout === layout) + '">' +
          (layout === 'board' ? 'Board' : 'List') + '</button>').join('') + '</div>' +
        (globalDemandLayout === 'board' ? demandBoard :
          '<ul class="sa-tickets sa-global-demand-list">' +
          (allDemands.map(demandCard).join('') ||
          '<li class="sa-empty">No native Demands / Runs found.</li>') + '</ul>') +
        '<p role="status">' + allDemands.length + ' native Demands loaded.</p>' +
        (allDemandsHasMore ? '<button type="button" data-sa-load-older-demands>Load older Demands</button>' : '')) +
      '</section>';
    const preflightCurrent = Boolean(chosen && demandPreflight &&
      demandPreflight.orchestrationId === chosen.id &&
      demandPreflight.policyRevision === chosen.policyRevision &&
      preflightObjective === demandObjective.trim() && preflightMode === demandMode &&
      preflightAttemptLimit === demandAttemptLimit && preflightDuration === demandDuration &&
      allowsDemandAttemptLimit(demandPreflight, demandAttemptLimit) &&
      preflightWorkerId === ((chosen.workerCount ?? 1) > 1 ? selectedDemandWorkerId : chosen.workerBotId) &&
      demandPreflight.selectedRole === (demandMode === 'coordinated' ? 'coordinator' : 'worker') &&
      demandPreflight.selectedBotId === (demandMode === 'coordinated'
        ? chosen.coordinatorBotId :
          ((chosen.workerCount ?? 1) > 1 ? selectedDemandWorkerId : chosen.workerBotId)));
    // A preview is a read-only observation, never a grant or authorization.
    const manualAdmissionReady = Boolean(chosen?.enabled && preflightCurrent &&
      demandPreflight && (demandPreflight.eligible || demandPreflight.canStageBlocked === true) &&
      demandPreflight.allowedTools.length === 0 && !demandPreflight.allowedSideEffects);
    const manualQueueReady = Boolean(chosen?.enabled && preflightCurrent &&
      demandPreflight?.canQueueDispatch === true && demandPreflight.allowedTools.length === 0 &&
      !demandPreflight.allowedSideEffects);
    const nativePreflight = preflightCurrent && demandPreflight
      ? '<section class="sa-pane" role="region" aria-label="Native demand preflight">' +
        '<h4>Native demand preflight</h4><p role="status">' +
        (demandPreflight.eligible ? 'Eligible for manual read-only admission now.' :
          demandPreflight.canStageBlocked
            ? 'Busy Worker: a blocked Demand may be durably queued for explicit retry.'
            : 'Not eligible for immediate admission: ' + safe(demandPreflight.reason)) + '</p>' +
        '<dl><dt>Selected role and bot</dt><dd>' + safe(demandPreflight.selectedRole) +
        ' · ' + safe(botName(demandPreflight.selectedBotId)) + '</dd>' +
        (demandMode === 'coordinated' ? '<dt>Worker after coordination</dt><dd>' +
          safe(botName(preflightWorkerId)) + '</dd>' : '') +
        '<dt>Team project / policy revision</dt><dd>' + safe(demandPreflight.projectId) +
        ' / ' + demandPreflight.policyRevision + '</dd>' +
        '<dt>Authorized tools / effects</dt><dd>' +
        safe(demandPreflight.allowedTools.join(', ') || 'none') + ' / ' +
        (demandPreflight.allowedSideEffects ? 'scoped' : 'no side effects') + '</dd>' +
        '<dt>Attempt time budget</dt><dd>' +
        safe(String(Math.floor(demandPreflight.attemptBudgetMs / 60000))) + ' minutes</dd>' +
        (typeof demandPreflight.teamWorkerAttemptLimit === 'number' ?
          '<dt>Worker attempt ceiling</dt><dd>' +
          safe(String(demandAttemptLimit ?? demandPreflight.teamWorkerAttemptLimit)) +
          ' / Team ceiling ' + safe(String(demandPreflight.teamWorkerAttemptLimit)) + '</dd>' : '') +
        '<dt>Authorization lifetime (including queue and review)</dt><dd>' + safe(String(demandDuration ?? 240)) + ' minutes</dd></dl>' +
        '<p>This is a read-only snapshot, not a grant, Ticket or guaranteed reservation. ' +
        'Native admission rechecks all policy, availability and checkout limits.</p></section>' : '';
    // A live native directory projection explains disabled controls. Missing
    // fields from legacy previews retain the conservative multi-member fence.
    const enableBlocker = chosen ? teamActivationBlocker(chosen) : null;
    const active = chosen ? '<section class="sa-pane" aria-label="Selected orchestration"><header><h3>' +
      safe(chosen.name) + '</h3><div class="sa-actions"><button type="button" data-sa-enable="' +
      safe(chosen.id) + '"' +
      (enableBlocker ? ' disabled aria-describedby="sa-native-enable-blocker"' : '') +
      '>' + (chosen.enabled ? 'Disable' : 'Enable manual') +
      '</button><button type="button" data-sa-duplicate="' + safe(chosen.id) +
      '">Duplicate as new Team</button><button type="button" data-sa-delete="' + safe(chosen.id) + '"' +
      (chosen.enabled ? ' disabled' : '') + '>Delete unused</button></div></header>' +
      (enableBlocker ? '<p id="sa-native-enable-blocker" role="status">Manual enable blocked: ' +
        safe(enableBlocker) + ' No task or grant was started.</p>' : '') +
      '<form data-sa-form="edit"><label>Preset title<input name="name" required maxlength="120" value="' + safe(chosen.name) + '"></label>' +
      '<div class="sa-grid"><label>Edit coordinator<select name="coordinatorBotId" required>' +
      optionsFor(chosen.coordinatorBotId) + '</select></label>' +
      '<label>Edit worker<select name="workerBotId" required>' + optionsFor(chosen.workerBotId) +
      '</select></label></div><button class="primary-button" type="submit"' +
      (policyEditBlocker ? ' disabled aria-describedby="sa-policy-edit-blocker"' : '') +
      '>Save preset</button></form>' +
      (policyEditBlocker ? '<p id="sa-policy-edit-blocker" role="status">Team policy edit blocked: ' +
        safe(policyEditBlocker) + '</p>' : '') +
      '<p>Policy revision ' + chosen.policyRevision + ' · Native read-only permission until separately authorized.</p>' +
      '<p>Disabled Teams may change primary roles after settled Demands only when historical native role snapshots are complete and no extra members or GitHub sources remain. Otherwise duplicate the Team.</p>' +
      '<form data-sa-form="run"><label>Task objective<textarea name="objective" rows="3" maxlength="16000" required>' +
      safe(demandObjective) + '</textarea></label>' +
      '<label>Dispatch<select name="mode"><option value="coordinated"' +
      (demandMode === 'coordinated' ? ' selected' : '') + '>Coordinator, then worker</option>' +
      '<option value="direct"' + (demandMode === 'direct' ? ' selected' : '') +
      '>Worker directly</option></select></label>' +
      ((chosen.workerCount ?? 1) > 1
        ? (roleRoster?.orchestrationId !== chosen.id || roleRoster.policyRevision !== chosen.policyRevision
          ? '<p>Load the native Team roster before choosing an executor.</p>' +
            '<button type="button" data-sa-role-load>Load configured Workers</button>'
          : '<label>Worker for this Demand<select name="demandWorkerId" required>' +
            '<option value="">Choose a configured Worker</option>' +
            roleRoster.workerBotIds.map(id =>
              '<option value="' + safe(id) + '"' +
              (selectedDemandWorkerId === id ? ' selected' : '') + '>' +
              safe(botName(id)) + '</option>').join('') +
            '</select></label><p>The selected Worker is pinned to this Demand for direct or coordinated read-only dispatch. ' +
            'Reviewer-backed execution and automatic Worker routing remain unavailable.</p>')
        : '') +
      '<label>Worker attempt ceiling for this Demand<select name="demandAttemptLimit">' +
      '<option value=""' + (demandAttemptLimit === null ? ' selected' : '') + '>Team default</option>' +
      [1,2,3,4].map(limit => '<option value="' + limit + '"' +
        (demandAttemptLimit === limit ? ' selected' : '') + '>' + limit + '</option>').join('') +
      '</select></label><p>Explicit limits must not exceed the reviewed native Team ceiling.</p>' +
      '<label>Demand authorization lifetime<select name="demandDurationMinutes">' +
      '<option value=""' + (demandDuration === null ? ' selected' : '') + '>Default (240 minutes)</option>' +
      [5,15,30,60,120,180].map(minutes => '<option value="' + minutes + '"' +
        (demandDuration === minutes ? ' selected' : '') + '>' + minutes + ' minutes</option>').join('') +
      '</select></label><p>Includes waiting in the queue, execution and review. Expiration cannot be extended by replay.</p>' +
      '<button type="button" data-sa-preflight>Review native preflight</button>' +
      '<button class="primary-button" type="submit"' + (manualAdmissionReady ? '' : ' disabled') +
      '>' + (demandPreflight?.canStageBlocked && preflightCurrent
        ? 'Submit busy Demand' : 'Dispatch manually') + '</button>' +
      (manualQueueReady ? '<button type="submit" data-sa-queue-manual>Queue read-only Demand</button>' +
        (demandMode === 'coordinated' ? '<button type="submit" data-sa-continue-coordinator>Queue and continue read-only Worker</button>' +
          (demandAttemptLimit === 1 ? '<label>Optional exact new file (Windows / local Codex only)<input name="scopedCreationPath" maxlength="1024" placeholder="src/new-file.txt" value="' + safe(scopedCreationDraft) + '"></label><label>Optional required post-creation native test<select name="scopedTestCommand"><option value="">No test requirement</option><option value="npm test"' + (scopedTestDraft === 'npm test' ? ' selected' : '') + '>npm test</option><option value="cargo test --locked --offline"' + (scopedTestDraft === 'cargo test --locked --offline' ? ' selected' : '') + '>cargo test --locked --offline</option></select></label><p>Tests use the existing read-only native sandbox. Unsupported or failed tests block acceptance.</p><button type="submit" data-sa-scoped-creation>Authorize new file and queue</button>' : '') : '') : '') + '</form>' +
      (chosen.enabled && !manualAdmissionReady
        ? '<p role="status">Review an eligible native read-only preflight before dispatch. ' +
          'Changes to the objective, role, attempt ceiling or Team policy require a new review.</p>'
        : '') + nativePreflight +
      '<div class="sa-title"><h4>Tickets</h4><button type="button" data-sa-refresh>Refresh</button></div>' +
      '<ul class="sa-tickets">' + (tickets.map(ticket =>
        '<li><div><strong>' + safe(ticket.objective) + '</strong><small>' + safe(ticket.state) +
        ' · Revision ' + ticket.revision + safe(cancelledWorkItemsNote(ticket.cancelledWorkItemCount)) + '</small></div>' +
        '<button type="button" data-sa-inspect-ticket="' + safe(ticket.id) +
        '" aria-expanded="' + (ticket.id === inspectedTicket) + '">View evidence</button>' +
        recoveryControls(ticket) +
        (ticket.state === 'waiting_approval'
          ? '<button type="button" data-sa-accept="' + safe(ticket.id) + '"' +
            (ticketDetails?.ticket.id === ticket.id &&
            (ticketDetails.finalizationGate === 'council_required' ||
             ticketDetails.finalizationGate === 'effects_unresolved' ||
             ticketDetails.finalizationGate === 'assignment_inconsistent' ||
             ticketDetails.finalizationGate === 'read_only_change_observed' ||
             ticketDetails.finalizationGate === 'scoped_creation_unverified')
              ? ' disabled aria-describedby="sa-finalization-blocked"' : '') +
            '>Accept evidence</button>' +
            '<button type="button" data-sa-reject="' + safe(ticket.id) + '">Reject evidence</button>' : '') +
        (ticket.state === 'queued' ? '<button type="button" data-sa-dispatch="' + safe(ticket.id) + '"' +
          (ticketDetails?.ticket.id === ticket.id && ticketDetails.ticket.revision === ticket.revision &&
            ticketDetails.coordinatorPlanReviewRequired === true
            ? ' disabled aria-describedby="sa-plan-review-required"' : '') + '>Dispatch worker</button>' : '') +
        (ticket.state === 'blocked' ? '<button type="button" data-sa-retry="' + safe(ticket.id) + '"' +
          (ticketDetails?.ticket.id === ticket.id && ticketDetails.ticket.revision === ticket.revision &&
            ticketDetails.coordinatorPlanReviewRequired === true
            ? ' disabled aria-describedby="sa-plan-review-required"' : '') + '>Retry manually</button>' : '') +
        (!['completed','failed','stopped','interrupted','inconclusive'].includes(ticket.state)
          ? '<button type="button" data-sa-stop="' + safe(ticket.id) + '">Stop</button>' : '') +
        '</li>').join('') || '<li class="sa-empty">No tickets yet.</li>') + '</ul>' +
        (rejectingTicket ? '<form data-sa-form="reject"><label>Rejection reason<textarea name="reason" maxlength="500" required></textarea></label>' +
          independentContinuationChoice +
          '<div class="sa-actions"><button type="submit" class="primary-button">Submit rejection</button>' +
          '<button type="button" data-sa-reject-cancel>Cancel</button></div></form>' : '') +
        details + '</section>' : '';
    const memberActivityView = chosen &&
      memberActivityTeamId === chosen.id && memberActivityBotId &&
      (memberActivityAttempt ? memberActivityAnchorCurrent(memberActivityAttempt) :
        workspaceView === 'teams' && effectiveTeam?.orchestrationId === chosen.id &&
        effectiveTeam.policyRevision === chosen.policyRevision &&
        effectiveTeam.members.some(member => member.botId === memberActivityBotId))
      ? '<section class="sa-pane" role="region" aria-label="Team member activity" tabindex="-1">' +
        '<h5>Team activity: ' + safe(botName(memberActivityBotId)) + '</h5>' +
        '<p>Actual native Assignment history for this Team only. A recorded result is not verified delivery or Council approval.</p>' +
        '<p class="sa-member-summary" role="status">' +
        (memberActivityCounts
          ? '<strong>' + memberActivityCounts.assignmentCount + ' assignments</strong> · ' +
            '<strong>' + memberActivityCounts.demandCount + ' demands</strong> · ' +
            '<strong>' + memberActivityCounts.attentionDemandCount + ' needs attention</strong> ' +
            (memberActivityDemandFilter || memberActivityAttentionOnly
              ? '(matching recorded Team history)' : '(entire recorded Team history)')
          : 'Loading native member summary') + '</p>' +
        '<button type="button" data-sa-member-clear>Close activity</button>' +
        '<button type="button" data-sa-member-refresh>Refresh activity</button>' +
        '<button type="button" data-sa-member-attention>' +
          (memberActivityAttentionOnly ? 'Show all Demand states' : 'Show needs attention only') + '</button>' +
        (memberActivityAttentionOnly
          ? '<p>Showing Demands that need attention (native filtered history).</p>' : '') +
        (memberActivityDemandFilter
          ? '<p>Showing Demand ' + safe(memberActivityDemandFilter) +
            ' (native filtered history).</p>' +
            '<button type="button" data-sa-member-filter-demand="">Show all Team activity</button>'
          : '<p>Showing all recorded Team Demands.</p>') +
        '<ol aria-label="Member assignment history">' +
        (memberActivityItems.map(item =>
          '<li>Demand ' + safe(item.ticketId) + ' · ' + safe(item.role) +
          ' · Attempt ' + safe(item.attempt) +
          ' · Assignment ' + safe(item.assignmentState) +
          ' · Demand ' + safe(item.ticketState) +
          ' · ' + safe(activityTime(item.createdAt)) +
          ' · ' + (item.hasResult ? 'Provider result recorded (unverified)' : 'No provider result') +
          ' <button type="button" data-sa-member-open-demand="' + safe(item.assignmentId) +
          '" aria-label="Open demand for assignment ' + safe(item.assignmentId) +
          '">Open demand</button>' +
          ' <button type="button" data-sa-member-filter-demand="' + safe(item.ticketId) +
          '" aria-label="Filter activity to Demand ' + safe(item.ticketId) +
          '">Only this Demand</button>' +
          (item.chatAvailable && openAssignmentChat
            ? ' <button type="button" data-sa-member-open-chat="' + safe(item.assignmentId) +
              '" aria-label="Open chat for assignment ' + safe(item.assignmentId) + '">Open chat</button>'
            : ' · Native chat unavailable') +
          '</li>').join('') || (memberActivityDemandFilter || memberActivityAttentionOnly
            ? '<li class="sa-empty">No matching Team assignments recorded for this bot.</li>'
            : '<li class="sa-empty">No Team assignments recorded for this bot.</li>')) +
        '</ol>' +
        (memberActivityHasMore
          ? '<button type="button" data-sa-member-older>Older activity</button>'
          : '<p>End of recorded Team activity.</p>') + '</section>'
      : '';
    const effectivePolicy = chosen && effectiveTeam &&
      effectiveTeam.orchestrationId === chosen.id &&
      effectiveTeam.policyRevision === chosen.policyRevision
      ? '<section role="region" aria-label="Native effective Team policy">' +
        '<h4>Effective Team roles and Skills</h4><p>Native configuration snapshot, not admission. ' +
        'Library status is distinct from provider eligibility and verified invocation. ' +
        'No role, model or Skill grants tools.</p>' +
        '<p>Policy revision ' + effectiveTeam.policyRevision + ' · ' +
        (effectiveTeam.enabled ? 'Team enabled for manual checks' : 'Team Off') + ' · ' +
        (effectiveTeam.executionReady ? 'Single-worker topology' :
          roleRoster?.reviewerBotIds.length ? 'Multi-role execution unavailable' :
            'Explicit Worker selection supported (read-only)') +
        ' · No task grant issued</p>' +
        (effectiveTeam.manualAdmissionBlockers.length
          ? '<p>Native manual admission blocked:</p><ul aria-label="Native manual admission blockers">' +
            effectiveTeam.manualAdmissionBlockers.map(reason => '<li>' + safe(reason) + '</li>').join('') + '</ul>'
          : '<p>Native manual topology and role preflight passed. Provider tools, Skills, grants and runtime capacity remain unverified.</p>') +
        '<ol>' + effectiveTeam.members.map(member =>
          '<li><strong>' + safe(member.role) + ' ' + (member.position + 1) +
          ': ' + safe(member.name) + '</strong>' +
          ' · Harness ' + safe(member.provider) + ' · Model ' + safe(member.model) +
          ' · Bot mode ' + safe(member.mode) +
          ' · Reasoning effort ' + safe(member.reasoningEffort || 'not specified') +
          ' · Project ' + safe(member.projectId) +
          ' <button type="button" data-sa-member-activity="' + safe(member.botId) +
          '" aria-label="View activity for ' + safe(member.name) + '">Activity</button>' +
          (member.present === false ? ' · Missing bot (not executable)' :
            member.paused ? ' · Paused' : ' · Not paused (live availability unverified)') +
          '<section class="sa-member-issues" aria-label="Local configuration checks">' +
          (member.configurationIssues?.length
            ? '<p>Native configuration issues:</p><ul>' +
              member.configurationIssues.map(issue => '<li>' + safe(issue) + '</li>').join('') + '</ul>'
            : '<p>No local configuration issues detected. Harness/tool eligibility unverified.</p>') +
          '</section><ul>' + (member.skills.map(skill =>
            '<li>Skill ' + safe(skill.id) + ' · Library ' + safe(skill.libraryStatus) +
            ' · Safety ' + safe(skill.safetyStatus) +
            ' · Harness eligibility ' + safe(skill.harnessEligibility) +
            ' · Invocation/evidence ' + safe(skill.invocationEvidence) + '</li>').join('') ||
            '<li>' + (member.present === false
              ? 'Skill inventory unavailable for missing bot' : 'No bot-assigned Skills') +
            '</li>') + '</ul></li>').join('') + '</ol>' + memberActivityView + '</section>'
      : '';
    const teamRoles = chosen
      ? '<section class="sa-pane" aria-label="Configured Team roles"><h3>Configure Team roles</h3>' +
        '<p>Roles reuse existing bot identities, models, harnesses and Skills. Additional configured Workers and optional Reviewers are configuration only until native role admission is implemented.</p>' +
        (!roleRoster || roleRoster.orchestrationId !== chosen.id
          ? '<button type="button" data-sa-role-load>Load native members</button>'
          : '<p>Coordinator: ' + safe(botName(roleRoster.coordinatorBotId)) +
            ' · Workers: ' + roleRoster.workerBotIds.map(botName).map(safe).join(', ') +
            ' · Policy revision ' + roleRoster.policyRevision + '</p>' +
            '<form data-sa-form="roster">' +
              roleChoices('workers', 'Workers (1 to 16)', workerOrder,
                [chosen.coordinatorBotId]) +
              '<ol class="sa-worker-order" aria-label="Worker order">' +
              workerOrder.map((id,index) => '<li><span>' + (index + 1) + '. ' + safe(botName(id)) +
                '</span><button type="button" data-sa-worker-move="' + safe(id) +
                '" data-sa-direction="up" aria-label="Move ' + safe(botName(id)) +
                ' up"' + (index === 0 || chosen.enabled ? ' disabled' : '') + '>Up</button>' +
                '<button type="button" data-sa-worker-move="' + safe(id) +
                '" data-sa-direction="down" aria-label="Move ' + safe(botName(id)) +
                ' down"' + (index === workerOrder.length - 1 || chosen.enabled ? ' disabled' : '') +
                '>Down</button></li>').join('') + '</ol>' +
              roleChoices('reviewers', 'Optional Council Reviewers (up to 8)', reviewerDraft,
                [chosen.coordinatorBotId]) +
              '<p>Choose at least one Worker. Order controls the legacy first-member API projection, not task priority. The current native executor remains limited to one Worker in one project; configured multi-role Teams cannot start. Active work and unresolved effects block saves.</p>' +
              '<button class="primary-button" type="submit"' +
                (policyEditBlocker || roleRoster.policyRevision !== chosen.policyRevision
                   ? ' disabled aria-describedby="sa-role-edit-blocker"' : '') +
                '>Save configured roles</button></form>' +
              (policyEditBlocker ? '<p id="sa-role-edit-blocker" role="status">Team role edit blocked: ' +
                safe(policyEditBlocker) + '</p>' : '') +
              '<form data-sa-form="attempt-budget">' +
                '<label>Maximum attempts per Demand<select name="maxWorkerAttempts">' +
                [1,2,3,4].map(limit => '<option value="' + limit + '"' +
                  (roleRoster?.maxWorkerAttempts === limit ? ' selected' : '') +
                  '>' + limit + '</option>').join('') + '</select></label>' +
                '<p>Native hard cap, including the first Worker attempt. Requires a disabled Team; future Demands only. No automatic retry is enabled.</p>' +
                '<button type="submit"' + (policyEditBlocker ? ' disabled aria-describedby="sa-budget-edit-blocker"' : '') +
                  '>Save Worker attempt budget</button></form>' +
              (policyEditBlocker ? '<p id="sa-budget-edit-blocker" role="status">Team budget edit blocked: ' +
                safe(policyEditBlocker) + '</p>' : '') +
              '<form data-sa-form="team-strategy">' +
                '<label>Team purpose<textarea name="purpose" rows="3" maxlength="400">' +
                  safe(roleRoster.purpose) + '</textarea></label>' +
                '<label>Optimization strategy<select name="strategy">' +
                  ([['balanced','Balanced'],['economy','Economy'],['performance','Performance'],
                    ['security_critical','Security-critical'],['custom','Custom']] as const)
                    .map(([value,label]) => '<option value="' + value + '"' +
                      (roleRoster?.strategy === value ? ' selected' : '') + '>' + label + '</option>').join('') +
                  '</select></label>' +
                '<p>Descriptive Team intent only. Optimization does not change native bot models, tool permissions, costs or required tests and reviews.</p>' +
                '<button type="submit"' + (policyEditBlocker ||
                  roleRoster.policyRevision !== chosen.policyRevision
                  ? ' disabled aria-describedby="sa-strategy-edit-blocker"' : '') +
                  '>Save Team purpose and strategy</button></form>' +
              (policyEditBlocker ? '<p id="sa-strategy-edit-blocker" role="status">Team strategy edit blocked: ' +
                safe(policyEditBlocker) + '</p>' : '') +
              '<p role="status">' + (roleRoster.executionReady ?
                'Single-worker manual execution available after explicit enable.' :
                roleRoster.reviewerBotIds.length ?
                  'Multi-member execution is disabled until native task-bound Council review is available.' :
                  'Explicit Worker selection is available after enable; execution remains read-only.') + '</p>' +
            '<button type="button" data-sa-effective-load>Inspect effective policy and Skills</button>' +
            effectivePolicy) +
        '</section>' : '';
    if (teamUsage && (teamUsage.orchestrationId !== chosen?.id ||
      teamUsage.policyRevision !== chosen.policyRevision)) teamUsage = null;
    const teamUsagePanel = '<section role="region" aria-label="Team usage"><h4>Team usage</h4>' +
      '<p>Last loaded observation across historical Demands, including archived work. ' +
      'Scan limited to 100 assignments; missing logs or public API prices remain unknown.</p>' +
      '<button type="button" data-sa-load-team-usage>Load Team usage</button>' +
      (teamUsage ? '<p>' + (teamUsage.usage ?
        safe(teamUsage.usage.input) + ' input · ' + safe(teamUsage.usage.output) + ' output · ' +
        safe(teamUsage.usage.cacheRead) + ' cache read · ' + safe(teamUsage.usage.cacheWrite) + ' cache write'
        : 'Token usage unknown') + '</p><p>' + safe(teamUsage.demandCount) + ' Demands · Linked log evidence: ' +
        safe(teamUsage.observedAssignmentCount) + ' / ' + safe(teamUsage.assignmentCount) +
        ' assignments · ' + safe(usageCostLabel(teamUsage)) + '</p>' : '') + '</section>';
    const overview = chosen
      ? '<section class="sa-pane" aria-label="Team overview"><h3>Selected Team</h3>' +
        '<p>' + safe(chosen.name) + ' · ' + (chosen.enabled ? 'Manual read-only' : 'Disabled / Off') +
        ' · Policy revision ' + chosen.policyRevision + '</p>' +
        '<dl><dt>Coordinator (read-only)</dt><dd>' + safe(botName(chosen.coordinatorBotId)) + '</dd>' +
        '<dt>Worker</dt><dd>' + safe(botName(chosen.workerBotId)) + '</dd>' +
        '<dt>Configured members</dt><dd>' + safe(roleSummary(chosen)) + '</dd>' +
        '<dt>Current native support</dt><dd>Explicit manual Worker selection; scoped writes, configured Council review and automatic GitHub intake unsupported.</dd></dl>' +
        '<div class="sa-actions"><button type="button" data-sa-open-runs>Assign demand / Open runs</button>' +
        '<button type="button" data-sa-duplicate="' + safe(chosen.id) +
        '">Duplicate as new Team</button></div>' + teamUsagePanel + '</section>'
      : '<section class="sa-pane"><h3>No Teams yet</h3><p>Create a disabled Team from two eligible existing bots. Nothing starts automatically.</p></section>';
    // Capture mutable UI state once so native review row predicates remain type-safe.
    const capturedRejection = globalRejection;
    const capturedAcceptance = globalAcceptance;
    const globalReviewPanel = '<section class="sa-pane sa-cross-team-review" ' +
      'role="region" aria-label="Cross-Team native review inbox"><header>' +
      '<h3>Review inbox · ' + safe(reviewTeamFilter
         ? presets.find(team => team.id === reviewTeamFilter)?.name ?? 'Selected Team'
         : 'All Teams') + '</h3><button type="button" data-sa-load-review-inbox>' +
      'Refresh review inbox</button></header>' +
      '<p>Up to 200 recently updated native Tickets requiring human acceptance or ' +
      'awaiting Council. A waiting Council verdict cannot be manually treated as passed. ' +
      'Open a Demand to inspect its native Team and revision before deciding.</p>' +
      '<label>Filter decisions by Team<select data-sa-review-team-filter ' +
      'aria-label="Filter review inbox by Team"><option value="">All Teams</option>' +
      presets.map(team => '<option value="' + safe(team.id) + '"' +
        (reviewTeamFilter === team.id ? ' selected' : '') + '>' + safe(team.name) +
        '</option>').join('') + '</select></label>' +
      (!reviewQueueLoaded ? '<p role="status">Load native review queue to inspect all Teams.</p>' :
        '<ul class="sa-tickets">' + (reviewQueue.map(item =>
          '<li><div><strong>' + safe(item.objective) + '</strong><small>' +
          safe(presets.find(team => team.id === item.orchestrationId)?.name ?? 'Unknown Team') +
          ' · ' + safe(item.state === 'waiting_approval' ? 'Human decision' :
            'Awaiting native Council (not approved)') + ' · Revision ' +
          item.revision + safe(cancelledWorkItemsNote(item.cancelledWorkItemCount)) + '</small><small>' + safe(demandOriginLabel(item)) +
          '</small></div><button type="button" data-sa-open-demand="' +
          safe(item.id) + '">Open demand</button>' +
          (item.state === 'waiting_approval'
            ? '<button type="button" data-sa-global-accept="' + safe(item.id) +
              '">Accept evidence</button><button type="button" data-sa-global-reject="' +
              safe(item.id) + '">Reject evidence</button>' : '<button type="button" data-sa-global-reject="' +
              safe(item.id) + '">Request changes</button>') + '</li>').join('') ||
          '<li>No native Tickets currently awaiting a decision.</li>') + '</ul>' +
          (capturedRejection && reviewQueue.some(row => row.id === capturedRejection.id &&
              row.orchestrationId === capturedRejection.teamId &&
              row.revision === capturedRejection.revision && row.state === capturedRejection.state)
            ? '<form data-sa-form="global-review-reject" class="sa-global-review-reject" ' +
              'aria-label="Reject native Demand evidence"><h4>Reject Demand ' +
              safe(capturedRejection.id) + '</h4><p>Original Team ' +
              safe(presets.find(team => team.id === capturedRejection.teamId)?.name ?? 'Unknown') +
              ' · Revision ' + capturedRejection.revision +
              '. This is a negative human decision, not a Council verdict or a retry.</p>' +
              '<p>Native Worker evidence excerpt (up to 2,000 characters):</p>' +
              '<blockquote class="sa-evidence-excerpt">' +
              safe(capturedRejection.evidence?.slice(0, 2000) || 'No evidence recorded') +
              '</blockquote>' +
              (capturedRejection.evidence && capturedRejection.evidence.length > 2000
                ? '<p>Evidence truncated. Open Demand to inspect the complete native record.</p>' : '') +
              '<label>Reason for rejecting evidence<textarea name="reason" rows="3" ' +
              'maxlength="500" required></textarea></label>' +
              (capturedRejection.state === 'waiting_approval' ? independentContinuationChoice : '') +
              '<div class="sa-actions"><button type="submit" class="primary-button">' +
              'Review rejection</button><button type="button" ' +
              'data-sa-global-reject-cancel>Cancel rejection</button></div></form>'
            : '') +
          (capturedAcceptance && reviewQueue.some(row => row.id === capturedAcceptance.id &&
              row.orchestrationId === capturedAcceptance.teamId &&
              row.revision === capturedAcceptance.revision && row.state === 'waiting_approval')
            ? '<form data-sa-form="global-review-accept" class="sa-global-review-accept" ' +
              'aria-label="Accept native Demand evidence"><h4>Accept Demand ' +
              safe(capturedAcceptance.id) + '</h4><p>Original Team ' +
              safe(presets.find(team => team.id === capturedAcceptance.teamId)?.name ?? 'Unknown') +
              ' · Revision ' + capturedAcceptance.revision +
              '. This records explicit human acceptance for a Council-Off Demand only. ' +
              'It is not a native Council verdict and cannot override unresolved effects.</p>' +
              '<p>Native Worker evidence excerpt (up to 2,000 characters):</p>' +
              '<blockquote class="sa-evidence-excerpt">' +
              safe(capturedAcceptance.evidence.slice(0, 2000)) + '</blockquote>' +
              (capturedAcceptance.evidence.length > 2000
                ? '<p>Evidence truncated. Open Demand to inspect the complete native record.</p>' : '') +
              '<div class="sa-actions"><button type="submit" class="primary-button">' +
              'Review acceptance</button><button type="button" ' +
              'data-sa-global-accept-cancel>Cancel acceptance</button></div></form>'
            : '') +
          '<p role="status">' + reviewQueue.length + ' native pending decisions loaded.</p>' +
          (reviewQueueHasMore ? '<button type="button" data-sa-load-older-reviews>' +
            'Load older pending decisions</button>' : '')) +
      '</section>';
    const selectedTeamReview = chosen
      ? '<section class="sa-pane" aria-label="Review inbox"><h3>Review inbox · ' + safe(chosen.name) +
        '</h3><p>Only native Tickets awaiting explicit human evidence acceptance; advisory Council is not a verified pass.</p>' +
        '<ul class="sa-tickets">' +
        (tickets.filter(ticket => ticket.state === 'waiting_approval').map(ticket =>
          '<li><div><strong>' + safe(ticket.objective) + '</strong><small>Ticket ' +
          safe(ticket.id) + ' · Revision ' + ticket.revision + '</small></div>' +
          '<button type="button" data-sa-inspect-ticket="' + safe(ticket.id) + '">View evidence</button>' +
          recoveryControls(ticket) +
          '<button type="button" data-sa-accept="' + safe(ticket.id) + '"' +
            (ticketDetails?.ticket.id === ticket.id &&
            (ticketDetails.finalizationGate === 'council_required' ||
             ticketDetails.finalizationGate === 'effects_unresolved' ||
             ticketDetails.finalizationGate === 'assignment_inconsistent' ||
             ticketDetails.finalizationGate === 'read_only_change_observed' ||
             ticketDetails.finalizationGate === 'scoped_creation_unverified')
              ? ' disabled aria-describedby="sa-finalization-blocked"' : '') +
            '>Accept evidence</button>' +
          '<button type="button" data-sa-reject="' + safe(ticket.id) + '">Reject evidence</button></li>'
        ).join('') || '<li class="sa-empty">No Tickets awaiting human approval for this Team.</li>') +
        '</ul>' +
        (rejectingTicket ? '<form data-sa-form="reject"><label>Rejection reason<textarea name="reason" maxlength="500" required></textarea></label>' +
          independentContinuationChoice +
          '<div class="sa-actions"><button type="submit" class="primary-button">Submit rejection</button>' +
          '<button type="button" data-sa-reject-cancel>Cancel</button></div></form>' : '') +
        details + '</section>'
      : '<section class="sa-pane"><p>Select a Team to inspect its native human review queue.</p></section>';
    const reviewPanel = globalReviewPanel + selectedTeamReview;
    const navigation = '<nav class="sa-navigation" aria-label="Orchestration views">' +
      ([
        ['teams','Teams'],['runs','Demands / Runs'],['review','Review inbox'],
        ['sources','Sources'],['portable','Portable configuration'],
      ] as const).map(([id,label]) =>
        '<button type="button" data-sa-view="' + id + '" aria-current="' +
        (workspaceView === id ? 'page' : 'false') + '">' + label + '</button>').join('') +
      '</nav>';
    // A full workspace render must not silently close the expanded member editor.
    const memberEditor = host.querySelector<HTMLDetailsElement>('details.sa-new-members');
    if (memberEditor) draftMembersExpanded = memberEditor.open;
    const restoreDraftFocus = captureLocalTeamDraftFocus(host);
    host.innerHTML = '<div class="sa-ui">' +
      '<p class="sa-intro">A Team is a reusable SuperAgent. All Run actions below use native Ticket and Mandate records; writes, automatic GitHub dispatch and Council verdicts are not yet supported.</p>' +
      (loading ? '<p role="status">Loading orchestrations…</p>' : '') +
      (error ? '<p role="alert" class="sa-error">' + safe(error) + '</p>' : '') +
      (feedback ? '<p role="status" class="sa-feedback">' + safe(feedback) + '</p>' : '') +
      (confirm ? '<section role="alertdialog" aria-label="Confirm orchestration action" class="sa-confirm"><p>' +
        safe(confirm.message) + '</p><div class="sa-actions"><button type="button" data-sa-cancel>Cancel</button>' +
        '<button class="primary-button" type="button" data-sa-confirm>Confirm</button></div></section>' : '') +
      navigation +
      '<div class="sa-layout"><aside class="sa-directory" aria-label="Teams directory">' +
      '<section class="sa-pane"><h3>Teams</h3>' +
      '<label>Search Teams<input type="search" data-sa-team-search value="' +
      safe(teamSearch) + '" placeholder="Team name"></label>' +
      '<label>Team status<select data-sa-team-status>' +
      '<option value="all"' + (teamStatusFilter === 'all' ? ' selected' : '') + '>All statuses</option>' +
      '<option value="enabled"' + (teamStatusFilter === 'enabled' ? ' selected' : '') + '>Manual enabled</option>' +
      '<option value="disabled"' + (teamStatusFilter === 'disabled' ? ' selected' : '') + '>Disabled / Off</option>' +
      '</select></label><p role="status">' + visibleTeams.length + ' of ' +
      presets.length + ' native Teams displayed. Selection remains open when filtered out.</p>' +
      '<ul class="sa-list">' + (list || '<li class="sa-empty">' +
      (presets.length ? 'No Teams match these filters.' : 'No orchestrations created.') +
      '</li>') + '</ul></section>' +
      '</aside><div class="sa-stage">' +
      (workspaceView === 'teams'
        ? '<section class="sa-pane"><h3>' +
          (teamWizardStep === null ? 'New manual preset' : 'New Team · guided setup') + '</h3>' +
          '<div class="sa-actions"><button type="button" data-sa-wizard-start' +
          (teamWizardStep !== null ? ' disabled' : '') + '>Guided team setup</button>' +
          (teamWizardStep !== null ? '<button type="button" data-sa-wizard-cancel>Exit guided setup</button>' : '') +
          '</div><form data-sa-form="create">' +
          '<label>Example preset<select data-sa-template aria-label="Example preset">' +
          '<option value="">Custom</option>' +
          '<option value="Software Development"' +
          (draftPresetTemplate === 'Software Development' ? ' selected' : '') +
          '>Software Development</option>' +
          '<option value="Issue Resolution"' +
          (draftPresetTemplate === 'Issue Resolution' ? ' selected' : '') +
          '>Issue Resolution</option>' +
          ['Economy','Balanced','Performance','Security-critical'].map(name =>
            '<option value="' + name + '"' +
            (draftPresetTemplate === name ? ' selected' : '') + '>' + name + '</option>'
          ).join('') + '</select></label>' +
          '<label>Name<input name="name" maxlength="120" placeholder="Software Development" value="' +
          safe(draftPresetName) + '" required></label>' +
          '<label>Coordinator<select name="coordinatorBotId" required>' +
          '<option value="">Choose bot</option>' + optionsFor(draftCoordinatorBotId) + '</select></label>' +
          '<p>Select 1 to 16 existing Workers. All selected Workers are peers; the first ' +
          'ID is only a legacy storage projection. Native manual execution currently requires ' +
          'one project; cross-project execution and automatic delegation are unavailable.</p>' +
          roleChoices('workers', 'Workers', draftWorkerBotIds,
            [draftCoordinatorBotId,...draftReviewerBotIds]) +
          '<details class="sa-new-members"' + (draftMembersExpanded ? ' open' : '') +
          '><summary>Optional Council Reviewers</summary>' +
          '<p>Choose up to eight independent Reviewers. Task-bound native Council ' +
          'execution is currently unavailable; reviewers do not grant approval.</p>' +
          roleChoices('reviewers', 'Optional Reviewers', draftReviewerBotIds,
            [draftCoordinatorBotId,...draftWorkerBotIds]) + '</details>' +
          '<label>Maximum attempts per Demand<select name="maxWorkerAttempts">' +
          [1,2,3,4].map(limit => '<option value="' + limit + '"' +
            (draftWorkerAttemptLimit === limit ? ' selected' : '') + '>' +
            limit + '</option>').join('') + '</select></label>' +
          '<label>Team purpose<textarea name="purpose" rows="3" maxlength="400">' +
          safe(draftPresetPurpose) + '</textarea></label>' +
          '<label>Optimization strategy<select name="strategy">' +
          ([['balanced','Balanced'],['economy','Economy'],['performance','Performance'],
            ['security_critical','Security-critical'],['custom','Custom']] as const)
            .map(([value,label]) => '<option value="' + value + '"' +
              (draftPresetStrategy === value ? ' selected' : '') + '>' + label + '</option>').join('') +
          '</select></label>' +
          '<p>Suggestions describe future Demands only; no tools or work are authorized.</p>' +
          '<p>Hard cap including the first attempt. Economy and Security-critical suggest 1; ' +
          'Balanced and Issue Resolution suggest 2; Performance and Software Development suggest 3. ' +
          'No automatic retry, tool grant or execution is enabled.</p>' +
          '<button class="primary-button" type="submit"' +
          (bots.length < 2 || !draftCoordinatorBotId || draftWorkerBotIds.length < 1
            ? ' disabled' : '') + '>Create disabled preset</button></form></section>' + overview + teamRoles
        : '') +
      (workspaceView === 'runs' ? globalDemands + (active ||
        '<section class="sa-pane"><p>Select a Team from the directory to assign and inspect native Tickets.</p></section>') + memberActivityView : '') +
      (workspaceView === 'review' ? reviewPanel : '') +
      (workspaceView === 'sources' ? (chosen ? '<section class="sa-pane">' + sourcePanel + '</section>'
        : '<section class="sa-pane"><p>Select a Team to configure its Off/Observe GitHub sources.</p></section>') : '') +
      (workspaceView === 'portable'
        ? '<section class="sa-pane"><h3>Portable configuration</h3>' +
          '<p>Configuration only: no credentials, memories, conversations, approvals or live tasks.</p>' +
          '<label>Companion manifest JSON<textarea data-sa-manifest rows="5" spellcheck="false">' +
          safe(importText) + '</textarea></label>' +
          '<div class="sa-actions"><button type="button" data-sa-export>Export</button>' +
          '<button type="button" data-sa-preview>Preview import</button></div>' +
          (preview ? '<p role="status">' + preview.wouldCreate.length + ' new; ' +
            preview.unchanged.length + ' unchanged. Imported presets will be disabled.</p>' +
            '<button class="primary-button" type="button" data-sa-import>Confirm import</button>' : '') +
          '</section>' : '') +
      '</div></div></div>';

    // Reuse the exact native create form and submit handler. Hidden steps still
    // contribute their controls to FormData; no client-side grant is created.
    const wizardForm = host.querySelector<HTMLFormElement>('form[data-sa-form="create"]');
    if (wizardForm && teamWizardStep !== null) {
      const labelFor = (selector: string) => wizardForm.querySelector(selector)?.closest('label');
      const workers = wizardForm.querySelector<HTMLElement>('fieldset[aria-label="Workers"]');
      const strategy = labelFor('select[name="strategy"]');
      const instructions = strategy?.nextElementSibling;
      const capNote = instructions?.nextElementSibling;
      const save = wizardForm.querySelector<HTMLButtonElement>('button[type="submit"]');
      const steps = [
        {name: 'Purpose', nodes: [
          labelFor('[data-sa-template]'), labelFor('input[name="name"]'),
          labelFor('textarea[name="purpose"]')]},
        {name: 'People and bots', nodes: [
          labelFor('select[name="coordinatorBotId"]'),
          workers?.previousElementSibling, workers,
          wizardForm.querySelector('details.sa-new-members')]},
        {name: 'Skills and permissions', nodes: []},
        {name: 'Execution and review', nodes: [
          labelFor('select[name="maxWorkerAttempts"]'), strategy, instructions, capNote]},
        {name: 'Preflight and Save', nodes: [save]},
      ];
      const wizard = document.createElement('div');
      wizard.className = 'sa-team-wizard';
      const progress = document.createElement('p');
      progress.className = 'sa-wizard-progress';
      progress.setAttribute('role', 'status');
      progress.textContent = 'Step ' + (teamWizardStep + 1) + ' of 5 · ' +
        steps[teamWizardStep].name;
      wizard.append(progress);
      steps.forEach((step, index) => {
        const section = document.createElement('section');
        section.className = 'sa-wizard-step';
        section.hidden = teamWizardStep !== index;
        section.setAttribute('role', 'group');
        section.setAttribute('aria-label', step.name);
        if (index === teamWizardStep) {
          section.tabIndex = -1;
          section.setAttribute('data-sa-wizard-active', '');
        }
        const heading = document.createElement('h4');
        heading.textContent = step.name;
        section.append(heading);
        step.nodes.forEach(node => { if (node) section.append(node); });
        if (index === 2) {
          const explanation = document.createElement('p');
          explanation.textContent = 'Existing bot Skills and provider permissions remain native. ' +
            'Task eligibility and actual invocation are not verified during Team creation. ' +
            'No tool, file, shell, MCP or GitHub write permission is granted here.';
          section.append(explanation);
          const roster = document.createElement('p');
          const memberIds = [draftCoordinatorBotId, ...draftWorkerBotIds, ...draftReviewerBotIds]
            .filter(Boolean);
          roster.textContent = memberIds.length
            ? 'Selected existing bots: ' + memberIds.map(botName).join(', ') +
              '. Review their native profiles before enabling any task.'
            : 'Select the Team members in the previous step.';
          section.append(roster);
        }
        if (index === 4) {
          const note = document.createElement('p');
          note.textContent = 'Creating the Team stores disabled configuration only. ' +
            'The native backend validates roles and policy; no Demand, grant, Council verdict ' +
            'or external effect is created.';
          section.insertBefore(note, save ?? null);
          const details = document.createElement('dl');
          const values = [
            ['Team', draftPresetName.trim() || 'Not specified'],
            ['Coordinator', draftCoordinatorBotId ? botName(draftCoordinatorBotId) : 'Missing'],
            ['Workers', draftWorkerBotIds.map(botName).join(', ') || 'Missing'],
            ['Reviewers', draftReviewerBotIds.map(botName).join(', ') || 'None'],
            ['Strategy', draftPresetStrategy],
            ['Attempt cap', String(draftWorkerAttemptLimit)],
            ['Execution', 'Disabled / Off; manual authorization required'],
          ];
          values.forEach(([title, value]) => {
            const dt = document.createElement('dt'), dd = document.createElement('dd');
            dt.textContent = title; dd.textContent = value;
            details.append(dt, dd);
          });
          section.insertBefore(details, save ?? null);
        }
        wizard.append(section);
      });
      wizardForm.append(wizard);
      const navigation = document.createElement('div');
      navigation.className = 'sa-actions sa-wizard-actions';
      if (teamWizardStep > 0) {
        const back = document.createElement('button');
        back.type = 'button'; back.dataset.saWizardBack = '';
        back.textContent = 'Previous step';
        navigation.append(back);
      }
      if (teamWizardStep < 4) {
        const next = document.createElement('button');
        next.type = 'button'; next.dataset.saWizardNext = '';
        next.textContent = 'Next step';
        navigation.append(next);
      }
      wizardForm.append(navigation);
    }
    // Native reloads replace the entire workspace. Block stateful actions
    // until the snapshot arrives, but preserve the local-only new-Team draft
    // (example template and name) without granting any native authority.
    if (loading || creatingTeam) {
      host.querySelectorAll<HTMLButtonElement | HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>(
        'button, input, select, textarea',
      ).forEach(control => {
        const localDraft = control.matches(
          'form[data-sa-form="create"] [data-sa-template], form[data-sa-form="create"] input[name="name"], form[data-sa-form="create"] select[name="maxWorkerAttempts"], form[data-sa-form="create"] textarea[name="purpose"], form[data-sa-form="create"] select[name="strategy"]',
        );
        control.disabled = creatingTeam || !localDraft;
      });
    } else if (busy) {
      host.querySelectorAll<HTMLButtonElement>('button').forEach(button => { button.disabled = true; });
    }
    host.setAttribute('aria-busy', String(busy || loading));
    restoreDraftFocus();
  }
  async function loadEffectReceiptPage(unresolvedOnly: boolean, cursor?: {createdAt:number; effectKey:string}): Promise<void> {
    const detail = ticketDetails;
    const ticketId = inspectedTicket;
    if (!detail || detail.ticket.id !== ticketId || detail.ticket.orchestrationId !== selected) return;
    effectReceipts = []; effectReceiptsLoaded = false; effectPage = null;
    const generation = nativeSnapshotGeneration;
    const isCurrent = () => generation === nativeSnapshotGeneration &&
      ticketDetails === detail && inspectedTicket === ticketId && selected === detail.ticket.orchestrationId;
    let page: EffectReceiptPage;
    try {
      page = await call<EffectReceiptPage>('superagent_effect_receipts_page', {
        ticketId, unresolvedOnly, ...(cursor ? {beforeCreatedAt:cursor.createdAt, beforeKey:cursor.effectKey} : {}),
      });
    } catch (cause) {
      if (!isCurrent()) throw new SupersededTicketObservation('Native effect receipt observation superseded by refresh.');
      throw cause;
    }
    // A retired receipt read must not commit evidence or let its caller
    // announce a stale observation after a newer Ticket refresh.
    if (!isCurrent()) throw new SupersededTicketObservation('Native effect receipt observation superseded by refresh.');
    const validCount = (count:number) => Number.isSafeInteger(count) && count >= 0;
    if (!page || page.ticketId !== ticketId || page.ticketRevision !== detail.ticket.revision ||
        page.filter !== (unresolvedOnly ? 'unresolved' : 'all') || page.observationalOnly !== true ||
        page.replayed !== false || !validCount(page.pendingTotal) || !validCount(page.uncertainTotal) ||
        !validCount(page.totalUnresolved) || page.totalUnresolved !== page.pendingTotal + page.uncertainTotal ||
        typeof page.requiresLiveHostVerification !== 'boolean' ||
        page.requiresIndependentRemoteReconciliation !== (page.totalUnresolved > 0) ||
        !Array.isArray(page.receipts) || page.receipts.length > 100 ||
        page.receipts.some(item => !isEffectReceipt(item, unresolvedOnly))) {
      throw new Error('Native effect receipt page changed or is inconsistent; refresh the Demand and inspect again.');
    }
    // The native page uses immutable created_at/effect_key descending order.
    // Validate every row, including terminal pages with no continuation cursor.
    const keys = new Set<string>();
    let previous = cursor;
    let pending = 0, uncertain = 0;
    for (const item of page.receipts) {
      if (keys.has(item.effectKey) || (previous &&
          !(item.createdAt < previous.createdAt ||
            (item.createdAt === previous.createdAt && item.effectKey < previous.effectKey)))) {
        throw new Error('Native effect receipt page overlaps or is out of order; inspect again.');
      }
      keys.add(item.effectKey);
      previous = item;
      if (item.state === 'pending') pending++;
      if (item.state === 'uncertain') uncertain++;
    }
    if (pending > page.pendingTotal || uncertain > page.uncertainTotal ||
        (page.pendingTotal > 0 && !page.requiresLiveHostVerification)) {
      throw new Error('Native effect receipt counts or recovery requirements are inconsistent; inspect again.');
    }
    // Counters and rows come from the same native SQLite read snapshot.
    // An initial terminal page contains every receipt for the selected filter.
    // Later pages legitimately omit receipts preceding their cursor.
    if (!cursor && ((page.nextCursor === null &&
          (pending !== page.pendingTotal || uncertain !== page.uncertainTotal)) ||
        (unresolvedOnly && page.nextCursor !== null &&
          page.receipts.length >= page.totalUnresolved))) {
      throw new Error('Native effect receipt page coverage is inconsistent; inspect again.');
    }
    const last = page.receipts[page.receipts.length - 1];
    if (page.nextCursor !== null && (!last || page.nextCursor.createdAt !== last.createdAt ||
        page.nextCursor.effectKey !== last.effectKey ||
        (cursor && (page.nextCursor.createdAt > cursor.createdAt ||
          (page.nextCursor.createdAt === cursor.createdAt && page.nextCursor.effectKey >= cursor.effectKey))))) {
      throw new Error('Native effect receipt cursor is inconsistent; inspect again.');
    }
    effectReceipts = page.receipts; effectReceiptsLoaded = true; effectPage = page;
  }
  class SupersededTicketObservation extends Error {}
  async function refreshTicketDetails(preloaded?: {snapshot:TicketDetails; links:ThreadLink[]}): Promise<void> {
    demandUsage = null;
    attemptUsage = null;
    const id = inspectedTicket;
    const generation = nativeSnapshotGeneration;
    if (!id || !tickets.some(ticket => ticket.id === id)) {
      inspectedTicket = ''; ticketDetails = null; threadLinks = [];
      inspectedAssignmentId = ''; return;
    }
    // Use existing native read endpoints, not model-generated summaries. A
    // revision change refreshes the snapshot before a later human decision.
    effectReceipts = []; effectReceiptsLoaded = false; effectPage = null;
    runGraph = null; runGraphLoaded = false;
    let snapshot: TicketDetails, links: ThreadLink[];
    try {
      [snapshot, links] = preloaded ? [preloaded.snapshot, preloaded.links] : await Promise.all([
        call<TicketDetails>('superagent_snapshot', { ticketId:id, limit:50 }),
        call<ThreadLink[]>('superagent_source_thread_links', { ticketId:id }),
      ]);
    } catch (cause) {
      if (generation !== nativeSnapshotGeneration) {
        throw new SupersededTicketObservation('Native Ticket observation superseded by refresh.');
      }
      throw cause;
    }
    // Reopening the workspace can refresh its native state while an inspector
    // read is pending. Neither stale evidence nor its error owns that refresh.
    if (generation !== nativeSnapshotGeneration) {
      throw new SupersededTicketObservation('Native Ticket observation superseded by refresh.');
    }
    if (inspectedTicket === id) {
      if (snapshot.ticket.id !== id || snapshot.ticket.orchestrationId !== selected) {
        ticketDetails = null; threadLinks = []; inspectedAssignmentId = '';
        throw new Error('Native Ticket identity or Team changed; reload before acting.');
      }
      // Older pages are contiguous only with the latest page's original tail.
      // A moving native window otherwise skips events between the two pages.
      const anchorId = snapshot.activity[snapshot.activity.length - 1]?.id;
      if (olderActivityTicketId !== id || olderActivityAnchorId !== anchorId) {
        olderActivity = []; olderActivityHasMore = true; olderActivityTicketId = id;
      }
      olderActivityAnchorId = anchorId;
      ticketDetails = snapshot;
      if (!snapshot.assignments.some(item => item.id === inspectedAssignmentId)) {
        inspectedAssignmentId = '';
      }
      threadLinks = links;
      linkedDecisions = []; linkedDecisionsLoaded = false; linkedDecisionsHasMore = false;
      // Keep the ticket row and its grant/history pinned to one native revision.
      const index = tickets.findIndex(ticket => ticket.id === id);
      if (index >= 0) tickets[index] = snapshot.ticket;
    }
  }
  // Native reloads may overlap a mutation or a view refresh. Serialize reads
  // so an older, slower list cannot overwrite a newer confirmed Team state.
  // A post-mutation reload also waits for any earlier in-flight observation.
  let reloadTail: Promise<void> = Promise.resolve();
  function reload(): Promise<void> {
    const next = reloadTail.then(() => loadNativeSnapshot());
    reloadTail = next.catch(() => {});
    return next;
  }
  // Never treat the create/duplicate ACK as a verified directory state.
  // A stale native read may be repeated; an acknowledged write never is.
  async function reloadCreatedTeam(
    created: Config, expectedRoster?: {workerBotIds:string[]; reviewerBotIds:string[]},
  ): Promise<void> {
    if (!created || typeof created.id !== 'string' ||
        !/^[A-Za-z0-9_-]{1,128}$/.test(created.id) || created.enabled !== false) {
      throw new Error('Native Team creation returned an invalid or enabled identity.');
    }
    // Creating a distinct Team is not a continuation of the previous Demand.
    // Never carry its objective, idempotency key, inspector or source state into
    // the new Team, even when a delayed directory refresh changes selection.
    selected = created.id;
    resetDemandDraft();
    retryRosterFor = '';
    tickets = []; inspectedTicket = ''; ticketDetails = null; threadLinks = [];
    inspectedAssignmentId = ''; rejectingTicket = '';
    olderActivity = []; olderActivityTicketId = ''; olderActivityHasMore = true;
    effectReceipts = []; effectReceiptsLoaded = false; effectPage = null;
    runGraph = null; runGraphLoaded = false;
    roleRoster = null; workerOrder = []; reviewerDraft = []; effectiveTeam = null;
    sourcesLoaded = false; sources = []; decisionSourceId = ''; decisions = [];
    sourceIntegrity = null;
    linkedDecisions = []; linkedDecisionsLoaded = false; linkedDecisionsHasMore = false;
    clearMemberActivity();
    teamSearch = ''; teamStatusFilter = 'all';
    // A row with the right ID is insufficient: the disabled Team policy
    // must still match the acknowledged creation, including its revision.
    const matchesCreatedTeam = (item: Config | undefined): item is Config =>
      Boolean(item && item.enabled === false &&
        item.name === created.name && item.policyRevision === created.policyRevision &&
        item.projectId === created.projectId &&
        item.coordinatorBotId === created.coordinatorBotId && item.workerBotId === created.workerBotId);
    await reload();
    let persisted = presets.find(item => item.id === created.id);
    if (!matchesCreatedTeam(persisted) || selected !== created.id || error) {
      selected = created.id;
      await reload();
      persisted = presets.find(item => item.id === created.id);
    }
    if (!matchesCreatedTeam(persisted) || selected !== created.id || error) {
      selected = '';
      throw new Error('Native Team creation was acknowledged but its disabled identity could not be verified. Refresh before retrying; the Team may already exist.');
    }
    if (expectedRoster) {
      // A create ACK and a directory row do not prove the requested roster
      // persisted. Recheck native membership before announcing creation.
      let saved: TeamRoster;
      try {
        saved = await call<TeamRoster>('superagent_roster',{orchestrationId:created.id});
      } catch {
        selected = '';
        throw new Error('Native Team creation was acknowledged but its configured roles could not be read. Refresh before retrying; the Team may already exist.');
      }
      if (saved.orchestrationId !== created.id ||
          saved.policyRevision !== persisted.policyRevision ||
          saved.coordinatorBotId !== created.coordinatorBotId ||
          !Array.isArray(saved.workerBotIds) || !Array.isArray(saved.reviewerBotIds) ||
          saved.workerBotIds.length !== expectedRoster.workerBotIds.length ||
          saved.reviewerBotIds.length !== expectedRoster.reviewerBotIds.length ||
          saved.workerBotIds.some((id,index)=>id !== expectedRoster.workerBotIds[index]) ||
          saved.reviewerBotIds.some((id,index)=>id !== expectedRoster.reviewerBotIds[index])) {
        selected = '';
        throw new Error('Native Team creation was acknowledged but its configured roles could not be verified. Refresh before retrying; the Team may already exist.');
      }
    }
    selected = created.id;
  }

  async function loadVerifiedRoster(team: Config): Promise<void> {
    // A roster read is not an authorization grant. Reject a stale or
    // cross-Team native projection before exposing any selectable bot IDs.
    const generation = nativeSnapshotGeneration;
    roleRoster = null; workerOrder = []; reviewerDraft = [];
    let roster: TeamRoster;
    try {
      roster = await call<TeamRoster>('superagent_roster',{orchestrationId:team.id});
    } catch (cause) {
      // A superseded roster read does not own the newer refresh's error.
      if (generation !== nativeSnapshotGeneration) return;
      throw cause;
    }
    // A same-Team, same-revision refresh can retire the pending observation.
    // Do not restore its members (or reset a newer Worker selection).
    if (generation !== nativeSnapshotGeneration) return;
    const members = roster && Array.isArray(roster.workerBotIds) &&
      Array.isArray(roster.reviewerBotIds)
      ? [roster.coordinatorBotId,...roster.workerBotIds,...roster.reviewerBotIds] : [];
    if (selected !== team.id || current()?.policyRevision !== team.policyRevision ||
        !roster || roster.orchestrationId !== team.id ||
        roster.policyRevision !== team.policyRevision ||
        roster.coordinatorBotId !== team.coordinatorBotId ||
        !Array.isArray(roster.workerBotIds) || !Array.isArray(roster.reviewerBotIds) ||
        roster.workerBotIds.length < 1 || roster.workerBotIds.length > 16 ||
        roster.reviewerBotIds.length > 8 ||
        (typeof team.workerCount === 'number' && roster.workerBotIds.length !== team.workerCount) ||
        (typeof team.reviewerCount === 'number' && roster.reviewerBotIds.length !== team.reviewerCount) ||
        members.some(id => typeof id !== 'string' || !id) ||
        new Set(members).size !== members.length) {
      throw new Error('Native Team roster identity, revision or members changed. Refresh this Team before selecting a Worker.');
    }
    roleRoster = roster;
    workerOrder = [...roster.workerBotIds];
    reviewerDraft = [...roster.reviewerBotIds];
    if (!roster.workerBotIds.includes(selectedDemandWorkerId)) selectedDemandWorkerId = '';
  }

  // Keep the selected Ticket ID as read-only reload intent, but retire every
  // observation and pending human decision captured from an older native read.
  function retireTicketObservation(): void {
    tickets = []; ticketDetails = null; inspectedAssignmentId = '';
    threadLinks = []; rejectingTicket = ''; confirm = null;
    demandUsage = null; attemptUsage = null; recoveryInspection = null;
    effectReceipts = []; effectReceiptsLoaded = false; effectPage = null;
    runGraph = null; runGraphLoaded = false;
    linkedDecisions = []; linkedDecisionsLoaded = false; linkedDecisionsHasMore = false;
  }

  async function loadNativeSnapshot(): Promise<void> {
    nativeSnapshotGeneration++;
    retireTicketObservation();
    let ticketObservationComplete = false;
    // Retire time-bound GitHub context before any native read. A failed
    // directory, source or receipt read must not expose old source actions
    // or linked Demand navigation as if they were freshly verified.
    const reloadSourceTeam = sourcesLoaded ? selected : '';
    const reloadDecisionSource = decisionSourceId;
    sourcesLoaded = false; sources = []; decisionSourceId = ''; decisions = [];
    sourceIntegrity = null;
    const reloadRosterFor = roleRoster?.orchestrationId ?? retryRosterFor;
    retryRosterFor = '';
    // Retire the old roster even if a directory or Ticket read fails before
    // reaching the membership read. A failed refresh cannot preserve authority.
    roleRoster = null; workerOrder = []; reviewerDraft = [];
    // Invalidate the time-bound native policy and activity before the first
    // read. A rejected directory or Ticket request must not retain chat links
    // from the previous successful observation.
    effectiveTeam = null; clearMemberActivity();
    teamUsage = null;
    loading = true;
    // Mutations invalidate the cross-Team index. Never show stale global
    // status as if the native Tickets had already been re-read.
    allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
    reviewQueue = []; reviewQueueLoaded = false; reviewQueueHasMore = false;
    globalRejection = null; globalAcceptance = null;
    demandPreflight = null;
    // Mutating work keeps its existing paint deferral. A held read-only Ticket
    // observation must not keep retired evidence or confirmation in the DOM.
    if (!busy || observingTicket) render();
    try {
      const [known, configs] = await Promise.all([call<Bot[]>('bots_list'), call<Config[]>('superagent_list')]);
      bots = known; presets = configs;
      if (demandTeamFilter && !presets.some(config => config.id === demandTeamFilter)) {
        demandTeamFilter = '';
      }
      if (reviewTeamFilter && !presets.some(config => config.id === reviewTeamFilter)) {
        reviewTeamFilter = '';
        reviewQueue = []; reviewQueueLoaded = false; reviewQueueHasMore = false;
      }
      if (!presets.some(config => config.id === selected)) {
        selectDemandTeam(presets[0]?.id ?? '');
        selectedDemandWorkerId = ''; demandPreflight = null;
        inspectedTicket = ''; threadLinks = [];
        linkedDecisions = []; linkedDecisionsLoaded = false; linkedDecisionsHasMore = false; roleRoster = null; workerOrder = []; reviewerDraft = []; effectiveTeam = null;
        sourcesLoaded = false; sources = []; decisionSourceId = ''; decisions = [];
        sourceIntegrity = null;
      }
      tickets = selected ? await call<Ticket[]>('superagent_tickets',{ orchestrationId:selected, limit:50 }) : [];
      // A Demand opened from the native cross-Team index may be older than
      // the selected Team's latest-50 page. Rehydrate only its exact native
      // Ticket identity; never substitute a similarly named or foreign Run.
      if (inspectedTicket && !tickets.some(ticket => ticket.id === inspectedTicket)) {
        const historical = await call<TicketDetails>('superagent_snapshot', {
          ticketId:inspectedTicket, limit:50,
        });
        if (historical.ticket.id !== inspectedTicket ||
            historical.ticket.orchestrationId !== selected) {
          inspectedTicket = '';
          throw new Error('Native demand ownership changed; reload the index.');
        }
        tickets = [historical.ticket, ...tickets];
      }
      await refreshTicketDetails();
      ticketObservationComplete = true;
      const selectedTeam = current();
      if (selectedTeam && reloadRosterFor === selectedTeam.id) {
        await loadVerifiedRoster(selectedTeam);
      }
      // Any native refresh invalidates this non-authoritative, time-bound scan.
      effectiveTeam = null; clearMemberActivity();
      if (reloadSourceTeam && selected === reloadSourceTeam) {
        const refreshedSources = verifySourceList(await call<EventSource[]>('superagent_source_list',
          {orchestrationId:reloadSourceTeam}),reloadSourceTeam);
        const refreshedDecisionId = refreshedSources.some(item => item.id === reloadDecisionSource)
          ? reloadDecisionSource : '';
        const refreshedDecisions = refreshedDecisionId ? verifySourceDecisions(
          await call<SourceDecision[]>('superagent_source_decisions',
            {sourceId:refreshedDecisionId,limit:50}),refreshedDecisionId) : [];
        if (selected === reloadSourceTeam) {
          sources = refreshedSources; decisionSourceId = refreshedDecisionId;
          decisions = refreshedDecisions; sourcesLoaded = true;
        }
      }
      error = '';
    } catch (cause) {
      // The directory, Ticket list and selected evidence form one observation.
      // A failure in that sequence must not expose a partial decision surface.
      if (!ticketObservationComplete) {
        retireTicketObservation();
        olderActivity = []; olderActivityTicketId = ''; olderActivityHasMore = true;
      }
      // A failed reload must not retain any roster read during the attempt.
      // Retry only the same Team's read on the next successful directory load.
      if (reloadRosterFor && reloadRosterFor === selected) retryRosterFor = selected;
      roleRoster = null; workerOrder = []; reviewerDraft = [];
      effectiveTeam = null; clearMemberActivity();
      sourcesLoaded = false; sources = []; decisionSourceId = ''; decisions = [];
      sourceIntegrity = null;
      error = cause instanceof Error ? cause.message : String(cause);
    }
    finally { loading = false; if (!busy || observingTicket) render(); }
  }
  let observingTicket = false;
  async function work(action: () => Promise<void>, freezeTeamDraft = false, observational = false): Promise<void> {
    if (busy) return;
    busy = true; creatingTeam = freezeTeamDraft; observingTicket = observational && !freezeTeamDraft; error = ''; feedback = '';
    host.setAttribute('aria-busy', 'true');
    // A native create owns the submitted draft until its ACK and identity
    // checks finish. Other operations (e.g. portable preview) still permit
    // local draft editing where their handlers explicitly support it.
    host.querySelectorAll<HTMLButtonElement | HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>(
      creatingTeam ? 'button, input, select, textarea' : 'button',
    ).forEach(control => { control.disabled = true; });
    try { await action(); } catch (cause) {
      // A superseded read must abort the caller's continuation without
      // replacing a newer refresh's evidence or error with a stale result.
      if (!(cause instanceof SupersededTicketObservation)) {
        error = cause instanceof Error ? cause.message : String(cause);
      }
    }
    finally { busy = false; creatingTeam = false; observingTicket = false; render(); }
  }
  function ask(message: string, action: () => Promise<void>, returnFocus?: () => HTMLElement | null): void {
    confirm = { message, action, returnFocus }; render();
    host.querySelector<HTMLButtonElement>('[data-sa-cancel]')?.focus();
  }
  // Templates suggest only a name and retry cap, never a bot, tool or task.
  host.addEventListener('change', event => {
    if (creatingTeam) return;
    const target = event.target;
    if (target instanceof HTMLInputElement && target.type === 'checkbox' &&
        ['workers', 'reviewers'].includes(target.name)) {
      const form = target.closest<HTMLFormElement>('form[data-sa-form]');
      if (!form || busy) return;
      const checked = Array.from(form.querySelectorAll<HTMLInputElement>(
        'input[type="checkbox"][name="' + target.name + '"]:checked',
      )).map(input => input.value);
      if (form.dataset.saForm === 'create') {
        if (target.name === 'workers') draftWorkerBotIds = checked;
        else draftReviewerBotIds = checked;
        render();
        Array.from(host.querySelectorAll<HTMLInputElement>(
          'form[data-sa-form="create"] input[type="checkbox"][name="' + target.name + '"]',
        )).find(input => input.value === target.value)?.focus({preventScroll:true});
      } else if (form.dataset.saForm === 'roster' &&
          roleRoster?.orchestrationId === selected) {
        if (target.name === 'reviewers') {
          reviewerDraft = checked;
        } else {
          const focusedId = target.value;
          workerOrder = [...workerOrder.filter(id => checked.includes(id)),
            ...checked.filter(id => !workerOrder.includes(id))];
          render();
          Array.from(host.querySelectorAll<HTMLInputElement>(
            'form[data-sa-form="roster"] input[name="workers"]',
          )).find(input => input.value === focusedId)?.focus({preventScroll:true});
        }
      }
      return;
    }
    if (target instanceof HTMLSelectElement &&
        target.closest('form[data-sa-form="create"]') &&
        target.name === 'coordinatorBotId') {
      draftCoordinatorBotId = target.value;
      draftWorkerBotIds = draftWorkerBotIds.filter(id => id !== draftCoordinatorBotId);
      draftReviewerBotIds = draftReviewerBotIds.filter(id => id !== draftCoordinatorBotId);
      render();
      Array.from(host.querySelectorAll<HTMLSelectElement>(
        'form[data-sa-form="create"] select',
      )).find(input => input.name === target.name)?.focus({preventScroll:true});
      return;
    }
    if (target instanceof HTMLSelectElement && target.hasAttribute('data-sa-team-status')) {
      if (!['all','enabled','disabled'].includes(target.value)) return;
      teamStatusFilter = target.value as typeof teamStatusFilter;
      render();
      host.querySelector<HTMLSelectElement>('[data-sa-team-status]')?.focus({preventScroll:true});
      return;
    }
    if (target instanceof HTMLSelectElement && target.hasAttribute('data-sa-review-team-filter')) {
      if (busy) { target.value = reviewTeamFilter; return; }
      const teamId = target.value;
      if (teamId && !presets.some(item => item.id === teamId)) {
        target.value = reviewTeamFilter; return;
      }
      reviewTeamFilter = teamId;
      globalRejection = null; globalAcceptance = null;
      reviewQueue = []; reviewQueueLoaded = false; reviewQueueHasMore = false;
      render();
      void work(async () => {
        await observeReviewInbox(() => fetchReviewPage(teamId), page => {
          reviewQueue = page;
          reviewQueueHasMore = page.length === 200;
          reviewQueueLoaded = true;
        });
      }, false, true);
      return;
    }
    if (target instanceof HTMLSelectElement && target.hasAttribute('data-sa-demand-team-filter')) {
      if (busy) { target.value = demandTeamFilter; return; }
      const filter = target.value;
      if (filter && !presets.some(item => item.id === filter)) {
        target.value = demandTeamFilter; return;
      }
      demandTeamFilter = filter;
      allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
      render();
      void work(async () => {
        const loaded = await fetchDemandPage({
          limit:200, orchestrationId:filter || undefined,
          stateFilter:demandStateFilter || undefined,
          searchQuery:demandSearch || undefined,
          projectId:demandProjectFilter || undefined,
        });
        allDemands = loaded; allDemandsHasMore = loaded.length === 200;
        allDemandsLoaded = true;
      });
      return;
    }
    if (target instanceof HTMLSelectElement && target.hasAttribute('data-sa-demand-project-filter')) {
      if (busy) { target.value = demandProjectFilter; return; }
      const filter = target.value;
      // Previously admitted Demands retain their original project even when
      // the Team has moved to a different project. Both are native-backed IDs.
      if (filter && !presets.some(item => item.projectId === filter)
          && !allDemands.some(item => item.projectId === filter)) {
        target.value = demandProjectFilter; return;
      }
      demandProjectFilter = filter;
      allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
      render();
      void work(async () => {
        const loaded = await fetchDemandPage({
          limit:200, orchestrationId:demandTeamFilter || undefined,
          stateFilter:demandStateFilter || undefined,
          searchQuery:demandSearch || undefined,
          projectId:filter || undefined,
        });
        allDemands = loaded; allDemandsHasMore = loaded.length === 200;
        allDemandsLoaded = true;
      });
      return;
    }
    if (target instanceof HTMLSelectElement && target.hasAttribute('data-sa-demand-visibility-filter')) {
      if (busy) { target.value = demandArchived ? 'archived' : 'active'; return; }
      if (target.value !== 'active' && target.value !== 'archived') return;
      demandArchived = target.value === 'archived';
      allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
      render();
      void work(async () => {
        const loaded = await fetchDemandPage({
          limit:200, orchestrationId:demandTeamFilter || undefined,
          stateFilter:demandStateFilter || undefined,
          searchQuery:demandSearch || undefined,
          projectId:demandProjectFilter || undefined,
        });
        allDemands = loaded; allDemandsHasMore = loaded.length === 200;
        allDemandsLoaded = true;
      });
      return;
    }
    if (target instanceof HTMLSelectElement && target.hasAttribute('data-sa-demand-state-filter')) {
      if (busy) { target.value = demandStateFilter; return; }
      const filter = target.value;
      const allowed = ['queued','running','waiting_approval','waiting_review','blocked',
        'completed','failed','stopped','interrupted','inconclusive','needs_attention'];
      if (filter && !allowed.includes(filter)) {
        target.value = demandStateFilter; return;
      }
      demandStateFilter = filter;
      allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
      render();
      void work(async () => {
        const loaded = await fetchDemandPage({
          limit:200, orchestrationId:demandTeamFilter || undefined,
          stateFilter:filter || undefined,
          searchQuery:demandSearch || undefined,
          projectId:demandProjectFilter || undefined,
        });
        allDemands = loaded; allDemandsHasMore = loaded.length === 200;
        allDemandsLoaded = true;
      });
      return;
    }
    if (target instanceof HTMLSelectElement && target.name === 'scopedTestCommand' &&
        target.closest<HTMLFormElement>('form[data-sa-form="run"]')) {
      scopedTestDraft = target.value;
      demandDraftGeneration++;
      return;
    }
    if (target instanceof HTMLSelectElement && target.name === 'demandWorkerId' &&
        target.closest<HTMLFormElement>('form[data-sa-form="run"]')) {
      selectedDemandWorkerId = target.value;
      demandDraftGeneration++;
      demandPreflight = null;
      render();
      host.querySelector<HTMLSelectElement>('form[data-sa-form="run"] select[name="demandWorkerId"]')
        ?.focus({preventScroll:true});
      return;
    }
    if (target instanceof HTMLSelectElement && target.name === 'demandDurationMinutes' &&
        target.closest<HTMLFormElement>('form[data-sa-form="run"]')) {
      demandDuration = target.value === '' ? null : Number(target.value);
      demandDraftGeneration++;
      demandPreflight = null;
      render();
      host.querySelector<HTMLSelectElement>('form[data-sa-form="run"] select[name="demandDurationMinutes"]')
        ?.focus({preventScroll:true});
      return;
    }
    if (target instanceof HTMLSelectElement && target.name === 'demandAttemptLimit' &&
        target.closest<HTMLFormElement>('form[data-sa-form="run"]')) {
      demandAttemptLimit = target.value === '' ? null : Number(target.value);
      demandDraftGeneration++;
      demandPreflight = null;
      render();
      host.querySelector<HTMLSelectElement>('form[data-sa-form="run"] select[name="demandAttemptLimit"]')
        ?.focus({preventScroll:true});
      return;
    }
    if (target instanceof HTMLSelectElement && target.name === 'mode' &&
        target.closest<HTMLFormElement>('form[data-sa-form="run"]')) {
      demandMode = target.value === 'direct' ? 'direct' : 'coordinated';
      demandDraftGeneration++;
      demandPreflight = null;
      render();
      host.querySelector<HTMLSelectElement>('form[data-sa-form="run"] select[name="mode"]')
        ?.focus({preventScroll:true});
      return;
    }
    if (target instanceof HTMLSelectElement && target.name === 'maxWorkerAttempts' &&
        target.closest('form[data-sa-form="create"]')) {
      const limit = Number(target.value);
      if ([1,2,3,4].includes(limit)) draftWorkerAttemptLimit = limit;
      return;
    }
    if (target instanceof HTMLSelectElement && target.name === 'strategy' &&
        target.closest('form[data-sa-form="create"]')) {
      draftPresetStrategy = target.value;
      return;
    }
    if (!(target instanceof HTMLSelectElement) || !target.hasAttribute('data-sa-template')) return;
    draftPresetTemplate = target.value;
    draftPresetName = target.value;
    draftWorkerAttemptLimit = ['Economy','Security-critical'].includes(target.value) ? 1 :
      ['Performance','Software Development'].includes(target.value) ? 3 : 2;
    const field = target.form?.querySelector<HTMLInputElement>('input[name="name"]');
    if (field) field.value = draftPresetName;
    const examples: Record<string, {purpose:string;strategy:string}> = {
      'Software Development': {purpose:'Implement software changes with reproducible tests and explicit native scope.',strategy:'balanced'},
      'Issue Resolution': {purpose:'Diagnose and resolve issues with traceable regression evidence.',strategy:'balanced'},
      'Economy': {purpose:'Minimize resource usage without skipping mandatory checks.',strategy:'economy'},
      'Balanced': {purpose:'Balance delivery quality, execution time and resource cost.',strategy:'balanced'},
      'Performance': {purpose:'Prioritize thorough verification within explicit time and cost budgets.',strategy:'performance'},
      'Security-critical': {purpose:'Prioritize scoped permissions and security verification for every change.',strategy:'security_critical'},
    };
    draftPresetPurpose = examples[target.value]?.purpose ?? '';
    draftPresetStrategy = examples[target.value]?.strategy ?? 'balanced';
    const budget = target.form?.querySelector<HTMLSelectElement>('select[name="maxWorkerAttempts"]');
    if (budget) budget.value = String(draftWorkerAttemptLimit);
    const purpose = target.form?.querySelector<HTMLTextAreaElement>('textarea[name="purpose"]');
    if (purpose) purpose.value = draftPresetPurpose;
    const strategy = target.form?.querySelector<HTMLSelectElement>('select[name="strategy"]');
    if (strategy) strategy.value = draftPresetStrategy;
  });
  host.addEventListener('input', event => {
    if (creatingTeam) return;
    const target = event.target;
    if (target instanceof HTMLInputElement && target.hasAttribute('data-sa-demand-search')) {
      demandSearchDraft = target.value;
      return;
    }
    if (target instanceof HTMLInputElement && target.hasAttribute('data-sa-team-search')) {
      teamSearch = target.value;
      const selection = target.selectionStart;
      render();
      const replacement = host.querySelector<HTMLInputElement>('[data-sa-team-search]');
      replacement?.focus({preventScroll:true});
      if (replacement && selection !== null) replacement.setSelectionRange(selection, selection);
      return;
    }
    if (target instanceof HTMLInputElement && target.name === 'scopedCreationPath' &&
        target.closest<HTMLFormElement>('form[data-sa-form="run"]')) {
      scopedCreationDraft = target.value;
      demandDraftGeneration++;
      return;
    }
    if (target instanceof HTMLTextAreaElement && target.name === 'objective' &&
        target.closest<HTMLFormElement>('form[data-sa-form="run"]')) {
      demandObjective = target.value;
      demandDraftGeneration++;
      demandPreflight = null;
      host.querySelector('[aria-label="Native demand preflight"]')?.remove();
      host.querySelectorAll<HTMLButtonElement>('form[data-sa-form="run"] button[type="submit"]')
        .forEach(button => { button.disabled = true; });
    }
    if (target instanceof HTMLInputElement && target.name === 'name' &&
        target.closest<HTMLFormElement>('form[data-sa-form="create"]')) {
      draftPresetName = target.value;
    }
    if (target instanceof HTMLTextAreaElement && target.name === 'purpose' &&
        target.closest<HTMLFormElement>('form[data-sa-form="create"]')) {
      draftPresetPurpose = target.value;
    }
    if (target instanceof HTMLTextAreaElement && target.hasAttribute('data-sa-manifest')) {
      importText = target.value; preview = null; inspected = null;
    }
    if (target instanceof HTMLInputElement && target.hasAttribute('data-sa-activity-filter')) {
      activityFilter = target.value;
      const selection = target.selectionStart;
      render();
      const replacement = host.querySelector<HTMLInputElement>('[data-sa-activity-filter]');
      replacement?.focus({preventScroll:true});
      if (replacement && selection !== null) replacement.setSelectionRange(selection, selection);
    }
  });
  host.addEventListener('click', event => {
    const target = event.target instanceof Element ? event.target.closest<HTMLButtonElement>('button') : null;
    if (!target || !host.contains(target) || target.disabled) return;

    if (target.hasAttribute('data-sa-wizard-start')) {
      if (loading || busy) return;
      teamWizardStep = 0; error = ''; render();
      host.querySelector<HTMLInputElement>('form[data-sa-form="create"] input[name="name"]')
        ?.focus({preventScroll:true});
      return;
    }
    if (target.hasAttribute('data-sa-wizard-cancel')) {
      teamWizardStep = null; error = ''; render();
      host.querySelector<HTMLButtonElement>('[data-sa-wizard-start]')
        ?.focus({preventScroll:true});
      return;
    }
    if (target.hasAttribute('data-sa-wizard-back') && teamWizardStep !== null &&
        teamWizardStep > 0 && !busy && !loading) {
      teamWizardStep = (teamWizardStep - 1) as typeof teamWizardStep;
      error = ''; render();
      host.querySelector<HTMLElement>('[data-sa-wizard-active]')?.focus({preventScroll:true});
      return;
    }
    if (target.hasAttribute('data-sa-wizard-next') && teamWizardStep !== null &&
        teamWizardStep < 4 && !busy && !loading) {
      if (teamWizardStep === 0 && (!draftPresetName.trim() ||
          new TextEncoder().encode(draftPresetName.trim()).length > 120)) {
        error = 'Enter a Team name of at most 120 bytes before continuing.';
        render(); return;
      }
      if (teamWizardStep === 1) {
        const ids = [draftCoordinatorBotId, ...draftWorkerBotIds, ...draftReviewerBotIds];
        if (!draftCoordinatorBotId || draftWorkerBotIds.length < 1 ||
            draftWorkerBotIds.length > 16 || draftReviewerBotIds.length > 8 ||
            new Set(ids).size !== ids.length ||
            ids.some(id => !bots.some(bot => bot.id === id && !bot.paused))) {
          error = 'Choose one active Coordinator, 1 to 16 distinct active Workers ' +
            'and up to eight distinct active Reviewers.';
          render(); return;
        }
      }
      teamWizardStep = (teamWizardStep + 1) as typeof teamWizardStep;
      error = ''; render();
      host.querySelector<HTMLElement>('[data-sa-wizard-active]')?.focus({preventScroll:true});
      return;
    }
    if (target.dataset.saWorkerMove) {
      if (busy || roleRoster?.orchestrationId !== selected || current()?.enabled) return;
      const index = workerOrder.indexOf(target.dataset.saWorkerMove);
      const offset = target.dataset.saDirection === 'up' ? -1 : 1;
      const next = index + offset;
      if (index < 0 || next < 0 || next >= workerOrder.length) return;
      [workerOrder[index], workerOrder[next]] = [workerOrder[next], workerOrder[index]];
      const movedId = target.dataset.saWorkerMove, direction = target.dataset.saDirection;
      render();
      Array.from(host.querySelectorAll<HTMLButtonElement>('[data-sa-worker-move]'))
        .find(button => button.dataset.saWorkerMove === movedId &&
          button.dataset.saDirection === direction)?.focus({preventScroll:true});
      return;
    }
    if (target.hasAttribute('data-sa-cancel')) {
      const returnFocus = confirm?.returnFocus;
      confirm = null; render();
      returnFocus?.()?.focus();
      return;
    }
    if (target.hasAttribute('data-sa-confirm')) {
      const action = confirm?.action; confirm = null; if (action) void work(action);
      return;
    }
    if (target.dataset.saDuplicate) {
      const source = presets.find(item => item.id === target.dataset.saDuplicate);
      if (!source || busy) return;
      const base = source.name.trim() + ' copy';
      let name = base;
      for (let index = 2; presets.some(item => item.name.toLowerCase() === name.toLowerCase()); index++) {
        name = base + ' ' + index;
      }
      if (new TextEncoder().encode(name).length > 120) {
        error = 'The Team name is too long to duplicate. Rename the source Team first.';
        render(); return;
      }
      ask('Create a disabled copy of ' + source.name +
        ' with its existing role roster? Tickets, source subscriptions, permissions and approvals are not copied.', async () => {
        // Native transaction freezes the source revision and ordered roles;
        // no renderer-side read/create gap can silently change the copied Team.
        const existingIds = new Set(presets.map(item => item.id));
        const created = await call<Config>('superagent_duplicate', {
          sourceId:source.id, expectedRevision:source.policyRevision, name,
        });
        requireNewTeamAck(created, {name, coordinatorBotId:source.coordinatorBotId,
          workerBotId:source.workerBotId}, existingIds);
        workspaceView = 'teams';
        selectedDemandWorkerId = ''; demandPreflight = null;
        roleRoster = null; workerOrder = []; reviewerDraft = []; sourcesLoaded = false; sources = [];
        await reloadCreatedTeam(created);
        feedback = 'Disabled Team duplicated. No prior Tickets, source grants or approvals were copied.';
      });
      return;
    }
    if (target.dataset.saLinkedCheckSource && target.dataset.saLinkedCheckPull) {
      const sourceId = target.dataset.saLinkedCheckSource;
      const pullKey = target.dataset.saLinkedCheckPull;
      const ticketId = inspectedTicket;
      const link = threadLinks.find(item => item.ticketId === ticketId &&
        item.sourceId === sourceId && item.subjectKey === pullKey);
      if (!ticketId || ticketDetails?.ticket.id !== ticketId ||
          ticketDetails.ticket.orchestrationId !== selected || !link || !linkedCheckSource(link)) return;
      void work(async () => {
        const result = await call<{
          sourceId:string; ticketId:string; pullKey:string; headSha:string;
          observed:number; duplicates:number; pendingSkipped:number; historicalSkipped:number; bounded:boolean;
          observationalOnly:boolean; authorizationIssued:boolean; councilApproved:boolean;
        }>('superagent_source_observe_linked_pr_checks', {sourceId,ticketId,pullKey});
        if (result.sourceId !== sourceId || result.ticketId !== ticketId ||
            result.pullKey !== pullKey || !/^[0-9a-f]{40}$/i.test(result.headSha) ||
            result.bounded !== true || result.observationalOnly !== true ||
            result.authorizationIssued !== false || result.councilApproved !== false ||
            ![result.observed,result.duplicates,result.pendingSkipped,result.historicalSkipped].every(count =>
              Number.isSafeInteger(count) && count >= 0 && count <= 100) ||
            result.observed + result.duplicates + result.pendingSkipped + result.historicalSkipped > 100) {
          throw new Error('Invalid native linked PR Checks result; reload before interpreting receipts.');
        }
        if (inspectedTicket !== ticketId) return;
        await reload();
        feedback = 'Observed linked PR Checks at ' + result.headSha.slice(0,12) + ': ' +
          result.observed + ' new, ' + result.duplicates + ' duplicates, ' +
          result.pendingSkipped + ' pending, ' + result.historicalSkipped +
          ' before Observe activation (not recorded). Context only; no task approval or external write.';
      });
      return;
    }
    if (target.dataset.saUnlinkSource && target.dataset.saUnlinkThread) {
      const sourceId=target.dataset.saUnlinkSource;
      const subjectKey=target.dataset.saUnlinkThread;
      const ticketId=inspectedTicket;
      if (!ticketId || !ticketDetails || !threadLinks.some(link =>
          link.ticketId===ticketId && link.sourceId===sourceId &&
          link.subjectKey===subjectKey)) return;
      ask('Unlink this exact GitHub source thread? Stored authenticated receipts will remain; other explicit links may still show the same thread.', async () => {
        await call('superagent_source_unlink_thread',{sourceId,ticketId,subjectKey});
        await refreshTicketDetails();
        feedback='Source thread unlinked. Stored authenticated receipts were not deleted.';
      });
      return;
    }
    if (target.hasAttribute('data-sa-load-older-activity')) {
      const id = inspectedTicket, details = ticketDetails;
      if (!id || details?.ticket.id !== id || details.activity.length !== 50 ||
          !olderActivityHasMore || busy) return;
      const known = [...details.activity, ...(olderActivityTicketId === id ? olderActivity : [])];
      const beforeId = Math.min(...known.map(entry => entry.id));
      if (!Number.isSafeInteger(beforeId) || beforeId <= 0) return;
      void work(async () => {
        let page: ActivityPage;
        try {
          page = await call<ActivityPage>('superagent_activity_page',
            {ticketId:id,beforeId,limit:50});
        } catch (cause) {
          // A retired page cannot replace a newer Ticket refresh's error.
          if (inspectedTicket !== id || ticketDetails !== details) return;
          throw cause;
        }
        if (inspectedTicket !== id || ticketDetails !== details) return;
        if (page.ticketId !== id || !Array.isArray(page.items) || page.items.length > 50 ||
            page.items.some((entry, index) =>
              !Number.isSafeInteger(entry.id) || entry.id <= 0 ||
              entry.id >= beforeId || (index > 0 && entry.id >= page.items[index-1].id)) ||
            (page.hasMore && (page.items.length === 0 ||
              page.nextCursor !== page.items[page.items.length-1].id)) ||
            (!page.hasMore && page.nextCursor !== null)) {
          throw new Error('Native activity page identity or cursor is inconsistent; reload Ticket.');
        }
        const seen = new Set(known.map(entry => entry.id));
        olderActivity = [...(olderActivityTicketId === id ? olderActivity : []),
          ...page.items.filter(entry => !seen.has(entry.id))];
        olderActivityTicketId = id;
        olderActivityHasMore = page.hasMore;
      }, false, true);
      return;
    }
    if (target.dataset.saActivityMode) {
      const mode = target.dataset.saActivityMode;
      if (!['all','compact','json'].includes(mode)) return;
      activityMode = mode as typeof activityMode;
      render();
      host.querySelector<HTMLButtonElement>('[data-sa-activity-mode="' + mode + '"]')?.focus({preventScroll:true});
      return;
    }
    if (target.dataset.saGlobalDemandLayout) {
      const layout = target.dataset.saGlobalDemandLayout;
      if (layout !== 'board' && layout !== 'list') return;
      globalDemandLayout = layout;
      render();
      host.querySelector<HTMLButtonElement>('[data-sa-global-demand-layout="' + layout + '"]')
        ?.focus({preventScroll:true});
      return;
    }
    if (target.dataset.saView) {
      const next = target.dataset.saView;
      if (!['teams','runs','review','sources','portable'].includes(next)) return;
      workspaceView = next as typeof workspaceView;
      // A decision staged in another view is no longer an active user intent.
      if (next !== 'review') { globalAcceptance = null; globalRejection = null; }
      render();
      host.querySelector<HTMLButtonElement>('[data-sa-view="' + next + '"]')?.focus({preventScroll:true});
      return;
    }
    if (target.hasAttribute('data-sa-preflight')) {
      if (busy || loading) return;
      const form = host.querySelector<HTMLFormElement>('form[data-sa-form="run"]');
      const chosen = current();
      const objective = form?.querySelector<HTMLTextAreaElement>('textarea[name="objective"]')?.value.trim() ?? '';
      const coordinated = form?.querySelector<HTMLSelectElement>('select[name="mode"]')?.value !== 'direct';
      const isMulti = (chosen?.workerCount ?? 1) > 1;
      if (!chosen || !objective) return;
      if (isMulti && (roleRoster?.orchestrationId !== chosen.id ||
          !roleRoster.workerBotIds.includes(selectedDemandWorkerId))) {
        error = 'Choose a configured Worker for this read-only Demand.';
        render(); return;
      }
      const workerId = isMulti ? selectedDemandWorkerId : chosen.workerBotId;
      const limit = demandAttemptLimit, duration = demandDuration;
      const reviewedGeneration = demandDraftGeneration;
      demandPreflight = null;
      void work(async () => {
        const snapshot = isMulti
          ? await call<ManualPreflight>('superagent_preflight_worker', {
            orchestrationId:chosen.id,objective,workerBotId:workerId,coordinated,
          })
          : await call<ManualPreflight>('superagent_preflight', {
            orchestrationId:chosen.id,objective,coordinated,
          });
        if (snapshot.orchestrationId !== chosen.id ||
            snapshot.policyRevision !== chosen.policyRevision ||
            snapshot.selectedRole !== (coordinated ? 'coordinator' : 'worker') ||
            snapshot.selectedBotId !== (coordinated ? chosen.coordinatorBotId : workerId) ||
            snapshot.allowedTools.length !== 0 || snapshot.allowedSideEffects) {
          demandPreflight = null;
          throw new Error('Native preflight identity, policy or read-only scope changed. Refresh the Team.');
        }
        if (demandDraftGeneration !== reviewedGeneration || selected !== chosen.id ||
            current()?.policyRevision !== chosen.policyRevision || demandAttemptLimit !== limit || demandDuration !== duration) {
          throw new Error('Demand draft or Team changed during native preflight. Review native preflight again.');
        }
        if (!allowsDemandAttemptLimit(snapshot, limit)) {
          throw new Error('Requested attempt limit exceeds the reviewed native Team ceiling or the ceiling is unavailable.');
        }
        demandPreflight = snapshot;
        preflightAttemptLimit = limit;
        preflightDuration = duration;
        preflightObjective = objective;
        preflightMode = coordinated ? 'coordinated' : 'direct';
        preflightWorkerId = workerId;
      });
      return;
    }
    if (target.hasAttribute('data-sa-load-team-usage')) {
      const chosen = current();
      if (chosen) void work(async () => {
        teamUsage = null;
        const result = await call<TeamUsage>('superagent_team_usage', {orchestrationId:chosen.id});
        if (current()?.id !== chosen.id) return;
        const count = (n: number) => Number.isSafeInteger(n) && n >= 0;
        if (!result || result.orchestrationId !== chosen.id ||
            result.policyRevision !== current()?.policyRevision ||
            !count(result.demandCount) ||
            !count(result.assignmentCount) || result.assignmentCount > 1000 ||
            !count(result.observedAssignmentCount) || result.observedAssignmentCount > result.assignmentCount ||
            (result.usage === null ? result.observedAssignmentCount !== 0 :
              !result.usage || ![result.usage.input, result.usage.cacheRead,
                result.usage.cacheWrite, result.usage.output].every(count))) {
          throw new Error('Invalid or stale Team usage; refresh the Team.');
        }
        teamUsage = result;
      });
      return;
    }
    if (target.hasAttribute('data-sa-load-demand-usage') || target.hasAttribute('data-sa-load-attempt-usage')) {
      const ticketId = inspectedTicket, orchestrationId = selected;
      const forAttempt = target.hasAttribute('data-sa-load-attempt-usage');
      const assignmentId = forAttempt ? inspectedAssignmentId : undefined;
      if (ticketId && ticketDetails && (!forAttempt ||
          ticketDetails.assignments.some(item => item.id === assignmentId))) void work(async () => {
        if (forAttempt) attemptUsage = null; else demandUsage = null;
        const result = await call<DemandUsage>('superagent_demand_usage', {
          ticketId, orchestrationId, ...(assignmentId ? {assignmentId} : {}),
        });
        if (inspectedTicket !== ticketId || selected !== orchestrationId ||
            (forAttempt && inspectedAssignmentId !== assignmentId)) return;
        const count = (n: number) => Number.isSafeInteger(n) && n >= 0;
        if (!result || result.ticketId !== ticketId || result.orchestrationId !== orchestrationId ||
            result.ticketRevision !== ticketDetails?.ticket.revision ||
            (result.assignmentId ?? undefined) !== assignmentId ||
            (forAttempt && result.assignmentCount !== 1) ||
            !count(result.assignmentCount) || result.assignmentCount > 1000 ||
            !count(result.observedAssignmentCount) || result.observedAssignmentCount > result.assignmentCount ||
            (result.usage === null ? result.observedAssignmentCount !== 0 :
              !result.usage || ![result.usage.input, result.usage.cacheRead,
                result.usage.cacheWrite, result.usage.output].every(count))) {
          throw new Error('Invalid or stale Demand usage; refresh the Inspector.');
        }
        if (forAttempt) attemptUsage = result; else demandUsage = result;
      });
      return;
    }
    if (target.hasAttribute('data-sa-load-run-graph')) {
      const ticketId = inspectedTicket, teamId = selected;
      if (ticketId && ticketDetails?.ticket.id === ticketId &&
          ticketDetails.ticket.orchestrationId === teamId) {
        const generation = nativeSnapshotGeneration, revision = ticketDetails.ticket.revision;
        const currentRead = () => generation === nativeSnapshotGeneration &&
          selected === teamId && inspectedTicket === ticketId &&
          ticketDetails?.ticket.id === ticketId && ticketDetails.ticket.orchestrationId === teamId &&
          ticketDetails.ticket.revision === revision;
        void work(async () => {
          runGraph = null; runGraphLoaded = false;
          const graph = await call<RunGraph>('superagent_graph',{ticketId}).catch(cause => {
            if (currentRead()) throw cause;
            return null;
          });
          if (!currentRead()) return;
          if (!graph || graph.ticketId !== ticketId || graph.ticketRevision !== revision ||
              !Array.isArray(graph.nodes) || !Array.isArray(graph.edges)) {
            throw new Error('Invalid or stale native Run graph; refresh the Inspector before viewing its graph.');
          }
          runGraph = graph; runGraphLoaded = true;
        }, false, true);
      }
      return;
    }
    if (target.hasAttribute('data-sa-load-linked-activity')) {
      const observation = linkedActivityObservation();
      if (observation) void work(async () => {
        linkedDecisions = []; linkedDecisionsLoaded = false; linkedDecisionsHasMore = false;
        const receipts = await call<SourceDecision[]>('superagent_source_thread_activity',
          {ticketId:observation.ticketId, limit:50}).catch(cause => {
            if (observation.current()) throw cause;
            return null;
          });
        if (!observation.current()) return;
        linkedDecisions = requireLinkedActivityRows(receipts, observation.subjects);
        linkedDecisionsLoaded = true;
        linkedDecisionsHasMore = linkedDecisions.length === 50;
      }, false, true);
      return;
    }
    if (target.hasAttribute('data-sa-load-older-linked-activity')) {
      const observation = linkedActivityObservation();
      const last = linkedDecisions[linkedDecisions.length - 1];
      if (!observation || busy || !linkedDecisionsLoaded || !linkedDecisionsHasMore || !last) return;
      if (!Number.isSafeInteger(last.at) || last.at <= 0 ||
          !isLinkedActivityKey(last.sourceId) || !isLinkedActivityKey(last.deliveryId)) {
        error = 'Invalid native linked activity cursor; reload the inspector.';
        render();
        return;
      }
      void work(async () => {
        const before:LinkedActivityCursor = {
          at:last.at, sourceId:last.sourceId, deliveryId:last.deliveryId,
        };
        const page = await call<LinkedActivityPage>('superagent_source_thread_activity_page', {
          ticketId:observation.ticketId, limit:50, before,
        }).catch(cause => {
          if (observation.current()) throw cause;
          return null;
        });
        if (!observation.current()) return;
        const { rows, hasMore } = requireLinkedActivityPage(page, observation.subjects, linkedDecisions);
        linkedDecisions = [...linkedDecisions,...rows];
        linkedDecisionsHasMore = hasMore;
      }, false, true);
      return;
    }
    if (target.hasAttribute('data-sa-global-accept-cancel')) {
      globalAcceptance = null; render(); return;
    }
    if (target.hasAttribute('data-sa-global-reject-cancel')) {
      globalRejection = null; render(); return;
    }
    if (target.dataset.saGlobalAccept) {
      const row = reviewQueue.find(item => item.id === target.dataset.saGlobalAccept);
      if (!row || row.state !== 'waiting_approval' || busy ||
          (reviewTeamFilter && row.orchestrationId !== reviewTeamFilter)) return;
      void work(async () => {
        await observeReviewInbox(() => call<TicketDetails>('superagent_snapshot',
          {ticketId:row.id, limit:1}), snapshot => {
          if (snapshot.ticket.id !== row.id ||
              snapshot.ticket.orchestrationId !== row.orchestrationId ||
              snapshot.ticket.revision !== row.revision ||
              snapshot.ticket.state !== 'waiting_approval') {
            throw new Error('Native review decision changed; refresh the inbox before accepting.');
          }
          if (!isHumanAcceptanceRecheck(snapshot.finalizationGate)) {
            throw new Error('Native finalization gate blocks human acceptance; inspect the Demand.');
          }
          if (!snapshot.ticket.evidence?.trim()) {
            throw new Error('Native Worker evidence is missing; human acceptance is unavailable.');
          }
          globalRejection = null;
          globalAcceptance = {id:row.id, teamId:row.orchestrationId,
            revision:row.revision, evidence:snapshot.ticket.evidence, filter:reviewTeamFilter};
        });
      }, false, true);
      return;
    }
    if (target.dataset.saGlobalReject) {
      const row = reviewQueue.find(item => item.id === target.dataset.saGlobalReject);
      if (!row || !['waiting_approval','waiting_review'].includes(row.state) || busy ||
          (reviewTeamFilter && row.orchestrationId !== reviewTeamFilter)) return;
      void work(async () => {
        // Index rows are untrusted until an exact native Ticket snapshot agrees.
        await observeReviewInbox(() => call<TicketDetails>('superagent_snapshot',
          {ticketId:row.id, limit:1}), snapshot => {
          if (snapshot.ticket.id !== row.id ||
              snapshot.ticket.orchestrationId !== row.orchestrationId ||
              snapshot.ticket.revision !== row.revision ||
              snapshot.ticket.state !== row.state) {
            throw new Error('Native review decision changed; refresh the inbox before rejecting.');
          }
          globalAcceptance = null;
          globalRejection = {id:row.id, teamId:row.orchestrationId,
            revision:row.revision, evidence:snapshot.ticket.evidence, filter:reviewTeamFilter, state:row.state};
        });
      }, false, true);
      return;
    }
    if (target.hasAttribute('data-sa-load-review-inbox')) {
      void work(async () => {
        globalRejection = null; globalAcceptance = null;
        reviewQueue = []; reviewQueueLoaded = false; reviewQueueHasMore = false;
        await observeReviewInbox(() => fetchReviewPage(reviewTeamFilter), page => {
          reviewQueue = page;
          reviewQueueHasMore = page.length === 200;
          reviewQueueLoaded = true;
        });
      }, false, true);
      return;
    }
    if (target.hasAttribute('data-sa-load-older-reviews')) {
      const last = reviewQueue[reviewQueue.length - 1];
      if (busy || !reviewQueueLoaded || !reviewQueueHasMore || !last) return;
      if (!Number.isSafeInteger(last.updatedAt) || last.updatedAt <= 0 ||
          !/^[A-Za-z0-9_-]{1,128}$/.test(last.id)) {
        error = 'Invalid native review cursor. Refresh the inbox.';
        render();
        return;
      }
      void work(async () => {
        await observeReviewInbox(() => fetchReviewPage(reviewTeamFilter, last), page => {
          reviewQueue = [...reviewQueue, ...page];
          reviewQueueHasMore = page.length === 200;
        });
      }, false, true);
      return;
    }
    if (target.hasAttribute('data-sa-load-all-demands')) {
      void work(async () => {
        allDemands = [];
        allDemandsLoaded = false; allDemandsHasMore = false;
        const loaded = await fetchDemandPage({
          limit:200, orchestrationId:demandTeamFilter || undefined,
          stateFilter:demandStateFilter || undefined,
          searchQuery:demandSearch || undefined,
          projectId:demandProjectFilter || undefined,
        });
        allDemands = loaded;
        allDemandsHasMore = loaded.length === 200;
        allDemandsLoaded = true;
      });
      return;
    }
    if (target.hasAttribute('data-sa-load-older-demands')) {
      const last = allDemands[allDemands.length - 1];
      if (busy || !allDemandsLoaded || !allDemandsHasMore || !last) return;
      if (!Number.isSafeInteger(last.updatedAt) || last.updatedAt <= 0 ||
          !/^[A-Za-z0-9_-]{1,128}$/.test(last.id)) {
        error = 'Invalid native Demand cursor. Refresh the index.';
        render();
        return;
      }
      const team = demandTeamFilter, state = demandStateFilter;
      const project = demandProjectFilter, search = demandSearch, archived = demandArchived;
      void work(async () => {
        const loaded = await fetchDemandPage({
          limit:200, beforeUpdatedAt:last.updatedAt, beforeId:last.id,
          orchestrationId:team || undefined,
          stateFilter:state || undefined,
          searchQuery:search || undefined,
          projectId:project || undefined,
        });
        const descends = (newer:DemandIndex, older:DemandIndex) =>
          older.updatedAt < newer.updatedAt ||
          (older.updatedAt === newer.updatedAt && older.id < newer.id);
        const known = new Set(allDemands.map(item => item.id));
        const pageIds = new Set<string>();
        if (!Array.isArray(loaded) || loaded.length > 200 ||
            loaded.some((item, index) => {
              if (!item || !/^[A-Za-z0-9_-]{1,128}$/.test(item.id) ||
                  !Number.isSafeInteger(item.updatedAt) || item.updatedAt <= 0 ||
                  !descends(index === 0 ? last : loaded[index - 1], item) ||
                  (team && item.orchestrationId !== team) ||
                  !isDemandStateMatch(state, item.state) ||
                  (archived ? item.archived !== true : item.archived === true) ||
                  (project && item.projectId !== project) ||
                  (search && (typeof item.objective !== 'string' ||
                    !nativeCaseFold(item.objective).includes(nativeCaseFold(search)))) ||
                  known.has(item.id) || pageIds.has(item.id)) return true;
              pageIds.add(item.id);
              return false;
            }) ||
            !allDemandsLoaded || allDemands[allDemands.length - 1]?.id !== last.id ||
            allDemands[allDemands.length - 1]?.updatedAt !== last.updatedAt ||
            team !== demandTeamFilter || state !== demandStateFilter ||
            project !== demandProjectFilter || search !== demandSearch ||
            archived !== demandArchived) {
          throw new Error('Native Demand page overlaps, changed scope or is out of order; refresh the index.');
        }
        allDemands = [...allDemands, ...loaded];
        allDemandsHasMore = loaded.length === 200;
      });
      return;
    }
    if (target.dataset.saRetryGlobalDemand) {
      const demand = allDemands.find(item => item.id === target.dataset.saRetryGlobalDemand);
      const team = presets.find(item => item.id === demand?.orchestrationId);
      if (!demand || demand.state !== 'blocked' || !team?.enabled ||
          (team.reviewerCount ?? 0) > 0 || busy) return;
      void work(async () => {
        // The cross-Team board is a read-only index, not a retry grant.
        // Pin the original Ticket identity and revision before user consent.
        const snapshot = await call<TicketDetails>('superagent_snapshot',
          {ticketId:demand.id,limit:1});
        const unchanged = (ticket:Ticket) =>
          ticket.id === demand.id && ticket.orchestrationId === demand.orchestrationId &&
          ticket.revision === demand.revision && ticket.state === 'blocked';
        if (!unchanged(snapshot.ticket) || snapshot.archived === true) {
          throw new Error('Demand changed since the native page was loaded; refresh before retrying.');
        }
        // Never infer the initial role from the list, roster or absence of a
        // paginated Assignment. Older snapshots may omit the projection.
        const pendingRole = snapshot.initialCoordinatorPending;
        const attemptLabel = pendingRole === true ? 'read-only Coordinator attempt'
          : pendingRole === false ? 'read-only Worker attempt'
          : 'read-only Coordinator or Worker attempt';
        ask('Retry blocked Demand ' + demand.id + ' at revision ' + demand.revision +
          '? Native admission rechecks the original role, mandate, project and attempt budget. ' +
          'This explicitly requests the next authorized ' + attemptLabel + ', not an approval.', async () => {
          // Confirmation can remain open while another session changes the Ticket.
          // Native retry itself also rechecks role, mandate, project and lease.
          const fresh = await call<TicketDetails>('superagent_snapshot',
            {ticketId:demand.id,limit:1});
          if (!unchanged(fresh.ticket) || fresh.archived === true ||
              fresh.initialCoordinatorPending !== pendingRole) {
            throw new Error('Demand changed before confirmation; refresh before retrying.');
          }
          let retried:Ticket;
          try {
            retried = await call<Ticket>('superagent_retry',{ticketId:demand.id,expectedRevision:demand.revision});
          } finally {
            // Native retry may persist a blocked launch failure before returning
            // an error. Never leave the prior board controls as if nothing changed.
            await reload();
            const page = await fetchDemandPage({
              limit:200, orchestrationId:demandTeamFilter || undefined,
              stateFilter:demandStateFilter || undefined,
              searchQuery:demandSearch || undefined,
              projectId:demandProjectFilter || undefined,
            });
            allDemands = page; allDemandsLoaded = true;
            allDemandsHasMore = page.length === 200;
          }
          if (!retried || retried.id !== demand.id ||
              retried.orchestrationId !== demand.orchestrationId ||
              retried.revision <= demand.revision) {
            throw new Error('Native retry returned an inconsistent Ticket; inspect its latest state.');
          }
          feedback = 'Native retry admitted for Demand ' + demand.id +
            '. Inspect the native attempt and evidence; completion is not implied.';
        });
      });
      return;
    }

    if (target.dataset.saArchiveGlobalDemand || target.dataset.saRestoreGlobalDemand) {
      const archive = Boolean(target.dataset.saArchiveGlobalDemand);
      const id = target.dataset.saArchiveGlobalDemand ?? target.dataset.saRestoreGlobalDemand;
      const demand = allDemands.find(item => item.id === id);
      if (!demand || busy || Boolean(demand.archived) === archive ||
          !presets.some(item => item.id === demand.orchestrationId)) return;
      void work(async () => {
        const snapshot = await call<TicketDetails>('superagent_snapshot',{
          ticketId:demand.id,limit:1,
        });
        if (snapshot.ticket.id !== demand.id ||
            snapshot.ticket.orchestrationId !== demand.orchestrationId ||
            snapshot.ticket.revision !== demand.revision ||
            snapshot.ticket.state !== demand.state) {
          throw new Error('Demand changed since the native page was loaded; refresh before archive/restore.');
        }
        ask((archive ? 'Delete Demand ' : 'Restore Demand ') + demand.id +
          ' at revision ' + demand.revision +
          '? This only changes visibility; durable Ticket, native chat, receipts and audit are retained. ' +
          'Cancellation does not undo applied Git/file effects.', async () => {
          const updated = await call<Ticket>(archive ?
              'superagent_archive_demand' : 'superagent_restore_demand',{
            ticketId:demand.id,expectedRevision:demand.revision,
          });
          if (!updated || updated.id !== demand.id ||
              updated.orchestrationId !== demand.orchestrationId ||
              updated.revision !== demand.revision + 1) {
            await reload();
            throw new Error('Native archive/restore returned an inconsistent Ticket identity or revision.');
          }
          await reload();
          const page = await fetchDemandPage({
            limit:200, orchestrationId:demandTeamFilter || undefined,
            stateFilter:demandStateFilter || undefined,
            searchQuery:demandSearch || undefined,
            projectId:demandProjectFilter || undefined,
          });
          allDemands = page; allDemandsLoaded = true;
          allDemandsHasMore = page.length === 200;
          feedback = 'Demand visibility changed. Native audit history and effect receipts remain intact.';
        });
      });
      return;
    }
    if (target.dataset.saStopGlobalDemand) {
      const demand = allDemands.find(item => item.id === target.dataset.saStopGlobalDemand);
      if (!demand || busy || !presets.some(item => item.id === demand.orchestrationId)) return;
      void work(async () => {
        // A cross-Team page is an observation, not permission. Re-read the
        // canonical Ticket before asking, and CAS the same revision at Stop.
        const snapshot = await call<TicketDetails>('superagent_snapshot',
          {ticketId:demand.id,limit:1});
        if (snapshot.ticket.id !== demand.id ||
            snapshot.ticket.orchestrationId !== demand.orchestrationId ||
            snapshot.ticket.revision !== demand.revision ||
            snapshot.ticket.state !== demand.state) {
          throw new Error('Demand changed since the native page was loaded; refresh before stopping.');
        }
        if (['completed','failed','stopped','interrupted','inconclusive']
          .includes(snapshot.ticket.state)) return;
        ask('Cancel Demand ' + demand.id + ' at revision ' + demand.revision +
          '? Native revocation stops future work and quarantines pending effects. Applied Git/file changes cannot be undone.', async () => {
          const stopped = await call<Ticket>('superagent_stop',
            {ticketId:demand.id,expectedRevision:snapshot.ticket.revision});
          // The mutating operation is only confirmed by its own native Ticket
          // result. A mismatched reply is not proof that this Demand was stopped.
          if (stopped.id !== demand.id ||
              stopped.orchestrationId !== demand.orchestrationId ||
              stopped.revision !== snapshot.ticket.revision + 1 ||
              stopped.state !== 'stopped') {
            await reload();
            throw new Error('Native Stop returned an inconsistent Ticket identity or revision; inspect the Demand.');
          }
          await reload();
          // Re-read the first page under the *current* filters, rather than
          // showing a stale Stop control or forcing the user to refresh by hand.
          // Never infer settlement from the pre-Stop cross-Team index.
          const loaded = await fetchDemandPage({
            limit:200, orchestrationId:demandTeamFilter || undefined,
            stateFilter:demandStateFilter || undefined,
            searchQuery:demandSearch || undefined,
            projectId:demandProjectFilter || undefined,
          });
          allDemands = loaded;
          allDemandsLoaded = true;
          allDemandsHasMore = loaded.length === 200;
          feedback = 'Demand ' + demand.id + ' stopped by native revocation. Inspect unresolved effects before retry.';
        });
      });
      return;
    }
    if (target.dataset.saOpenDemand) {
      const demand = allDemands.find(item => item.id === target.dataset.saOpenDemand) ??
        reviewQueue.find(item => item.id === target.dataset.saOpenDemand);
      if (!demand || !presets.some(item => item.id === demand.orchestrationId)) return;
      selectDemandTeam(demand.orchestrationId);
      selectedDemandWorkerId = ''; demandPreflight = null;
      workspaceView = 'runs';
      tickets = []; inspectedTicket = ''; ticketDetails = null; threadLinks = [];
      inspectedAssignmentId = ''; roleRoster = null; workerOrder = []; reviewerDraft = []; effectiveTeam = null;
      sourcesLoaded = false; sources = []; decisionSourceId = ''; decisions = [];
      sourceIntegrity = null;
      void work(async () => {
        tickets = await call<Ticket[]>('superagent_tickets',{
          orchestrationId:demand.orchestrationId,limit:50,
        });
        // The global index can include an older Ticket outside the Team's
        // latest-50 page. Resolve it through the native immutable Ticket
        // identity and verify its Team before exposing any approval controls.
        if (!tickets.some(item => item.id === demand.id)) {
          const detail = await call<TicketDetails>('superagent_snapshot',{
            ticketId:demand.id,limit:50,
          });
          if (detail.ticket.orchestrationId !== demand.orchestrationId) {
            throw new Error('Native demand ownership changed; reload the index.');
          }
          tickets = [detail.ticket,...tickets];
        }
        inspectedTicket = demand.id;
        await refreshTicketDetails();
      });
      return;
    }
    if (target.hasAttribute('data-sa-role-load')) {
      const team = current();
      if (team && !busy && !loading) void work(async () => {
        await loadVerifiedRoster(team);
      });
      return;
    }
    if (target.dataset.saMemberActivity) {
      const cfg = current(), botId = target.dataset.saMemberActivity;
      if (!cfg || !effectiveTeam || effectiveTeam.orchestrationId !== cfg.id ||
          effectiveTeam.policyRevision !== cfg.policyRevision ||
          !effectiveTeam.members.some(member => member.botId === botId)) return;
      clearMemberActivity();
      memberActivityTeamId = cfg.id; memberActivityBotId = botId;
      void work(async () => {
        const page = await fetchMemberActivity(cfg.id, botId);
        if (selected !== cfg.id || memberActivityBotId !== botId) return;
        memberActivityItems = page.items;
        memberActivityCounts = {
          assignmentCount: page.assignmentCount,
          demandCount: page.demandCount,
          attentionDemandCount: page.attentionDemandCount,
        };
        memberActivityHasMore = page.hasMore;
        memberActivityCursor = page.nextCursor;
      });
      return;
    }
    if (target.hasAttribute('data-sa-member-clear')) {
      clearMemberActivity(); render(); return;
    }
    if (target.hasAttribute('data-sa-member-older')) {
      const teamId = memberActivityTeamId, botId = memberActivityBotId;
      const before = memberActivityCursor;
      const generation = nativeSnapshotGeneration, anchor = memberActivityAttempt;
      if (!teamId || teamId !== selected || !botId || !memberActivityHasMore || !before) return;
      void work(async () => {
        const page = await fetchMemberActivity(teamId, botId, before,
          memberActivityDemandFilter || undefined, memberActivityAttentionOnly);
        if (generation !== nativeSnapshotGeneration || selected !== teamId ||
            memberActivityTeamId !== teamId || memberActivityBotId !== botId ||
            memberActivityAttempt !== anchor) return;
        if (anchor && !memberActivityAnchorCurrent(anchor)) { clearMemberActivity(); return; }
        const seen = new Set(memberActivityItems.map(item => item.assignmentId));
        if (page.items.some(item => seen.has(item.assignmentId))) {
          throw new Error('Native activity page overlaps already inspected Team history.');
        }
        const items = [...memberActivityItems, ...page.items];
        assertAttemptActivityIdentity(anchor, items, page.hasMore,
          memberActivityDemandFilter, memberActivityAttentionOnly);
        memberActivityItems = items;
        memberActivityCounts = {
          assignmentCount: page.assignmentCount,
          demandCount: page.demandCount,
          attentionDemandCount: page.attentionDemandCount,
        };
        memberActivityHasMore = page.hasMore;
        memberActivityCursor = page.nextCursor;
      });
      return;
    }

    if (target.hasAttribute('data-sa-member-filter-demand') ||
        target.hasAttribute('data-sa-member-refresh') || target.hasAttribute('data-sa-member-attention')) {
      const teamId = memberActivityTeamId, botId = memberActivityBotId;
      const filterDemand = target.hasAttribute('data-sa-member-filter-demand');
      const demandId = filterDemand ? (target.dataset.saMemberFilterDemand || '') : memberActivityDemandFilter;
      const attentionOnly = target.hasAttribute('data-sa-member-attention')
        ? !memberActivityAttentionOnly : memberActivityAttentionOnly;
      const generation = nativeSnapshotGeneration, anchor = memberActivityAttempt;
      if (!teamId || teamId !== selected || !botId ||
          (filterDemand && demandId && !memberActivityItems.some(item => item.ticketId === demandId))) return;
      void work(async () => {
        const page = await fetchMemberActivity(teamId, botId, undefined, demandId || undefined, attentionOnly);
        if (generation !== nativeSnapshotGeneration || selected !== teamId ||
            memberActivityTeamId !== teamId || memberActivityBotId !== botId ||
            memberActivityAttempt !== anchor) return;
        if (anchor && !memberActivityAnchorCurrent(anchor)) { clearMemberActivity(); return; }
        assertAttemptActivityIdentity(anchor, page.items, page.hasMore, demandId, attentionOnly);
        memberActivityDemandFilter = demandId;
        memberActivityAttentionOnly = attentionOnly;
        memberActivityItems = page.items;
        memberActivityCounts = {
          assignmentCount: page.assignmentCount, demandCount: page.demandCount,
          attentionDemandCount: page.attentionDemandCount,
        };
        memberActivityHasMore = page.hasMore;
        memberActivityCursor = page.nextCursor;
      });
      return;
    }

    if (target.dataset.saMemberOpenDemand) {
      const item = memberActivityItems.find(entry =>
        entry.assignmentId === target.dataset.saMemberOpenDemand);
      const cfg = current();
      if (!item || busy || !cfg || cfg.id !== memberActivityTeamId ||
          item.orchestrationId !== cfg.id || item.botId !== memberActivityBotId) return;
      void work(async () => {
        // A historical activity row is not authority to open an unrelated
        // Ticket. Recheck its immutable Team and exact native Assignment.
        const fresh = await call<TicketDetails>('superagent_snapshot', {
          ticketId:item.ticketId,limit:200,
        });
        if (!fresh?.ticket || !fresh.mandate ||
            fresh.ticket.id !== item.ticketId ||
            fresh.ticket.orchestrationId !== item.orchestrationId ||
            !Array.isArray(fresh.assignments) ||
            !fresh.assignments.some(assignment =>
              assignment.id === item.assignmentId &&
              assignment.botId === item.botId &&
              assignment.sessionId === item.sessionId &&
              assignment.attempt === item.attempt)) {
          throw new Error('Native Demand or Assignment identity changed; refresh member activity.');
        }
        const archived = fresh.archived === true;
        const [latest,page,links] = await Promise.all([
          call<Ticket[]>('superagent_tickets', {orchestrationId:item.orchestrationId,limit:50}),
          fetchDemandPage({limit:200,orchestrationId:item.orchestrationId}, archived),
          call<ThreadLink[]>('superagent_source_thread_links',{ticketId:item.ticketId}),
        ]);
        if (!Array.isArray(latest) ||
            latest.some(ticket => ticket.orchestrationId !== item.orchestrationId)) {
          throw new Error('Native Team Ticket list returned foreign records; navigation denied.');
        }
        // Keep the same bounded historical Assignment window on the final read.
        // Do not replace the verified attempt with the ordinary 50-row inspector.
        const verified = await call<TicketDetails>('superagent_snapshot', {
          ticketId:item.ticketId,limit:200,
        });
        if (!verified?.ticket || !verified.mandate ||
            verified.ticket.id !== item.ticketId ||
            verified.ticket.orchestrationId !== item.orchestrationId ||
            verified.ticket.revision !== fresh.ticket.revision ||
            (verified.archived === true) !== archived ||
            !Array.isArray(verified.assignments) ||
            !verified.assignments.some(assignment => assignment.id === item.assignmentId &&
              assignment.botId === item.botId && assignment.sessionId === item.sessionId &&
              assignment.attempt === item.attempt) ||
            page.some(ticket => ticket.id === item.ticketId && ticket.revision !== verified.ticket.revision) ||
            latest.some(ticket => ticket.id === item.ticketId &&
              (archived || ticket.revision !== verified.ticket.revision))) {
          throw new Error('Native Demand visibility or Assignment changed; refresh member activity.');
        }
        if (selected !== item.orchestrationId ||
            memberActivityTeamId !== item.orchestrationId ||
            memberActivityBotId !== item.botId) {
          throw new Error('Team selection changed while opening the Demand; retry from activity.');
        }
        // The selected assignment may be older than the Team's last 50
        // Tickets; inject only its reverified canonical Ticket snapshot.
        tickets = [verified.ticket, ...latest.filter(ticket => ticket.id !== item.ticketId)];
        inspectedTicket = item.ticketId;
        inspectedAssignmentId = item.assignmentId;
        ticketDetails = null; threadLinks = [];
        await refreshTicketDetails({snapshot:verified,links});
        demandArchived = archived;
        demandTeamFilter = item.orchestrationId;
        demandProjectFilter = ''; demandStateFilter = '';
        demandSearch = ''; demandSearchDraft = '';
        allDemands = page; allDemandsLoaded = true; allDemandsHasMore = page.length === 200;
        workspaceView = 'runs';
        effectiveTeam = null; clearMemberActivity();
      });
      return;
    }
    if (target.dataset.saMemberOpenChat) {
      const item = memberActivityItems.find(entry =>
        entry.assignmentId === target.dataset.saMemberOpenChat);
      if (!item || !item.chatAvailable || !openAssignmentChat ||
          !memberActivityTeamId || memberActivityTeamId !== selected ||
          item.orchestrationId !== selected || item.botId !== memberActivityBotId) return;
      void work(async () => {
        // Recheck the native task thread at navigation time. An immutable
        // Assignment alone cannot authorize a remapped bot conversation.
        let link: AssignmentChatLink;
        try {
          link = await call<AssignmentChatLink>(
            'superagent_member_assignment_chat_link', {
              orchestrationId:item.orchestrationId, ticketId:item.ticketId,
              assignmentId:item.assignmentId, botId:item.botId,
            });
          if (!link || selected !== item.orchestrationId ||
              memberActivityTeamId !== item.orchestrationId ||
              memberActivityBotId !== item.botId ||
              link.orchestrationId !== item.orchestrationId ||
              link.ticketId !== item.ticketId ||
              link.assignmentId !== item.assignmentId ||
              link.botId !== item.botId ||
              link.sessionId !== item.sessionId) {
            throw new Error('Native assignment chat identity changed; refresh Team activity before opening chat.');
          }
        } catch (cause) {
          // A rejected native link is no longer an available chat. Preserve
          // the exact historical row and require a new activity observation.
          // Object identity avoids changing a refreshed or different Team row.
          memberActivityItems = memberActivityItems.map(entry =>
            entry === item ? {...entry, chatAvailable:false} : entry);
          throw cause;
        }
        await openAssignmentChat({
          teamId: link.orchestrationId, ticketId: link.ticketId,
          assignmentId: link.assignmentId, botId: link.botId,
          sessionId: link.sessionId,
        });
      });
      return;
    }
    if (target.hasAttribute('data-sa-effective-load')) {
      const cfg=current();
      if (cfg && roleRoster?.orchestrationId===cfg.id) void work(async () => {
        const generation = nativeSnapshotGeneration;
        const snapshot=await call<EffectiveTeam>('superagent_effective_team',
          {orchestrationId:cfg.id});
        if (generation !== nativeSnapshotGeneration || loading ||
            selected !== cfg.id || current()?.policyRevision !== cfg.policyRevision ||
            snapshot.orchestrationId!==cfg.id ||
            snapshot.policyRevision!==cfg.policyRevision) {
          effectiveTeam=null; clearMemberActivity();
          throw new Error('Team policy changed during inspection; reload before using this view.');
        }
        effectiveTeam=snapshot;
      });
      return;
    }
    if (target.dataset.saReviewTeam) {
      if (busy || loading) return;
      const teamId = target.dataset.saReviewTeam;
      if (!presets.some(team => team.id === teamId)) return;
      // A Team shortcut is a read-only navigation request, not an approval.
      // Drop prior Team and decision state before exposing any native controls.
      selectDemandTeam(teamId);
      workspaceView = 'review';
      reviewTeamFilter = teamId;
      globalRejection = null; globalAcceptance = null;
      reviewQueue = []; reviewQueueLoaded = false; reviewQueueHasMore = false;
      tickets = []; inspectedTicket = ''; ticketDetails = null; threadLinks = [];
      inspectedAssignmentId = ''; clearMemberActivity();
      roleRoster = null; workerOrder = []; reviewerDraft = []; effectiveTeam = null;
      sourcesLoaded = false; sources = []; decisionSourceId = ''; decisions = [];
      sourceIntegrity = null; selectedDemandWorkerId = ''; demandPreflight = null;
      render();
      void work(async () => {
        await observeReviewInbox(() => Promise.all([
          call<Ticket[]>('superagent_tickets',{orchestrationId:teamId,limit:50}),
          fetchReviewPage(teamId),
        ]), ([teamTickets, pending]) => {
          if (selected !== teamId || workspaceView !== 'review' || reviewTeamFilter !== teamId) return;
          if (!Array.isArray(teamTickets) || teamTickets.some(ticket =>
              !ticket || ticket.orchestrationId !== teamId ||
              typeof ticket.id !== 'string' || !/^[A-Za-z0-9_-]{1,128}$/.test(ticket.id))) {
            throw new Error('Native Team Ticket list returned foreign or malformed records; review navigation denied.');
          }
          tickets = teamTickets;
          reviewQueue = pending;
          reviewQueueHasMore = pending.length === 200;
          reviewQueueLoaded = true;
        });
      }, false, true).then(() => {
        if (!error && selected === teamId && workspaceView === 'review') {
          host.querySelector<HTMLSelectElement>('[data-sa-review-team-filter]')
            ?.focus({preventScroll:true});
        }
      });
      return;
    }
    if (target.hasAttribute('data-sa-open-runs')) {
      if (busy || loading || !selected || !presets.some(team => team.id === selected)) return;
      const teamId = selected;
      // Team detail navigates to a real native Team-scoped Demand page.
      // Do not reuse another Team's prior query or infer a new admission.
      workspaceView = 'runs';
      demandTeamFilter = teamId; demandProjectFilter = ''; demandStateFilter = '';
      demandSearch = ''; demandSearchDraft = '';
      allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
      render();
      void work(async () => {
        const page = await fetchDemandPage({limit:200, orchestrationId:teamId});
        if (selected !== teamId || workspaceView !== 'runs' || demandTeamFilter !== teamId) return;
        allDemands = page;
        allDemandsHasMore = page.length === 200;
        allDemandsLoaded = true;
      }).then(() => {
        if (!error && selected === teamId && workspaceView === 'runs') {
          host.querySelector<HTMLTextAreaElement>(
            'form[data-sa-form="run"] textarea[name="objective"]',
          )?.focus({preventScroll:true});
        }
      });
      return;
    }
    if (target.dataset.saSelect || target.dataset.saAssignTeam || target.dataset.saAttentionTeam) {
      if (busy || loading) return;
      const next = target.dataset.saSelect ?? target.dataset.saAssignTeam ??
        target.dataset.saAttentionTeam ?? '';
      if (!presets.some(item => item.id === next)) return;
      const assigning = target.hasAttribute('data-sa-assign-team');
      const attentionOnly = target.hasAttribute('data-sa-attention-team');
      const loadScopedDemands = assigning || attentionOnly;
      workspaceView = loadScopedDemands ? 'runs' : 'teams';
      if (loadScopedDemands) {
        // Choose this Team's durable Demand scope; never infer admission.
        demandTeamFilter = next; demandProjectFilter = '';
        demandStateFilter = attentionOnly ? 'needs_attention' : '';
        demandSearch = ''; demandSearchDraft = '';
        allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
      }
      const focusObjective = () => {
        if (assigning && !error && selected === next && workspaceView === 'runs') {
          host.querySelector<HTMLTextAreaElement>(
            'form[data-sa-form="run"] textarea[name="objective"]')?.focus();
        }
      };
      const loadTeamDemands = async () => {
        const loaded = await fetchDemandPage({
          limit:200,orchestrationId:next,
          stateFilter:attentionOnly ? 'needs_attention' : undefined,
        });
        if (selected !== next || demandTeamFilter !== next) return;
        allDemands = loaded; allDemandsHasMore = loaded.length === 200;
        allDemandsLoaded = true;
      };
      if (selected === next) {
        if (loadScopedDemands) void work(loadTeamDemands).then(focusObjective);
        else render();
        return;
      }
      selectDemandTeam(next);
      clearMemberActivity();
      selectedDemandWorkerId = ''; demandPreflight = null;
      tickets = [];
      inspectedTicket = ''; ticketDetails = null; threadLinks = [];
      inspectedAssignmentId = ''; roleRoster = null; workerOrder = []; reviewerDraft = []; effectiveTeam = null;
      sourcesLoaded = false; sources = []; decisionSourceId = ''; decisions = [];
      sourceIntegrity = null;
      void work(async () => {
        tickets = await call<Ticket[]>('superagent_tickets',{ orchestrationId:next, limit:50 });
        if (loadScopedDemands) await loadTeamDemands();
      }).then(focusObjective);
      return;
    }
    if (target.dataset.saEnable) {
      const c = presets.find(item => item.id === target.dataset.saEnable);
      if (!c || busy || loading || !Number.isSafeInteger(c.policyRevision) ||
          teamActivationBlocker(c)) return;
      const requestedEnabled = !c.enabled;
      ask(requestedEnabled
        ? 'Enable manual mode for ' + c.name +
          '? Native admission still checks every Demand; this grants no tools or automatic tasks.'
        : 'Disable Team ' + c.name +
          '? Native Off revokes active mandates and quarantines unresolved effects. ' +
          'Already applied external changes cannot be undone.', async () => {
        // The directory and inspector share one revision-guarded local action.
        // A stale confirmation cannot authorize a different policy revision.
        const updated = await call<Config>('superagent_set_enabled', {
          orchestrationId:c.id, expectedRevision:c.policyRevision, enabled:requestedEnabled,
        });
        if (!updated || updated.id !== c.id ||
            updated.enabled !== requestedEnabled ||
            updated.policyRevision !== c.policyRevision + 1) {
          await reload();
          throw new Error('Native Team status response was inconsistent. Refresh before retrying.');
        }
        await reload();
        const persisted = presets.find(item => item.id === c.id);
        if (!persisted || persisted.enabled !== requestedEnabled ||
            persisted.policyRevision !== updated.policyRevision) {
          throw new Error('Native Team status change could not be verified after reload. Inspect the Team before retrying.');
        }
        feedback = requestedEnabled
          ? 'Manual Team enabled. No grant or task was started.'
          : 'Team disabled. Native mandates were revoked; verify any unresolved external effects.';
      });
      return;
    }
    if (target.dataset.saDelete) {
      const c = presets.find(item => item.id === target.dataset.saDelete);
      if (c) ask('Delete unused preset ' + c.name + '? Ticket history cannot be deleted.', async () => {
        await call('superagent_delete',{ orchestrationId:c.id, expectedRevision:c.policyRevision });
        selectDemandTeam('');
        selectedDemandWorkerId = ''; demandPreflight = null;
        await reload();
      });
      return;
    }
    if (target.hasAttribute('data-sa-load-sources')) {
      const teamId = selected, generation = nativeSnapshotGeneration;
      if (teamId) void work(async () => {
        const currentRead = () => generation === nativeSnapshotGeneration && selected === teamId;
        try {
          const loaded = await call<EventSource[]>('superagent_source_list',{orchestrationId:teamId});
          if (!currentRead()) return;
          sources = verifySourceList(loaded,teamId);
          sourcesLoaded = true;
        } catch (cause) {
          if (currentRead()) throw cause;
        }
      });
      return;
    }
    if (target.dataset.saSourceMode) {
      const src = sources.find(item => item.id === target.dataset.saSourceMode);
      const mode = target.dataset.saNextMode;
      if (src && (mode === 'off' || mode === 'observe'))
        ask('Set this source to ' + mode + '? This never launches tasks.',async () => {
          await call('superagent_source_set_mode',
            {sourceId:src.id,expectedRevision:src.policyRevision,mode});
          await reload();
        });
      return;
    }
    if (target.dataset.saSourceCheckRun) {
      const selected = sources.find(item => item.id === target.dataset.saSourceCheckRun);
      const input = target.closest('li')?.querySelector<HTMLInputElement>('[data-sa-check-run-id]');
      const raw = input?.value.trim() || '';
      if (!selected || selected.mode !== 'observe' || selected.eventKind !== 'check_run.completed') return;
      const runId = Number(raw);
      if (!/^[1-9][0-9]{0,15}$/.test(raw) || !Number.isSafeInteger(runId)) {
        feedback = 'Enter a positive, bounded Check Run ID from the configured repository.';
        render();
        return;
      }
      void work(async () => {
        const receipt = await call<{decision:string;duplicate:boolean}>(
          'superagent_source_observe_check_run', {sourceId:selected.id,checkRunId:runId});
        feedback = 'Authenticated Checks API: ' + receipt.decision +
          (receipt.duplicate ? ' (duplicate)' : '') +
          '. Context receipt only; no task, approval or external effect started.';
        await reload();
      });
      return;
    }
    if (target.hasAttribute('data-sa-source-poll-team')) {
      const teamId = selected;
      if (!teamId || !sourcesLoaded ||
          !sources.some(src => src.mode === 'observe')) return;
      void work(async () => {
        const summary = await call<{
          orchestrationId:string; observationalOnly:boolean; skippedOff:number; skippedCheckRuns:number;
          observed:Array<{scanned:number;recorded:number;duplicates:number;selfIgnored:number;pagesFetched:number}>;
          observedChecks?:Array<{observed:number;duplicates:number;pendingSkipped:number;historicalSkipped:number;observationalOnly:boolean;authorizationIssued:boolean;councilApproved:boolean}>;
        }>('superagent_source_poll_team_authenticated', {orchestrationId:teamId});
        if (summary.orchestrationId !== teamId || !summary.observationalOnly ||
            !Array.isArray(summary.observed)) {
          throw new Error('Native Team Observe response does not match the selected Team.');
        }
        const counts = summary.observed.reduce((tot, item) => {
          tot.scanned += item.scanned;
          tot.recorded += item.recorded;
          tot.duplicates += item.duplicates;
          tot.selfIgnored += item.selfIgnored;
          tot.pagesFetched += item.pagesFetched;
          return tot;
        }, {scanned:0,recorded:0,duplicates:0,selfIgnored:0,pagesFetched:0});
        const checks = summary.observedChecks ?? [];
        if (!Array.isArray(checks) || checks.some(item => !item.observationalOnly ||
            item.authorizationIssued !== false || item.councilApproved !== false ||
            ![item.observed,item.duplicates,item.pendingSkipped,item.historicalSkipped]
              .every(value => Number.isSafeInteger(value) && value >= 0))) {
          throw new Error('Native linked PR Checks response is not an observational receipt.');
        }
        const checkCounts = checks.reduce((tot,item) => ({
          observed:tot.observed+item.observed,duplicates:tot.duplicates+item.duplicates,
          pending:tot.pending+item.pendingSkipped,historical:tot.historical+item.historicalSkipped,
        }),{observed:0,duplicates:0,pending:0,historical:0});
        const checkFeedback = checks.length ? checks.length + ' linked PR(s): ' +
          checkCounts.observed + ' checks recorded, ' + checkCounts.duplicates + ' duplicate, ' +
          checkCounts.pending + ' pending skipped, ' + checkCounts.historical + ' historical skipped. ' : '';
        feedback = 'Authenticated Team Observe: ' + summary.observed.length + ' source(s), ' +
          counts.scanned + ' scanned across ' + counts.pagesFetched + ' page(s), ' +
          counts.recorded + ' recorded, ' + counts.duplicates + ' duplicate, ' +
          counts.selfIgnored + ' self-authored ignored. ' +
          checkFeedback + summary.skippedOff + ' Off and ' + summary.skippedCheckRuns +
          ' Check Run source(s) skipped. No tasks or effects started.';
        await reload();
      });
      return;
    }
    if (target.dataset.saSourcePoll) {
      const currentSource = sources.find(item => item.id === target.dataset.saSourcePoll);
      if (currentSource?.mode === 'observe') void work(async () => {
        const summary = await call<{
          scanned:number;recorded:number;duplicates:number;selfIgnored:number;pagesFetched:number
        }>('superagent_source_poll_authenticated', {sourceId:currentSource.id});
        feedback = 'Authenticated bounded poll: ' + summary.scanned + ' scanned across ' +
          summary.pagesFetched + ' page(s), ' + summary.recorded + ' recorded, ' +
          summary.selfIgnored + ' self-authored ignored, ' + summary.duplicates +
          ' duplicate. No tasks or effects started. This is not a gap-free subscription.';
        await reload();
      });
      return;
    }
    if (target.dataset.saSourceHealth) {
      const sourceId = target.dataset.saSourceHealth;
      const source = sources.find(item => item.id === sourceId && item.orchestrationId === selected);
      const generation = nativeSnapshotGeneration;
      if (source) void work(async () => {
        const currentRead = () => generation === nativeSnapshotGeneration &&
          selected === source.orchestrationId && sources.includes(source);
        sourceIntegrity = null;
        // A different health context cannot replace the quarantine evidence
        // used by the currently displayed source's Demand staging controls.
        if (decisionSourceId && decisionSourceId !== sourceId) {
          decisionSourceId = ''; decisions = [];
        }
        try {
          const diagnosis = await call<SourceIntegrity>('superagent_source_integrity', {sourceId});
          if (!currentRead()) return;
          if (!diagnosis || diagnosis.sourceId !== sourceId || diagnosis.repository !== source.repository ||
              diagnosis.mode !== source.mode || diagnosis.policyRevision !== source.policyRevision ||
              diagnosis.observationalOnly !== true) {
            throw new Error('Native source integrity identity does not match the selected source policy. Refresh before acting.');
          }
          sourceIntegrity = diagnosis;
        } catch (cause) {
          if (!currentRead()) return;
          if (decisionSourceId === sourceId) { decisionSourceId = ''; decisions = []; }
          throw cause;
        }
      });
      return;
    }
    if (target.dataset.saSourceLinkedDemand) {
      const source = sources.find(item => item.id === decisionSourceId);
      const receipt = decisions.find(item => item.deliveryId === target.dataset.saSourceLinkedDemand &&
        item.sourceId === decisionSourceId && item.decision === 'observed_permitted');
      const ticketId = receipt?.linkedTicketId;
      if (busy || !source || source.orchestrationId !== selected || !receipt ||
          typeof ticketId !== 'string' || !/^[A-Za-z0-9_-]{1,128}$/.test(ticketId)) return;
      const teamId = selected, generation = nativeSnapshotGeneration;
      const verifyLink = async () => {
        const rows = await call<SourceDecision[]>('superagent_source_decisions',
          {sourceId:source.id,limit:50});
        if (generation !== nativeSnapshotGeneration || selected !== teamId ||
            decisionSourceId !== source.id || !Array.isArray(rows) ||
            !rows.some(row => row.sourceId === source.id && row.deliveryId === receipt.deliveryId &&
              row.subjectKey === receipt.subjectKey && row.eventKind === receipt.eventKind &&
              row.policyRevision === receipt.policyRevision && row.decision === 'observed_permitted' &&
              row.linkedTicketId === ticketId)) {
          throw new Error('Native source link changed; refresh source decisions before opening the Demand.');
        }
        return verifySourceDecisions(rows,source.id);
      };
      void work(async () => {
        // A decision directory row is context, not authority. Recheck the
        // exact native link and Team, including historical or archived Tickets.
        await verifyLink();
        const [snapshot,links] = await Promise.all([
          call<TicketDetails>('superagent_snapshot',{ticketId,limit:50}),
          call<ThreadLink[]>('superagent_source_thread_links',{ticketId}),
        ]);
        if (!snapshot?.ticket || snapshot.ticket.id !== ticketId ||
            snapshot.ticket.orchestrationId !== teamId || !Array.isArray(links) ||
            links.some(link => link.ticketId !== ticketId)) {
          throw new Error('Native linked Demand identity changed; navigation denied.');
        }
        decisions = await verifyLink();
        tickets = [snapshot.ticket,...tickets.filter(item => item.id !== ticketId)];
        inspectedTicket = ticketId; inspectedAssignmentId = '';
        await refreshTicketDetails({snapshot,links});
        workspaceView = 'runs';
        effectiveTeam = null; clearMemberActivity();
      });
      return;
    }
    if (target.dataset.saSourceDecisions) {
      const id = target.dataset.saSourceDecisions;
      const source = sources.find(item => item.id === id && item.orchestrationId === selected);
      const generation = nativeSnapshotGeneration;
      if (source) void work(async () => {
        const currentRead = () => generation === nativeSnapshotGeneration &&
          selected === source.orchestrationId && sources.includes(source);
        decisionSourceId = ''; decisions = [];
        try {
          const loaded = await call<SourceDecision[]>('superagent_source_decisions',
            {sourceId:id,limit:50});
          if (!currentRead()) return;
          decisions = verifySourceDecisions(loaded,id); decisionSourceId = id;
          const team = current();
          if (team && (team.workerCount ?? 0) > 1 && team.reviewerCount === 0 &&
              source.mode === 'observe' && isDemandIntakeKind(source.eventKind)) {
            await loadVerifiedRoster(team);
          }
        } catch (cause) {
          if (currentRead()) throw cause;
        }
      });
      return;
    }
    if (target.dataset.saInspectRecovery) {
      const ticket = tickets.find(item=>item.id === target.dataset.saInspectRecovery);
      if (!ticket || ticket.orchestrationId !== selected || busy) return;
      const generation = nativeSnapshotGeneration;
      recoveryInspection = null;
      void work(async () => {
        // Recovery status can change without advancing the Ticket revision.
        // A native refresh retires this observation, including its errors.
        const result = await call<RecoveryInspection>('superagent_recovery_status', {
          ticketId:ticket.id, orchestrationId:ticket.orchestrationId, expectedRevision:ticket.revision,
        }).catch(cause => {
          if (generation === nativeSnapshotGeneration) throw cause;
          return null;
        });
        if (generation !== nativeSnapshotGeneration) return;
        if (!result || result.ticketId !== ticket.id || result.orchestrationId !== selected ||
            result.orchestrationId !== ticket.orchestrationId || result.revision !== ticket.revision ||
            result.state !== ticket.state ||
            !tickets.some(item=>item.id === ticket.id && item.revision === ticket.revision) ||
            (result.action !== null && !Object.prototype.hasOwnProperty.call(recoveryActionLabels,result.action)) ||
            result.recovery?.observationalOnly !== true || result.recovery.automaticReplayAllowed !== false) {
          throw new Error('Native assignment recovery identity changed; refresh before acting.');
        }
        recoveryInspection = result;
      }, false, true);
      return;
    }
    if (target.dataset.saQuarantineAssignment) {
      const observed = recoveryInspection;
      const ticket = tickets.find(item=>item.id === target.dataset.saQuarantineAssignment);
      if (!observed?.action || !ticket || busy || observed.ticketId !== ticket.id ||
          observed.orchestrationId !== selected || observed.orchestrationId !== ticket.orchestrationId ||
          observed.revision !== ticket.revision || observed.state !== ticket.state) return;
      const action = observed.action;
      ask('Quarantine native assignment fault for Demand ' + ticket.id + ' at revision ' +
        ticket.revision + '? This revokes durable authority and marks pending effects uncertain; it does not verify provider stop, remote result or authorize replay.', async () => {
        if (recoveryInspection !== observed || selected !== ticket.orchestrationId ||
            !tickets.some(item=>item.id === ticket.id && item.revision === ticket.revision)) {
          throw new Error('Native assignment recovery selection changed; inspect again.');
        }
        // If IPC acknowledgement is lost, require fresh native inspection.
        recoveryInspection = null;
        const result = await call<{
          ticketId:string;orchestrationId:string;revision:number;state:string;action:RecoveryAction;
          providerStoppedByCommand:boolean;liveProviderState:string;externalEffectReplayAllowed:boolean;
          quarantinedAssignments:number;pendingEffectsMarkedUncertain:number;
        }>('superagent_quarantine_assignment_fault', {
          ticketId:ticket.id,orchestrationId:ticket.orchestrationId,expectedRevision:ticket.revision,action,
        }).catch(cause => {
          throw new Error('Native recovery outcome not acknowledged; refresh before retrying. ' +
            (cause instanceof Error ? cause.message : String(cause)));
        });
        const expectedState = action === 'terminal_orphan' ? ticket.state : 'interrupted';
        if (!result || result.ticketId !== ticket.id || result.orchestrationId !== ticket.orchestrationId ||
            result.revision !== ticket.revision + 1 || result.state !== expectedState || result.action !== action ||
            result.providerStoppedByCommand !== false || result.liveProviderState !== 'unknown' ||
            result.externalEffectReplayAllowed !== false ||
            !Number.isSafeInteger(result.quarantinedAssignments) || result.quarantinedAssignments < 0 ||
            !Number.isSafeInteger(result.pendingEffectsMarkedUncertain) || result.pendingEffectsMarkedUncertain < 0) {
          throw new Error('Native recovery acknowledgement is inconsistent; refresh before retrying.');
        }
        if (inspectedTicket === ticket.id) {
          inspectedTicket = ''; ticketDetails = null; inspectedAssignmentId = '';
        }
        await reload();
        feedback = 'Native assignment fault quarantined. Verify live provider state and reconcile any uncertain effects independently; no replay authorized.';
      }, () => Array.from(host.querySelectorAll<HTMLElement>('[data-sa-quarantine-assignment]'))
        .find(button => button.dataset.saQuarantineAssignment === ticket.id) ?? null);
      return;
    }
    if (target.hasAttribute('data-sa-refresh')) { void work(reload); return; }
    if (target.hasAttribute('data-sa-load-effect-receipts') ||
        target.hasAttribute('data-sa-load-unresolved-effects')) {
      const unresolvedOnly = target.hasAttribute('data-sa-load-unresolved-effects');
      void work(() => loadEffectReceiptPage(unresolvedOnly), false, true);
      return;
    }
    if (target.hasAttribute('data-sa-older-effects')) {
      const page = effectPage;
      if (page?.nextCursor && page.ticketId === inspectedTicket) {
        const cursor = page.nextCursor;
        void work(() => loadEffectReceiptPage(page.filter === 'unresolved', cursor), false, true);
      }
      return;
    }
    if (target.dataset.saQuarantineEffect) {
      const detail = ticketDetails;
      const ticketId = inspectedTicket;
      const receipt = effectReceipts.find(item =>
        item.effectKey === target.dataset.saQuarantineEffect && item.state === 'pending');
      if (!detail || detail.ticket.id !== ticketId || detail.ticket.orchestrationId !== selected ||
          !effectReceiptsLoaded || !receipt || !/^[a-f0-9]{64}$/.test(receipt.payloadSha256) ||
          !/^[A-Za-z0-9_.:-]{1,128}$/.test(receipt.effectKey) || busy) return;
      const revision = detail.ticket.revision;
      ask('Mark pending effect ' + receipt.effectKey + ' as uncertain at Ticket revision ' + revision +
        '? This only quarantines the local receipt. It does not stop a provider, verify its result, or authorize replay. Verify the live host and reconcile independently.', async () => {
        if (ticketDetails !== detail || inspectedTicket !== ticketId ||
            selected !== detail.ticket.orchestrationId || !effectReceipts.includes(receipt)) {
          throw new Error('Demand or receipt changed before quarantine confirmation.');
        }
        // An IPC failure can happen after the native transaction commits.
        // Invalidate the old pending projection before invoking the command.
        // Only a fresh native read may expose a further quarantine action.
        effectReceipts = []; effectReceiptsLoaded = false; effectPage = null;
        const result = await call<{
          ticketId:string; ticketRevision:number; effectKey:string; payloadSha256:string;
          state:string; changed:boolean; remoteResultVerified:boolean; providerDispatchedByCommand:boolean;
          providerStoppedByCommand:boolean; externalEffectReplayAllowed:boolean;
          requiresIndependentRemoteReconciliation:boolean; requiresLiveHostVerification:boolean;
        }>('superagent_quarantine_pending_effect', {
          ticketId, expectedRevision:revision, effectKey:receipt.effectKey,
          payloadSha256:receipt.payloadSha256,
        }).catch(cause => {
          throw new Error('Native quarantine outcome was not acknowledged; refresh the Demand and inspect receipts before retrying. ' +
            (cause instanceof Error ? cause.message : String(cause)));
        });
        if (!result || result.ticketId !== ticketId || result.ticketRevision !== revision ||
            result.effectKey !== receipt.effectKey || result.payloadSha256 !== receipt.payloadSha256 ||
            result.state !== 'uncertain' || typeof result.changed !== 'boolean' ||
            typeof result.requiresLiveHostVerification !== 'boolean' || result.remoteResultVerified !== false ||
            result.providerDispatchedByCommand !== false || result.providerStoppedByCommand !== false ||
            result.externalEffectReplayAllowed !== false ||
            result.requiresIndependentRemoteReconciliation !== true) {
          effectReceipts = []; effectReceiptsLoaded = false; effectPage = null;
          throw new Error('Native quarantine acknowledgement is inconsistent; inspect receipts again.');
        }
        await refreshTicketDetails();
        if (inspectedTicket === ticketId && ticketDetails?.ticket.id === ticketId) {
          await loadEffectReceiptPage(false);
        }
        feedback = 'Native receipt quarantined as uncertain. No provider stop or remote outcome was verified; independent reconciliation is required.';
      }, () => Array.from(host.querySelectorAll<HTMLElement>('[data-sa-quarantine-effect]'))
        .find(button => button.dataset.saQuarantineEffect === receipt.effectKey) ?? null);
      return;
    }
    if (target.hasAttribute('data-sa-close-details')) {
      inspectedTicket = ''; ticketDetails = null; inspectedAssignmentId = '';
      render(); return;
    }
    if (target.hasAttribute('data-sa-close-assignment')) {
      inspectedAssignmentId = ''; render(); return;
    }
    if (target.dataset.saGraphInspectAssignment) {
      const assignmentId = target.dataset.saGraphInspectAssignment;
      // Graph data is a projection, never permission. Only navigate to an
      // attempt confirmed by this Ticket's same-revision native snapshot.
      const snapshot = ticketDetails;
      const node = runGraph?.nodes.find(item =>
        item.kind === 'assignment' && item.id === 'assignment:' + assignmentId);
      const assignment = snapshot?.assignments.find(item => item.id === assignmentId);
      if (!runGraphLoaded || !snapshot || !assignment || !node || !runGraph ||
          runGraph.ticketId !== inspectedTicket ||
          runGraph.ticketRevision !== snapshot.ticket.revision ||
          snapshot.ticket.id !== inspectedTicket ||
          node.botId !== assignment.botId || node.attempt !== assignment.attempt) return;
      inspectedAssignmentId = assignmentId;
      render();
      host.querySelector<HTMLElement>('.sa-assignment-inspector')?.focus({preventScroll:true});
      return;
    }
    if (target.dataset.saAttemptMemberActivity) {
      const snapshot = ticketDetails;
      const assignment = snapshot?.assignments.find(item =>
        item.id === target.dataset.saAttemptMemberActivity);
      if (busy || loading || !snapshot || !assignment || !assignment.botId || !assignment.sessionId) return;
      const anchor: AttemptActivityAnchor = {
        teamId: snapshot.ticket.orchestrationId, ticketId: snapshot.ticket.id,
        ticketRevision: snapshot.ticket.revision, assignmentId: assignment.id,
        botId: assignment.botId, sessionId: assignment.sessionId, attempt: assignment.attempt,
      };
      if (!memberActivityAnchorCurrent(anchor)) return;
      const generation = nativeSnapshotGeneration;
      clearMemberActivity();
      void work(async () => {
        // Native history supports removed members as well as the current roster.
        // Query the exact original Team, bot and Demand, never ambient bot history.
        const page = await fetchMemberActivity(anchor.teamId, anchor.botId, undefined, anchor.ticketId);
        if (generation !== nativeSnapshotGeneration || !memberActivityAnchorCurrent(anchor)) return;
        // An old attempt may be on a later page; do not substitute another
        // session when the selected assignment is present or history is complete.
        assertAttemptActivityIdentity(anchor, page.items, page.hasMore, anchor.ticketId, false);
        memberActivityAttempt = anchor;
        memberActivityTeamId = anchor.teamId; memberActivityBotId = anchor.botId;
        memberActivityDemandFilter = anchor.ticketId;
        memberActivityItems = page.items;
        memberActivityCounts = {
          assignmentCount: page.assignmentCount, demandCount: page.demandCount,
          attentionDemandCount: page.attentionDemandCount,
        };
        memberActivityHasMore = page.hasMore; memberActivityCursor = page.nextCursor;
      }).then(() => {
        if (memberActivityAttempt === anchor && memberActivityAnchorCurrent(anchor)) {
          host.querySelector<HTMLElement>('[aria-label="Team member activity"]')?.focus();
        }
      });
      return;
    }
    if (target.dataset.saOpenAssignmentChat) {
      // Navigation is only offered for a currently selected, native Ticket-bound
      // assignment. The host independently rechecks the native bot thread.
      const snapshot = ticketDetails;
      const assignment = snapshot?.assignments.find(item =>
        item.id === target.dataset.saOpenAssignmentChat);
      if (!openAssignmentChat || !snapshot || snapshot.ticket.id !== inspectedTicket ||
          snapshot.ticket.orchestrationId !== selected || !assignment ||
          assignment.id !== inspectedAssignmentId || !assignment.botId ||
          !assignment.sessionId) return;
      void work(() => openAssignmentChat({
        teamId: selected, ticketId: snapshot.ticket.id,
        assignmentId: assignment.id, botId: assignment.botId,
        sessionId: assignment.sessionId,
      }));
      return;
    }
    if (target.dataset.saInspectAssignment) {
      if (ticketDetails?.ticket.id !== inspectedTicket ||
          !ticketDetails.assignments.some(item => item.id === target.dataset.saInspectAssignment)) return;
      inspectedAssignmentId = inspectedAssignmentId === target.dataset.saInspectAssignment
        ? '' : target.dataset.saInspectAssignment;
      render();
      return;
    }
    if (target.dataset.saInspectTicket) {
      const id = target.dataset.saInspectTicket;
      if (inspectedTicket === id) {
        inspectedTicket = ''; ticketDetails = null; inspectedAssignmentId = '';
        render();
      } else {
        inspectedTicket = id; ticketDetails = null; inspectedAssignmentId = '';
        void work(refreshTicketDetails, false, true);
      }
      return;
    }
    if (target.hasAttribute('data-sa-export')) {
      void work(async () => {
        importText = JSON.stringify(await call<unknown>('superagent_manifest_export'),null,2);
        preview = null; inspected = null;
      }); return;
    }
    if (target.hasAttribute('data-sa-preview')) {
      void work(async () => {
        const reviewedText = importText;
        const document = JSON.parse(reviewedText);
        const verified = await call<Preview>('superagent_manifest_preview',{ document });
        // The textarea stays editable during native preflight. A late result
        // must not resurrect confirmation for a superseded document.
        if (importText !== reviewedText) {
          inspected = null; preview = null;
          throw new Error('Manifest changed during preview; preview again before importing.');
        }
        if (!verified.importedPresetsDisabled || !/^[a-f0-9]{64}$/.test(verified.reviewDigest)) {
          throw new Error('Native preview did not verify a disabled-only configuration and review digest.');
        }
        inspected = document; preview = verified;
      }); return;
    }
    if (target.hasAttribute('data-sa-import') && inspected) {
      const document = inspected, reviewedText = importText;
      ask('Import these configurations, disabled, without changing existing bots?', async () => {
        // Editing the textarea after preview invalidates an already open
        // confirmation. Never submit a document the user did not review.
        if (inspected !== document || !preview || importText !== reviewedText)
          throw new Error('Manifest changed since preview; preview again before importing.');
        const reviewDigest = preview.reviewDigest;
        const result = await call<ImportResult>('superagent_manifest_import',{
          document, confirmed:true, reviewDigest,
        });
        preview = null; inspected = null; await reload();
        feedback = result.created.length + ' presets imported; ' + result.unchanged.length +
          ' unchanged.' + (result.backupPath ? ' Recovery snapshot: ' + result.backupPath : '');
      }); return;
    }
    if (target.hasAttribute('data-sa-cancel-dispatch')) {
      const detail=ticketDetails, request=detail?.pendingDispatch;
      if (!detail || !request || request.state!=='pending' || request.ticketId!==detail.ticket.id ||
          inspectedTicket!==detail.ticket.id || selected!==detail.ticket.orchestrationId) return;
      ask('Cancel this pending dispatch authorization? No admitted Assignment will be stopped.',async()=>{
        if (ticketDetails!==detail || inspectedTicket!==request.ticketId ||
            selected!==detail.ticket.orchestrationId) {
          throw new Error('Demand changed before dispatch cancellation. Refresh before acting.');
        }
        const receipt=await call<PendingDispatch>('superagent_cancel_dispatch_request',{
          ticketId:request.ticketId,expectedRevision:request.expectedRevision,requestKey:request.requestKey,
        });
        if (receipt.id!==request.id || receipt.ticketId!==request.ticketId ||
            receipt.expectedRevision!==request.expectedRevision || receipt.requestKey!==request.requestKey ||
            receipt.state!=='rejected') {
          throw new Error('Native dispatch cancellation acknowledgement is inconsistent.');
        }
        await refreshTicketDetails();
        feedback='Pending dispatch cancelled or already rejected. Native Demand history is preserved.';
      }, () => ticketDetails===detail && inspectedTicket===request.ticketId
        ? host.querySelector<HTMLElement>('[data-sa-cancel-dispatch]') : null);
      return;
    }
    if (target.hasAttribute('data-sa-dispatch-reviewed-plan')) {
      const detail=ticketDetails;
      if (!detail || detail.ticket.id!==inspectedTicket ||
          detail.ticket.orchestrationId!==selected || !['queued','blocked'].includes(detail.ticket.state) ||
          detail.pendingDispatch || detail.truncatedWorkItems || !detail.workItems?.some(item=>item.state==='planned' && (!item.assignmentId || detail.ticket.state==='blocked'))) return;
      const ticketId=detail.ticket.id, revision=detail.ticket.revision;
      const continueOnFailure=target.hasAttribute('data-sa-continue-on-failure');
      const retryItemId=target.dataset.saRetryWorkItem;
      const retryItem=retryItemId ? detail.workItems?.find(item=>item.id===retryItemId) : undefined;
      if (retryItemId && (detail.ticket.state!=='blocked' || continueOnFailure ||
          detail.initialCoordinatorPending===true ||
          retryItem?.state!=='planned' || retryItem.ticketId!==ticketId ||
          !retryItem.assignmentId || !/^[A-Za-z0-9_-]{1,128}$/.test(retryItem.assignmentId) ||
          !['failed','finished'].includes(retryItem.assignmentState ?? '') ||
          detail.workItems?.filter(item=>item.id===retryItemId).length!==1)) return;
      const retryAssignmentId=retryItem?.assignmentId ?? undefined;
      if (!pendingDesktopPlan || pendingDesktopPlan.ticketId!==ticketId || pendingDesktopPlan.revision!==revision ||
          pendingDesktopPlan.continueOnFailure!==continueOnFailure ||
          pendingDesktopPlan.retryAssignmentId!==retryAssignmentId) {
        pendingDesktopPlan={ticketId,revision,key:crypto.randomUUID(),continueOnFailure,retryAssignmentId};
      }
      const pending=pendingDesktopPlan;
      const confirmation=retryAssignmentId
        ? 'Retry the selected WorkItem "'+retryItem?.summary+'" at revision '+revision+
          '? Only its exact previous native attempt is authorized. After human acceptance, the reviewed plan can continue with new ready items. A failure requires fresh authorization. Each result still requires human acceptance. No write grant or Council verdict is issued.'
        : 'Authorize sequential read-only dispatch of the reviewed WorkItem plan at revision '+revision+
          '? This explicitly authorizes retry of a blocked ready item, if selected by native policy. Each result still requires human acceptance. No write grant or Council verdict is issued.'+
          (continueOnFailure ? ' After a settled provider failure, permit only previously unattempted independent WorkItems. Failed items are never automatically retried or accepted.' : '');
      ask(confirmation,async()=>{
        if (pendingDesktopPlan!==pending || ticketDetails!==detail ||
            inspectedTicket!==ticketId || selected!==detail.ticket.orchestrationId) {
          throw new Error('Demand changed before plan dispatch confirmation.');
        }
        const receipt=await call<{id:string;ticketId:string;expectedRevision:number;requestKey:string;state:string}>(
          'superagent_dispatch_reviewed_plan',{ticketId,expectedRevision:revision,requestKey:pending.key,
            ...(continueOnFailure ? {continueIndependentOnFailure:true} : {}),
            ...(retryAssignmentId ? {retryAssignmentId} : {})});
        const expectedKey=retryAssignmentId ? 'plan-retry.'+pending.key : pending.key;
        if (!receipt.id || receipt.ticketId!==ticketId || receipt.expectedRevision!==revision ||
            receipt.requestKey!==expectedKey || !['pending','admitted','rejected'].includes(receipt.state)) {
          throw new Error('Native plan dispatch acknowledgement is inconsistent.');
        }
        await refreshTicketDetails();
        pendingDesktopPlan=null;
        feedback=receipt.state==='rejected'
          ? 'Plan dispatch was rejected. Inspect native Ticket activity before authorizing again.'
          : 'Reviewed read-only plan authorization recorded ('+receipt.state+'). Refresh for native execution activity; human acceptance is still required.';
      }, () => ticketDetails===detail && inspectedTicket===ticketId
        ? retryItemId
          ? Array.from(host.querySelectorAll<HTMLElement>('[data-sa-retry-work-item]'))
              .find(button=>button.dataset.saRetryWorkItem===retryItemId) ?? null
          : host.querySelector<HTMLElement>(continueOnFailure
            ? '[data-sa-dispatch-reviewed-plan][data-sa-continue-on-failure]'
            : '[data-sa-dispatch-reviewed-plan]:not([data-sa-continue-on-failure]):not([data-sa-retry-work-item])')
        : null);
      return;
    }
    if (target.dataset.saCancelWorkItem) {
      const detail=ticketDetails;
      const ticketId=inspectedTicket;
      const itemId=target.dataset.saCancelWorkItem;
      const item=detail?.workItems?.find(value=>value.id===itemId);
      const includeDependents=target.hasAttribute('data-sa-cancel-dependents');
      const branch=item && detail?.workItems &&
        new Set(detail.workItems.map(value=>value.id)).size===detail.workItems.length
        ? unexecutedWorkBranch(detail.workItems,item) : null;
      if (!detail || ticketId!==detail.ticket.id ||
          detail.ticket.orchestrationId!==selected ||
          !['blocked','queued'].includes(detail.ticket.state) ||
          detail.truncatedWorkItems || item?.state!=='planned' || item.assignmentId ||
          !branch || (includeDependents ? branch.length<2 : branch.length!==1)) return;
      if (!pendingCancelWorkItem || pendingCancelWorkItem.ticketId!==ticketId ||
          pendingCancelWorkItem.itemId!==itemId || pendingCancelWorkItem.includeDependents!==includeDependents) {
        pendingCancelWorkItem={ticketId,itemId,key:crypto.randomUUID(),includeDependents};
      }
      const pending=pendingCancelWorkItem;
      const description=includeDependents
        ? 'Cancel ' + branch.length + ' unexecuted WorkItems (including dependent joins): ' +
          branch.map(value=>value.summary).join('; ') + '? Their original plans and audit history will remain. '
        : 'Cancel planned WorkItem ' + item.summary + '? Its original plan and audit history will remain. ';
      ask(description+'No Worker will be dispatched.',async()=>{
        if (pendingCancelWorkItem!==pending || ticketDetails!==detail ||
            inspectedTicket!==ticketId || selected!==detail.ticket.orchestrationId) {
          throw new Error('Demand changed before WorkItem cancellation confirmation.');
        }
        const cancelled=await call<PlannedWorkItem>('superagent_cancel_work_item',{
          ticketId,expectedRevision:detail.ticket.revision,itemId,requestKey:pending.key,
          ...(includeDependents ? {includeDependents:true} : {}),
        });
        if (cancelled.id!==itemId || cancelled.ticketId!==ticketId ||
            cancelled.state!=='cancelled') {
          throw new Error('Native WorkItem cancellation acknowledgement is inconsistent.');
        }
        // Preserve the idempotency key if authoritative reload fails after mutation.
        await refreshTicketDetails();
        pendingCancelWorkItem=null;
        feedback=includeDependents
          ? 'Planned WorkItem branch cancelled atomically. Audit and lineage retained; no provider dispatched.'
          : 'Planned WorkItem cancelled. Audit and lineage retained; no provider dispatched.';
      });
      return;
    }
    if (target.dataset.saAccept) {
      const t = tickets.find(item => item.id === target.dataset.saAccept);
      if (t?.state === 'waiting_approval') ask('Accept the recorded worker evidence at ticket revision ' + t.revision + '? If another WorkItem remains, the Demand stays open.', async () => {
        await call('superagent_accept',{ ticketId:t.id, expectedRevision:t.revision }); await reload();
      });
      return;
    }
    if (target.dataset.saReject) { rejectingTicket = target.dataset.saReject; render(); return; }
    if (target.hasAttribute('data-sa-reject-cancel')) { rejectingTicket = ''; render(); return; }
    if (target.dataset.saDispatch) {
      const t = tickets.find(item => item.id === target.dataset.saDispatch);
      if (t?.state === 'queued') ask('Dispatch the read-only Worker using the original coordinator evidence and current operator plan at revision ' + t.revision + '?', async () => {
        await call('superagent_dispatch_worker',{ ticketId:t.id, expectedRevision:t.revision }); await reload();
      });
      return;
    }
    if (target.dataset.saRetry) {
      const t = tickets.find(item => item.id === target.dataset.saRetry);
      if (t?.state === 'blocked') ask('Retry the original mandate and current operator plan with unchanged permissions at revision ' + t.revision + '?', async () => {
        await call('superagent_retry',{ ticketId:t.id, expectedRevision:t.revision }); await reload();
      });
      return;
    }
    if (target.dataset.saStop) {
      const t = tickets.find(item => item.id === target.dataset.saStop);
      if (t) ask('Stop the task and revoke its authorization?', async () => {
        await call('superagent_stop',{ ticketId:t.id, expectedRevision:t.revision }); await reload();
      });
    }
  });
  host.addEventListener('submit', event => {
    const form = event.target;
    if (!(form instanceof HTMLFormElement) || !host.contains(form)) return;
    event.preventDefault();
    // This workspace owns its async form lifecycle. The document-level form
    // dispatcher would otherwise re-enable our submitter before native settlement.
    event.stopPropagation();
    // Enter/submit events must not bypass disabled native-backed controls
    // while hydration or a previous native operation remains unresolved.
    if (loading || busy) return;
    const data = new FormData(form);
    if (form.dataset.saForm === 'demand-project-id') {
      const exact = String(data.get('projectId') ?? '').trim();
      if (exact.length > 128 || (exact && !/^[A-Za-z0-9_-]+$/.test(exact))) {
        error = 'Use an exact Project ID: letters, numbers, hyphens or underscores (max 128).';
        render();
        return;
      }
      demandProjectFilter = exact;
      allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
      render();
      void work(async () => {
        const loaded = await fetchDemandPage({
          limit:200, orchestrationId:demandTeamFilter || undefined,
          stateFilter:demandStateFilter || undefined,
          searchQuery:demandSearch || undefined,
          projectId:exact || undefined,
        });
        allDemands = loaded; allDemandsHasMore = loaded.length === 200;
        allDemandsLoaded = true;
      });
      return;
    }
    if (form.dataset.saForm === 'demand-search') {
      const next = String(data.get('searchQuery') ?? '').trim();
      if (new TextEncoder().encode(next).length > 128 ||
          Array.from(next).some(char => char.charCodeAt(0) < 32 || char.charCodeAt(0) === 127)) {
        return;
      }
      demandSearch = next;
      demandSearchDraft = next;
      allDemands = []; allDemandsLoaded = false; allDemandsHasMore = false;
      render();
      void work(async () => {
        const loaded = await fetchDemandPage({
          limit:200, orchestrationId:demandTeamFilter || undefined,
          stateFilter:demandStateFilter || undefined,
          searchQuery:demandSearch || undefined,
          projectId:demandProjectFilter || undefined,
        });
        allDemands = loaded; allDemandsHasMore = loaded.length === 200;
        allDemandsLoaded = true;
      });
      return;
    }
    if (form.dataset.saForm === 'global-review-accept') {
      const currentDecision = globalAcceptance;
      if (!currentDecision || currentDecision.filter !== reviewTeamFilter ||
          workspaceView !== 'review' ||
          !reviewQueue.some(item => item.id === currentDecision.id &&
            item.orchestrationId === currentDecision.teamId &&
            item.revision === currentDecision.revision &&
            item.state === 'waiting_approval')) return;
      ask('Accept native Worker evidence for Demand ' + currentDecision.id +
        ' at revision ' + currentDecision.revision +
        '? This records the current Council-Off evidence; the Demand stays open if WorkItems remain. All native guards must pass.', async () => {
        if (globalAcceptance !== currentDecision || workspaceView !== 'review' ||
            currentDecision.filter !== reviewTeamFilter) {
          throw new Error('Review selection changed before confirmation.');
        }
        const fresh = await call<TicketDetails>('superagent_snapshot',
          {ticketId:currentDecision.id, limit:1});
        if (fresh.ticket.id !== currentDecision.id ||
            fresh.ticket.orchestrationId !== currentDecision.teamId ||
            fresh.ticket.revision !== currentDecision.revision ||
            fresh.ticket.state !== 'waiting_approval' ||
            fresh.ticket.evidence !== currentDecision.evidence) {
          throw new Error('Native review evidence changed before confirmation; refresh the inbox.');
        }
        if (!isHumanAcceptanceRecheck(fresh.finalizationGate)) {
          throw new Error('Native finalization gate changed; acceptance denied.');
        }
        const pendingItems = (fresh.workItems ?? []).filter(item => item.state === 'planned').length;
        if (fresh.truncatedWorkItems) throw new Error('Native WorkItem snapshot is incomplete; acceptance denied.');
        try {
          const accepted = await call<Ticket>('superagent_accept', {
            ticketId:currentDecision.id, expectedRevision:currentDecision.revision,
          });
          if (accepted.id !== currentDecision.id ||
              accepted.orchestrationId !== currentDecision.teamId ||
              accepted.revision !== currentDecision.revision + 1 ||
              (pendingItems > 1 ? !['queued','blocked'].includes(accepted.state) : accepted.state !== 'completed')) {
            throw new Error('Native acceptance returned an inconsistent Ticket; inspect the latest history.');
          }
          feedback = 'Native human acceptance recorded for Demand ' + currentDecision.id +
            (accepted.state === 'completed' ? '. Demand completed' +
              cancelledWorkItemsNote(accepted.cancelledWorkItemCount) + '.' : '. WorkItems remain; dispatch the next ready item.') +
            ' No Council verdict or external effect was inferred.';
        } finally {
          // IPC may fail after committing a native decision; never retain an
          // active approval button until the exact authoritative inbox is read.
          globalAcceptance = null;
          reviewQueue = []; reviewQueueLoaded = false; reviewQueueHasMore = false;
          await observeReviewInbox(() => fetchReviewPage(reviewTeamFilter), updated => {
            reviewQueue = updated;
            reviewQueueHasMore = updated.length === 200;
            reviewQueueLoaded = true;
          });
        }
      });
      return;
    }
    if (form.dataset.saForm === 'global-review-reject') {
      const currentDecision = globalRejection;
      const reason = String(data.get('reason') ?? '').trim();
      if (!currentDecision || currentDecision.filter !== reviewTeamFilter ||
          workspaceView !== 'review' ||
          !reviewQueue.some(item => item.id === currentDecision.id &&
            item.orchestrationId === currentDecision.teamId &&
            item.revision === currentDecision.revision &&
            item.state === currentDecision.state)) return;
      if (!reason || new TextEncoder().encode(reason).length > 500 ||
          Array.from(reason).some(char => char.charCodeAt(0) < 32 || char.charCodeAt(0) === 127)) {
        error = 'Enter a nonempty rejection reason of at most 500 bytes without control characters.';
        render(); return;
      }
      const continueIndependent=currentDecision.state === 'waiting_approval' && data.has('continueIndependent');
      ask('Reject native evidence for Demand ' + currentDecision.id +
        ' at revision ' + currentDecision.revision +
        (continueIndependent
          ? '? This records a negative human decision and permits only an eligible new independent item from the same reviewed plan. No retry or approval.'
          : '? This records a negative human decision and blocks the Ticket; it cannot approve or run work.'), async () => {
        if (globalRejection !== currentDecision || workspaceView !== 'review' ||
            currentDecision.filter !== reviewTeamFilter) {
          throw new Error('Review selection changed before confirmation.');
        }
        const fresh = await call<TicketDetails>('superagent_snapshot',
          {ticketId:currentDecision.id, limit:1});
        if (fresh.ticket.id !== currentDecision.id ||
            fresh.ticket.orchestrationId !== currentDecision.teamId ||
            fresh.ticket.revision !== currentDecision.revision ||
            fresh.ticket.state !== currentDecision.state ||
            fresh.ticket.evidence !== currentDecision.evidence) {
          throw new Error('Native review evidence changed before confirmation; refresh the inbox.');
        }
        try {
          const rejected = await call<Ticket>('superagent_reject', {
            ticketId:currentDecision.id,
            expectedRevision:currentDecision.revision, reason,
            ...(continueIndependent?{continueIndependent:true}:{}),
          });
          if (rejected.id !== currentDecision.id ||
              rejected.orchestrationId !== currentDecision.teamId ||
              rejected.revision !== currentDecision.revision + 1 ||
              rejected.state !== 'blocked') {
            throw new Error('Native rejection returned an inconsistent Ticket; inspect the latest history.');
          }
          feedback = 'Native evidence rejection recorded for Demand ' + currentDecision.id +
            (continueIndependent
              ? '. Inspect native Demand activity for any eligible independent continuation; the rejected item remains unaccepted.'
              : '. It remains blocked until separately authorized recovery.');
        } finally {
          // Even a failed native call may have committed a decision before an
          // IPC error. Clear stale controls and re-read the native inbox.
          globalRejection = null;
          reviewQueue = []; reviewQueueLoaded = false; reviewQueueHasMore = false;
          await observeReviewInbox(() => fetchReviewPage(reviewTeamFilter), updated => {
            reviewQueue = updated;
            reviewQueueHasMore = updated.length === 200;
            reviewQueueLoaded = true;
          });
        }
      });
      return;
    }
    if (form.dataset.saForm === 'roster') {
      const cfg=current();
      if (!cfg || !roleRoster || roleRoster.orchestrationId!==cfg.id ||
          cfg.enabled || cfg.policyEditBlocker || roleRoster.policyRevision!==cfg.policyRevision) return;
      const workerBotIds=[...workerOrder];
      if (workerBotIds.length<1 || workerBotIds.length>16 || reviewerDraft.length>8) {
        error='Choose 1 to 16 Workers and at most 8 Reviewers.';
        render(); return;
      }
      // Disabled checked controls are intentionally omitted by FormData.
      // Retain the native roster draft so a paused reviewer is never silently
      // dropped from the persisted Team as a side effect of editing Workers.
      const reviewerBotIds=[...reviewerDraft];
      void work(async () => {
        roleRoster=await call<TeamRoster>('superagent_roster_update',{
          orchestrationId:cfg.id, expectedRevision:cfg.policyRevision,
          input:{workerBotIds,reviewerBotIds},
        });
        await reload();
        workspaceView='teams';
      });
      return;
    }
    if (form.dataset.saForm === 'team-strategy') {
      const cfg=current();
      if (!cfg || !roleRoster || roleRoster.orchestrationId!==cfg.id ||
          roleRoster.policyRevision!==cfg.policyRevision || cfg.enabled || cfg.policyEditBlocker) return;
      const purpose=String(data.get('purpose') ?? '').trim();
      const strategy=String(data.get('strategy') ?? '');
      if ([...purpose].length>400 || /[\x00-\x09\x0b-\x1f\x7f]/.test(purpose) ||
          !['balanced','economy','performance','security_critical','custom'].includes(strategy)) return;
      void work(async () => {
        roleRoster=await call<TeamRoster>('superagent_team_strategy_update',{
          orchestrationId:cfg.id,expectedRevision:cfg.policyRevision,purpose,strategy,
        });
        await reload();
        workspaceView='teams';
      });
      return;
    }
    if (form.dataset.saForm === 'attempt-budget') {
      const cfg=current();
      if (!cfg || !roleRoster || roleRoster.orchestrationId!==cfg.id ||
          roleRoster.policyRevision!==cfg.policyRevision || cfg.enabled || cfg.policyEditBlocker) return;
      const maxWorkerAttempts=Number(data.get('maxWorkerAttempts'));
      if (!Number.isInteger(maxWorkerAttempts) ||
          maxWorkerAttempts<1 || maxWorkerAttempts>4) return;
      void work(async () => {
        roleRoster=await call<TeamRoster>('superagent_worker_attempt_limit_update',{
          orchestrationId:cfg.id,expectedRevision:cfg.policyRevision,maxWorkerAttempts,
        });
        await reload();
        workspaceView='teams';
      });
      return;
    }
    if (form.dataset.saForm === 'thread-link') {
      const ticketId = inspectedTicket;
      const sourceId = String(data.get('sourceId') ?? '');
      const subjectKey = String(data.get('subjectKey') ?? '').trim();
      if (!ticketId || !ticketDetails || !sources.some(src => src.id === sourceId) ||
          !/^(issue|pull):[1-9][0-9]{0,11}$/.test(subjectKey)) return;
      void work(async () => {
        await call('superagent_source_link_thread', {sourceId,ticketId,subjectKey});
        await refreshTicketDetails();
        feedback = 'Thread linked as context only; no task or authorization created.';
      });
      return;
    }
    if (form.dataset.saForm === 'issue-pull-link') {
      const ticketId=inspectedTicket;
      const selectedLink=String(data.get('issueLink') ?? '');
      const issueLink=threadLinks.find(link => link.ticketId===ticketId &&
        link.subjectKey.startsWith('issue:') &&
        link.sourceId+'|'+link.subjectKey===selectedLink);
      const pullKey=String(data.get('pullKey') ?? '').trim();
      if (!ticketId || !issueLink || !ticketDetails ||
          ticketDetails.ticket.id !== ticketId || ticketDetails.ticket.orchestrationId !== selected ||
          !/^pull:[1-9][0-9]{0,11}$/.test(pullKey)) return;
      const explicitSource = String(data.get('pullSourceId') ?? '');
      if (explicitSource && !sources.some(src => src.id === explicitSource &&
          src.orchestrationId === selected)) return;
      const sourceId = explicitSource || issueLink.sourceId;
      const verifyGitHub = data.get('verifyGitHub') === 'on';
      void work(async () => {
        const association = await call<{githubCrossReferenceObserved?:boolean}>(verifyGitHub
          ? 'superagent_source_verify_link_issue_pull'
          : 'superagent_source_link_issue_pull',{
          sourceId,ticketId,issueKey:issueLink.subjectKey,pullKey,
        });
        await refreshTicketDetails();
        feedback=verifyGitHub
          ? (association?.githubCrossReferenceObserved===true
            ? 'GitHub timeline cross-reference verified; context only, not proof of resolution. No task or grant created.'
            : 'GitHub Issue and PR objects verified; relationship remains operator asserted. No task or grant created.')
          : 'PR associated as operator context only; GitHub relationship is not verified.';
      });
      return;
    }
    if (form.dataset.saForm === 'plan-work-items') {
      const detail=ticketDetails;
      const ticketId=inspectedTicket;
      const planJson=String(data.get('planJson') ?? '');
      if (!detail || ticketId!==detail.ticket.id || detail.ticket.orchestrationId!==selected ||
          !['blocked','queued'].includes(detail.ticket.state)) return;
      batchPlanDraft={ticketId:detail.ticket.id,json:planJson};
      const submitter=(event as SubmitEvent).submitter;
      const combined=submitter?.hasAttribute('data-sa-combined-plan')===true;
      const continueOnFailure=combined && submitter?.hasAttribute('data-sa-continue-on-failure')===true;
      if (combined && (detail.pendingDispatch || detail.truncatedWorkItems || detail.workItems?.length)) return;
      if (combined && (!pendingCombinedPlan || pendingCombinedPlan.ticketId!==ticketId ||
          pendingCombinedPlan.revision!==detail.ticket.revision || pendingCombinedPlan.json!==planJson ||
          pendingCombinedPlan.continueOnFailure!==continueOnFailure)) {
        pendingCombinedPlan={ticketId,revision:detail.ticket.revision,json:planJson,key:crypto.randomUUID(),continueOnFailure};
      }
      const pending=combined ? pendingCombinedPlan : null;
      const proposal=detail.coordinatorPlanProposal;
      const exactProposal=combined && proposal?.ticketRevision===detail.ticket.revision && proposal.planJson===planJson ? proposal : null;
      const action=async () => {
        if (combined && (!pending || pendingCombinedPlan!==pending || ticketDetails!==detail ||
            inspectedTicket!==ticketId || selected!==detail.ticket.orchestrationId))
          throw Error('Demand changed before initial plan authorization.');
        if (new TextEncoder().encode(planJson).length>16*1024)
          throw Error('WorkItem plan exceeds the native 16 KiB limit.');
        let parsed:unknown;
        try { parsed=JSON.parse(planJson); }
        catch { throw Error('Provide a reviewed JSON dependency plan.'); }
        if (!Array.isArray(parsed) || parsed.length<1 || parsed.length>16 ||
            parsed.some(item=>!item || typeof item.requestKey!=='string' ||
              typeof item.summary!=='string' || (item.parentRequestKey!=null &&
                typeof item.parentRequestKey!=='string') ||
              (item.dependencyRequestKeys!=null && (!Array.isArray(item.dependencyRequestKeys) ||
                item.dependencyRequestKeys.length>15 || item.dependencyRequestKeys.some((key:unknown)=>typeof key!=='string'))) ||
              ((item.workerBotId!=null || item.routingReason!=null) &&
                (typeof item.workerBotId!=='string' || typeof item.routingReason!=='string')))) {
          throw Error('Provide 1 to 16 WorkItems with stable requestKey and summary.');
        }
        if (detail.coordinatorPlanReviewRequired === true && parsed.some(item=>
            typeof item.workerBotId!=='string' || !item.workerBotId.trim() ||
            typeof item.routingReason!=='string' || !item.routingReason.trim())) {
          throw Error('Review each Coordinator WorkItem with an explicit Worker ID and routing rationale.');
        }
        if (multiWorkerPlan(detail) && parsed.some(item=>
            !(detail.workItems ?? []).some(previous=>previous.requestKey===item.requestKey) &&
            (typeof item.workerBotId!=='string' || !item.workerBotId.trim() ||
             typeof item.routingReason!=='string' || !item.routingReason.trim()))) {
          throw Error('Multi-worker plans require an explicit Worker ID and routing rationale for each new WorkItem.');
        }
        const existing=new Map<string,string>();
        for (const item of detail.workItems ?? []) {
          if (item.ticketId!==ticketId || typeof item.requestKey!=='string' ||
              !/^[A-Za-z0-9_.-]{1,128}$/.test(item.requestKey) ||
              typeof item.id!=='string' || !/^[A-Za-z0-9_-]{1,128}$/.test(item.id) ||
              existing.has(item.requestKey)) throw Error('Native WorkItem snapshot is inconsistent; reload before planning.');
          existing.set(item.requestKey,item.id);
        }
        if (exactProposal && (!exactProposal.assignmentId ||
            !/^[a-f0-9]{64}$/.test(exactProposal.proposalSha256)))
          throw Error('Native Coordinator proposal identity is incomplete; refresh before confirming.');
        const result=pending ? await call<{items:PlannedWorkItem[];dispatchRequest:{
          id:string;ticketId:string;expectedRevision:number;requestKey:string;state:string;
        };continueOnFailure:boolean}>(exactProposal ? 'superagent_accept_coordinator_plan' : 'superagent_plan_and_dispatch',{
          ticketId,expectedRevision:detail.ticket.revision,requestKey:pending.key,
          continueOnFailure:pending.continueOnFailure,
          ...(exactProposal ? {proposal:{assignmentId:exactProposal.assignmentId,proposalSha256:exactProposal.proposalSha256}} : {planJson}),
        }) : null;
        if (pending && (!result?.dispatchRequest?.id || result.continueOnFailure!==pending.continueOnFailure ||
            result.dispatchRequest.ticketId!==ticketId ||
            result.dispatchRequest.expectedRevision!==detail.ticket.revision+parsed.length ||
            result.dispatchRequest.requestKey!=='plan-create.'+pending.key ||
            !['pending','admitted','rejected'].includes(result.dispatchRequest.state)))
          throw Error('Native initial plan dispatch acknowledgement is inconsistent.');
        const items=result ? result.items : await call<PlannedWorkItem[]>('superagent_plan_work_items',{
          ticketId,expectedRevision:detail.ticket.revision,planJson,
        });
        const ids=new Map<string,string>();
        if (!Array.isArray(items) || items.length!==parsed.length ||
            items.some((item,index)=>{
              const input=parsed[index];
              const parent=input.parentRequestKey==null ? null :
                ids.get(input.parentRequestKey) ?? (parsed.some(candidate=>
                  candidate.requestKey===input.parentRequestKey) ? undefined : existing.get(input.parentRequestKey));
              const dependencies=(input.dependencyRequestKeys ?? []).map((key:string)=>
                ids.get(key) ?? (parsed.some(candidate=>candidate.requestKey===key) ? undefined : existing.get(key)));
              if (!item || item.ticketId!==ticketId || item.requestKey!==input.requestKey ||
                  item.summary!==input.summary.trim() || item.parentId!==parent ||
                  dependencies.some((id:unknown)=>typeof id!=='string') ||
                  JSON.stringify(item.dependencyIds ?? [])!==JSON.stringify(dependencies) ||
                  (item.workerBotId ?? null)!==(input.workerBotId ?? null) ||
                  (item.routingReason ?? null)!==(input.routingReason?.trim() ?? null) ||
                  typeof item.id!=='string' || !/^[A-Za-z0-9_-]{1,128}$/.test(item.id) ||
                  !['planned','cancelled','accepted'].includes(item.state) ||
                  ids.has(item.requestKey) ||
                  (existing.has(item.requestKey) && existing.get(item.requestKey)!==item.id)) return true;
              ids.set(item.requestKey,item.id);
              return false;
            })) throw Error('Native dependency plan acknowledgement is inconsistent.');
        await refreshTicketDetails();
        batchPlanDraft=null;
        if (pending) pendingCombinedPlan=null;
        feedback=result ? 'Reviewed read-only plan saved and dispatch authorization recorded ('+
          result.dispatchRequest.state+'). Human acceptance is still required.' :
          'Dependency plan saved atomically. No Worker was dispatched or authorized.';
      };
      if (combined) {
        ask((exactProposal ? 'Confirm the exact original Coordinator proposal and authorize sequential read-only dispatch at revision ' :
          'Save this entire reviewed initial plan and authorize sequential read-only dispatch at revision ')+
          detail.ticket.revision+'? Each result still requires human acceptance. No write grant or Council verdict is issued.'+
          (continueOnFailure ? ' After a recoverable provider failure, only new independent WorkItems may continue; failed items are not retried.' : ' Progression stops on provider failure.'),
          action, () => host.querySelector<HTMLElement>(continueOnFailure ? '[data-sa-combined-plan][data-sa-continue-on-failure]' : '[data-sa-combined-plan]:not([data-sa-continue-on-failure])'));
      } else void work(action);
      return;
    }
    if (form.dataset.saForm === 'plan-work-item') {
      const detail=ticketDetails;
      const ticketId=inspectedTicket;
      const summary=String(data.get('summary') ?? '').trim();
      const parentId=String(data.get('parentId') ?? '') || null;
      if (!detail || ticketId!==detail.ticket.id || detail.ticket.orchestrationId!==selected ||
          !['blocked','queued'].includes(detail.ticket.state) || multiWorkerPlan(detail) ||
          !summary || summary.length>1000 || /[\x00-\x1F\x7F]/.test(summary) ||
          (parentId!==null && !detail.workItems?.some(item=>item.id===parentId))) return;
      if (!pendingWorkItem || pendingWorkItem.ticketId!==ticketId ||
          pendingWorkItem.summary!==summary || pendingWorkItem.parentId!==parentId) {
        pendingWorkItem={ticketId,summary,parentId,key:crypto.randomUUID()};
      }
      const request=pendingWorkItem;
      void work(async () => {
        const item=await call<PlannedWorkItem>('superagent_plan_work_item',{
          ticketId,expectedRevision:detail.ticket.revision,
          requestKey:request.key,summary,parentId,
        });
        if (item.ticketId!==ticketId || item.requestKey!==request.key ||
            item.summary!==summary || item.parentId!==parentId ||
            item.state!=='planned') {
          throw new Error('Native WorkItem acknowledgement is inconsistent.');
        }
        await refreshTicketDetails();
        // An uncertain reload must preserve the original request key for
        // idempotent replay instead of creating a duplicate native WorkItem.
        pendingWorkItem=null;
        feedback='WorkItem plan saved. No Worker was dispatched or authorized.';
      });
      return;
    }
    if (form.dataset.saForm === 'observed-issue-demand') {
      const intake = observedIssueIntake();
      const deliveryId = String(data.get('deliveryId') ?? '');
      const workerBotId = String(data.get('workerBotId') ?? '');
      const objective = String(data.get('objective') ?? '').trim();
      const initialRole = String(data.get('initialRole') ?? '');
      const receipt = intake?.receipts.find(d => d.deliveryId === deliveryId);
      if (!['worker','coordinator'].includes(initialRole) || !intake || !receipt || !intake.workers.includes(workerBotId) || !objective ||
          new TextEncoder().encode(objective).length > 16 * 1024 || objective.includes('\0')) {
        error = 'Select a current permitted issue or pull request and configured Worker, and provide a bounded objective.';
        render(); return;
      }
      const continueAfterCoordinator = data.get('continueAfterCoordinator') === 'on';
      if (continueAfterCoordinator && (initialRole !== 'coordinator' || data.get('authorizeDispatch') !== 'on')) {
        error = 'Worker continuation requires Coordinator-first planning and explicit initial dispatch authorization.';
        render(); return;
      }
      const input = {
        orchestrationId:intake.team.id, workerBotId, objective,
        coordinated:initialRole === 'coordinator',
        authorizeDispatch:data.get('authorizeDispatch') === 'on',
        ...(continueAfterCoordinator ? {continueAfterCoordinator:true} : {}),
        sourceId:intake.source.id, deliveryId,
        sourceRevision:intake.source.policyRevision, teamRevision:intake.team.policyRevision,
      };
      const identity = JSON.stringify(input);
      // A previously submitted key may have committed despite a lost ACK.
      // Resolve that exact key through native idempotency, not fresh staging.
      const previous = pendingObservedIssue?.identity === identity ? pendingObservedIssue : null;
      const request = previous ?? {identity,key:crypto.randomUUID()};
      const review = () => ask((input.authorizeDispatch ? 'Stage and authorize dispatch for ' : 'Stage ') + intake.source.repository + ' ' + receipt.subjectKey +
        ' for Team ' + intake.team.name + ' and Worker ' + botName(workerBotId) +
        (input.coordinated ? ' with Coordinator-first planning' : ' with direct Worker execution') +
        ' at Team revision ' + input.teamRevision + ' and source revision ' + input.sourceRevision +
        (input.authorizeDispatch
          ? '? This authorizes the native host to start the initial read-only assignment when eligible.' +
            (continueAfterCoordinator ? ' After successful plain-text Coordinator advice, it may also start one selected read-only Worker without another click. Source revocation or unlink cancels unused continuation authority.' : '') +
            ' It does not grant writes or approve a structured plan or result.'
          : '? This creates a manual read-only Demand without starting a provider or granting writes.'), async () => {
        const fresh = observedIssueIntake();
        if (!fresh || fresh.team.id !== input.orchestrationId ||
            fresh.team.policyRevision !== input.teamRevision || fresh.source.id !== input.sourceId ||
            fresh.source.policyRevision !== input.sourceRevision || !fresh.workers.includes(workerBotId) ||
            !fresh.receipts.some(d => d.deliveryId === deliveryId && d.subjectKey === receipt.subjectKey &&
              d.eventKind === receipt.eventKind)) {
          throw new Error('Observed thread selection changed. Review the current source again.');
        }
        pendingObservedIssue = request;
        const saved = await call<Ticket>('superagent_stage_observed_issue',{
          input:{...input,requestKey:request.key},
        });
        if (!saved || typeof saved.id !== 'string' || !/^[A-Za-z0-9_-]{1,128}$/.test(saved.id) ||
            saved.orchestrationId !== input.orchestrationId || saved.objective !== objective ||
            !Number.isSafeInteger(saved.revision) || saved.revision < 0) {
          throw new Error('Native '+intake.subjectLabel+' Demand acknowledgement is inconsistent. Inspect before retrying.');
        }
        // Independently re-read the exact Ticket, including an older idempotent
        // replay outside the latest list page. Preserve the request key on failure.
        const verified = await call<Ticket>('superagent_ticket',{ticketId:saved.id});
        if (!verified || verified.id !== saved.id || verified.orchestrationId !== input.orchestrationId ||
            verified.objective !== objective || !Number.isSafeInteger(verified.revision) ||
            verified.revision < saved.revision) {
          throw new Error(intake.titleLabel+' Demand may already exist; refresh native history before retrying.');
        }
        await reload();
        pendingObservedIssue = null;
        feedback = 'Native ' + intake.subjectLabel + ' Demand ' + verified.id + ' recorded (' + verified.state +
          (input.authorizeDispatch
            ? '). Initial read-only dispatch authorized' + (continueAfterCoordinator ? ' with one bounded Worker continuation' : '') + '; inspect native Demand activity for admission and execution.'
            : '). No provider or external effect was started by staging.');
      });
      if (previous) {
        review();
      } else {
        let verified = false;
        void work(async () => {
          const preview = await call<{
            orchestrationId:string;teamRevision:number;sourceId:string;sourceRevision:number;
            repository:string;subjectKey:string;deliveryId:string;requestedWorkerBotId:string;
            selectedBotId:string;initialRole:string;objectiveBytes:number;
            observationalOnly:boolean;requiresLiveAdmissionRecheck:boolean;mandateIssued:boolean;
            providerDispatched:boolean;allowedSideEffects:boolean;
          }>('superagent_source_preflight_demand',{input:{...input,requestKey:request.key}});
          if (!preview || preview.orchestrationId !== input.orchestrationId ||
              preview.teamRevision !== input.teamRevision || preview.sourceId !== input.sourceId ||
              preview.sourceRevision !== input.sourceRevision || preview.repository !== intake.source.repository ||
              preview.subjectKey !== receipt.subjectKey || preview.deliveryId !== deliveryId ||
              preview.requestedWorkerBotId !== workerBotId ||
              preview.selectedBotId !== (input.coordinated ? intake.team.coordinatorBotId : workerBotId) ||
              preview.initialRole !== initialRole ||
              preview.objectiveBytes !== new TextEncoder().encode(objective).length ||
              preview.observationalOnly !== true || preview.requiresLiveAdmissionRecheck !== true ||
              preview.mandateIssued !== false || preview.providerDispatched !== false ||
              preview.allowedSideEffects !== false) {
            throw new Error('Native observed Demand preflight is inconsistent. No dispatch was authorized.');
          }
          const fresh = observedIssueIntake();
          if (!fresh || fresh.team.id !== input.orchestrationId ||
              fresh.team.policyRevision !== input.teamRevision || fresh.source.id !== input.sourceId ||
              fresh.source.policyRevision !== input.sourceRevision || !fresh.workers.includes(workerBotId) ||
              !fresh.receipts.some(d => d.deliveryId === deliveryId && d.subjectKey === receipt.subjectKey &&
                d.eventKind === receipt.eventKind)) {
            throw new Error('Observed thread selection changed during preflight. Review the current source again.');
          }
          verified = true;
        }).then(() => { if (verified) review(); });
      }
      return;
    }
    if (form.dataset.saForm === 'source') {
      const orchestrationId = selected;
      const repository = String(data.get('repository') ?? '').trim();
      const actorFilter = String(data.get('actorFilter') ?? '').trim();
      const eventKind = String(data.get('eventKind') ?? '');
      if (!sourcesLoaded || !orchestrationId || !repository || !actorFilter) return;
      void work(async () => {
        await call('superagent_source_create',{orchestrationId,repository,actorFilter,eventKind});
        await reload();
      });
      return;
    }
    if (form.dataset.saForm === 'edit') {
      const existing = current();
      if (!existing || existing.enabled || existing.policyEditBlocker) return;
      const input = {
        name:String(data.get('name') ?? '').trim(),
        coordinatorBotId:String(data.get('coordinatorBotId') ?? ''),
        workerBotId:String(data.get('workerBotId') ?? ''),
      };
      void work(async () => {
        await call('superagent_update',{ orchestrationId:existing.id, expectedRevision:existing.policyRevision, input });
        await reload();
      });
    }
    if (form.dataset.saForm === 'create') {
      // Synthetic submit/Enter cannot bypass the guided review step.
      if (teamWizardStep !== null && teamWizardStep !== 4) return;
      const workerBotIds=data.getAll('workers').map(String);
      const input = { name:String(data.get('name') ?? '').trim(),
        coordinatorBotId:String(data.get('coordinatorBotId') ?? ''),
        // Retained only for the existing native one-worker/legacy projection.
        workerBotId:workerBotIds[0] ?? '' };
      const reviewerBotIds=data.getAll('reviewers').map(String);
      const maxWorkerAttempts=Number(data.get('maxWorkerAttempts'));
      const purpose=String(data.get('purpose') ?? '');
      const strategy=String(data.get('strategy') ?? 'balanced');
      void work(async () => {
        if (purpose.length > 400 || /[\x00-\x09\x0B-\x1F\x7F]/.test(purpose))
          throw new Error('Team purpose must be at most 400 characters and contain no unsafe controls.');
        if (!['balanced','economy','performance','security_critical','custom'].includes(strategy))
          throw new Error('Choose a supported optimization strategy.');
        if (![1,2,3,4].includes(maxWorkerAttempts))
          throw new Error('Choose a Worker-attempt limit from 1 to 4.');
        if (!input.name || !input.coordinatorBotId || !workerBotIds.length)
          throw new Error('Choose a Team name, Coordinator and at least one Worker.');
        if (workerBotIds.length>16 || reviewerBotIds.length>8)
          throw new Error('Choose 1 to 16 Workers and up to eight Reviewers.');
        const ids=[input.coordinatorBotId,...workerBotIds,...reviewerBotIds];
        if(new Set(ids).size!==ids.length)
          throw new Error('Each Team bot must have exactly one role.');
        const roster=workerBotIds.length>1 || reviewerBotIds.length
          ? {workerBotIds,reviewerBotIds}
          : undefined;
        const existingIds = new Set(presets.map(item => item.id));
        const created = await call<Config>('superagent_create',{
          input,roster,maxWorkerAttempts,purpose,strategy,
        });
        requireNewTeamAck(created,input,existingIds);
        draftPresetName = ''; draftPresetTemplate = ''; draftWorkerAttemptLimit = 2;
        draftPresetPurpose = ''; draftPresetStrategy = 'balanced';
        draftCoordinatorBotId = '';
        draftWorkerBotIds = []; draftReviewerBotIds = []; draftMembersExpanded = false;
        teamWizardStep = null;
        selectedDemandWorkerId = ''; demandPreflight = null;
        workspaceView = 'runs'; await reloadCreatedTeam(created,roster);
      }, true);
    }
    if (form.dataset.saForm === 'reject') {
      const ticket = tickets.find(item => item.id === rejectingTicket);
      const reason = String(data.get('reason') ?? '').trim();
      if (ticket?.state !== 'waiting_approval' || !reason) return;
      const continueIndependent=data.has('continueIndependent');
      void work(async () => {
        await call('superagent_reject',{ ticketId:ticket.id, expectedRevision:ticket.revision, reason,
          ...(continueIndependent?{continueIndependent:true}:{}) });
        rejectingTicket = ''; await reload();
        if (continueIndependent) feedback='Rejection recorded. Inspect native Demand activity for any eligible independent continuation.';
      });
    }
    if (form.dataset.saForm === 'run') {
      const submitter = (event as SubmitEvent).submitter;
      const scopedCreation = submitter?.hasAttribute('data-sa-scoped-creation') === true;
      const scopedCreationPath = String(data.get('scopedCreationPath') ?? '').trim();
      const scopedTestCommand = String(data.get('scopedTestCommand') ?? '');
      if (scopedCreation && (!scopedCreationPath || demandAttemptLimit !== 1 ||
          scopedCreationPath !== scopedCreationDraft.trim() || scopedTestCommand !== scopedTestDraft ||
          !['','npm test','cargo test --locked --offline'].includes(scopedTestCommand))) {
        error = 'Choose one Worker attempt and one exact project-relative new-file path.'; render(); return;
      }
      const continueAfterCoordinator = scopedCreation || submitter?.hasAttribute('data-sa-continue-coordinator') === true;
      const queue = continueAfterCoordinator || submitter?.hasAttribute('data-sa-queue-manual') === true;
      const selectedConfig = current(), objective = String(data.get('objective') ?? '').trim();
      const coordinated = data.get('mode') !== 'direct';
      if (continueAfterCoordinator && !coordinated) return;
      const isMulti=(selectedConfig?.workerCount ?? 1)>1;
      const workerId=isMulti ? selectedDemandWorkerId : selectedConfig?.workerBotId ?? '';
      const command = coordinated ? 'superagent_submit_coordinated'
        : isMulti ? 'superagent_submit_to_worker' : 'superagent_submit';
      const reviewed = demandPreflight;
      const limit = demandAttemptLimit, duration = demandDuration;
      if (isMulti && (roleRoster?.orchestrationId !== selectedConfig?.id ||
          !roleRoster?.workerBotIds.includes(workerId))) return;
      if (!selectedConfig?.enabled || !objective || !reviewed ||
          reviewed.orchestrationId !== selectedConfig.id ||
          reviewed.policyRevision !== selectedConfig.policyRevision ||
          reviewed.selectedRole !== (coordinated ? 'coordinator' : 'worker') ||
          reviewed.selectedBotId !== (coordinated ? selectedConfig.coordinatorBotId : workerId) ||
          preflightObjective !== objective || preflightWorkerId !== workerId ||
          preflightAttemptLimit !== limit || preflightDuration !== duration || !allowsDemandAttemptLimit(reviewed, limit) ||
          preflightMode !== (coordinated ? 'coordinated' : 'direct') ||
          (queue ? reviewed.canQueueDispatch !== true : (!reviewed.eligible && !reviewed.canStageBlocked)) ||
          reviewed.allowedSideEffects || reviewed.allowedTools.length !== 0) {
        error = 'Review an eligible native read-only preflight before submitting this Demand.';
        render();
        return;
      }
      const key = taskKey, confirmedGeneration = demandDraftGeneration;
      ask((scopedCreation ? 'Queue a scoped file-creation Demand for Team ' : queue ? 'Queue a read-only Demand for Team ' : reviewed.canStageBlocked ? 'Submit a manual read-only Demand for busy Team ' :
        'Start this manual read-only Demand for Team ') + selectedConfig.name +
        ' at policy revision ' + reviewed.policyRevision +
        (queue ? '? Authorize a finite-lived native dispatch that may start when a checkout becomes available.' : reviewed.canStageBlocked
          ? '? A blocked Ticket is stored if still busy. If capacity opens before native admission, the Worker may start immediately.'
          : '? Native admission will recheck scope and availability.') +
        (limit === null ? '' : ' Worker attempt ceiling: ' + limit + '.') +
        ' Authorization lifetime: ' + (duration ?? 240) + ' minutes, including queue and review.' +
        (continueAfterCoordinator ? ' After successful plain-text Coordinator advice, authorize one read-only continuation to the selected Worker. Structured plans and final evidence still require explicit review.' : '') +
        (scopedCreation ? ' A separate native confirmation will authorize creation of exactly ' + scopedCreationPath + '; no overwrite or other write is granted. Required native test: ' + (scopedTestCommand || 'none') + '.' : ' No write grant is issued.'), async () => {
        if ((scopedCreation && demandDraftGeneration !== confirmedGeneration) ||
            selected !== selectedConfig.id || demandPreflight !== reviewed ||
            (isMulti && selectedDemandWorkerId !== workerId) ||
            demandObjective.trim() !== objective ||
            demandAttemptLimit !== limit || preflightAttemptLimit !== limit ||
            demandDuration !== duration || preflightDuration !== duration ||
            preflightObjective !== objective || preflightWorkerId !== workerId ||
            preflightMode !== (coordinated ? 'coordinated' : 'direct')) {
          throw new Error('Demand or Team changed before confirmation. Review native preflight again.');
        }
        // A cached preview never confers authority. Fresh native preflight is
        // followed by the native submit's own authorization and lease checks.
        const latest = isMulti
          ? await call<ManualPreflight>('superagent_preflight_worker', {
            orchestrationId:selectedConfig.id,objective,workerBotId:workerId,coordinated,
          })
          : await call<ManualPreflight>('superagent_preflight', {
            orchestrationId:selectedConfig.id,objective,coordinated,
          });
        if ((queue ? latest.canQueueDispatch !== true :
              ((!latest.eligible && !latest.canStageBlocked) ||
               latest.eligible !== reviewed.eligible ||
               Boolean(latest.canStageBlocked) !== Boolean(reviewed.canStageBlocked))) ||
            latest.orchestrationId !== reviewed.orchestrationId ||
            latest.policyRevision !== reviewed.policyRevision ||
            latest.projectId !== reviewed.projectId ||
            latest.selectedRole !== reviewed.selectedRole ||
            latest.selectedBotId !== reviewed.selectedBotId ||
            latest.attemptBudgetMs !== reviewed.attemptBudgetMs ||
            latest.teamWorkerAttemptLimit !== reviewed.teamWorkerAttemptLimit ||
            (scopedCreation && demandDraftGeneration !== confirmedGeneration) ||
            demandAttemptLimit !== limit || demandDuration !== duration || demandPreflight !== reviewed ||
            !allowsDemandAttemptLimit(latest, limit) ||
            latest.allowedTools.length !== 0 || latest.allowedSideEffects) {
          demandPreflight = null;
          throw new Error('Native admission scope or availability changed. Review a fresh preflight.');
        }
        const admission = {
          orchestrationId:selectedConfig.id, objective, requestKey:key,
          expectedTeamRevision:reviewed.policyRevision,
          ...(isMulti ? {workerBotId:workerId} : {}),
        };
        const durationOption = duration === null ? {} : {maxDurationMinutes:duration};
        const admitted = queue
          ? await call<Ticket>(scopedCreation ? 'superagent_queue_scoped_creation' : 'superagent_queue_manual_demand', {
            ...(scopedCreation ? {path:scopedCreationPath, testCommand:scopedTestCommand || null} : {}),input:{
            ...admission, workerBotId:workerId, coordinated, maxWorkerAttempts:limit, ...durationOption,
            ...(continueAfterCoordinator ? {continueAfterCoordinator:true} : {}),
          }})
          : limit === null && duration === null ? await call<Ticket>(command, admission)
          : await call<Ticket>('superagent_submit_bounded', {input:{
            ...admission, coordinated, maxWorkerAttempts:limit, ...durationOption,
          }});
        // A successful provider dispatch is not a verified Ticket identity.
        // Keep the request key if the native ACK is malformed or a subsequent
        // read fails: retrying must never create a second independent Demand.
        if (!admitted || typeof admitted.id !== 'string' ||
            !/^[A-Za-z0-9_-]{1,128}$/.test(admitted.id) ||
            admitted.orchestrationId !== selectedConfig.id ||
            admitted.objective !== objective ||
            !Number.isSafeInteger(admitted.revision) || admitted.revision < 0) {
          throw new Error('Native admission returned an inconsistent Ticket identity. The Demand may already exist; inspect native history before retrying.');
        }
        // Pin the acknowledged native Ticket before the directory reload. A
        // newly admitted or old idempotent Ticket might not be in the latest 50.
        inspectedTicket = admitted.id;
        await reload();
        const verifiedTicket = ticketDetails?.ticket;
        if (!verifiedTicket || !tickets.some(ticket => ticket.id === admitted.id) ||
            verifiedTicket.id !== admitted.id ||
            verifiedTicket.orchestrationId !== selectedConfig.id ||
            verifiedTicket.objective !== objective ||
            verifiedTicket.revision < admitted.revision) {
          throw new Error('Demand ' + admitted.id +
            ' was admitted, but its native Ticket could not be verified. Refresh history before retrying.');
        }
        taskKey = crypto.randomUUID(); demandObjective = ''; demandPreflight = null;
        scopedCreationDraft = ''; scopedTestDraft = '';
        demandAttemptLimit = null; preflightAttemptLimit = null; demandDuration = null; preflightDuration = null;
        feedback = 'Native Demand ' + admitted.id +
          ' opened for inspection. Current state: ' + verifiedTicket.state +
          '. No completion or Council approval inferred.';
      });
    }
  });
  render();
  void reload();
  return { refresh: reload };
}
